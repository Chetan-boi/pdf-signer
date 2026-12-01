//! The Home view: quick tools and recently opened files.

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Layout, RichText, Sense,
    Stroke, Ui,
};
use egui_material_icons::{icons, MaterialIcon};

use crate::app::{file_label, App};
use crate::dialogs::KeygenForm;
use crate::theme;
use crate::viewer::Nav;

enum HomeAction {
    Open,
    Sign,
    Verify,
    CreateId,
    OpenRecent(std::path::PathBuf),
    Forget(std::path::PathBuf),
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let pal = theme::p();
    let mut action = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let width = ui.available_width().min(1040.0);
        let margin = ((ui.available_width() - width) / 2.0).max(24.0);
        ui.horizontal(|ui| {
            ui.add_space(margin);
            ui.vertical(|ui| {
                ui.set_width(width - 48.0);
                ui.add_space(28.0);
                ui.label(RichText::new("Welcome to PDF Signer").size(26.0).strong());
                ui.label(RichText::new("Read, search and sign PDF documents with certificate signatures.").color(pal.muted));
                ui.add_space(20.0);

                // Tool cards
                let tools: [(MaterialIcon, &str, &str, Color32); 4] = [
                    (icons::ICON_FILE_OPEN, "Open a file", "View, search and copy text from any PDF.", pal.accent),
                    (icons::ICON_SIGNATURE, "Sign with certificate", "Add a PAdES digital signature, like Acrobat.", Color32::from_rgb(124, 58, 237)),
                    (icons::ICON_VERIFIED, "Verify signatures", "Check who signed and whether anything changed.", pal.ok),
                    (icons::ICON_BADGE, "Create a digital ID", "Make a self-signed .p12 for testing.", Color32::from_rgb(217, 119, 6)),
                ];
                let gap = 14.0;
                let card_w = ((ui.available_width() - gap * 3.0) / 4.0).max(160.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (i, (icon, title, desc, color)) in tools.iter().enumerate() {
                        if tool_card(ui, *icon, title, desc, *color, card_w) {
                            action = Some(match i {
                                0 => HomeAction::Open,
                                1 => HomeAction::Sign,
                                2 => HomeAction::Verify,
                                _ => HomeAction::CreateId,
                            });
                        }
                    }
                });

                ui.add_space(26.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Recent").size(17.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !app.settings.recent.is_empty() && ui.button("Open other file...").clicked() {
                            action = Some(HomeAction::Open);
                        }
                    });
                });
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(6, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if app.settings.recent.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(theme::icon(icons::ICON_HISTORY, 30.0).color(pal.muted));
                                ui.label(RichText::new("Files you open appear here, and reopen where you left off.").color(pal.muted));
                                ui.add_space(6.0);
                                if theme::primary_button(ui, "Open a PDF", Some(icons::ICON_FILE_OPEN), true).clicked() {
                                    action = Some(HomeAction::Open);
                                }
                            });
                            ui.add_space(20.0);
                            return;
                        }
                        // Header row
                        ui.horizontal(|ui| {
                            ui.add_space(46.0);
                            ui.label(RichText::new("NAME").size(11.0).color(pal.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(40.0);
                                ui.allocate_ui(vec2(120.0, 16.0), |ui| ui.label(RichText::new("OPENED").size(11.0).color(pal.muted)));
                                ui.allocate_ui(vec2(120.0, 16.0), |ui| ui.label(RichText::new("POSITION").size(11.0).color(pal.muted)));
                            });
                        });
                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                        for r in app.settings.recent.clone() {
                            let exists = r.path.is_file();
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(6), pal.hover);
                            }
                            let icon = icons::ICON_PICTURE_AS_PDF;
                            ui.painter().text(
                                rect.left_center() + vec2(22.0, 0.0),
                                Align2::CENTER_CENTER,
                                icon.codepoint,
                                FontId::new(24.0, icon.outlined().font_family()),
                                if exists { Color32::from_rgb(214, 48, 49) } else { pal.muted },
                            );
                            ui.painter().text(rect.left_top() + vec2(46.0, 8.0), Align2::LEFT_TOP, file_label(&r.path), FontId::proportional(14.0), if exists { pal.text } else { pal.muted });
                            let folder = r.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                            let folder = if exists { folder } else { format!("{folder} (missing)") };
                            ui.painter().text(rect.left_top() + vec2(46.0, 27.0), Align2::LEFT_TOP, shorten(&folder, 80), FontId::proportional(11.5), pal.muted);
                            ui.painter().text(rect.right_center() - vec2(56.0, 0.0), Align2::RIGHT_CENTER, ago(now.saturating_sub(r.opened)), FontId::proportional(12.5), pal.muted);
                            if r.pages > 0 {
                                ui.painter().text(
                                    rect.right_center() - vec2(176.0, 0.0),
                                    Align2::RIGHT_CENTER,
                                    format!("Page {} of {}", r.page + 1, r.pages),
                                    FontId::proportional(12.5),
                                    pal.muted,
                                );
                            }
                            let x_rect = egui::Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), vec2(24.0, 24.0));
                            let x = ui.interact(x_rect, ui.scope_id().with(("forget", &r.path)), Sense::click());
                            if resp.hovered() || x.hovered() {
                                ui.painter().text(x_rect.center(), Align2::CENTER_CENTER, icons::ICON_CLOSE.codepoint, FontId::new(16.0, icons::ICON_CLOSE.outlined().font_family()), if x.hovered() { pal.text } else { pal.muted });
                            }
                            if x.on_hover_text("Remove from the list").clicked() {
                                action = Some(HomeAction::Forget(r.path.clone()));
                            } else if resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(r.path.display().to_string()).clicked() && exists {
                                action = Some(HomeAction::OpenRecent(r.path.clone()));
                            }
                        }
                    });
                ui.add_space(14.0);
                ui.label(RichText::new("Tip: drop PDF files, digital IDs (.p12) or logo images anywhere on this window.").small().color(pal.muted));
                ui.add_space(24.0);
            });
        });
    });

    match action {
        Some(HomeAction::Open) => app.open_dialog(),
        Some(HomeAction::Sign) => {
            let ctx = ui.ctx().clone();
            app.start_signing(&ctx, false);
        }
        Some(HomeAction::Verify) => {
            app.open_dialog();
            if let Some(t) = app.tab_mut() {
                t.nav = Some(Nav::Signatures);
            }
        }
        Some(HomeAction::CreateId) => app.keygen = Some(KeygenForm::default()),
        Some(HomeAction::OpenRecent(p)) => app.open_path(p),
        Some(HomeAction::Forget(p)) => app.settings.recent.retain(|r| r.path != p),
        None => {}
    }
}

