//! The navigation pane on the left of a document: thumbnails, bookmarks and
//! the signature panel.

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Layout, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui,
};
use egui_material_icons::icons;
use signer_core::{SignatureInfo, SignatureStatus};

use crate::editing::{self, EditAction};
use crate::theme;
use crate::viewer::{nav_icon, nav_label, DocTab, Nav};

/// Requests from the pane to the app.
pub enum NavEvent {
    ShowProperties(usize),
    ViewRevision(usize),
    ExportReport,
    Edit(EditAction),
}

/// The icon rail; returns true when the selection changed.
pub fn rail(ui: &mut Ui, tab: &mut DocTab) {
    ui.add_space(6.0);
    ui.vertical_centered(|ui| {
        for n in [Nav::Pages, Nav::Bookmarks, Nav::Signatures] {
            let on = tab.nav == Some(n);
            let resp = theme::tool_button(ui, nav_icon(n), nav_label(n), on);
            // Badge on the signature icon when something is wrong.
            if n == Nav::Signatures {
                if let Ok(r) = &tab.doc.report {
                    if !r.signatures.is_empty() {
                        let bad = r
                            .signatures
                            .iter()
                            .any(|s| s.status != SignatureStatus::Valid);
                        let c = if bad { theme::p().bad } else { theme::p().ok };
                        ui.painter()
                            .circle_filled(resp.rect.right_top() + vec2(-6.0, 6.0), 4.0, c);
                    }
                }
            }
            if resp.clicked() {
                tab.nav = if on { None } else { Some(n) };
            }
            ui.add_space(2.0);
        }
    });
}

pub fn panel(ui: &mut Ui, tab: &mut DocTab, events: &mut Vec<NavEvent>) {
    let Some(nav) = tab.nav else { return };
    let pal = theme::p();
    ui.horizontal(|ui| {
        ui.label(RichText::new(nav_label(nav)).strong().size(14.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::tool_button(ui, icons::ICON_CLOSE, "Close panel", false).clicked() {
                tab.nav = None;
            }
        });
    });
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.cursor().top(),
        Stroke::new(1.0, pal.border),
    );
    ui.add_space(6.0);
    match nav {
        Nav::Pages => thumbnails(ui, tab, events),
        Nav::Bookmarks => bookmarks(ui, tab),
        Nav::Signatures => signatures(ui, tab, events),
    }
}

fn thumbnails(ui: &mut Ui, tab: &mut DocTab, events: &mut Vec<NavEvent>) {
    let pal = theme::p();
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    if !tab.doc.read_only {
        // Page tools for the current page; the same commands are in each
        // thumbnail's context menu.
        let (page, pages) = (tab.current_page, tab.doc.page_count());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut tool = |ui: &mut Ui, icon, tip: &str, enabled: bool, action: EditAction| {
                ui.add_enabled_ui(enabled, |ui| {
                    if theme::tool_button(ui, icon, tip, false).clicked() {
                        events.push(NavEvent::Edit(action));
                    }
                });
            };
            tool(
                ui,
                icons::ICON_ROTATE_LEFT,
                "Rotate page left",
                true,
                EditAction::RotateLeft(page),
            );
            tool(
                ui,
                icons::ICON_ROTATE_RIGHT,
                "Rotate page right",
                true,
                EditAction::RotateRight(page),
            );
            tool(
                ui,
                icons::ICON_ARROW_UPWARD,
                "Move page up",
                page > 0,
                EditAction::MoveUp(page),
            );
            tool(
                ui,
                icons::ICON_ARROW_DOWNWARD,
                "Move page down",
                page + 1 < pages,
                EditAction::MoveDown(page),
            );
            tool(
                ui,
                icons::ICON_NOTE_ADD,
                "Insert pages from a PDF after this page",
                true,
                EditAction::InsertPdfAfter(page),
            );
            tool(
                ui,
                icons::ICON_DELETE,
                "Delete page",
                pages > 1,
                EditAction::Delete(page),
            );
        });
        ui.add_space(4.0);
    }
    let width = (ui.available_width() - 36.0).clamp(60.0, 220.0);
    let n = tab.doc.page_count();
    let heights: Vec<f32> = (0..n)
        .map(|i| {
            let (w, h) = tab.doc.display_size(i);
            width * h / w
        })
        .collect();
    let changed = tab.doc.changed_pages();
    let mut goto = None;
    egui::ScrollArea::vertical()
        .id_salt(("thumbs", tab.id))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let total: f32 = heights.iter().map(|h| h + 34.0).sum();
            ui.set_min_size(vec2(ui.available_width(), total));
            let origin = ui.max_rect().min;
            let mut y = 4.0;
            let mut budget = 3;
            for (i, h) in heights.iter().enumerate() {
                let local = Rect::from_min_size(
                    Pos2::new((ui.available_width() - width) / 2.0, y),
                    vec2(width, *h),
                );
                y += h + 34.0;
                if !viewport.expand(200.0).intersects(local) {
                    continue;
                }
                let rect = local.translate(origin.to_vec2());
                let resp = ui.interact(
                    rect.expand(4.0),
                    ui.scope_id().with(("thumb", tab.id, i)),
                    Sense::click(),
                );
                let painter = ui.painter();
                let current = tab.current_page == i;
                if current {
                    painter.rect_filled(rect.expand(5.0), CornerRadius::same(5), pal.accent_soft);
                }
                painter.rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);
                if tab.doc.thumbnail(i).is_none() && budget > 0 {
                    budget -= 1;
                    tab.doc.render_thumbnail(&ctx, i, width, ppp);
                    ctx.request_repaint();
                }
                if let Some(t) = tab.doc.thumbnail(i) {
                    painter.image(
                        t.id(),
                        rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                let stroke = if current {
                    Stroke::new(2.0, pal.accent)
                } else if resp.hovered() {
                    Stroke::new(1.0, pal.accent.gamma_multiply(0.6))
                } else {
                    Stroke::new(1.0, pal.border)
                };
                painter.rect_stroke(rect, CornerRadius::ZERO, stroke, StrokeKind::Outside);
                if changed.contains(&i) {
                    painter.rect_stroke(
                        rect,
                        CornerRadius::ZERO,
                        Stroke::new(2.0, pal.bad),
                        StrokeKind::Outside,
                    );
                    let b =
                        Rect::from_min_size(rect.right_top() + vec2(-22.0, 4.0), vec2(18.0, 18.0));
                    painter.circle_filled(b.center(), 9.0, pal.bad);
                    painter.text(
                        b.center(),
                        Align2::CENTER_CENTER,
                        "!",
                        FontId::proportional(13.0),
                        Color32::WHITE,
                    );
                }
                painter.text(
                    Pos2::new(rect.center().x, rect.bottom() + 13.0),
                    Align2::CENTER_CENTER,
                    (i + 1).to_string(),
                    FontId::proportional(12.0),
                    if current { pal.accent } else { pal.muted },
                );
                if !tab.doc.read_only {
                    resp.context_menu(|ui| {
                        if let Some(a) = editing::page_menu(ui, i, n) {
                            events.push(NavEvent::Edit(a));
                        }
                    });
                }
                if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    goto = Some(i);
                }
            }
        });
    if let Some(p) = goto {
        tab.go_to_page(p);
    }
}

