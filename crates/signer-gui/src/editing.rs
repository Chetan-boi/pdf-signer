//! Basic PDF editing in the app: page operations, text boxes, undo and save.
//!
//! Edits apply to the open document in memory. Nothing on disk changes until
//! the user saves, and the first save of an edited document asks for a file
//! name (suggesting `<name>-edited.pdf`), so a signed original is never
//! overwritten by accident.

use std::path::PathBuf;

use egui::{vec2, Align, Color32, Id, Layout, Modal, RichText};
use egui_material_icons::icons;
use signer_core::{Edit, TextBox};

use crate::app::{file_label, write_atomic, App};
use crate::document::{guarded, Document};
use crate::theme;

/// Earlier versions kept for Undo, per document.
const UNDO_LEVELS: usize = 20;

/// An editing command. Page commands act on the given page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditAction {
    RotateLeft(usize),
    RotateRight(usize),
    MoveUp(usize),
    MoveDown(usize),
    Delete(usize),
    InsertBlankAfter(usize),
    InsertPdfAfter(usize),
    Extract(usize),
    /// Start placing a text box: the next click on a page sets its position.
    AddText,
    Undo,
    Save,
}

/// The "Add text" dialog, opened by clicking a page in text placement mode.
pub struct TextDialog {
    pub tab_id: u64,
    pub page: usize,
    /// Top-left of the text, in PDF user space.
    pub x: f64,
    pub y: f64,
    pub text: String,
    pub focus: bool,
}

impl App {
    /// Whether the active document can be edited, with the reason if not.
    pub(crate) fn editable(&self) -> Result<(), String> {
        let Some(tab) = self.tab() else {
            return Err("Open a document first.".into());
        };
        if tab.doc.read_only {
            return Err("This is a view of an earlier signed version and cannot be edited.".into());
        }
        Ok(())
    }

    pub(crate) fn edit_action(&mut self, ctx: &egui::Context, action: EditAction) {
        match action {
            EditAction::Undo => return self.undo(ctx),
            EditAction::Save => return self.save_document(ctx),
            _ => {}
        }
        if let Err(why) = self.editable() {
            return self.show_error("Cannot edit", why);
        }
        let Some(tab) = self.tab_mut() else { return };
        let n = tab.doc.page_count();
        match action {
            EditAction::RotateLeft(page) => self.apply_edit(
                ctx,
                Edit::RotatePage {
                    page,
                    clockwise: false,
                },
                format!("Rotated page {}.", page + 1),
                Some(page),
            ),
            EditAction::RotateRight(page) => self.apply_edit(
                ctx,
                Edit::RotatePage {
                    page,
                    clockwise: true,
                },
                format!("Rotated page {}.", page + 1),
                Some(page),
            ),
            EditAction::MoveUp(page) if page > 0 => self.apply_edit(
                ctx,
                Edit::MovePage {
                    from: page,
                    to: page - 1,
                },
                format!("Moved page {} up.", page + 1),
                Some(page - 1),
            ),
            EditAction::MoveDown(page) if page + 1 < n => self.apply_edit(
                ctx,
                Edit::MovePage {
                    from: page,
                    to: page + 1,
                },
                format!("Moved page {} down.", page + 1),
                Some(page + 1),
            ),
            EditAction::MoveUp(_) | EditAction::MoveDown(_) => {}
            EditAction::Delete(page) => {
                if n <= 1 {
                    return self.show_error(
                        "Cannot delete the page",
                        "A document needs at least one page.",
                    );
                }
                self.apply_edit(
                    ctx,
                    Edit::DeletePage { page },
                    format!("Deleted page {}.", page + 1),
                    Some(page.min(n - 2)),
                );
            }
            EditAction::InsertBlankAfter(page) => self.apply_edit(
                ctx,
                Edit::InsertBlankPage { at: page + 1 },
                format!("Inserted a blank page after page {}.", page + 1),
                Some(page + 1),
            ),
            EditAction::InsertPdfAfter(page) => {
                let Some(path) = rfd::FileDialog::new()
                    .set_title("Insert pages from")
                    .add_filter("PDF", &["pdf"])
                    .pick_file()
                else {
                    return;
                };
                match std::fs::read(&path) {
                    Ok(pdf) => self.apply_edit(
                        ctx,
                        Edit::InsertPdf { at: page + 1, pdf },
                        format!("Inserted {} after page {}.", file_label(&path), page + 1),
                        Some(page + 1),
                    ),
                    Err(e) => self
                        .show_error("Cannot read the file", format!("{}\n\n{e}", path.display())),
                }
            }
            EditAction::Extract(page) => self.extract_page(ctx, page),
            EditAction::AddText => {
                tab.placing = false;
                tab.placing_text = true;
            }
            EditAction::Undo | EditAction::Save => {}
        }
    }

