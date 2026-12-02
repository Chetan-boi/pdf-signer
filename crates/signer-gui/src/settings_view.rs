//! The Settings tab: signature appearance, signer details and reading
//! preferences. Everything here is saved automatically with the other
//! preferences and applies to the next signature.

use std::path::PathBuf;

use egui::{vec2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui};
use signer_core::{AppearanceOptions, AppearancePreset, NamePosition};

use crate::app::App;
use crate::theme;

/// Box shapes offered for the preview: label, width and height in points.
const SHAPES: [(&str, f64, f64); 3] = [
    ("Wide", 260.0, 70.0),
    ("Medium", 300.0, 120.0),
    ("Square", 220.0, 220.0),
];

const LABEL_W: f32 = 150.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    let pal = theme::p();
    let ctx = ui.ctx().clone();
    let logo_tex = app.logo_texture(&ctx);
    let mut pick_logo: Option<Option<PathBuf>> = None;
    let mut choose_logo = false;

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width().min(860.0);
            let margin = ((ui.available_width() - width) / 2.0).max(24.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width - 48.0);
                    ui.add_space(28.0);
                    ui.label(RichText::new("Settings").size(26.0).strong());
                    ui.label(
                        RichText::new("Saved automatically. Signature settings apply to the next signature you place.")
                            .color(pal.muted),
                    );

                    section(ui, "Signature appearance", |ui| {
                        row(ui, "Style", |ui| {
                            egui::ComboBox::from_id_salt("settings-style")
                                .width(180.0)
                                .selected_text(app.preset.label())
                                .show_ui(ui, |ui| {
                                    for p in AppearancePreset::ALL {
                                        ui.selectable_value(&mut app.preset, p, p.label());
                                    }
                                });
                        });
                        if app.preset.needs_logo() {
                            row(ui, "Logo", |ui| {
                                let current = app
                                    .logo
                                    .as_ref()
                                    .map(|l| l.label.clone())
                                    .unwrap_or_else(|| "None".into());
                                egui::ComboBox::from_id_salt("settings-logo")
                                    .width(180.0)
                                    .selected_text(current)
                                    .show_ui(ui, |ui| {
                                        for b in &app.branding {
                                            let on = app.logo.as_ref().is_some_and(|l| l.path == b.path);
                                            if ui.selectable_label(on, &b.name).clicked() {
                                                pick_logo = Some(Some(b.path.clone()));
                                            }
                                        }
                                        if let Some(l) = app
                                            .logo
                                            .as_ref()
                                            .filter(|l| !app.branding.iter().any(|b| b.path == l.path))
                                        {
                                            let _ = ui.selectable_label(true, &l.label);
                                        }
                                        if ui.selectable_label(app.logo.is_none(), "None").clicked() {
                                            pick_logo = Some(None);
                                        }
                                    });
                                if ui.button("Choose image...").clicked() {
                                    choose_logo = true;
                                }
                            });
                        }

                        ui.add_space(8.0);
                        preview(app, ui, logo_tex);
                        ui.add_space(10.0);

                        let s = &mut app.settings;
                        row(ui, "Border", |ui| {
                            ui.checkbox(&mut s.sig_border, "Draw a frame around the signature");
                        });
                        row(ui, "Text size", |ui| {
                            let r = AppearanceOptions::TEXT_SCALE;
                            slider(
                                ui,
                                true,
                                egui::Slider::new(
                                    &mut s.sig_text_scale,
                                    (*r.start() * 100.0) as f32..=(*r.end() * 100.0) as f32,
                                )
                                .fixed_decimals(0)
                                .suffix(" %"),
                            );
                            hint(ui, "of the largest text that fits the box");
                        });
                        row(ui, "Largest text", |ui| {
                            let r = AppearanceOptions::MAX_TEXT_SIZE;
                            slider(
                                ui,
                                true,
                                egui::Slider::new(&mut s.sig_max_text, *r.start() as f32..=*r.end() as f32)
                                    .fixed_decimals(0)
                                    .suffix(" pt"),
                            );
                            hint(ui, "the details never get bigger than this");
                        });
                        row(ui, "Name size", |ui| {
                            let r = AppearanceOptions::NAME_SCALE;
                            slider(
                                ui,
                                true,
                                egui::Slider::new(&mut s.sig_name_scale, *r.start() as f32..=*r.end() as f32)
                                    .fixed_decimals(1)
                                    .suffix(" x"),
                            );
                            hint(ui, "relative to the details");
                        });
                        row(ui, "Name position", |ui| {
                            let mut pos: NamePosition = s.sig_name_position.parse().unwrap_or_default();
                            egui::ComboBox::from_id_salt("settings-name-position")
                                .width(180.0)
                                .selected_text(pos.label())
                                .show_ui(ui, |ui| {
                                    for p in NamePosition::ALL {
                                        ui.selectable_value(&mut pos, p, p.label());
                                    }
                                });
                            s.sig_name_position = pos.id().into();
                        });
                        row(ui, "Watermark opacity", |ui| {
                            let r = AppearanceOptions::WATERMARK_OPACITY;
                            slider(
                                ui,
                                app.preset == AppearancePreset::LogoWatermark,
                                egui::Slider::new(
                                    &mut s.sig_watermark_opacity,
                                    (*r.start() * 100.0) as f32..=(*r.end() * 100.0) as f32,
                                )
                                .fixed_decimals(0)
                                .suffix(" %"),
                            );
                            hint(ui, "Logo watermark style only");
                        });
                        row(ui, "Name colour", |ui| {
                            colour(ui, &mut s.sig_name_color, [26, 42, 87]);
                        });
                        row(ui, "Text colour", |ui| {
                            colour(ui, &mut s.sig_text_color, [51, 56, 69]);
                        });
                        ui.add_space(6.0);
                        if ui.button("Reset appearance to defaults").clicked() {
                            s.reset_appearance();
                        }
                    });

                    section(ui, "Signer details", |ui| {
                        let s = &mut app.settings;
                        ui.label(
                            RichText::new("Shown in the signature box. Empty fields are left out.")
                                .small()
                                .color(pal.muted),
                        );
                        ui.add_space(4.0);
                        for (label, value, hint_text) in [
                            ("Name", &mut s.name, "certificate name"),
                            ("Email", &mut s.email, "optional"),
                            ("Mobile", &mut s.mobile, "optional"),
                            ("Location", &mut s.location, "optional"),
                            ("Reason", &mut s.reason, "e.g. I approve this document"),
                        ] {
                            row(ui, label, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(value)
                                        .hint_text(hint_text)
                                        .desired_width(340.0),
                                );
                            });
                        }
                        row(ui, "Date", |ui| {
                            ui.checkbox(&mut s.local_time, "Show the date in local time (with UTC offset)");
                        });
                    });

                    section(ui, "Reading", |ui| {
                        let s = &mut app.settings;
                        row(ui, "Theme", |ui| {
                            ui.checkbox(&mut s.dark, "Dark theme");
                        });
                        row(ui, "Pages", |ui| {
                            ui.checkbox(&mut s.night, "Night mode (dark pages)");
                        });
                        row(ui, "Navigation pane", |ui| {
                            ui.checkbox(&mut s.nav_default, "Open it with every new document");
                        });
                    });
                    ui.add_space(32.0);
                });
            });
        });

    if let Some(l) = pick_logo {
        match l {
            Some(p) => {
                app.set_logo(p, true);
            }
            None => app.logo = None,
        }
    }
    if choose_logo {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "tif", "tiff"])
            .pick_file()
        {
            app.set_logo(p, true);
        }
    }
}

