//! Vector appearance stream for a visible signature widget.
//!
//! The box is drawn with plain PDF path and text operators using the
//! standard 14 Helvetica fonts (no embedding needed), and the text is sized to
//! fit the rectangle exactly using the Helvetica AFM metrics.

use std::io::Write;

use crate::incremental::write_real;

/// The text lines shown in the signature box.
#[derive(Debug, Clone)]
pub struct AppearanceText {
    pub signer_cn: String,
    /// ISO-8601 UTC timestamp, e.g. `2026-11-29T10:15:30Z`.
    pub date_iso: String,
    pub reason: Option<String>,
    pub location: Option<String>,
}

impl AppearanceText {
    /// The lines in display order. The first is drawn in bold.
    pub fn lines(&self) -> Vec<String> {
        let mut v = vec![
            format!("Digitally signed by {}", self.signer_cn),
            format!("Date: {}", self.date_iso),
        ];
        if let Some(r) = self.reason.as_deref().filter(|s| !s.trim().is_empty()) {
            v.push(format!("Reason: {}", r.trim()));
        }
        if let Some(l) = self.location.as_deref().filter(|s| !s.trim().is_empty()) {
            v.push(format!("Location: {}", l.trim()));
        }
        v
    }
}

/// Resource names used by the content stream.
pub const FONT_REGULAR: &str = "F1";
pub const FONT_BOLD: &str = "F2";

/// Colours (DeviceRGB) of the appearance.
const BG: [f64; 3] = [0.965, 0.973, 0.992];
const BORDER: [f64; 3] = [0.239, 0.353, 0.643];
const ACCENT: [f64; 3] = [0.165, 0.290, 0.612];
const TITLE: [f64; 3] = [0.102, 0.165, 0.341];
const BODY: [f64; 3] = [0.20, 0.22, 0.27];

/// Layout of the text, exposed so the GUI preview matches the PDF output.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    pub font_size: f64,
    pub padding: f64,
    pub accent_width: f64,
    /// Baseline origin (x, y) of each line, in box coordinates (bottom-left origin).
    pub baselines: Vec<(f64, f64)>,
    /// Lines after truncation to fit.
    pub lines: Vec<String>,
}

/// Compute the font size and line positions for a `width` x `height` box.
pub fn layout(width: f64, height: f64, lines: &[String]) -> TextLayout {
    let short = width.min(height);
    let padding = (short * 0.08).clamp(1.5, 8.0);
    let accent_width = (width * 0.012).clamp(1.0, 3.5);
    let text_left = padding + accent_width + padding * 0.6;
    let avail_w = (width - text_left - padding).max(1.0);
    let avail_h = (height - 2.0 * padding).max(1.0);
    let n = lines.len().max(1) as f64;
    const LEADING: f64 = 1.25;

    // Vertical extent of a text block: cap height of the first line, the
    // leading between lines, and the descender of the last one.
    const CAP: f64 = 0.72;
    const DESC: f64 = 0.21;
    let size_h = avail_h / (CAP + DESC + LEADING * (n - 1.0));
    let size_w = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let w = text_width(l, i == 0);
            if w > 0.0 {
                avail_w / w
            } else {
                f64::INFINITY
            }
        })
        .fold(f64::INFINITY, f64::min);
    let font_size = size_h.min(size_w).clamp(3.0, 14.0);

    // When even the minimum size overflows, ellipsise the long lines.
    let lines: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| fit_line(l, i == 0, avail_w / font_size))
        .collect();

    let line_h = font_size * LEADING;
    let block_h = font_size * (CAP + DESC) + line_h * (n - 1.0);
    let bottom = (height - block_h) / 2.0;
    let first = bottom + block_h - font_size * CAP;
    let baselines = (0..lines.len())
        .map(|i| (text_left, first - line_h * i as f64))
        .collect();
    TextLayout {
        font_size,
        padding,
        accent_width,
        baselines,
        lines,
    }
}

/// Build the content stream of the appearance Form XObject.
pub fn content_stream(width: f64, height: f64, text: &AppearanceText) -> Vec<u8> {
    let lines = text.lines();
    let lay = layout(width, height, &lines);
    let mut b = Vec::new();
    let num = |b: &mut Vec<u8>, v: f64| {
        write_real(b, v);
        b.push(b' ');
    };
    let rgb = |b: &mut Vec<u8>, c: [f64; 3], op: &str| {
        for v in c {
            write_real(b, v);
            b.push(b' ');
        }
        b.extend_from_slice(op.as_bytes());
        b.push(b'\n');
    };

    b.extend_from_slice(b"q\n");
    // Background
    rgb(&mut b, BG, "rg");
    b.extend_from_slice(b"0 0 ");
    num(&mut b, width);
    num(&mut b, height);
    b.extend_from_slice(b"re f\n");
    // Left accent bar
    rgb(&mut b, ACCENT, "rg");
    b.extend_from_slice(b"0 0 ");
    num(&mut b, lay.accent_width);
    num(&mut b, height);
    b.extend_from_slice(b"re f\n");
    // Border
    let bw = (width.min(height) * 0.01).clamp(0.5, 1.0);
    rgb(&mut b, BORDER, "RG");
    num(&mut b, bw);
    b.extend_from_slice(b"w\n");
    num(&mut b, bw / 2.0);
    num(&mut b, bw / 2.0);
    num(&mut b, width - bw);
    num(&mut b, height - bw);
    b.extend_from_slice(b"re S\n");
    // Clip text to the box
    b.extend_from_slice(b"0 0 ");
    num(&mut b, width);
    num(&mut b, height);
    b.extend_from_slice(b"re W n\n");

    for (i, (line, (x, y))) in lay.lines.iter().zip(&lay.baselines).enumerate() {
        b.extend_from_slice(b"BT\n");
        rgb(&mut b, if i == 0 { TITLE } else { BODY }, "rg");
        let _ = write!(b, "/{} ", if i == 0 { FONT_BOLD } else { FONT_REGULAR });
        num(&mut b, lay.font_size);
        b.extend_from_slice(b"Tf\n");
        num(&mut b, *x);
        num(&mut b, *y);
        b.extend_from_slice(b"Td\n");
        write_win_ansi_string(&mut b, line);
        b.extend_from_slice(b" Tj\nET\n");
    }
    b.extend_from_slice(b"Q\n");
    b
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
            date_iso: "2026-11-29T10:15:30Z".into(),
            reason: Some("Approved".into()),
            location: Some("Berlin".into()),
        }
    }

    #[test]
    fn lines_have_required_labels() {
        let l = sample().lines();
        assert_eq!(l[0], "Digitally signed by Alice Example");
        assert_eq!(l[1], "Date: 2026-11-29T10:15:30Z");
        assert_eq!(l[2], "Reason: Approved");
        assert_eq!(l[3], "Location: Berlin");
    }

    #[test]
    fn text_fits_inside_box() {
        let lines = sample().lines();
        for (w, h) in [(200.0, 60.0), (120.0, 40.0), (400.0, 120.0), (60.0, 20.0)] {
            let lay = layout(w, h, &lines);
            for (i, (line, (x, y))) in lay.lines.iter().zip(&lay.baselines).enumerate() {
                let tw = text_width(line, i == 0) * lay.font_size;
                assert!(x + tw <= w + 0.01, "line {i} overflows width in {w}x{h}");
                assert!(
                    *y >= 0.0 && *y <= h,
                    "line {i} baseline outside box in {w}x{h}"
                );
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
}
