//! An open PDF: bytes, PDFium handle, page geometry, verification report and
//! the rasterised page texture cache.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use pdfium_render::prelude::*;
use signer_core::{PageGeometry, SignerError, VerificationReport};

/// Largest texture edge we ask PDFium to render (keeps GPU memory bounded).
const MAX_TEXTURE_EDGE: f32 = 8192.0;
/// Upper bound on cached page textures.
const MAX_CACHED_TEXTURES: usize = 32;

/// Cache key: page index and zoom (in thousandths) — rendering is re-done
/// only when either changes, never on a plain repaint.
pub type TextureKey = (usize, u32);

pub fn zoom_key(zoom: f32) -> u32 {
    (zoom * 1000.0).round() as u32
}

pub struct Document {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pdf: PdfDocument<'static>,
    /// Geometry per page (crop box and rotation), used for coordinate conversion.
    pub pages: Vec<PageGeometry>,
    pub report: Result<VerificationReport, String>,
    /// `Err` with a reason when the document cannot be signed (e.g. encrypted).
    pub signable: Result<(), String>,
    textures: HashMap<TextureKey, TextureHandle>,
    /// Device pixels per point the cache was rendered for.
    cached_ppp: f32,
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
        Self::from_bytes(pdfium, path, bytes)
    }

    pub fn from_bytes(
        pdfium: &'static Pdfium,
        path: PathBuf,
        bytes: Vec<u8>,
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

        let signable = match guarded(|| signer_core::inspect_pdf(&bytes)) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(SignerError::EncryptedPdf)) => Err(
                "This PDF is encrypted (it has permission restrictions). It can be viewed, but signing \
                 would corrupt the encrypted content. Remove the security settings first."
                    .to_string(),
            ),
            Ok(Err(e)) => Err(e.to_string()),
            Err(p) => Err(p),
        };

        let report = match guarded(|| signer_core::verify_pdf(&bytes)) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(e.to_string()),
            Err(p) => Err(p),
        };

        Ok(Self {
            path,
            bytes,
            pdf,
            pages,
            report,
            signable,
            textures: HashMap::new(),
            cached_ppp: 0.0,
            render_errors: HashMap::new(),
        })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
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

    /// Rasterise `page` at `zoom` for a display with `ppp` pixels per point.
    pub fn render(&mut self, ctx: &Context, page: usize, zoom: f32, ppp: f32) {
        if (ppp - self.cached_ppp).abs() > f32::EPSILON {
            // Moved to a display with a different scale factor: everything is stale.
            self.textures.clear();
            self.cached_ppp = ppp;
        }
        let key = (page, zoom_key(zoom));
        if self.textures.contains_key(&key) {
            return;
        }
        let (w, h) = self.display_size(page);
        let scale = (zoom * ppp).min(MAX_TEXTURE_EDGE / w.max(h).max(1.0));
        let px_w = (w * scale).round().max(1.0) as Pixels;

        let pdf = &self.pdf;
        let result = guarded(|| -> Result<ColorImage, String> {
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
            Ok(ColorImage::from_rgba_unmultiplied(
                [bw, bh],
                &bitmap.as_rgba_bytes(),
            ))
        });
        match result {
            Ok(Ok(img)) => {
                self.evict(zoom_key(zoom));
                let tex = ctx.load_texture(
                    format!("page-{page}-{}", key.1),
                    img,
                    TextureOptions::LINEAR,
                );
                self.textures.insert(key, tex);
                self.render_errors.remove(&page);
            }
            Ok(Err(e)) | Err(e) => {
                self.render_errors.insert(page, e);
            }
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

    /// Whether the document was already certified with "no changes".
    pub fn is_locked(&self) -> bool {
        self.report.as_ref().ok().and_then(|r| r.docmdp_permission) == Some(1)
    }

    pub fn signature_count(&self) -> usize {
        self.report
            .as_ref()
            .map(|r| r.signatures.len())
            .unwrap_or(0)
    }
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
