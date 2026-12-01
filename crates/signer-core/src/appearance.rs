//! Visible signature appearances.
//!
//! An appearance is first composed into a small list of [`Shape`]s (rectangles,
//! lines, an optional logo image and text runs) in box coordinates with the
//! origin at the bottom-left. The same list is turned into a PDF content
//! stream by [`content_stream`] and painted on screen by the desktop app, so
//! the preview and the signed output always match.
//!
//! Text uses the standard 14 Helvetica fonts (no embedding needed) and is
//! sized with the Helvetica AFM metrics so it fits the box exactly.

use std::io::Write;

use crate::error::{Result, SignerError};
use crate::incremental::write_real;

/// The information shown in the signature box. Presets never contain any of
/// this: every personal field is supplied when signing.
#[derive(Debug, Clone, Default)]
pub struct AppearanceText {
    /// Common name from the signing certificate.
    pub signer_cn: String,
    /// ISO-8601 UTC timestamp, e.g. `2026-11-29T10:15:30.123Z`.
    pub date_iso: String,
    /// Display name, shown when it differs from the certificate name.
    pub name: Option<String>,
    pub email: Option<String>,
    pub mobile: Option<String>,
    pub reason: Option<String>,
    pub location: Option<String>,
}

fn non_empty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

impl AppearanceText {
    /// The lines in display order. The first is the title.
    pub fn lines(&self) -> Vec<String> {
        let mut v = vec![format!("Digitally signed by {}", self.signer_cn)];
        if let Some(n) = non_empty(&self.name).filter(|n| *n != self.signer_cn.trim()) {
            v.push(format!("Name: {n}"));
        }
        if let Some(e) = non_empty(&self.email) {
            v.push(format!("Email: {e}"));
        }
        if let Some(m) = non_empty(&self.mobile) {
            v.push(format!("Mobile: {m}"));
        }
        v.push(format!("Date: {}", self.date_iso));
        if let Some(r) = non_empty(&self.reason) {
            v.push(format!("Reason: {r}"));
        }
        if let Some(l) = non_empty(&self.location) {
            v.push(format!("Location: {l}"));
        }
        v
    }
}

/// Built-in appearance designs. None of them carries personal data; the
/// logo presets draw an image supplied at signing time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum AppearancePreset {
    /// Adobe Acrobat's "Standard Text" look: the name large on the left and
    /// the details on the right, drawn directly on the page without a frame.
    #[default]
    Standard,
    /// Light panel with an accent bar.
    Classic,
    /// White panel with a hairline border.
    Minimal,
    /// Centered text inside a double border.
    Stamp,
    /// The logo, faded and centred, behind a centred text block.
    LogoWatermark,
    /// The logo in a column on the left, text on the right.
    LogoSide,
}

impl AppearancePreset {
    pub const ALL: [AppearancePreset; 6] = [
        Self::Standard,
        Self::Classic,
        Self::Minimal,
        Self::Stamp,
        Self::LogoWatermark,
        Self::LogoSide,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Classic => "Classic",
            Self::Minimal => "Minimal",
            Self::Stamp => "Stamp",
            Self::LogoWatermark => "Logo watermark",
            Self::LogoSide => "Logo side",
        }
    }

    /// Identifier used on the command line and in settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Classic => "classic",
            Self::Minimal => "minimal",
            Self::Stamp => "stamp",
            Self::LogoWatermark => "logo-watermark",
            Self::LogoSide => "logo-side",
        }
    }

    pub fn needs_logo(self) -> bool {
        matches!(self, Self::LogoWatermark | Self::LogoSide)
    }
}

impl std::str::FromStr for AppearancePreset {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| {
                format!(
                    "unknown style '{s}' (use {})",
                    Self::ALL.map(|p| p.id()).join(", ")
                )
            })
    }
}

/// A decoded logo, ready to embed as an image XObject.
#[derive(Clone, PartialEq, Eq)]
pub struct LogoImage {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGB samples, row-major.
    pub rgb: Vec<u8>,
    /// 8-bit alpha samples, if the logo has transparency.
    pub alpha: Option<Vec<u8>>,
}

impl std::fmt::Debug for LogoImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogoImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("alpha", &self.alpha.is_some())
            .finish()
    }
}

/// Longest edge of an embedded logo, in pixels. Larger images are downscaled;
/// at typical signature sizes this is still well above 300 dpi.
const MAX_LOGO_EDGE: u32 = 900;

