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
    /// The detail rows as `(label, value)`, in display order.
    pub fn rows(&self) -> Vec<(&'static str, &str)> {
        let mut v = Vec::new();
        if let Some(n) = non_empty(&self.name).filter(|n| *n != self.signer_cn.trim()) {
            v.push(("Name", n));
        }
        if let Some(e) = non_empty(&self.email) {
            v.push(("Email", e));
        }
        if let Some(m) = non_empty(&self.mobile) {
            v.push(("Mobile", m));
        }
        v.push(("Date", self.date_iso.as_str()));
        if let Some(r) = non_empty(&self.reason) {
            v.push(("Reason", r));
        }
        if let Some(l) = non_empty(&self.location) {
            v.push(("Location", l));
        }
        v
    }

    /// The same information as plain lines. The first is the title.
    pub fn lines(&self) -> Vec<String> {
        std::iter::once(format!("{CAPTION} {}", self.signer_cn))
            .chain(self.rows().into_iter().map(|(k, v)| format!("{k}: {v}")))
            .collect()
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
    /// The logo, large and faint, behind a centred text block.
    LogoWatermark,
    /// The logo in a column on the left, text on the right; in square and
    /// tall boxes the logo sits above the text.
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
const LABEL: Rgb = [0.40, 0.43, 0.50];
const MUTED_BORDER: Rgb = [0.74, 0.76, 0.80];
const WHITE: Rgb = [1.0, 1.0, 1.0];
const LEADING: f64 = 1.25;
/// Caption above (or in front of) the signer's name.
const CAPTION: &str = "Digitally signed by";
/// Cap height and descender of Helvetica, in ems.
const CAP: f64 = 0.72;
const DESC: f64 = 0.21;

/// Parse a colour written as `RRGGBB` or `#RRGGBB`.
pub fn parse_hex_color(s: &str) -> std::result::Result<Rgb, String> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("'{s}' is not a colour (use RRGGBB, e.g. 1A2A57)"));
    }
    let channel = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
    Ok([channel(0), channel(2), channel(4)])
}

/// Where the signer's name goes in the framed styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum NamePosition {
    /// Left of the details whenever the text stays readable there, above
    /// them only when the box is too narrow.
    #[default]
    Auto,
    /// Always left of the details.
    Left,
    /// Always above the details.
    Top,
}

impl NamePosition {
    pub const ALL: [NamePosition; 3] = [Self::Auto, Self::Left, Self::Top];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Left when it fits",
            Self::Left => "Always left",
            Self::Top => "Always on top",
        }
    }

    /// Identifier used on the command line and in settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Left => "left",
            Self::Top => "top",
        }
    }
}

impl std::str::FromStr for NamePosition {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("unknown name position '{s}' (use auto, left or top)"))
    }
}

/// The adjustable parts of an appearance. [`Default`] is the built-in look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppearanceOptions {
    /// Draw a frame around the box. Without it the framed styles sit
    /// directly on the page (Stamp always keeps its double border).
    pub border: bool,
    /// Text size as a fraction of the largest that fits the box.
    pub text_scale: f64,
    /// Largest size of the detail text, in points.
    pub max_text_size: f64,
    /// Size of the name relative to the detail text.
    pub name_scale: f64,
    pub name_position: NamePosition,
    /// Opacity of the logo in the watermark style.
    pub watermark_opacity: f64,
    /// Colour of the name; `None` keeps the style's own.
    pub name_color: Option<Rgb>,
    /// Colour of the details; `None` keeps the style's own.
    pub text_color: Option<Rgb>,
}

impl AppearanceOptions {
    pub const TEXT_SCALE: std::ops::RangeInclusive<f64> = 0.4..=1.0;
    pub const MAX_TEXT_SIZE: std::ops::RangeInclusive<f64> = 4.0..=72.0;
    pub const NAME_SCALE: std::ops::RangeInclusive<f64> = 1.0..=2.5;
    pub const WATERMARK_OPACITY: std::ops::RangeInclusive<f64> = 0.02..=0.5;

    /// The options with every value forced into its valid range.
    pub fn sanitized(self) -> Self {
        let clamp = |v: f64, r: std::ops::RangeInclusive<f64>, default: f64| {
            if v.is_finite() {
                v.clamp(*r.start(), *r.end())
            } else {
                default
            }
        };
        let d = Self::default();
        let color = |c: Option<Rgb>| c.map(|c| c.map(|v| clamp(v, 0.0..=1.0, 0.0)));
        Self {
            text_scale: clamp(self.text_scale, Self::TEXT_SCALE, d.text_scale),
            max_text_size: clamp(self.max_text_size, Self::MAX_TEXT_SIZE, d.max_text_size),
            name_scale: clamp(self.name_scale, Self::NAME_SCALE, d.name_scale),
            watermark_opacity: clamp(
                self.watermark_opacity,
                Self::WATERMARK_OPACITY,
                d.watermark_opacity,
            ),
            name_color: color(self.name_color),
            text_color: color(self.text_color),
            ..self
        }
    }
}