/// A titled card.
fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let pal = theme::p();
    ui.add_space(22.0);
    ui.label(RichText::new(title).size(17.0).strong());
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui);
        });
}

/// A fixed-width label followed by its controls.
fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, 24.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            theme::p().text,
        );
        add(ui);
    });
}

/// A slider with a visible rail (the app theme leaves widget backgrounds
/// blank, which hides egui's default rail).
fn slider(ui: &mut Ui, enabled: bool, widget: egui::Slider<'_>) {
    let pal = theme::p();
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.slider_trailing_fill = true;
        v.selection.bg_fill = pal.accent;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.bg_fill = pal.border;
        }
        ui.spacing_mut().slider_width = 180.0;
        ui.add_enabled(enabled, widget);
    });
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::p().muted));
}

/// "Style's own" or a custom colour.
fn colour(ui: &mut Ui, value: &mut Option<[u8; 3]>, default: [u8; 3]) {
    let mut custom = value.is_some();
    if ui.checkbox(&mut custom, "Custom").changed() {
        *value = custom.then_some(default);
    }
    match value {
        Some(c) => {
            ui.color_edit_button_srgb(c);
        }
        None => hint(ui, "uses the style's own colour"),
    }
}

/// Live preview of the signature with the current settings.
fn preview(app: &mut App, ui: &mut Ui, logo_tex: Option<egui::TextureId>) {
    let pal = theme::p();
    ui.horizontal(|ui| {
        hint(ui, "Preview box");
        for (i, (label, _, _)) in SHAPES.iter().enumerate() {
            ui.selectable_value(&mut app.preview_shape, i, *label);
        }
    });
    let (_, bw, bh) = SHAPES[app.preview_shape.min(SHAPES.len() - 1)];
    let cn = app.current_signer();
    let text = app.appearance_text(
        cn.as_deref(),
        crate::dialogs::now_iso(app.settings.local_time),
    );
    let (pw, ph) = (ui.available_width(), 250.0f32);
    let scale = ((pw - 48.0) / bw as f32)
        .min((ph - 36.0) / bh as f32)
        .min(2.2);
    let (rect, _) = ui.allocate_exact_size(vec2(pw, ph), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), pal.chrome_deep);
    let paper = Rect::from_center_size(rect.center(), vec2(bw as f32 * scale, bh as f32 * scale));
    ui.painter()
        .rect_filled(paper.expand(8.0), CornerRadius::same(2), Color32::WHITE);
    let aspect = if app.preset.needs_logo() {
        app.logo.as_ref().map(|l| l.image.aspect())
    } else {
        None
    };
    let shapes = signer_core::appearance::compose(
        bw,
        bh,
        &text,
        app.preset,
        aspect,
        &app.settings.appearance(),
    );
    crate::paint::paint_shapes(ui.painter(), paper, bh, scale, &shapes, logo_tex);
    ui.painter().rect_stroke(
        paper.expand(8.0),
        CornerRadius::same(2),
        Stroke::new(1.0, pal.border),
        egui::StrokeKind::Outside,
    );
    if app.preset.needs_logo() && app.logo.is_none() {
        ui.label(
            RichText::new("This style shows a logo: choose an image.")
                .small()
                .color(pal.warn),
        );
    }
}