impl LogoImage {
    /// Decode a PNG, JPEG or TIFF image.
    ///
    /// Images without an alpha channel get one derived from their background:
    /// near-white pixels become transparent (with a soft edge), so logos on a
    /// white canvas sit cleanly on any appearance background.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let img =
            image::load_from_memory(bytes).map_err(|e| SignerError::InvalidImage(e.to_string()))?;
        let had_alpha = img.color().has_alpha();
        let mut rgba = img.to_rgba8();
        if rgba.width() == 0 || rgba.height() == 0 {
            return Err(SignerError::InvalidImage("the image is empty".into()));
        }
        if !had_alpha {
            // Distance from white decides opacity; un-blend the colour so
            // anti-aliased edges keep their hue instead of turning pale.
            for p in rgba.pixels_mut() {
                let [r, g, b, _] = p.0;
                let d = 255 - r.min(g).min(b);
                let a = (u32::from(d) * 255 / 48).min(255) as u8;
                let unblend = |c: u8| -> u8 {
                    if a == 0 {
                        return 255;
                    }
                    let af = f32::from(a) / 255.0;
                    ((f32::from(c) - 255.0 * (1.0 - af)) / af).clamp(0.0, 255.0) as u8
                };
                p.0 = [unblend(r), unblend(g), unblend(b), a];
            }
        }

        // Trim fully transparent borders so the logo fills its slot.
        let (w, h) = rgba.dimensions();
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
        for (x, y, p) in rgba.enumerate_pixels() {
            if p.0[3] > 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        if x0 > x1 || y0 > y1 {
            return Err(SignerError::InvalidImage("the image is blank".into()));
        }
        if (x0, y0, x1, y1) != (0, 0, w - 1, h - 1) {
            rgba = image::imageops::crop_imm(&rgba, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
        }

        let (w, h) = rgba.dimensions();
        if w.max(h) > MAX_LOGO_EDGE {
            let scale = f64::from(MAX_LOGO_EDGE) / f64::from(w.max(h));
            let (nw, nh) = (
                ((f64::from(w) * scale).round() as u32).max(1),
                ((f64::from(h) * scale).round() as u32).max(1),
            );
            rgba = image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Lanczos3);
        }
        let (width, height) = rgba.dimensions();
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        let mut alpha = Vec::with_capacity((width * height) as usize);
        for p in rgba.pixels() {
            rgb.extend_from_slice(&p.0[..3]);
            alpha.push(p.0[3]);
        }
        let opaque = alpha.iter().all(|&a| a == 255);
        Ok(Self {
            width,
            height,
            rgb,
            alpha: (!opaque).then_some(alpha),
        })
    }

    /// Load from a file.
    pub fn from_file(path: impl AsRef<std::path::Path>) -> Result<Self> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Width divided by height.
    pub fn aspect(&self) -> f64 {
        f64::from(self.width) / f64::from(self.height.max(1))
    }

    /// Unpremultiplied RGBA samples (for on-screen previews).
    pub fn rgba(&self) -> Vec<u8> {
        let n = (self.width * self.height) as usize;
        let mut out = Vec::with_capacity(n * 4);
        for i in 0..n {
            out.extend_from_slice(&self.rgb[i * 3..i * 3 + 3]);
            out.push(self.alpha.as_ref().map_or(255, |a| a[i]));
        }
        out
    }
}

/// An RGB colour with components in `0.0..=1.0`.
pub type Rgb = [f64; 3];

/// One drawing primitive, in box coordinates (origin bottom-left, PDF points).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
        fill: Option<Rgb>,
        stroke: Option<(Rgb, f64)>,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: Rgb,
        width: f64,
    },
    /// The logo, drawn into the given rectangle with the given opacity.
    Image {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        opacity: f64,
    },
    /// A line of text; `(x, y)` is the start of its baseline.
    Text {
        x: f64,
        y: f64,
        size: f64,
        bold: bool,
        color: Rgb,
        text: String,
    },
}

/// Resource names used by the content stream.
pub const FONT_REGULAR: &str = "F1";
pub const FONT_BOLD: &str = "F2";
pub const IMAGE: &str = "Im1";