    /// Apply `edit` to the active document. Asks once per document before
    /// editing a signed one, because the edit removes its signatures.
    pub(crate) fn apply_edit(
        &mut self,
        ctx: &egui::Context,
        edit: Edit,
        done: String,
        go_to: Option<usize>,
    ) {
        let Ok(pdfium) = self.pdfium else { return };
        let Some(tab) = self.tab() else { return };
        let signatures = tab.doc.signature_count();
        if signatures > 0 && !tab.edit_confirmed && !confirm_signed_edit(signatures) {
            return;
        }
        let bytes = &tab.doc.bytes;
        let outcome = match guarded(|| signer_core::edit_pdf(bytes, &edit)) {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return self.show_error("Editing failed", e.to_string()),
            Err(p) => return self.show_error("Editing failed", p),
        };
        let (path, title) = (tab.doc.path.clone(), tab.doc.title.clone());
        let doc = match Document::from_bytes(pdfium, path, outcome.pdf, Some(title), false) {
            Ok(d) => d,
            Err(e) => return self.show_error(e.title, e.message),
        };
        let Some(tab) = self.tab_mut() else { return };
        let old = std::mem::replace(&mut tab.doc, doc).bytes;
        tab.history.push(old);
        if tab.history.len() > UNDO_LEVELS {
            tab.history.remove(0);
        }
        tab.after_edit(go_to);
        tab.edit_confirmed = true;
        tab.dirty = true;
        let note = if outcome.removed_signatures > 0 {
            format!(
                "{done} Removed {} signature(s) from the edited copy.",
                outcome.removed_signatures
            )
        } else {
            done
        };
        self.notify(ctx, note);
    }

    fn undo(&mut self, ctx: &egui::Context) {
        let Ok(pdfium) = self.pdfium else { return };
        let Some(tab) = self.tab_mut() else { return };
        let Some(bytes) = tab.history.pop() else {
            return;
        };
        let (path, title) = (tab.doc.path.clone(), tab.doc.title.clone());
        match Document::from_bytes(pdfium, path, bytes, Some(title), false) {
            Ok(doc) => {
                tab.doc = doc;
                tab.after_edit(None);
                // Back at the version on disk once every edit is undone.
                tab.dirty = !tab.history.is_empty() || tab.saved_once;
                self.notify(ctx, "Undid the last edit.");
            }
            Err(e) => self.show_error(e.title, e.message),
        }
    }