impl Default for AppearanceOptions {
    fn default() -> Self {
        Self {
            border: false,
            text_scale: 1.0,
            max_text_size: 36.0,
            name_scale: 1.5,
            name_position: NamePosition::Auto,
            watermark_opacity: 0.06,
            name_color: None,
            text_color: None,
        }
    }
}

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
    options: &AppearanceOptions,
) -> Vec<Shape> {
    let o = options.sanitized();
    let short = width.min(height);
    // The Standard style hugs the box as Acrobat does; the framed styles keep
    // a margin that grows with the box.
    let pad = (short * 0.08).clamp(
        1.5,
        if preset == AppearancePreset::Standard {
            8.0
        } else {
            28.0
        },
    );
    let mut s = Vec::new();
    // A panel filling the box, with the frame inside its edge.
    let panel = |fill: Rgb, stroke: Option<(Rgb, f64)>, radius: f64| {
        let w = stroke.map_or(0.0, |(_, w)| w);
        Shape::Rect {
            x: w / 2.0,
            y: w / 2.0,
            w: width - w,
            h: height - w,
            radius,
            fill: Some(fill),
            stroke,
        }
    };
    let hairline = o.border.then_some((MUTED_BORDER, 0.5));
    let ink = |name: Rgb, label: Rgb, value: Rgb, rule: Rgb| Ink {
        name: o.name_color.unwrap_or(name),
        // A custom text colour brings its own, lighter label colour.
        label: o
            .text_color
            .map_or(label, |c| c.map(|v| v + (1.0 - v) * 0.38)),
        value: o.text_color.unwrap_or(value),
        rule,
    };
    let plain = ink(TITLE, LABEL, BODY, MUTED_BORDER);

    match preset {
        AppearancePreset::Standard => {
            const INK: Rgb = [0.0, 0.0, 0.0];
            let name_ink = o.name_color.unwrap_or(INK);
            let detail_ink = o.text_color.unwrap_or(INK);
            let display = non_empty(&text.name)
                .unwrap_or(text.signer_cn.trim())
                .to_string();
            let details: Vec<String> = text
                .lines()
                .into_iter()
                .filter(|l| !l.starts_with("Name: "))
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
                    name_ink,
                    &o,
                ));
                let left = col + pad * 0.5;
                s.extend(fit_text(
                    left,
                    pad,
                    width - left - pad,
                    height - 2.0 * pad,
                    &details,
                    detail_ink,
                    &o,
                ));
            } else {
                let name_h = (height - 2.0 * pad) * 0.42;
                s.extend(fit_name(
                    pad,
                    height - pad - name_h,
                    width - 2.0 * pad,
                    name_h,
                    &display,
                    name_ink,
                    &o,
                ));
                s.extend(fit_text(
                    pad,
                    pad,
                    width - 2.0 * pad,
                    height - 2.0 * pad - name_h - pad * 0.5,
                    &details,
                    detail_ink,
                    &o,
                ));
            }
        }
        AppearancePreset::Classic => {
            let accent_w = (width * 0.012).clamp(1.0, 3.5);
            let border_w = (short * 0.01).clamp(0.5, 1.0);
            s.push(panel(
                [0.965, 0.973, 0.992],
                o.border.then_some((BORDER, border_w)),
                0.0,
            ));
            s.push(Shape::Rect {
                x: 0.0,
                y: 0.0,
                w: accent_w,
                h: height,
                radius: 0.0,
                fill: Some(ACCENT),
                stroke: None,
            });
            let left = accent_w + pad * 1.2;
            s.extend(
                fit_block(
                    left,
                    pad,
                    width - left - pad,
                    height - 2.0 * pad,
                    text,
                    Align::Left,
                    ink(TITLE, LABEL, BODY, [0.72, 0.77, 0.89]),
                    &o,
                )
                .shapes,
            );
        }
        AppearancePreset::Minimal => {
            if hairline.is_some() {
                s.push(panel(WHITE, hairline, 0.0));
            }
            s.extend(
                fit_block(
                    pad,
                    pad,
                    width - 2.0 * pad,
                    height - 2.0 * pad,
                    text,
                    Align::Block,
                    ink(
                        [0.10, 0.11, 0.14],
                        [0.46, 0.48, 0.52],
                        [0.24, 0.26, 0.30],
                        [0.82, 0.83, 0.86],
                    ),
                    &o,
                )
                .shapes,
            );
        }
        AppearancePreset::Stamp => {
            let r = (short * 0.10).min(6.0);
            let outer = (short * 0.025).clamp(0.8, 1.6);
            s.push(panel([0.972, 0.980, 0.996], Some((ACCENT, outer)), r));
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
            s.extend(
                fit_block(
                    p,
                    p,
                    width - 2.0 * p,
                    height - 2.0 * p,
                    text,
                    Align::Lines,
                    ink(ACCENT, LABEL, BODY, [0.62, 0.69, 0.86]),
                    &o,
                )
                .shapes,
            );
        }
        AppearancePreset::LogoWatermark => {
            if hairline.is_some() {
                s.push(panel(WHITE, hairline, 0.0));
            }
            let block = fit_block(
                pad,
                pad,
                width - 2.0 * pad,
                height - 2.0 * pad,
                text,
                Align::Block,
                plain,
                &o,
            );
            if let Some(a) = logo_aspect {
                // The logo backs the details: right of the divider between
                // name and details, or the right half when the name is on top.
                let left = block.split.map_or(width / 2.0, |x| x + pad * 0.3);
                let right = width - pad * 0.5;
                let (iw, ih) = fit_aspect(right - left, height - pad, a);
                s.push(Shape::Image {
                    x: left + (right - left - iw) / 2.0,
                    y: (height - ih) / 2.0,
                    w: iw,
                    h: ih,
                    opacity: o.watermark_opacity,
                });
            }
            s.extend(block.shapes);
        }
        AppearancePreset::LogoSide => {
            if hairline.is_some() {
                s.push(panel(WHITE, hairline, 0.0));
            }
            // Square and tall boxes have no room for a logo column: the
            // logo goes above the text instead.
            if let Some(a) = logo_aspect.filter(|_| width / height < 1.6) {
                let inner_h = height - 2.0 * pad;
                let (iw, ih) = fit_aspect((width - 2.0 * pad) * 0.6, inner_h * 0.28, a);
                let block_h = inner_h - ih - pad * 0.7;
                let block = fit_block(
                    pad,
                    pad,
                    width - 2.0 * pad,
                    block_h,
                    text,
                    Align::Block,
                    plain,
                    &o,
                )
                .shapes;
                // The block is centred in its area; move the logo down by
                // the same slack so logo and text sit together, centred.
                let block_top = block
                    .iter()
                    .filter_map(|shape| match shape {
                        Shape::Text { y, size, .. } => Some(y + size * CAP),
                        _ => None,
                    })
                    .fold(pad, f64::max);
                let slack = (pad + block_h - block_top).max(0.0);
                s.push(Shape::Image {
                    x: (width - iw) / 2.0,
                    y: height - pad - ih - slack,
                    w: iw,
                    h: ih,
                    opacity: 1.0,
                });
                s.extend(block);
                return s;
            }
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
            s.extend(
                fit_block(
                    left,
                    pad,
                    width - left - pad,
                    height - 2.0 * pad,
                    text,
                    Align::Left,
                    plain,
                    &o,
                )
                .shapes,
            );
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

/// The best way to break `name` over two lines at a space (the split with
/// the narrowest result), if it has one.
fn split_name(name: &str, bold: bool) -> Option<[String; 2]> {
    name.char_indices()
        .filter(|(_, c)| *c == ' ')
        .map(|(i, _)| [name[..i].trim().to_string(), name[i..].trim().to_string()])
        .filter(|l| l.iter().all(|p| !p.is_empty()))
        .min_by(|p, q| {
            let widest = |l: &[String; 2]| text_width(&l[0], bold).max(text_width(&l[1], bold));
            widest(p).total_cmp(&widest(q))
        })
}

/// Draw `name` as large as fits in `(x, y, w, h)`, on one line or split over
/// two, vertically centred (the large name of the Standard style).
fn fit_name(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    name: &str,
    color: Rgb,
    o: &AppearanceOptions,
) -> Vec<Shape> {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let one = (h / (CAP + DESC)).min(w / text_width(name, false).max(1e-9));
    let two = split_name(name, false).map(|l| {
        let widest = text_width(&l[0], false)
            .max(text_width(&l[1], false))
            .max(1e-9);
        ((h / (CAP + DESC + LEADING)).min(w / widest), l.to_vec())
    });
    let (size, lines) = match two {
        Some((size2, l)) if size2 > one * 1.15 => (size2, l),
        _ => (one, vec![name.to_string()]),
    };
    let size = (size * o.text_scale).clamp(3.0, 36.0);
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

/// Largest font size used for the Standard style's detail lines.
const MAX_TEXT_SIZE: f64 = 20.0;

/// Size plain `lines` (the first one bold) to fill the area `(x, y, w, h)`,
/// left-aligned and vertically centred. Used by the Standard style.
fn fit_text(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    lines: &[String],
    color: Rgb,
    o: &AppearanceOptions,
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
    let size =
        ((size_h * 0.92).min(size_w) * o.text_scale).clamp(3.0, MAX_TEXT_SIZE.min(o.max_text_size));
    let line_h = size * LEADING;
    let block_h = size * (CAP + DESC) + line_h * (n - 1.0);
    let first = y + (h - block_h) / 2.0 + block_h - size * CAP;
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| Shape::Text {
            x,
            y: first - line_h * i as f64,
            size,
            bold: i == 0,
            color,
            text: fit_line(l, i == 0, w / size),
        })
        .collect()
}

// ---- Text block of the framed styles ---------------------------------------
//
// The block shows the caption, the signer's name as the headline and the
// details as a label/value grid. It is laid out at a detail size of 1 (ems,
// y growing downwards) in one of three arrangements:
//
// * side by side: caption and large name | grid. The default: the name sits
//   on the left whenever the text stays readable there.
// * stacked: caption, large name, hairline, grid. For boxes too narrow for
//   the name beside the details.
// * compact: caption and name on one line, grid. For small, flat boxes where
//   the stacked arrangement would be hard to read.

/// Horizontal placement of a text block.
#[derive(Clone, Copy, PartialEq)]
enum Align {
    /// The block starts at the left edge.
    Left,
    /// The block is centred, its rows stay aligned in columns.
    Block,
    /// Every line is centred (stamp).
    Lines,
}

/// Colours of a text block.
#[derive(Clone, Copy)]
struct Ink {
    name: Rgb,
    /// Caption and row labels.
    label: Rgb,
    value: Rgb,
    rule: Rgb,
}

#[derive(Clone, Copy)]
enum Tone {
    Name,
    Label,
    Value,
}

/// A text run of a [`Plan`]: position of the baseline start and size, in ems.
struct Run {
    x: f64,
    y: f64,
    size: f64,
    tone: Tone,
    text: String,
}

/// A block arrangement at detail size 1.
struct Plan {
    w: f64,
    h: f64,
    runs: Vec<Run>,
    /// Hairlines as `[x1, y1, x2, y2]`.
    rules: Vec<[f64; 4]>,
    /// Position of the divider between name and details, if they sit side
    /// by side.
    split: Option<f64>,
}

/// A laid-out text block.
struct Block {
    shapes: Vec<Shape>,
    /// Box x coordinate of the divider between name and details, if any.
    split: Option<f64>,
}

/// Caption size relative to the detail size.
const CAPTION_EM: f64 = 0.82;
/// Baseline distance of the detail rows.
const ROW_LEADING: f64 = 1.34;
/// Space between the label column and the values.
const LABEL_GAP: f64 = 0.8;
/// Space between label and value when every line is centred.
const INLINE_GAP: f64 = 0.4;
/// Smallest detail size. Tiny text stays complete (and readable when zoomed
/// in), which beats cropping it; only below the minimum is it shortened.
const MIN_BLOCK_SIZE: f64 = 1.0;
/// How much larger the text must get before a busier arrangement is chosen.
const SPLIT_GAIN: f64 = 1.08;
/// Detail size from which the name stays left of the details: below it,
/// the name moves on top if that makes the text larger.
const READABLE_SIZE: f64 = 5.0;
/// Detail size below which the compact arrangement replaces the stacked one.
const COMFORTABLE_SIZE: f64 = 7.0;

/// The detail rows with their first baseline at `y`, from `x`. `centre`
/// holds the block width when every line is centred.
fn row_runs(rows: &[(&str, &str)], x: f64, y: f64, centre: Option<f64>) -> Vec<Run> {
    let label_col = rows
        .iter()
        .map(|(k, _)| text_width(k, false))
        .fold(0.0, f64::max)
        + LABEL_GAP;
    let mut runs = Vec::with_capacity(rows.len() * 2);
    for (i, (k, v)) in rows.iter().enumerate() {
        let y = y + ROW_LEADING * i as f64;
        let (kx, vx) = match centre {
            Some(w) => {
                let kw = text_width(k, false);
                let start = x + (w - kw - INLINE_GAP - text_width(v, false)) / 2.0;
                (start, start + kw + INLINE_GAP)
            }
            None => (x, x + label_col),
        };
        runs.push(Run {
            x: kx,
            y,
            size: 1.0,
            tone: Tone::Label,
            text: (*k).to_string(),
        });
        runs.push(Run {
            x: vx,
            y,
            size: 1.0,
            tone: Tone::Value,
            text: (*v).to_string(),
        });
    }
    runs
}

/// Width of the detail rows.
fn rows_width(rows: &[(&str, &str)], centred: bool) -> f64 {
    let widest = |f: &dyn Fn(&(&str, &str)) -> f64| rows.iter().map(f).fold(0.0, f64::max);
    if centred {
        widest(&|(k, v)| text_width(k, false) + INLINE_GAP + text_width(v, false))
    } else {
        widest(&|(k, _)| text_width(k, false)) + LABEL_GAP + widest(&|(_, v)| text_width(v, false))
    }
}

fn rows_height(n: usize) -> f64 {
    CAP + ROW_LEADING * n.saturating_sub(1) as f64 + DESC
}

/// Caption above the name (on `name` lines, at `name_em`), top at `y`.
/// Returns the runs, their width and their height.
fn header_runs(
    name: &[String],
    name_em: f64,
    x: f64,
    y: f64,
    centre: Option<f64>,
) -> (Vec<Run>, f64, f64) {
    let caption_w = text_width(CAPTION, false) * CAPTION_EM;
    let width = name
        .iter()
        .map(|l| text_width(l, true) * name_em)
        .fold(caption_w, f64::max);
    let at = |w: f64| x + centre.map_or(0.0, |total| (total - w) / 2.0);
    let mut base = y + CAPTION_EM * CAP;
    let mut runs = vec![Run {
        x: at(caption_w),
        y: base,
        size: CAPTION_EM,
        tone: Tone::Label,
        text: CAPTION.to_string(),
    }];
    for (i, l) in name.iter().enumerate() {
        base += if i == 0 { name_em } else { name_em * 1.12 };
        runs.push(Run {
            x: at(text_width(l, true) * name_em),
            y: base,
            size: name_em,
            tone: Tone::Name,
            text: l.clone(),
        });
    }
    (runs, width, base + name_em * DESC - y)
}

/// Caption, large name, hairline, rows.
fn plan_stacked(name: &[String], name_em: f64, rows: &[(&str, &str)], centred: bool) -> Plan {
    let (_, header_w, header_h) = header_runs(name, name_em, 0.0, 0.0, None);
    let w = header_w.max(rows_width(rows, centred));
    let centre = centred.then_some(w);
    let (mut runs, _, _) = header_runs(name, name_em, 0.0, 0.0, centre);
    let rule_y = header_h + 0.32;
    let first = rule_y + 0.52 + CAP;
    runs.extend(row_runs(rows, 0.0, first, centre));
    Plan {
        w,
        h: first - CAP + rows_height(rows.len()),
        runs,
        rules: vec![[0.0, rule_y, w, rule_y]],
        split: None,
    }
}

/// Caption and large name on the left, rows on the right.
fn plan_side(name: &[String], name_em: f64, rows: &[(&str, &str)]) -> Plan {
    const GUTTER: f64 = 2.0;
    let (_, header_w, header_h) = header_runs(name, name_em, 0.0, 0.0, None);
    let rows_h = rows_height(rows.len());
    let h = header_h.max(rows_h);
    let (mut runs, _, _) = header_runs(name, name_em, 0.0, (h - header_h) / 2.0, None);
    let right = header_w + GUTTER;
    runs.extend(row_runs(rows, right, (h - rows_h) / 2.0 + CAP, None));
    let rule_x = header_w + GUTTER / 2.0;
    Plan {
        w: right + rows_width(rows, false),
        h,
        runs,
        rules: vec![[rule_x, 0.0, rule_x, h]],
        split: Some(rule_x),
    }
}

/// Caption and name on one line, rows below.
fn plan_compact(name: &str, rows: &[(&str, &str)], centred: bool) -> Plan {
    const SPACE: f64 = 0.28;
    let caption_w = text_width(CAPTION, false);
    let title_w = caption_w + SPACE + text_width(name, true);
    let w = title_w.max(rows_width(rows, centred));
    let centre = centred.then_some(w);
    let start = centre.map_or(0.0, |total| (total - title_w) / 2.0);
    let mut runs = vec![
        Run {
            x: start,
            y: CAP,
            size: 1.0,
            tone: Tone::Label,
            text: CAPTION.to_string(),
        },
        Run {
            x: start + caption_w + SPACE,
            y: CAP,
            size: 1.0,
            tone: Tone::Name,
            text: name.to_string(),
        },
    ];
    let first = CAP + ROW_LEADING + 0.12;
    runs.extend(row_runs(rows, 0.0, first, centre));
    Plan {
        w,
        h: first - CAP + rows_height(rows.len()),
        runs,
        rules: Vec::new(),
        split: None,
    }
}

/// Lay the signature details out in the area `(x, y, w, h)`, as large as
/// fits, vertically centred.
#[allow(clippy::too_many_arguments)]
fn fit_block(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    text: &AppearanceText,
    align: Align,
    ink: Ink,
    o: &AppearanceOptions,
) -> Block {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let rows = text.rows();
    let name = text.signer_cn.trim();
    let centred = align == Align::Lines;
    let one = [name.to_string()];
    let two = split_name(name, true);
    let fit = |p: &Plan| (w / p.w.max(1e-9)).min(h / p.h.max(1e-9));
    // With the name on one line, or on two when that pays off.
    let best = |make: &dyn Fn(&[String]) -> Plan| {
        let single = make(&one);
        match two.as_ref().map(|t| make(t)) {
            Some(double) if fit(&double) > fit(&single) * SPLIT_GAIN => double,
            _ => single,
        }
    };
    let stacked = || best(&|n| plan_stacked(n, o.name_scale, &rows, centred));
    let side = || best(&|n| plan_side(n, o.name_scale, &rows));
    let mut plan = match o.name_position {
        // Centred lines have no left column.
        _ if centred => stacked(),
        NamePosition::Top => stacked(),
        NamePosition::Left => side(),
        NamePosition::Auto => {
            let side = side();
            if fit(&side) >= READABLE_SIZE {
                side
            } else {
                // Too narrow to read with the name on the left: put it on
                // top, if that actually helps.
                let stacked = stacked();
                if fit(&stacked) > fit(&side) {
                    stacked
                } else {
                    side
                }
            }
        }
    };
    // Where the stacked block leaves the details hard to read, legibility
    // comes first.
    if plan.split.is_none() && fit(&plan) < COMFORTABLE_SIZE {
        let compact = plan_compact(name, &rows, centred);
        if fit(&compact) > fit(&plan) * SPLIT_GAIN {
            plan = compact;
        }
    }

    let fitted = fit(&plan);
    let shorten = fitted < MIN_BLOCK_SIZE;
    let size = (fitted * o.text_scale)
        .min(o.max_text_size)
        .max(MIN_BLOCK_SIZE);
    let left = match align {
        Align::Left => x,
        Align::Block | Align::Lines => x + ((w - plan.w * size) / 2.0).max(0.0),
    };
    let top = y + h - ((h - plan.h * size) / 2.0).max(0.0);
    let mut shapes = Vec::with_capacity(plan.runs.len() + plan.rules.len());
    for [x1, y1, x2, y2] in &plan.rules {
        shapes.push(Shape::Line {
            x1: left + x1 * size,
            y1: top - y1 * size,
            x2: (left + x2 * size).min(x + w),
            y2: top - y2 * size,
            color: ink.rule,
            width: (size * 0.05).clamp(0.3, 1.0),
        });
    }
    for run in plan.runs {
        let bold = matches!(run.tone, Tone::Name);
        let rx = left + run.x * size;
        let font = run.size * size;
        let text = if shorten {
            // The box is too small even for the smallest text: cut lines at
            // its right edge. Runs that start beyond it are dropped.
            fit_line(&run.text, bold, (x + w - rx) / font)
        } else {
            run.text
        };
        if text.is_empty() {
            continue;
        }
        shapes.push(Shape::Text {
            x: rx,
            y: top - run.y * size,
            size: font,
            bold,
            color: match run.tone {
                Tone::Name => ink.name,
                Tone::Label => ink.label,
                Tone::Value => ink.value,
            },
            text,
        });
    }
    Block {
        shapes,
        split: plan.split.map(|sx| left + sx * size),
    }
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
        &AppearanceOptions::default(),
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

pub(crate) fn write_win_ansi_string(b: &mut Vec<u8>, s: &str) {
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
                let shapes = compose(w, h, &t, preset, Some(2.4), &AppearanceOptions::default());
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
    fn details_are_never_cut_in_usable_boxes() {
        let mut t = sample();
        t.signer_cn = "Maximiliane Alexandra von Hohenstaufen-Example".into();
        t.email = Some("someone.with.a.long.address@example.com".into());
        t.mobile = Some("+49 30 1234567".into());
        for preset in AppearancePreset::ALL {
            if preset == AppearancePreset::Standard {
                continue;
            }
            for (w, h) in [(120.0, 45.0), (150.0, 50.0), (260.0, 70.0), (300.0, 300.0)] {
                let shapes = compose(w, h, &t, preset, Some(2.4), &AppearanceOptions::default());
                let texts: Vec<&str> = shapes
                    .iter()
                    .filter_map(|s| match s {
                        Shape::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                for (label, value) in t.rows() {
                    assert!(texts.contains(&label), "{preset:?} {w}x{h}: {label}");
                    assert!(texts.contains(&value), "{preset:?} {w}x{h}: {value}");
                }
                assert!(
                    !texts.iter().any(|s| s.ends_with("...")),
                    "{preset:?} {w}x{h}: shortened text"
                );
            }
        }
    }

    #[test]
    fn block_stays_inside_its_box_vertically() {
        let mut t = sample();
        t.name = Some("Alice E.".into());
        t.email = Some("alice@example.com".into());
        t.mobile = Some("+49 30 1234567".into());
        // Standard keeps Acrobat's fixed minimum size and may overflow tiny boxes.
        for preset in AppearancePreset::ALL.into_iter().skip(1) {
            for (w, h) in [(60.0, 20.0), (120.0, 40.0), (130.0, 160.0), (480.0, 90.0)] {
                for s in compose(w, h, &t, preset, Some(2.4), &AppearanceOptions::default()) {
                    if let Shape::Text { y, size, text, .. } = s {
                        assert!(
                            y - size * DESC >= -0.01 && y + size * CAP <= h + 0.01,
                            "{preset:?} {w}x{h}: '{text}' leaves the box"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn wide_boxes_put_the_name_beside_the_details() {
        let mut t = sample();
        t.signer_cn = "Alice".into();
        let d = AppearanceOptions::default();
        let shapes = compose(480.0, 90.0, &t, AppearancePreset::Minimal, None, &d);
        let (mut name_x, mut date_x) = (None, None);
        for s in &shapes {
            if let Shape::Text { x, text, .. } = s {
                match text.as_str() {
                    "Alice" => name_x = Some(*x),
                    "Date" => date_x = Some(*x),
                    _ => {}
                }
            }
        }
        assert!(name_x.unwrap() < date_x.unwrap(), "name left of the rows");
        // A box too narrow for that stacks them: both start at the same left edge.
        let shapes = compose(110.0, 150.0, &t, AppearancePreset::Minimal, None, &d);
        let xs: Vec<f64> = shapes
            .iter()
            .filter_map(|s| match s {
                Shape::Text { x, text, .. } if text == "Alice" || text == "Date" => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(xs.len(), 2);
        assert!((xs[0] - xs[1]).abs() < 1e-6);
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
            &AppearanceOptions::default(),
        );
        let s = String::from_utf8_lossy(&content_stream_for(&shapes)).into_owned();
        assert!(s.contains("/GS6 gs"));
        assert!(s.contains("/Im1 Do"));
        assert_eq!(opacities(&shapes), vec![0.06]);
    }

    fn texts(shapes: &[Shape]) -> Vec<(&str, f64, f64)> {
        shapes
            .iter()
            .filter_map(|s| match s {
                Shape::Text { x, size, text, .. } => Some((text.as_str(), *x, *size)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn framed_styles_have_no_border_unless_asked() {
        let framed = AppearanceOptions {
            border: true,
            ..Default::default()
        };
        for preset in [
            AppearancePreset::Minimal,
            AppearancePreset::LogoWatermark,
            AppearancePreset::LogoSide,
        ] {
            let rects = |o: &AppearanceOptions| {
                compose(260.0, 70.0, &sample(), preset, Some(2.0), o)
                    .iter()
                    .filter(|s| matches!(s, Shape::Rect { .. }))
                    .count()
            };
            assert_eq!(rects(&AppearanceOptions::default()), 0, "{preset:?}");
            assert_eq!(rects(&framed), 1, "{preset:?}");
        }
        // Classic keeps its panel but loses the outline.
        let classic = compose(
            260.0,
            70.0,
            &sample(),
            AppearancePreset::Classic,
            None,
            &AppearanceOptions::default(),
        );
        assert!(classic.iter().all(|s| !matches!(
            s,
            Shape::Rect {
                stroke: Some(_),
                ..
            }
        )));
    }

    #[test]
    fn name_stays_left_until_the_box_is_too_narrow() {
        let d = AppearanceOptions::default();
        let left_of_rows = |w: f64, h: f64, o: &AppearanceOptions| {
            let shapes = compose(w, h, &sample(), AppearancePreset::Minimal, None, o);
            let t = texts(&shapes);
            let x = |needle: &str| t.iter().find(|(s, ..)| *s == needle).map(|(_, x, _)| *x);
            x(CAPTION).unwrap() + 1.0 < x("Date").unwrap()
        };
        // Wide, square and moderately tall boxes: name on the left.
        for (w, h) in [(480.0, 90.0), (260.0, 70.0), (300.0, 300.0), (240.0, 320.0)] {
            assert!(left_of_rows(w, h, &d), "{w}x{h}");
        }
        // Only a box too narrow to read that way puts the name on top.
        assert!(!left_of_rows(110.0, 150.0, &d));
        let forced = |name_position| AppearanceOptions {
            name_position,
            ..Default::default()
        };
        assert!(left_of_rows(110.0, 150.0, &forced(NamePosition::Left)));
        assert!(!left_of_rows(480.0, 90.0, &forced(NamePosition::Top)));
    }

    #[test]
    fn watermark_logo_sits_right_of_the_divider() {
        let d = AppearanceOptions::default();
        for (w, h) in [(480.0, 90.0), (260.0, 70.0), (300.0, 300.0), (110.0, 150.0)] {
            let shapes = compose(
                w,
                h,
                &sample(),
                AppearancePreset::LogoWatermark,
                Some(2.4),
                &d,
            );
            let image_x = shapes
                .iter()
                .find_map(|s| match s {
                    Shape::Image { x, .. } => Some(*x),
                    _ => None,
                })
                .unwrap();
            let divider = shapes.iter().find_map(|s| match s {
                Shape::Line { x1, x2, .. } if x1 == x2 => Some(*x1),
                _ => None,
            });
            assert!(
                image_x >= divider.unwrap_or(w / 2.0) - 0.01,
                "{w}x{h}: logo at {image_x}, divider {divider:?}"
            );
            // The image comes first, so the text is drawn over it.
            assert!(matches!(shapes[0], Shape::Image { .. }));
        }
    }

    #[test]
    fn options_change_sizes_colours_and_opacity() {
        let size_of = |o: &AppearanceOptions, needle: &str| {
            let shapes = compose(300.0, 120.0, &sample(), AppearancePreset::Minimal, None, o);
            texts(&shapes)
                .iter()
                .find(|(s, ..)| s.ends_with(needle))
                .map(|(_, _, size)| *size)
                .unwrap()
        };
        let d = AppearanceOptions::default();
        let full = size_of(&d, "Date");
        let half = AppearanceOptions {
            text_scale: 0.5,
            ..d
        };
        assert!((size_of(&half, "Date") - full / 2.0).abs() < 1e-6);
        let capped = AppearanceOptions {
            max_text_size: 5.0,
            ..d
        };
        assert!((size_of(&capped, "Date") - 5.0).abs() < 1e-6);
        let big_name = AppearanceOptions {
            name_scale: 2.0,
            ..d
        };
        let ratio = size_of(&big_name, "Example") / size_of(&big_name, "Date");
        assert!((ratio - 2.0).abs() < 1e-6);

        let red = AppearanceOptions {
            name_color: Some([1.0, 0.0, 0.0]),
            watermark_opacity: 0.2,
            ..d
        };
        let shapes = compose(
            300.0,
            120.0,
            &sample(),
            AppearancePreset::LogoWatermark,
            Some(2.0),
            &red,
        );
        assert!(shapes.iter().any(|s| matches!(
            s,
            Shape::Text { color, text, .. } if text.ends_with("Example") && *color == [1.0, 0.0, 0.0]
        )));
        assert_eq!(opacities(&shapes), vec![0.2]);
        // Out-of-range values are clamped rather than trusted.
        let wild = AppearanceOptions {
            text_scale: f64::NAN,
            max_text_size: 1e9,
            watermark_opacity: -1.0,
            ..d
        }
        .sanitized();
        assert_eq!(wild.text_scale, 1.0);
        assert_eq!(wild.max_text_size, 72.0);
        assert_eq!(wild.watermark_opacity, 0.02);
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