const ACCENT: Rgb = [0.165, 0.290, 0.612];
const BORDER: Rgb = [0.239, 0.353, 0.643];
const TITLE: Rgb = [0.102, 0.165, 0.341];
const BODY: Rgb = [0.20, 0.22, 0.27];
const MUTED_BORDER: Rgb = [0.74, 0.76, 0.80];
const WHITE: Rgb = [1.0, 1.0, 1.0];
const LEADING: f64 = 1.25;
/// Cap height and descender of Helvetica, in ems.
const CAP: f64 = 0.72;
const DESC: f64 = 0.21;

/// Compose the appearance of a `width` x `height` box.
///
/// `logo_aspect` is the logo's width/height; logo presets without a logo are
/// laid out as if the logo were absent.
pub fn compose(
    width: f64,
    height: f64,
    text: &AppearanceText,
    preset: AppearancePreset,
    logo_aspect: Option<f64>,
) -> Vec<Shape> {
    let lines = text.lines();
    let short = width.min(height);
    let pad = (short * 0.08).clamp(1.5, 8.0);
    let border_w = (short * 0.01).clamp(0.5, 1.0);
    let mut s = Vec::new();
    let frame = |fill: Rgb, stroke: Rgb, w: f64, radius: f64| Shape::Rect {
        x: w / 2.0,
        y: w / 2.0,
        w: width - w,
        h: height - w,
        radius,
        fill: Some(fill),
        stroke: Some((stroke, w)),
    };

    match preset {
        AppearancePreset::Standard => {
            const INK: Rgb = [0.0, 0.0, 0.0];
            let display = non_empty(&text.name)
                .unwrap_or(text.signer_cn.trim())
                .to_string();
            let details: Vec<String> = lines
                .iter()
                .filter(|l| !l.starts_with("Name: "))
                .cloned()
                .collect();
            if width / height >= 2.0 {
                // Side by side, as Acrobat does for wide boxes.
                let col = width * 0.46;
                s.extend(fit_name(
                    pad,
                    pad,
                    col - pad * 1.5,
                    height - 2.0 * pad,
                    &display,
                    INK,
                ));
                let left = col + pad * 0.5;
                s.extend(fit_text(
                    left,
                    pad,
                    width - left - pad,
                    height - 2.0 * pad,
                    &details,
                    Align::Left,
                    INK,
                    INK,
                ));
            } else {
                let name_h = (height - 2.0 * pad) * 0.42;
                s.extend(fit_name(
                    pad,
                    height - pad - name_h,
                    width - 2.0 * pad,
                    name_h,
                    &display,
                    INK,
                ));
                s.extend(fit_text(
                    pad,
                    pad,
                    width - 2.0 * pad,
                    height - 2.0 * pad - name_h - pad * 0.5,
                    &details,
                    Align::Left,
                    INK,
                    INK,
                ));
            }
        }
        AppearancePreset::Classic => {
            let accent_w = (width * 0.012).clamp(1.0, 3.5);
            s.push(frame([0.965, 0.973, 0.992], BORDER, border_w, 0.0));
            s.push(Shape::Rect {
                x: 0.0,
                y: 0.0,
                w: accent_w,
                h: height,
                radius: 0.0,
                fill: Some(ACCENT),
                stroke: None,
            });
            let left = accent_w + pad * 1.6;
            s.extend(fit_text(
                left,
                pad,
                width - left - pad,
                height - 2.0 * pad,
                &lines,
                Align::Left,
                TITLE,
                BODY,
            ));
        }
        AppearancePreset::Minimal => {
            s.push(frame(WHITE, MUTED_BORDER, 0.5, 0.0));
            s.extend(fit_text(
                pad,
                pad,
                width - 2.0 * pad,
                height - 2.0 * pad,
                &lines,
                Align::Block,
                [0.12, 0.13, 0.16],
                [0.30, 0.32, 0.36],
            ));
        }
        AppearancePreset::Stamp => {
            let r = (short * 0.10).min(6.0);
            let outer = (short * 0.025).clamp(0.8, 1.6);
            s.push(frame([0.972, 0.980, 0.996], ACCENT, outer, r));
            let inset = outer + (short * 0.035).clamp(1.2, 3.0);
            s.push(Shape::Rect {
                x: inset,
                y: inset,
                w: width - 2.0 * inset,
                h: height - 2.0 * inset,
                radius: (r - inset / 2.0).max(0.0),
                fill: None,
                stroke: Some((ACCENT, outer * 0.45)),
            });
            let p = inset + pad * 0.8;
            s.extend(fit_text(
                p,
                p,
                width - 2.0 * p,
                height - 2.0 * p,
                &lines,
                Align::Lines,
                ACCENT,
                BODY,
            ));
        }
        AppearancePreset::LogoWatermark => {
            s.push(frame(WHITE, MUTED_BORDER, 0.5, 0.0));
            if let Some(a) = logo_aspect {
                let (iw, ih) = fit_aspect(width * 0.70, height * 0.64, a);
                s.push(Shape::Image {
                    x: (width - iw) / 2.0,
                    y: (height - ih) / 2.0,
                    w: iw,
                    h: ih,
                    opacity: 0.10,
                });
            }
            s.extend(fit_text(
                pad,
                pad,
                width - 2.0 * pad,
                height - 2.0 * pad,
                &lines,
                Align::Block,
                TITLE,
                BODY,
            ));
        }
        AppearancePreset::LogoSide => {
            s.push(frame(WHITE, MUTED_BORDER, 0.5, 0.0));
            let col = match logo_aspect {
                Some(a) => (height * 0.62 * a).clamp(width * 0.18, width * 0.38),
                None => 0.0,
            };
            if let Some(a) = logo_aspect {
                let (iw, ih) = fit_aspect(col - pad, height - 2.0 * pad, a);
                s.push(Shape::Image {
                    x: pad + (col - pad - iw) / 2.0,
                    y: (height - ih) / 2.0,
                    w: iw,
                    h: ih,
                    opacity: 1.0,
                });
                s.push(Shape::Line {
                    x1: col + pad * 0.6,
                    y1: pad,
                    x2: col + pad * 0.6,
                    y2: height - pad,
                    color: MUTED_BORDER,
                    width: 0.6,
                });
            }
            let left = if col > 0.0 { col + pad * 1.4 } else { pad };
            s.extend(fit_text(
                left,
                pad,
                width - left - pad,
                height - 2.0 * pad,
                &lines,
                Align::Left,
                TITLE,
                BODY,
            ));
        }
    }
    s
}