    /// Save the edited document. The first save asks where.
    pub(crate) fn save_document(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab() else { return };
        if !tab.dirty {
            return;
        }
        let out = if tab.saved_once {
            tab.doc.path.clone()
        } else {
            let stem = tab
                .doc
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document".into());
            let mut dialog = rfd::FileDialog::new()
                .set_title("Save the edited PDF")
                .add_filter("PDF", &["pdf"])
                .set_file_name(format!("{stem}-edited.pdf"));
            if let Some(dir) = tab.doc.path.parent().filter(|d| d.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            match dialog.save_file() {
                Some(p) => p,
                None => return,
            }
        };
        self.save_document_to(ctx, out);
    }

    pub(crate) fn save_document_to(&mut self, ctx: &egui::Context, out: PathBuf) {
        let Some(tab) = self.tab_mut() else { return };
        if let Err(e) = write_atomic(&out, &tab.doc.bytes) {
            return self.show_error("Could not save", format!("{}\n\n{e}", out.display()));
        }
        tab.doc.title = file_label(&out);
        tab.doc.path = out.clone();
        tab.dirty = false;
        tab.saved_once = true;
        self.notify(ctx, format!("Saved {}.", file_label(&out)));
    }

    fn extract_page(&mut self, ctx: &egui::Context, page: usize) {
        let Some(tab) = self.tab() else { return };
        let bytes = &tab.doc.bytes;
        let pdf = match guarded(|| signer_core::extract_pages(bytes, &[page])) {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => return self.show_error("Could not extract the page", e.to_string()),
            Err(p) => return self.show_error("Could not extract the page", p),
        };
        let stem = tab
            .doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let Some(out) = rfd::FileDialog::new()
            .set_title("Save the page as")
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{stem}-page-{}.pdf", page + 1))
            .save_file()
        else {
            return;
        };
        match write_atomic(&out, &pdf) {
            Ok(()) => self.notify(
                ctx,
                format!("Saved page {} as {}.", page + 1, file_label(&out)),
            ),
            Err(e) => self.show_error("Could not save", e.to_string()),
        }
    }

    /// Whether a tab with unsaved edits may be closed (asks the user).
    pub(crate) fn confirm_discard(&self, i: usize) -> bool {
        let Some(tab) = self.tabs.get(i).filter(|t| t.dirty) else {
            return true;
        };
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Unsaved edits")
            .set_description(format!(
                "{} has edits that are not saved. Close it and lose them?",
                tab.doc.title
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    }

    /// The "Add text" dialog.
    pub(crate) fn text_dialog_ui(&mut self, ctx: &egui::Context) {
        if self.text_dialog.is_none() {
            return;
        }
        let pal = theme::p();
        let (mut add, mut cancel) = (false, false);
        let resp = Modal::new(Id::unique("add-text")).show(ctx, |ui| {
            ui.set_width(440.0);
            let Some(d) = self.text_dialog.as_mut() else {
                return;
            };
            ui.horizontal(|ui| {
                ui.label(theme::icon_filled(icons::ICON_TEXT_FIELDS, 24.0).color(pal.accent));
                ui.label(RichText::new("Add text").size(18.0).strong());
            });
            ui.label(
                RichText::new(format!(
                    "On page {}, starting where you clicked.",
                    d.page + 1
                ))
                .small()
                .color(pal.muted),
            );
            ui.add_space(8.0);
            let edit = ui.add(
                egui::TextEdit::multiline(&mut d.text)
                    .hint_text("Type the text. Enter starts a new line.")
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if d.focus {
                edit.request_focus();
                d.focus = false;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Size");
                ui.add(
                    egui::DragValue::new(&mut self.settings.text_box_size)
                        .range(4.0..=96.0)
                        .speed(0.25)
                        .suffix(" pt"),
                );
                ui.add_space(12.0);
                ui.label("Colour");
                ui.color_edit_button_srgb(&mut self.settings.text_box_color);
            });
            ui.label(
                RichText::new("Uses Helvetica; characters outside Latin-1 are not supported.")
                    .small()
                    .color(pal.muted),
            );
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = !d.text.trim().is_empty();
                if theme::primary_button(ui, "Add", Some(icons::ICON_ADD), ready).clicked() {
                    add = true;
                }
                if ui
                    .add(egui::Button::new("Cancel").min_size(vec2(0.0, 30.0)))
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
        if add {
            if let Some(d) = self.text_dialog.take() {
                if self.tab().is_some_and(|t| t.id == d.tab_id) {
                    let c = self.settings.text_box_color;
                    self.apply_edit(
                        ctx,
                        Edit::AddText(TextBox {
                            page: d.page,
                            x: d.x,
                            y: d.y,
                            size: f64::from(self.settings.text_box_size),
                            color: c.map(|v| f64::from(v) / 255.0),
                            text: d.text,
                        }),
                        format!("Added text to page {}.", d.page + 1),
                        None,
                    );
                }
            }
        } else if cancel || resp.should_close() {
            self.text_dialog = None;
        }
    }
}

/// The page commands as menu items. Returns the one chosen.
pub fn page_menu(ui: &mut egui::Ui, page: usize, pages: usize) -> Option<EditAction> {
    let mut chosen = None;
    let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, action: EditAction| {
        if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
            chosen = Some(action);
            ui.close();
        }
    };
    item(ui, true, "Rotate Left", EditAction::RotateLeft(page));
    item(ui, true, "Rotate Right", EditAction::RotateRight(page));
    ui.separator();
    item(ui, page > 0, "Move Up", EditAction::MoveUp(page));
    item(
        ui,
        page + 1 < pages,
        "Move Down",
        EditAction::MoveDown(page),
    );
    ui.separator();
    item(
        ui,
        true,
        "Insert Blank Page After",
        EditAction::InsertBlankAfter(page),
    );
    item(
        ui,
        true,
        "Insert Pages from PDF After...",
        EditAction::InsertPdfAfter(page),
    );
    item(ui, true, "Extract Page...", EditAction::Extract(page));
    ui.separator();
    item(ui, pages > 1, "Delete Page", EditAction::Delete(page));
    chosen
}

/// Ask before quitting with unsaved edits.
pub fn confirm_quit() -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Unsaved edits")
        .set_description("Some documents have edits that are not saved. Quit and lose them?")
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

fn confirm_signed_edit(signatures: usize) -> bool {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title("Edit a signed document?")
        .set_description(format!(
            "This document has {signatures} signature(s). Editing changes the file, so the signatures \
             would no longer be valid; they are removed from the edited copy.\n\nThe signed file on disk \
             stays as it is until you save over it. Continue?"
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

/// The hint shown while the next click places a text box.
pub fn text_hint(ui: &mut egui::Ui, tab: &mut crate::viewer::DocTab) {
    let pal = theme::p();
    let rect = ui.max_rect();
    egui::Area::new(Id::unique(("text-hint", tab.id)))
        .fixed_pos(egui::pos2(rect.center().x - 190.0, rect.top() + 12.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(pal.accent)
                .corner_radius(egui::CornerRadius::same(18))
                .inner_margin(egui::Margin::symmetric(16, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(theme::icon(icons::ICON_TEXT_FIELDS, 18.0).color(Color32::WHITE));
                        ui.label(
                            RichText::new("Click where the text should start")
                                .color(Color32::WHITE),
                        );
                        let cancel =
                            egui::Button::new(RichText::new("Cancel").color(Color32::WHITE))
                                .fill(Color32::from_white_alpha(40));
                        if ui.add(cancel).clicked() {
                            tab.placing_text = false;
                        }
                    });
                });
        });
}