fn tool_card(
    ui: &mut Ui,
    icon: MaterialIcon,
    title: &str,
    desc: &str,
    color: Color32,
    width: f32,
) -> bool {
    let pal = theme::p();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 132.0), Sense::click());
    let hovered = resp.hovered();
    ui.painter()
        .rect_filled(rect, CornerRadius::same(12), pal.surface);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(
            1.0,
            if hovered {
                color.gamma_multiply(0.7)
            } else {
                pal.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    let badge = egui::Rect::from_min_size(rect.min + vec2(16.0, 16.0), vec2(40.0, 40.0));
    ui.painter()
        .rect_filled(badge, CornerRadius::same(10), theme::tint(color, 0.14));
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        icon.codepoint,
        FontId::new(22.0, icon.outlined().font_family()),
        color,
    );
    ui.painter().text(
        rect.min + vec2(16.0, 68.0),
        Align2::LEFT_TOP,
        title,
        FontId::new(14.5, egui::FontFamily::Name("bold".into())),
        pal.text,
    );
    let galley = ui.painter().layout(
        desc.to_string(),
        FontId::proportional(12.0),
        pal.muted,
        width - 32.0,
    );
    ui.painter()
        .galley(rect.min + vec2(16.0, 90.0), galley, pal.muted);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        86_400..=172_799 => "Yesterday".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

fn shorten(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        s.to_string()
    } else {
        format!("...{}", s.chars().skip(count - n + 3).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relative_times() {
        assert_eq!(super::ago(5), "Just now");
        assert_eq!(super::ago(125), "2 min ago");
        assert_eq!(super::ago(90_000), "Yesterday");
        assert_eq!(super::ago(3 * 86_400), "3 days ago");
    }
}
