//! An open PDF: bytes, PDFium handle, page geometry, metadata, outline,
//! verification report, text cache and rasterised page textures.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use pdfium_render::prelude::*;
use signer_core::{PageGeometry, SignerError, VerificationReport};

/// Largest texture edge we ask PDFium to render (keeps GPU memory bounded).
/// The GPU's own limit, which can be lower, is applied as well.
const MAX_TEXTURE_EDGE: f32 = 8192.0;

/// Largest texture edge usable on this GPU.
fn max_edge(ctx: &Context) -> f32 {
    (ctx.input(|i| i.max_texture_side) as f32).clamp(256.0, MAX_TEXTURE_EDGE)
}
/// Upper bound on cached page textures.
const MAX_CACHED_TEXTURES: usize = 40;

/// Cache key: page index and zoom (in thousandths). Pages are rasterised
/// again only when one of them changes, never on a plain repaint.
pub type TextureKey = (usize, u32);

pub fn zoom_key(zoom: f32) -> u32 {
    (zoom * 1000.0).round() as u32
}

/// Document information for the properties dialog.
#[derive(Debug, Clone, Default)]
pub struct DocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub version: String,
    pub file_size: usize,
}

/// One entry of the document outline (bookmarks).
#[derive(Debug, Clone)]
pub struct OutlineItem {
    pub title: String,
    pub depth: usize,
    pub page: Option<usize>,
}

/// A character on a page with its box in PDF user space.
#[derive(Debug, Clone, Copy)]
pub struct TextChar {
    pub ch: char,
    /// `[left, bottom, right, top]`; `None` for characters PDFium generated
    /// (spaces and line breaks between text runs).
    pub rect: Option<[f32; 4]>,
}

/// All characters of a page, in reading order.
#[derive(Debug, Clone, Default)]
pub struct PageText {
    pub chars: Vec<TextChar>,
}

impl PageText {
    /// Text of the characters `from..=to`.
    pub fn slice(&self, from: usize, to: usize) -> String {
        let (a, b) = (
            from.min(to),
            from.max(to).min(self.chars.len().saturating_sub(1)),
        );
        if self.chars.is_empty() {
            return String::new();
        }
        let mut s: String = self.chars[a..=b].iter().map(|c| c.ch).collect();
        s = s.replace("\r\n", "\n").replace('\r', "\n");
        s
    }

    /// Index of the character closest to a point (user space), within `tolerance`.
    pub fn char_near(&self, x: f32, y: f32, tolerance: f32) -> Option<usize> {
        let mut best = None;
        let mut best_d = f32::MAX;
        for (i, c) in self.chars.iter().enumerate() {
            let Some([l, b, r, t]) = c.rect else { continue };
            let dx = if x < l {
                l - x
            } else if x > r {
                x - r
            } else {
                0.0
            };
            let dy = if y < b {
                b - y
            } else if y > t {
                y - t
            } else {
                0.0
            };
            // Prefer characters on the same line.
            let d = dx + dy * 3.0;
            if d < best_d {
                best_d = d;
                best = Some(i);
            }
        }
        best.filter(|_| best_d <= tolerance)
    }

    /// Rectangles covering `from..=to`, merged per line.
    pub fn rects(&self, from: usize, to: usize) -> Vec<[f32; 4]> {
        let (a, b) = (from.min(to), from.max(to));
        let mut out: Vec<[f32; 4]> = Vec::new();
        for c in self.chars.iter().take(b + 1).skip(a) {
            let Some(r) = c.rect else { continue };
            match out.last_mut() {
                Some(last)
                    if (last[1] - r[1]).abs() < (r[3] - r[1]).max(1.0) * 0.5
                        && r[0] >= last[0] - 1.0 =>
                {
                    last[0] = last[0].min(r[0]);
                    last[1] = last[1].min(r[1]);
                    last[2] = last[2].max(r[2]);
                    last[3] = last[3].max(r[3]);
                }
                _ => out.push(r),
            }
        }
        out
    }