fn fit_aspect(max_w: f64, max_h: f64, aspect: f64) -> (f64, f64) {
    let (max_w, max_h) = (max_w.max(0.0), max_h.max(0.0));
    if max_w / max_h.max(1e-9) > aspect {
        (max_h * aspect, max_h)
    } else {
        (max_w, max_w / aspect)
    }
}

/// Draw `name` as large as fits in `(x, y, w, h)`, on one line or split over
/// two, vertically centred (the large name of the Standard style).
fn fit_name(x: f64, y: f64, w: f64, h: f64, name: &str, color: Rgb) -> Vec<Shape> {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let one = (h / (CAP + DESC)).min(w / text_width(name, false).max(1e-9));
    // Best split into two lines at a space, if any.
    let two = name
        .char_indices()
        .filter(|(_, c)| *c == ' ')
        .map(|(i, _)| {
            let (a, b) = (name[..i].trim(), name[i..].trim());
            let widest = text_width(a, false).max(text_width(b, false)).max(1e-9);
            (
                (h / (CAP + DESC + LEADING)).min(w / widest),
                vec![a.to_string(), b.to_string()],
            )
        })
        .max_by(|p, q| p.0.total_cmp(&q.0));
    let (size, lines) = match two {
        Some((size2, l)) if size2 > one * 1.15 => (size2, l),
        _ => (one, vec![name.to_string()]),
    };
    let size = size.clamp(3.0, 36.0);
    let n = lines.len() as f64;
    let line_h = size * LEADING;
    let block_h = size * (CAP + DESC) + line_h * (n - 1.0);
    let first = y + (h - block_h) / 2.0 + block_h - size * CAP;
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| Shape::Text {
            x,
            y: first - line_h * i as f64,
            size,
            bold: false,
            color,
            text: fit_line(&l, false, w / size),
        })
        .collect()
}

/// Horizontal placement of a text block.
#[derive(Clone, Copy, PartialEq)]
enum Align {
    /// Lines start at the left edge.
    Left,
    /// Every line is centred (stamp).
    Lines,
    /// The block is centred, lines stay left-aligned within it.
    Block,
}

/// Largest font size used for the detail lines; big boxes get bigger text,
/// but never shouting.
const MAX_TEXT_SIZE: f64 = 20.0;