fn bookmarks(ui: &mut Ui, tab: &mut DocTab) {
    let pal = theme::p();
    if tab.doc.outline.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new("This document has no bookmarks.").color(pal.muted));
        return;
    }
    let mut goto = None;
    egui::ScrollArea::vertical()
        .id_salt(("bm", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for item in &tab.doc.outline {
                ui.horizontal(|ui| {
                    ui.add_space(item.depth as f32 * 14.0);
                    let text = RichText::new(&item.title).size(13.0);
                    let resp = ui.add(
                        egui::Label::new(if item.depth == 0 { text.strong() } else { text })
                            .sense(Sense::click())
                            .truncate(),
                    );
                    if let Some(p) = item.page {
                        let resp = resp
                            .on_hover_text(format!("Page {}", p + 1))
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if resp.clicked() {
                            goto = Some(p);
                        }
                    }
                });
            }
        });
    if let Some(p) = goto {
        tab.go_to_page(p);
    }
}

/// Acrobat-style summary line for the whole document.
pub fn summary(tab: &DocTab) -> Option<(Color32, String)> {
    let pal = theme::p();
    let r = tab.doc.report.as_ref().ok()?;
    if r.signatures.is_empty() {
        return None;
    }
    let bad = r
        .signatures
        .iter()
        .filter(|s| s.status != SignatureStatus::Valid)
        .count();
    if bad > 0 {
        return Some((
            pal.bad,
            format!(
                "At least one signature is invalid: {bad} of {} signature(s) have problems.",
                r.signatures.len()
            ),
        ));
    }
    let certifier = r.signatures.iter().find(|s| s.certification.is_some());
    let text = match certifier {
        Some(c) => format!(
            "Certified by {}. Signed and all signatures are valid.",
            c.signer_cn
        ),
        None => "Signed and all signatures are valid.".into(),
    };
    Some((pal.ok, text))
}

