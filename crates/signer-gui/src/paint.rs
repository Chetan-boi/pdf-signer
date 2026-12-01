//! Painting signature appearance shapes on screen.

use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind};
use signer_core::appearance::{self, Shape};

/// Paint appearance shapes (box coordinates, origin bottom-left, PDF points)
/// into `rect` on screen, `scale` screen points per PDF point.
pub fn paint_shapes(
    painter: &egui::Painter,
    rect: Rect,
    box_h: f64,
    scale: f32,
    shapes: &[Shape],
    logo: Option<egui::TextureId>,
) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let pos = |x: f64, y: f64| rect.min + vec2(x as f32 * scale, (box_h - y) as f32 * scale);
    let col = |c: [f64; 3]| {
        Color32::from_rgb(
            (c[0] * 255.0) as u8,
            (c[1] * 255.0) as u8,
            (c[2] * 255.0) as u8,
        )
    };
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
                let r = Rect::from_two_pos(pos(*x, *y), pos(x + w, y + h));
                let cr =
                    CornerRadius::same((radius * f64::from(scale)).round().clamp(0.0, 255.0) as u8);
                if let Some(c) = fill {
                    painter.rect_filled(r, cr, col(*c));
                }
                if let Some((c, lw)) = stroke {
                    painter.rect_stroke(
                        r,
                        cr,
                        Stroke::new((*lw as f32 * scale).max(0.5), col(*c)),
                        StrokeKind::Middle,
                    );
                }
            }
            Shape::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                width,
            } => {
                painter.line_segment(
                    [pos(*x1, *y1), pos(*x2, *y2)],
                    Stroke::new((*width as f32 * scale).max(0.5), col(*color)),
                );
            }
            Shape::Image {
                x,
                y,
                w,
                h,
                opacity,
            } => {
                if let Some(tex) = logo {
                    let r = Rect::from_two_pos(pos(*x, *y), pos(x + w, y + h));
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    painter.image(tex, r, uv, Color32::WHITE.gamma_multiply(*opacity as f32));
                }
            }
            Shape::Text {
                x,
                y,
                size,
                bold,
                color,
                text,
            } => {
                let px = (*size as f32 * scale).max(1.0);
                if px < 2.0 {
                    // Too small to read: draw a hint of the line instead of noise.
                    let w = appearance::text_width(text, *bold) as f32 * px;
                    let p = pos(*x, *y);
                    painter.line_segment(
                        [p - vec2(0.0, px * 0.35), p + vec2(w, -px * 0.35)],
                        Stroke::new(px * 0.6, col(*color).gamma_multiply(0.6)),
                    );
                    continue;
                }
                let font = if *bold {
                    FontId::new(px, egui::FontFamily::Name("bold".into()))
                } else {
                    FontId::proportional(px)
                };
                painter.text(
                    pos(*x, *y) + vec2(0.0, px * 0.22),
                    Align2::LEFT_BOTTOM,
                    text,
                    font,
                    col(*color),
                );
            }
        }
    }
}