/// Size `lines` to fill the area `(x, y, w, h)` and centre them vertically.
#[allow(clippy::too_many_arguments)]
fn fit_text(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    lines: &[String],
    align: Align,
    title: Rgb,
    body: Rgb,
) -> Vec<Shape> {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let n = lines.len().max(1) as f64;
    let size_h = h / (CAP + DESC + LEADING * (n - 1.0));
    let size_w = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let tw = text_width(l, i == 0);
            if tw > 0.0 {
                w / tw
            } else {
                f64::INFINITY
            }
        })
        .fold(f64::INFINITY, f64::min);
    // Keep a little air above and below the block.
    let size = (size_h * 0.92).min(size_w).clamp(3.0, MAX_TEXT_SIZE);
    let line_h = size * LEADING;
    let block_h = size * (CAP + DESC) + line_h * (n - 1.0);
    let first = y + (h - block_h) / 2.0 + block_h - size * CAP;
    let fitted: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| fit_line(l, i == 0, w / size))
        .collect();
    let block_w = fitted
        .iter()
        .enumerate()
        .map(|(i, t)| text_width(t, i == 0) * size)
        .fold(0.0, f64::max);
    fitted
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let bold = i == 0;
            let tw = text_width(&text, bold) * size;
            Shape::Text {
                x: match align {
                    Align::Left => x,
                    Align::Lines => x + (w - tw) / 2.0,
                    Align::Block => x + (w - block_w) / 2.0,
                },
                y: first - line_h * i as f64,
                size,
                bold,
                color: if bold { title } else { body },
                text,
            }
        })
        .collect()
}

/// Whether the shapes draw the logo.
pub fn uses_image(shapes: &[Shape]) -> bool {
    shapes.iter().any(|s| matches!(s, Shape::Image { .. }))
}

/// Opacity values used by images, for the `/ExtGState` resources.
pub fn opacities(shapes: &[Shape]) -> Vec<f64> {
    let mut v: Vec<f64> = shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Image { opacity, .. } if *opacity < 1.0 => Some(*opacity),
            _ => None,
        })
        .collect();
    v.dedup();
    v
}

/// Name of the graphics state used for an opacity value.
pub fn gs_name(opacity: f64) -> String {
    format!("GS{}", (opacity * 100.0).round() as u32)
}

/// Build the content stream of the appearance Form XObject.
pub fn content_stream_for(shapes: &[Shape]) -> Vec<u8> {
    let mut b = Vec::new();
    let num = |b: &mut Vec<u8>, v: f64| {
        write_real(b, v);
        b.push(b' ');
    };
    let rgb = |b: &mut Vec<u8>, c: Rgb, op: &str| {
        for v in c {
            write_real(b, v);
            b.push(b' ');
        }
        b.extend_from_slice(op.as_bytes());
        b.push(b'\n');
    };
    b.extend_from_slice(b"q\n");
    for shape in shapes {
        match shape {
            Shape::Rect {
                x,
                y,
                w,
                h,
                radius,
                fill,
                stroke,
            } => {
                b.extend_from_slice(b"q\n");
                if let Some(c) = fill {
                    rgb(&mut b, *c, "rg");
                }
                if let Some((c, lw)) = stroke {
                    rgb(&mut b, *c, "RG");
                    num(&mut b, *lw);
                    b.extend_from_slice(b"w\n");
                }
                rect_path(&mut b, *x, *y, *w, *h, *radius);
                b.extend_from_slice(match (fill.is_some(), stroke.is_some()) {
                    (true, true) => b"B\n",
                    (true, false) => b"f\n",
                    (false, true) => b"S\n",
                    (false, false) => b"n\n",
                });
                b.extend_from_slice(b"Q\n");
            }
            Shape::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                width,
            } => {
                b.extend_from_slice(b"q\n");
                rgb(&mut b, *color, "RG");
                num(&mut b, *width);
                b.extend_from_slice(b"w\n");
                num(&mut b, *x1);
                num(&mut b, *y1);
                b.extend_from_slice(b"m ");
                num(&mut b, *x2);
                num(&mut b, *y2);
                b.extend_from_slice(b"l S\nQ\n");
            }
            Shape::Image {
                x,
                y,
                w,
                h,
                opacity,
            } => {
                b.extend_from_slice(b"q\n");
                if *opacity < 1.0 {
                    let _ = writeln!(b, "/{} gs", gs_name(*opacity));
                }
                num(&mut b, *w);
                b.extend_from_slice(b"0 0 ");
                num(&mut b, *h);
                num(&mut b, *x);
                num(&mut b, *y);
                let _ = writeln!(b, "cm /{IMAGE} Do");
                b.extend_from_slice(b"Q\n");
            }
            Shape::Text {
                x,
                y,
                size,
                bold,
                color,
                text,
            } => {
                b.extend_from_slice(b"BT\n");
                rgb(&mut b, *color, "rg");
                let _ = write!(b, "/{} ", if *bold { FONT_BOLD } else { FONT_REGULAR });
                num(&mut b, *size);
                b.extend_from_slice(b"Tf\n");
                num(&mut b, *x);
                num(&mut b, *y);
                b.extend_from_slice(b"Td\n");
                write_win_ansi_string(&mut b, text);
                b.extend_from_slice(b" Tj\nET\n");
            }
        }
    }
    b.extend_from_slice(b"Q\n");
    b
}

