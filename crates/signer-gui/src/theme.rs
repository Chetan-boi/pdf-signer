//! Visual style: a light, document-centric theme.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, RichText, Stroke, Ui};
use signer_core::SignatureStatus;

pub const ACCENT: Color32 = Color32::from_rgb(42, 74, 156);
pub const OK: Color32 = Color32::from_rgb(22, 128, 74);
pub const BAD: Color32 = Color32::from_rgb(196, 43, 43);
pub const WARN: Color32 = Color32::from_rgb(190, 110, 10);
pub const MUTED: Color32 = Color32::from_rgb(105, 112, 128);
pub const BORDER: Color32 = Color32::from_rgb(222, 226, 234);
pub const PANEL: Color32 = Color32::from_rgb(250, 251, 253);
pub const CANVAS: Color32 = Color32::from_rgb(229, 232, 238);
const TEXT: Color32 = Color32::from_rgb(30, 34, 44);

pub fn status_color(s: SignatureStatus) -> Color32 {
    match s {
        SignatureStatus::Valid => OK,
        SignatureStatus::Tampered => BAD,
        SignatureStatus::Invalid => WARN,
    }
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_visuals(egui::Visuals::light());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = PANEL;
        v.window_fill = Color32::WHITE;
        v.window_corner_radius = CornerRadius::same(10);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.25);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.hyperlink_color = ACCENT;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(5);
        }
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(238, 241, 246);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(228, 233, 243);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.6));
        v.widgets.active.weak_bg_fill = Color32::from_rgb(214, 222, 238);
    });
}

/// Use Arial when available: it is metric-compatible with Helvetica, which the
/// PDF appearance uses, so the on-screen preview wraps exactly like the output.
fn install_fonts(ctx: &egui::Context) {
    let candidates: &[(&str, &str)] = &[
        (
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        ),
        (
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ),
        (
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        ),
    ];
    let mut fonts = FontDefinitions::default();
    let mut bold_family = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (regular, bold) in candidates {
        if let (Ok(r), Ok(b)) = (std::fs::read(regular), std::fs::read(bold)) {
            fonts
                .font_data
                .insert("sans".into(), Arc::new(FontData::from_owned(r)));
            fonts
                .font_data
                .insert("sans-bold".into(), Arc::new(FontData::from_owned(b)));
            if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
                f.insert(0, "sans".into());
            }
            bold_family.insert(0, "sans-bold".into());
            break;
        }
    }
    fonts
        .families
        .insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
}

pub fn section_header(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title.to_uppercase())
            .size(12.0)
            .color(MUTED)
            .strong()
            .extra_letter_spacing(0.8),
    );
    ui.add_space(2.0);
    let r = ui.available_rect_before_wrap();
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0, BORDER));
    ui.add_space(8.0);
}

pub fn banner(ui: &mut Ui, color: Color32, title: &str, detail: &str) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.09))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().color(color));
            ui.label(RichText::new(detail).small());
        });
}

pub fn pill(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(color));
        });
}