fn signatures(ui: &mut Ui, tab: &mut DocTab, events: &mut Vec<NavEvent>) {
    let pal = theme::p();
    let report = match &tab.doc.report {
        Ok(r) => r.clone(),
        Err(e) => {
            ui.label(
                RichText::new("Signatures could not be verified.")
                    .color(pal.warn)
                    .strong(),
            );
            ui.label(RichText::new(e).small());
            return;
        }
    };
    if report.signatures.is_empty() {
        ui.add_space(12.0);
        ui.label(RichText::new("This document is not signed.").color(pal.muted));
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Use Sign with certificate in the toolbar to add a certificate signature.",
            )
            .small()
            .color(pal.muted),
        );
        return;
    }
    if let Some((c, text)) = summary(tab) {
        ui.label(RichText::new(text).color(c).strong());
    }
    if let Some(p) = report.docmdp_permission {
        ui.label(
            RichText::new(format!(
                "Certified: {}.",
                signer_core::verify::docmdp_label(p)
            ))
            .small()
            .color(pal.muted),
        );
    }
    ui.add_space(6.0);
    let mut goto = None;
    let mut select = None;
    egui::ScrollArea::vertical()
        .id_salt(("sigs", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, s) in report.signatures.iter().enumerate() {
                let open = tab.selected_sig == Some(i);
                if signature_entry(ui, i, s, open, events, &mut goto) {
                    select = Some(if open { None } else { Some(i) });
                }
                ui.add_space(6.0);
            }
            ui.add_space(4.0);
            if ui
                .add(egui::Button::new(theme::icon(icons::ICON_IOS_SHARE, 15.0)).frame(false))
                .on_hover_text("Export a verification report")
                .clicked()
            {
                events.push(NavEvent::ExportReport);
            }
        });
    if let Some(sel) = select {
        tab.selected_sig = sel;
        if let Some(i) = sel {
            if let Some(p) = report.signatures[i]
                .page
                .filter(|_| report.signatures[i].rect.is_some())
            {
                tab.go_to_page(p as usize);
            }
        }
    }
    if let Some(p) = goto {
        tab.go_to_page(p);
    }
}

fn signature_entry(
    ui: &mut Ui,
    index: usize,
    s: &SignatureInfo,
    open: bool,
    events: &mut Vec<NavEvent>,
    goto: &mut Option<usize>,
) -> bool {
    let pal = theme::p();
    let color = theme::status_color(s.status);
    let status_icon = match s.status {
        SignatureStatus::Valid => icons::ICON_CHECK_CIRCLE,
        SignatureStatus::Tampered => icons::ICON_ERROR,
        SignatureStatus::Invalid => icons::ICON_WARNING,
    };
    let frame = egui::Frame::new()
        .fill(if open { pal.accent_soft } else { pal.surface })
        .stroke(Stroke::new(
            1.0,
            if open {
                pal.accent.gamma_multiply(0.5)
            } else {
                pal.border
            },
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10));
    let mut toggled = false;
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let header = ui.horizontal(|ui| {
            ui.label(theme::icon_filled(status_icon, 18.0).color(color));
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("Rev. {}: Signed by {}", index + 1, s.signer_cn))
                        .strong(),
                );
                let mut sub = s
                    .signing_time
                    .clone()
                    .map(|t| t.replace('T', " ").replace('Z', " UTC"))
                    .unwrap_or_default();
                if let Some(p) = s.certification {
                    sub.push_str(&format!("  |  Certified (P={p})"));
                }
                ui.label(RichText::new(sub).small().color(pal.muted));
            });
        });
        let hdr = header
            .response
            .interact(Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if hdr.clicked() {
            toggled = true;
        }
        if !open {
            return;
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(match s.status {
                SignatureStatus::Valid => "Signature is valid",
                SignatureStatus::Tampered => "Signature is invalid: the document was altered",
                SignatureStatus::Invalid => "Signature could not be verified",
            })
            .color(color)
            .strong(),
        );
        for n in &s.notes {
            ui.add(egui::Label::new(RichText::new(n).small()).wrap());
            ui.add_space(1.0);
        }
        if !s.changed_pages.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Changed after signing:")
                        .small()
                        .color(pal.bad)
                        .strong(),
                );
                for p in &s.changed_pages {
                    if ui
                        .link(RichText::new(format!("page {}", p + 1)).small())
                        .clicked()
                    {
                        *goto = Some(*p as usize);
                    }
                }
            });
        }
        ui.add_space(4.0);
        let field = |ui: &mut Ui, k: &str, v: &str| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(k).small().color(pal.muted));
                ui.label(RichText::new(v).small());
            });
        };
        if let Some(r) = &s.reason {
            field(ui, "Reason:", r);
        }
        if let Some(l) = &s.location {
            field(ui, "Location:", l);
        }
        match (s.page, s.rect) {
            (Some(p), Some(_)) => {
                field(ui, "Field:", &format!("{} on page {}", s.field_name, p + 1))
            }
            _ => field(ui, "Field:", &format!("{} (invisible)", s.field_name)),
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Certificate details").clicked() {
                events.push(NavEvent::ShowProperties(index));
            }
            if ui
                .button("View signed version")
                .on_hover_text(
                    "Open the document exactly as it was when this signature was applied",
                )
                .clicked()
            {
                events.push(NavEvent::ViewRevision(index));
            }
        });
    });
    toggled
}