/// Content stream of the Classic preset (kept for API compatibility).
pub fn content_stream(width: f64, height: f64, text: &AppearanceText) -> Vec<u8> {
    content_stream_for(&compose(
        width,
        height,
        text,
        AppearancePreset::Classic,
        None,
    ))
}

fn rect_path(b: &mut Vec<u8>, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut p = |s: String| b.extend_from_slice(s.as_bytes());
    let f = |v: f64| {
        let mut t = Vec::new();
        write_real(&mut t, v);
        String::from_utf8(t).unwrap_or_default()
    };
    if r <= 0.0 {
        p(format!("{} {} {} {} re ", f(x), f(y), f(w), f(h)));
        return;
    }
    let k = 0.5523 * r;
    let (x1, y1) = (x + w, y + h);
    p(format!("{} {} m ", f(x + r), f(y)));
    p(format!(
        "{} {} l {} {} {} {} {} {} c ",
        f(x1 - r),
        f(y),
        f(x1 - r + k),
        f(y),
        f(x1),
        f(y + r - k),
        f(x1),
        f(y + r)
    ));
    p(format!(
        "{} {} l {} {} {} {} {} {} c ",
        f(x1),
        f(y1 - r),
        f(x1),
        f(y1 - r + k),
        f(x1 - r + k),
        f(y1),
        f(x1 - r),
        f(y1)
    ));
    p(format!(
        "{} {} l {} {} {} {} {} {} c ",
        f(x + r),
        f(y1),
        f(x + r - k),
        f(y1),
        f(x),
        f(y1 - r + k),
        f(x),
        f(y1 - r)
    ));
    p(format!(
        "{} {} l {} {} {} {} {} {} c h ",
        f(x),
        f(y + r),
        f(x),
        f(y + r - k),
        f(x + r - k),
        f(y),
        f(x + r),
        f(y)
    ));
}

/// Map a character to its WinAnsiEncoding byte (Latin-1 subset), `?` otherwise.
pub fn win_ansi_byte(c: char) -> u8 {
    match c as u32 {
        0x20..=0x7E | 0xA0..=0xFF => c as u32 as u8,
        0x2013 => 0x96,
        0x2014 => 0x97,
        0x2018 => 0x91,
        0x2019 => 0x92,
        0x201C => 0x93,
        0x201D => 0x94,
        0x2022 => 0x95,
        0x2026 => 0x85,
        0x20AC => 0x80,
        _ => b'?',
    }
}

fn write_win_ansi_string(b: &mut Vec<u8>, s: &str) {
    b.push(b'(');
    for c in s.chars() {
        let byte = win_ansi_byte(c);
        if matches!(byte, b'(' | b')' | b'\\') {
            b.push(b'\\');
        }
        b.push(byte);
    }
    b.push(b')');
}

/// Width of `s` at font size 1 in Helvetica or Helvetica-Bold.
pub fn text_width(s: &str, bold: bool) -> f64 {
    let table = if bold { &HELVETICA_BOLD } else { &HELVETICA };
    s.chars()
        .map(|c| {
            let b = win_ansi_byte(c);
            if (32..=126).contains(&b) {
                table[(b - 32) as usize]
            } else {
                556
            }
        })
        .map(f64::from)
        .sum::<f64>()
        / 1000.0
}

fn fit_line(line: &str, bold: bool, max_em: f64) -> String {
    if text_width(line, bold) <= max_em {
        return line.to_string();
    }
    let mut chars: Vec<char> = line.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>() + "...";
        if text_width(&candidate, bold) <= max_em {
            return candidate;
        }
    }
    String::new()
}