    /// Case-insensitive occurrences of `needle`, as `(first, last)` char indices.
    pub fn find_all(&self, needle: &str) -> Vec<(usize, usize)> {
        let needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
        if needle.is_empty() {
            return Vec::new();
        }
        let hay: Vec<char> = self
            .chars
            .iter()
            .map(|c| {
                if c.ch == '\r' || c.ch == '\n' {
                    ' '
                } else {
                    c.ch.to_lowercase().next().unwrap_or(c.ch)
                }
            })
            .collect();
        let mut hits = Vec::new();
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            if hay[i..i + needle.len()] == needle[..] {
                hits.push((i, i + needle.len() - 1));
                i += needle.len();
            } else {
                i += 1;
            }
        }
        hits
    }
}

pub struct Document {
    pub path: PathBuf,
    /// Tab title.
    pub title: String,
    pub bytes: Vec<u8>,
    pdf: PdfDocument<'static>,
    /// Geometry per page (crop box and rotation), used for coordinate conversion.
    pub pages: Vec<PageGeometry>,
    pub report: Result<VerificationReport, String>,
    /// `Err` with a reason when the document cannot be signed (e.g. encrypted).
    pub signable: Result<(), String>,
    /// Set for views of an earlier signed revision.
    pub read_only: bool,
    pub info: DocInfo,
    pub outline: Vec<OutlineItem>,
    textures: HashMap<TextureKey, TextureHandle>,
    thumbs: HashMap<usize, TextureHandle>,
    text: HashMap<usize, Arc<PageText>>,
    /// Device pixels per point and night mode the cache was rendered for.
    cached_ppp: f32,
    cached_night: bool,
    pub render_errors: HashMap<usize, String>,
}

/// Errors when opening a document, already phrased for the user.
pub struct OpenError {
    pub title: &'static str,
    pub message: String,
}

impl Document {
    pub fn open(pdfium: &'static Pdfium, path: PathBuf) -> Result<Self, OpenError> {
        let bytes = std::fs::read(&path).map_err(|e| OpenError {
            title: "Cannot open file",
            message: format!("{}\n\n{e}", path.display()),
        })?;
        Self::from_bytes(pdfium, path, bytes, None, false)
    }

    pub fn from_bytes(
        pdfium: &'static Pdfium,
        path: PathBuf,
        bytes: Vec<u8>,
        title: Option<String>,
        read_only: bool,
    ) -> Result<Self, OpenError> {
        let pdf = pdfium.load_pdf_from_byte_vec(bytes.clone(), None).map_err(|e| match e {
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => OpenError {
                title: "Password-protected PDF",
                message: "This PDF is encrypted with an open password. Remove the password protection \
                          (for example with your PDF editor's \"Remove security\" option) and open it again."
                    .into(),
            },
            PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => OpenError {
                title: "Not a valid PDF",
                message: format!("{} is damaged or is not a PDF document.", path.display()),
            },
            other => OpenError { title: "Cannot open PDF", message: other.to_string() },
        })?;

        let page_count = pdf.pages().len().max(0) as usize;
        if page_count == 0 {
            return Err(OpenError {
                title: "Empty PDF",
                message: "The document has no pages.".into(),
            });
        }

        // Geometry from our own parser so the coordinates match what signing uses;
        // fall back to PDFium's page sizes if the file is unusual.
        let core_pages = guarded(|| signer_core::page_geometries(&bytes))
            .ok()
            .and_then(Result::ok);
        let pages = match core_pages {
            Some(p) if p.len() == page_count => p,
            _ => (0..page_count)
                .map(|i| {
                    let (w, h) = pdf
                        .pages()
                        .get(i as PdfPageIndex)
                        .map(|p| (f64::from(p.width().value), f64::from(p.height().value)))
                        .unwrap_or((612.0, 792.0));
                    PageGeometry {
                        media_box: [0.0, 0.0, w, h],
                        crop_box: [0.0, 0.0, w, h],
                        rotate: 0,
                    }
                })
                .collect(),
        };

        let signable = if read_only {
            Err("This is a view of an earlier signed version. Open the current document to sign it.".to_string())
        } else {
            match guarded(|| signer_core::inspect_pdf(&bytes)) {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(SignerError::EncryptedPdf)) => Err(
                    "This PDF is encrypted (it has permission restrictions). It can be viewed, but signing \
                     would corrupt the encrypted content. Remove the security settings first."
                        .to_string(),
                ),
                Ok(Err(e)) => Err(e.to_string()),
                Err(p) => Err(p),
            }
        };

