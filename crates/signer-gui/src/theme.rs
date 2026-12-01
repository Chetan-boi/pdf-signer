//! Visual style: light and dark palettes, fonts, icons and small widgets.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use egui::{
    vec2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Response, RichText, Sense,
    Stroke, Ui,
};
use egui_material_icons::MaterialIcon;
use signer_core::SignatureStatus;

static DARK: AtomicBool = AtomicBool::new(false);

/// Colours of the current theme.
#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Color32,
    pub accent_soft: Color32,
    pub ok: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    /// Window chrome (toolbars, panels).
    pub chrome: Color32,
    /// Slightly darker chrome (tab strip, nav rail).
    pub chrome_deep: Color32,
    /// Background behind the pages.
    pub canvas: Color32,
    /// Cards and inputs.
    pub surface: Color32,
    pub hover: Color32,
}

const LIGHT: Palette = Palette {
    accent: Color32::from_rgb(29, 99, 237),
    accent_soft: Color32::from_rgb(232, 240, 254),
    ok: Color32::from_rgb(22, 128, 74),
    bad: Color32::from_rgb(200, 40, 40),
    warn: Color32::from_rgb(196, 110, 0),
    text: Color32::from_rgb(29, 33, 41),
    muted: Color32::from_rgb(107, 114, 128),
    border: Color32::from_rgb(222, 225, 231),
    chrome: Color32::from_rgb(255, 255, 255),
    chrome_deep: Color32::from_rgb(245, 246, 248),
    canvas: Color32::from_rgb(233, 235, 239),
    surface: Color32::from_rgb(255, 255, 255),
    hover: Color32::from_rgb(238, 240, 244),
};

const DARKP: Palette = Palette {
    accent: Color32::from_rgb(96, 148, 255),
    accent_soft: Color32::from_rgb(34, 48, 78),
    ok: Color32::from_rgb(74, 196, 130),
    bad: Color32::from_rgb(246, 96, 96),
    warn: Color32::from_rgb(240, 168, 60),
    text: Color32::from_rgb(228, 231, 237),
    muted: Color32::from_rgb(150, 156, 168),
    border: Color32::from_rgb(58, 62, 70),
    chrome: Color32::from_rgb(36, 38, 43),
    chrome_deep: Color32::from_rgb(29, 31, 35),
    canvas: Color32::from_rgb(22, 23, 26),
    surface: Color32::from_rgb(44, 47, 53),
    hover: Color32::from_rgb(52, 55, 62),
};

/// The active palette.
pub fn p() -> Palette {
    if DARK.load(Ordering::Relaxed) {
        DARKP
    } else {
        LIGHT
    }
}

pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

pub fn status_color(s: SignatureStatus) -> Color32 {
    match s {
        SignatureStatus::Valid => p().ok,
        SignatureStatus::Tampered => p().bad,
        SignatureStatus::Invalid => p().warn,
    }
}

/// Install fonts once at start-up.
pub fn install_fonts(ctx: &egui::Context) {
    // Arial is metric-compatible with Helvetica, which the PDF appearances use,
    // so signature previews wrap exactly like the signed output.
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
    egui_material_icons::initialize(ctx);
}

/// Apply the light or dark style.
pub fn apply(ctx: &egui::Context, dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
    let pal = p();
    ctx.set_visuals(if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    });
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(9.0, 4.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.menu_margin = egui::Margin::same(6);
        let v = &mut style.visuals;
        v.override_text_color = Some(pal.text);
        v.panel_fill = pal.chrome;
        v.window_fill = pal.surface;
        v.extreme_bg_color = pal.surface;
        v.faint_bg_color = pal.chrome_deep;
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_stroke = Stroke::new(1.0, pal.border);
        v.selection.bg_fill = pal.accent.gamma_multiply(0.30);
        v.selection.stroke = Stroke::new(1.0, pal.accent);
        v.hyperlink_color = pal.accent;
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(6);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
        v.widgets.inactive.weak_bg_fill = pal.chrome_deep;
        v.widgets.inactive.bg_fill = pal.surface;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
        v.widgets.hovered.weak_bg_fill = pal.hover;
        v.widgets.hovered.bg_fill = pal.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.accent.gamma_multiply(0.6));
        v.widgets.active.weak_bg_fill = pal.accent_soft;
        v.widgets.active.bg_fill = pal.accent_soft;
        v.widgets.open.weak_bg_fill = pal.hover;
    });
}

/// `color` mixed into the panel background: an opaque, light tint.
pub fn tint(color: Color32, amount: f32) -> Color32 {
    let base = p().chrome;
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color32::from_rgb(
        mix(base.r(), color.r()),
        mix(base.g(), color.g()),
        mix(base.b(), color.b()),
    )
}

/// An outlined Material icon as rich text.
pub fn icon(i: MaterialIcon, size: f32) -> RichText {
    i.outlined().rich_text().size(size)
}

/// A filled Material icon as rich text.
pub fn icon_filled(i: MaterialIcon, size: f32) -> RichText {
    i.filled().rich_text().size(size)
}

/// A square toolbar button with an icon, a tooltip and an optional "on" state.
pub fn tool_button(ui: &mut Ui, i: MaterialIcon, tooltip: &str, selected: bool) -> Response {
    let size = vec2(32.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let pal = p();
    let bg = if selected {
        pal.accent_soft
    } else if resp.hovered() {
        pal.hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    let color = if selected {
        pal.accent
    } else if resp.hovered() {
        pal.text
    } else {
        pal.text.gamma_multiply(0.85)
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        i.codepoint,
        egui::FontId::new(20.0, i.outlined().font_family()),
        color,
    );
    resp.on_hover_text(tooltip)
}

/// A primary (filled accent) button.
pub fn primary_button(
    ui: &mut Ui,
    label: impl Into<String>,
    i: Option<MaterialIcon>,
    enabled: bool,
) -> Response {
    let pal = p();
    let mut job = egui::text::LayoutJob::default();
    if let Some(i) = i {
        job.append(
            i.codepoint,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(17.0, i.outlined().font_family()),
                color: Color32::WHITE,
                valign: egui::Align::Center,
                ..Default::default()
            },
        );
        job.append(
            " ",
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::proportional(14.0),
                color: Color32::WHITE,
                ..Default::default()
            },
        );
    }
    job.append(
        &label.into(),
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::proportional(14.0),
            color: Color32::WHITE,
            valign: egui::Align::Center,
            ..Default::default()
        },
    );
    let fill = if enabled {
        pal.accent
    } else {
        pal.accent.gamma_multiply(0.45)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(job)
            .fill(fill)
            .stroke(Stroke::NONE)
            .min_size(vec2(0.0, 30.0)),
    )
}

/// Section caption in panels.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.0)
            .color(p().muted)
            .strong()
            .extra_letter_spacing(0.6),
    );
}