/// Helvetica AFM advance widths for WinAnsi codes 32..=126.
#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// Helvetica-Bold AFM advance widths for WinAnsi codes 32..=126.
#[rustfmt::skip]
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
    975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
    333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
    611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> AppearanceText {
        AppearanceText {
            signer_cn: "Alice Example".into(),
            date_iso: "2026-11-29T10:15:30.123Z".into(),
            reason: Some("Approved".into()),
            location: Some("Berlin".into()),
            ..Default::default()
        }
    }

    #[test]
    fn lines_have_required_labels() {
        let l = sample().lines();
        assert_eq!(l[0], "Digitally signed by Alice Example");
        assert_eq!(l[1], "Date: 2026-11-29T10:15:30.123Z");
        assert_eq!(l[2], "Reason: Approved");
        assert_eq!(l[3], "Location: Berlin");
    }

    #[test]
    fn optional_fields_appear_in_order() {
        let mut t = sample();
        t.name = Some("Alice E.".into());
        t.email = Some("alice@example.com".into());
        t.mobile = Some("+49 30 1234567".into());
        let l = t.lines();
        assert_eq!(l[1], "Name: Alice E.");
        assert_eq!(l[2], "Email: alice@example.com");
        assert_eq!(l[3], "Mobile: +49 30 1234567");
        assert!(l[4].starts_with("Date: "));
        // The name is not repeated when it equals the certificate name.
        t.name = Some("Alice Example".into());
        assert!(!t.lines().iter().any(|l| l.starts_with("Name:")));
    }

    #[test]
    fn text_fits_inside_box_for_every_preset() {
        let mut t = sample();
        t.email = Some("someone.with.a.long.address@example.com".into());
        for preset in AppearancePreset::ALL {
            for (w, h) in [(200.0, 60.0), (120.0, 40.0), (400.0, 120.0), (60.0, 20.0)] {
                let shapes = compose(w, h, &t, preset, Some(2.4));
                for s in &shapes {
                    match s {
                        Shape::Text {
                            x,
                            y,
                            size,
                            bold,
                            text,
                            ..
                        } => {
                            let tw = text_width(text, *bold) * size;
                            assert!(
                                *x >= -0.01 && x + tw <= w + 0.01,
                                "{preset:?} {w}x{h}: '{text}' overflows"
                            );
                            assert!(*y >= 0.0 && *y <= h, "{preset:?} {w}x{h}: baseline outside");
                        }
                        Shape::Image {
                            x, y, w: iw, h: ih, ..
                        } => {
                            assert!(
                                *x >= 0.0 && *y >= 0.0 && x + iw <= w + 0.01 && y + ih <= h + 0.01
                            );
                        }
                        _ => {}
                    }
                }
                assert_eq!(uses_image(&shapes), preset.needs_logo(), "{preset:?}");
            }
        }
    }

    #[test]
    fn escapes_parentheses() {
        let mut t = sample();
        t.reason = Some("Final (v2)".into());
        let s = String::from_utf8_lossy(&content_stream(300.0, 80.0, &t)).into_owned();
        assert!(s.contains("Final \\(v2\\)"));
    }

    #[test]
    fn watermark_uses_graphics_state() {
        let shapes = compose(
            300.0,
            80.0,
            &sample(),
            AppearancePreset::LogoWatermark,
            Some(2.0),
        );
        let s = String::from_utf8_lossy(&content_stream_for(&shapes)).into_owned();
        assert!(s.contains("/GS10 gs"));
        assert!(s.contains("/Im1 Do"));
        assert_eq!(opacities(&shapes), vec![0.10]);
    }

    #[test]
    fn white_background_becomes_transparent() {
        // 2x1 image: one white pixel, one red pixel, no alpha channel.
        let mut png = Vec::new();
        let img = image::RgbImage::from_raw(2, 1, vec![255, 255, 255, 220, 20, 40]).unwrap();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let logo = LogoImage::from_bytes(&png).unwrap();
        // The white pixel became transparent and was trimmed away.
        assert_eq!((logo.width, logo.height), (1, 1));
        assert_eq!(&logo.rgb[..], &[220, 20, 40]);
        assert!(logo.alpha.is_none(), "the remaining pixel is opaque");
    }

    #[test]
    fn rejects_non_images() {
        assert!(matches!(
            LogoImage::from_bytes(b"not an image"),
            Err(SignerError::InvalidImage(_))
        ));
    }
}