        let report = match guarded(|| signer_core::verify_pdf(&bytes)) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(e.to_string()),
            Err(p) => Err(p),
        };

        let info = read_info(&pdf, bytes.len());
        let outline = guarded(|| read_outline(&pdf)).unwrap_or_default();
        let title = title.unwrap_or_else(|| file_name(&path));

        Ok(Self {
            path,
            title,
            bytes,
            pdf,
            pages,
            report,
            signable,
            read_only,
            info,
            outline,
            textures: HashMap::new(),
            thumbs: HashMap::new(),
            text: HashMap::new(),
            cached_ppp: 0.0,
            cached_night: false,
            render_errors: HashMap::new(),
        })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn file_name(&self) -> String {
        file_name(&self.path)
    }

    /// Displayed page size in PDF points.
    pub fn display_size(&self, page: usize) -> (f32, f32) {
        let (w, h) = self.pages[page].display_size();
        (w as f32, h as f32)
    }

    pub fn has_texture(&self, page: usize, zoom: f32) -> bool {
        self.textures.contains_key(&(page, zoom_key(zoom)))
    }

    pub fn cached_texture(&self, page: usize, zoom: f32) -> Option<&TextureHandle> {
        self.textures.get(&(page, zoom_key(zoom)))
    }

    /// Any cached texture of the page, used as a placeholder while re-rendering at a new zoom.
    pub fn any_texture(&self, page: usize) -> Option<&TextureHandle> {
        self.textures
            .iter()
            .find(|((p, _), _)| *p == page)
            .map(|(_, t)| t)
    }

    fn rasterise(&self, page: usize, px_w: Pixels, night: bool) -> Result<ColorImage, String> {
        let pdf = &self.pdf;
        guarded(|| -> Result<ColorImage, String> {
            let p = pdf
                .pages()
                .get(page as PdfPageIndex)
                .map_err(|e| e.to_string())?;
            let cfg = PdfRenderConfig::new()
                .set_target_width(px_w)
                .render_form_data(true)
                .render_annotations(true)
                .set_clear_color(PdfColor::WHITE);
            let bitmap = p.render_with_config(&cfg).map_err(|e| e.to_string())?;
            let (bw, bh) = (bitmap.width() as usize, bitmap.height() as usize);
            let mut rgba = bitmap.as_rgba_bytes();
            if night {
                night_filter(&mut rgba);
            }
            Ok(ColorImage::from_rgba_unmultiplied([bw, bh], &rgba))
        })?
    }

    /// Rasterise `page` at `zoom` for a display with `ppp` pixels per point.
    pub fn render(&mut self, ctx: &Context, page: usize, zoom: f32, ppp: f32, night: bool) {
        if (ppp - self.cached_ppp).abs() > f32::EPSILON || night != self.cached_night {
            // New display scale or night mode: everything is stale.
            self.textures.clear();
            self.thumbs.clear();
            self.cached_ppp = ppp;
            self.cached_night = night;
        }
        let key = (page, zoom_key(zoom));
        if self.textures.contains_key(&key) {
            return;
        }
        let (w, h) = self.display_size(page);
        // Stay below the GPU limit on both edges (rounding included).
        let scale = (zoom * ppp).min((max_edge(ctx) - 2.0) / w.max(h).max(1.0));
        let px_w = (w * scale).floor().max(1.0) as Pixels;
        match self.rasterise(page, px_w, night) {
            Ok(img) => {
                self.evict(zoom_key(zoom));
                let tex = ctx.load_texture(
                    format!("page-{page}-{}", key.1),
                    img,
                    TextureOptions::LINEAR,
                );
                self.textures.insert(key, tex);
                self.render_errors.remove(&page);
            }
            Err(e) => {
                self.render_errors.insert(page, e);
            }
        }
    }

    pub fn thumbnail(&self, page: usize) -> Option<&TextureHandle> {
        self.thumbs.get(&page)
    }

    /// Rasterise a thumbnail `width_pt` points wide.
    pub fn render_thumbnail(&mut self, ctx: &Context, page: usize, width_pt: f32, ppp: f32) {
        if self.thumbs.contains_key(&page) {
            return;
        }
        let (w, h) = self.display_size(page);
        let scale = (width_pt * ppp / w.max(1.0)).min((max_edge(ctx) - 2.0) / w.max(h).max(1.0));
        let px_w = (w * scale).floor().max(16.0) as Pixels;
        if let Ok(img) = self.rasterise(page, px_w, self.cached_night) {
            let tex = ctx.load_texture(format!("thumb-{page}"), img, TextureOptions::LINEAR);
            self.thumbs.insert(page, tex);
        }
    }

    fn evict(&mut self, current_zoom: u32) {
        if self.textures.len() < MAX_CACHED_TEXTURES {
            return;
        }
        // Drop other zoom levels first, then arbitrary pages.
        self.textures.retain(|(_, z), _| *z == current_zoom);
        while self.textures.len() >= MAX_CACHED_TEXTURES {
            let Some(k) = self.textures.keys().next().copied() else {
                break;
            };
            self.textures.remove(&k);
        }
    }

    /// Characters of a page (extracted once and cached).
    pub fn page_text(&mut self, page: usize) -> Arc<PageText> {
        if let Some(t) = self.text.get(&page) {
            return t.clone();
        }
        let pdf = &self.pdf;
        let text = guarded(|| -> PageText {
            let Ok(p) = pdf.pages().get(page as PdfPageIndex) else {
                return PageText::default();
            };
            let Ok(t) = p.text() else {
                return PageText::default();
            };
            let chars = t
                .chars()
                .iter()
                .filter_map(|c| {
                    let ch = c.unicode_char()?;
                    let rect = c.loose_bounds().ok().map(|r| {
                        [
                            r.left().value,
                            r.bottom().value,
                            r.right().value,
                            r.top().value,
                        ]
                    });
                    Some(TextChar {
                        ch,
                        rect: rect.filter(|r| r[2] > r[0] && r[3] > r[1]),
                    })
                })
                .collect();
            PageText { chars }
        })
        .unwrap_or_default();
        let text = Arc::new(text);
        self.text.insert(page, text.clone());
        text
    }

    /// Whole-document text, pages separated by form feeds.
    pub fn all_text(&mut self) -> String {
        (0..self.page_count())
            .map(|p| {
                let t = self.page_text(p);
                if t.chars.is_empty() {
                    String::new()
                } else {
                    t.slice(0, t.chars.len() - 1)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\u{c}\n")
    }

    /// Render a page to a PNG file at `dpi`.
    pub fn export_png(&self, page: usize, dpi: f32, out: &Path) -> Result<(), String> {
        let (w, _) = self.display_size(page);
        let px_w = (w / 72.0 * dpi).round() as Pixels;
        let pdf = &self.pdf;
        guarded(|| -> Result<(), String> {
            let p = pdf
                .pages()
                .get(page as PdfPageIndex)
                .map_err(|e| e.to_string())?;
            let cfg = PdfRenderConfig::new()
                .set_target_width(px_w)
                .render_form_data(true)
                .render_annotations(true);
            let img = p
                .render_with_config(&cfg)
                .map_err(|e| e.to_string())?
                .as_image()
                .map_err(|e| e.to_string())?;
            img.save(out).map_err(|e| e.to_string())
        })?
    }

    /// Whether the document was certified with "no changes".
    pub fn is_locked(&self) -> bool {
        self.report.as_ref().ok().and_then(|r| r.docmdp_permission) == Some(1)
    }

    pub fn signature_count(&self) -> usize {
        self.report
            .as_ref()
            .map(|r| r.signatures.len())
            .unwrap_or(0)
    }

    /// Pages changed after any signature (for the tamper locator).
    pub fn changed_pages(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .report
            .as_ref()
            .map(|r| {
                r.signatures
                    .iter()
                    .flat_map(|s| s.changed_pages.iter().map(|&p| p as usize))
                    .collect()
            })
            .unwrap_or_default();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Darken the page for night reading: invert lightness while keeping hues.
fn night_filter(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let (r, g, b) = (f32::from(px[0]), f32::from(px[1]), f32::from(px[2]));
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        // Inverting each channel flips hue; shifting by (max + min) keeps it.
        let shift = 255.0 - (max + min);
        let map = |c: f32| ((c + shift).clamp(0.0, 255.0) * 0.86 + 18.0) as u8;
        px[0] = map(r);
        px[1] = map(g);
        px[2] = map(b);
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn read_info(pdf: &PdfDocument<'_>, size: usize) -> DocInfo {
    use PdfDocumentMetadataTagType as T;
    let meta = pdf.metadata();
    let get = |t: T| {
        meta.get(t)
            .map(|m| m.value().trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let date = |t: T| get(t).map(|d| signer_core::verify::parse_pdf_date(&d).unwrap_or(d));
    DocInfo {
        title: get(T::Title),
        author: get(T::Author),
        subject: get(T::Subject),
        keywords: get(T::Keywords),
        creator: get(T::Creator),
        producer: get(T::Producer),
        created: date(T::CreationDate),
        modified: date(T::ModificationDate),
        version: format!("{:?}", pdf.version())
            .replace("Pdf", "PDF ")
            .replace('_', "."),
        file_size: size,
    }
}

fn read_outline(pdf: &PdfDocument<'_>) -> Vec<OutlineItem> {
    fn walk(b: Option<PdfBookmark<'_>>, depth: usize, out: &mut Vec<OutlineItem>) {
        let mut cur = b;
        let mut guard = 0;
        while let Some(bm) = cur {
            guard += 1;
            if guard > 5000 || out.len() > 5000 || depth > 16 {
                return;
            }
            let page = bm
                .destination()
                .and_then(|d| d.page_index().ok())
                .or_else(|| {
                    bm.action().and_then(|a| {
                        a.as_local_destination_action()
                            .and_then(|l| l.destination().ok())
                            .and_then(|d| d.page_index().ok())
                    })
                })
                .map(|i| i as usize);
            out.push(OutlineItem {
                title: bm.title().unwrap_or_default(),
                depth,
                page,
            });
            walk(bm.first_child(), depth + 1, out);
            cur = bm.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(pdf.bookmarks().root(), 0, &mut out);
    out
}

/// Run `f`, converting a panic into an error message instead of crashing the UI.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown error".into());
        format!("An internal error occurred while processing the document: {msg}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> PageText {
        PageText {
            chars: s
                .chars()
                .enumerate()
                .map(|(i, ch)| TextChar {
                    ch,
                    rect: Some([i as f32 * 5.0, 0.0, i as f32 * 5.0 + 5.0, 10.0]),
                })
                .collect(),
        }
    }

    #[test]
    fn finds_case_insensitively() {
        let t = text("Fees and fees and FEES");
        assert_eq!(t.find_all("fees"), vec![(0, 3), (9, 12), (18, 21)]);
        assert!(t.find_all("").is_empty());
    }

    #[test]
    fn slices_and_merges_rects() {
        let t = text("hello world");
        assert_eq!(t.slice(6, 10), "world");
        assert_eq!(t.slice(10, 6), "world");
        assert_eq!(t.rects(0, 4).len(), 1);
        assert_eq!(t.char_near(26.0, 5.0, 2.0), Some(5));
    }

    #[test]
    fn night_filter_darkens_white_and_keeps_hue() {
        let mut px = [255, 255, 255, 255, 200, 30, 30, 255];
        night_filter(&mut px);
        assert!(px[0] < 40, "white becomes dark");
        assert!(px[4] > px[5] && px[4] > px[6], "red stays red");
    }
}
