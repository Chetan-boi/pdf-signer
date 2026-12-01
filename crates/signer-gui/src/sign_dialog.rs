//! The "Sign with a Digital ID" dialog and digital ID management.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use egui::{
    vec2, Align, Color32, CornerRadius, CursorIcon, Id, Key, Layout, Modal, Rect, RichText, Sense,
    Stroke, Ui,
};
use egui_material_icons::icons;
use signer_core::{
    sign_pdf, AppearancePreset, CertifyMode, SignRequest, SignatureRect, SignerError,
    SigningIdentity,
};

use crate::app::{file_label, write_atomic, App, IdEntry};
use crate::document::{guarded, Document};
use crate::location::{self, Detected, Source};
use crate::theme;
use crate::viewer::{Nav, Placement};

pub struct SignDialog {
    pub tab_id: u64,
    /// `None` for an invisible signature.
    pub placement: Option<Placement>,
    pub password: String,
    pub error: Option<String>,
    /// Certify with "no changes allowed" (only offered for the first signature).
    pub lock: bool,
    pub certifying: bool,
    location_rx: Option<Receiver<Result<Detected, String>>>,
    location_note: Option<String>,
}

impl SignDialog {
    pub fn new(app: &App, tab_id: u64, placement: Option<Placement>) -> Self {
        let certifying = app
            .tab_index_by_id(tab_id)
            .and_then(|i| app.tabs.get(i))
            .is_some_and(|t| t.doc.signature_count() == 0);
        Self {
            tab_id,
            placement,
            password: String::new(),
            error: None,
            lock: false,
            certifying,
            location_rx: None,
            location_note: None,
        }
    }
}

enum Action {
    None,
    Cancel,
    Sign,
    Unlock,
    AddId,
    CreateId,
}

impl App {
    pub(crate) fn add_digital_id_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Add a digital ID")
            .add_filter("Digital ID (PKCS#12)", &["p12", "pfx"])
            .pick_file();
        if let Some(p) = picked {
            self.add_digital_id(p);
        }
    }

    pub(crate) fn add_digital_id(&mut self, path: PathBuf) {
        if !self.settings.digital_ids.iter().any(|d| d.path == path) {
            self.settings.digital_ids.push(IdEntry {
                path: path.clone(),
                cn: None,
                org: None,
                expires: None,
            });
        }
        self.settings.last_id = Some(path);
        if let Some(d) = &mut self.sign_dialog {
            d.password.clear();
            d.error = None;
        }
    }

    /// Unlock a digital ID for this session.
    pub(crate) fn unlock_id(&mut self, path: &PathBuf, password: &str) -> Result<(), String> {
        if self.unlocked.contains_key(path) {
            return Ok(());
        }
        let bytes =
            std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        match guarded(|| SigningIdentity::from_p12_bytes(&bytes, password)) {
            Ok(Ok(id)) => {
                if let Some(e) = self
                    .settings
                    .digital_ids
                    .iter_mut()
                    .find(|d| &d.path == path)
                {
                    e.cn = Some(id.common_name.clone());
                    e.org = id.organization.clone();
                    e.expires = Some(id.not_after.clone());
                }
                self.unlocked.insert(path.clone(), id);
                Ok(())
            }
            Ok(Err(SignerError::BadPassword)) => Err(
                "Incorrect password. Check the password for this digital ID and try again.".into(),
            ),
            Ok(Err(e)) => Err(e.to_string()),
            Err(p) => Err(p),
        }
    }

    pub(crate) fn sign_dialog_ui(&mut self, ctx: &egui::Context) {
        if self.sign_dialog.is_none() {
            return;
        }
        // Poll location detection.
        if let Some(d) = &mut self.sign_dialog {
            if let Some(rx) = &d.location_rx {
                match rx.try_recv() {
                    Ok(Ok(found)) => {
                        self.settings.location = found.text.clone();
                        d.location_note = Some(match found.source {
                            Source::Network => {
                                "Approximate location from your internet connection (ipapi.co)."
                                    .into()
                            }
                            Source::TimeZone => "From your computer's time zone.".into(),
                        });
                        d.location_rx = None;
                    }
                    Ok(Err(e)) => {
                        d.location_note = Some(e);
                        d.location_rx = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
                    Err(_) => d.location_rx = None,
                }
            }
        }

        let pal = theme::p();
        let logo_tex = self.logo_texture(ctx);
        let mut action = Action::None;
        let mut pick_logo: Option<Option<PathBuf>> = None;
        let mut choose_logo = false;
        let mut select_id: Option<PathBuf> = None;
        let mut detect = false;

        let resp = Modal::new(Id::unique("sign-dialog")).show(ctx, |ui| {
            ui.set_width(860.0);
            // Header
            ui.horizontal(|ui| {
                ui.label(theme::icon(icons::ICON_SIGNATURE, 24.0).color(pal.accent));
                ui.vertical(|ui| {
                    ui.label(RichText::new("Sign with a Digital ID").size(18.0).strong());
                    let what = match self.sign_dialog.as_ref().and_then(|d| d.placement) {
                        Some(p) => format!("Signature field on page {}", p.page + 1),
                        None => "Invisible signature".into(),
                    };
                    ui.label(RichText::new(what).small().color(pal.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if theme::tool_button(ui, icons::ICON_CLOSE, "Cancel", false).clicked() {
                        action = Action::Cancel;
                    }
                });
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal_top(|ui| {
                // ---- Left: digital IDs
                ui.allocate_ui_with_layout(vec2(300.0, 460.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(300.0);
                    theme::caption(ui, "Choose a digital ID");
                    ui.add_space(4.0);
                    let ids = self.settings.digital_ids.clone();
                    if ids.is_empty() {
                        egui::Frame::new()
                            .fill(pal.chrome_deep)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new("No digital IDs yet").strong());
                                ui.label(
                                    RichText::new("Add a .p12 / .pfx file from your certificate provider, or create a self-signed test ID.")
                                        .small()
                                        .color(pal.muted),
                                );
                            });
                    }
                    egui::ScrollArea::vertical().id_salt("ids").max_height(250.0).show(ui, |ui| {
                        for d in &ids {
                            let selected = self.settings.last_id.as_ref() == Some(&d.path);
                            let unlocked = self.unlocked.contains_key(&d.path);
                            if id_card(ui, d, selected, unlocked) {
                                select_id = Some(d.path.clone());
                            }
                            ui.add_space(4.0);
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(theme::icon(icons::ICON_ADD, 15.0)).on_hover_text("Add a digital ID file").clicked() {
                            action = Action::AddId;
                        }
                        if ui.button("Add file...").clicked() {
                            action = Action::AddId;
                        }
                        if ui.button("Create test ID...").clicked() {
                            action = Action::CreateId;
                        }
                    });

                    // Password for the selected ID
                    if let Some(path) = self.settings.last_id.clone() {
                        if !self.unlocked.contains_key(&path) && self.settings.digital_ids.iter().any(|d| d.path == path) {
                            ui.add_space(10.0);
                            theme::caption(ui, "Password");
                            let d = self.sign_dialog.as_mut().expect("dialog open");
                            ui.horizontal(|ui| {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut d.password)
                                        .password(true)
                                        .hint_text("Digital ID password")
                                        .desired_width(200.0),
                                );
                                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    action = Action::Unlock;
                                }
                                if ui.button("Unlock").clicked() {
                                    action = Action::Unlock;
                                }
                            });
                        } else if self.unlocked.contains_key(&path) {
                            ui.add_space(8.0);
                            ui.label(RichText::new("Unlocked for this session.").small().color(pal.ok));
                        }
                    }
                });

                // Fixed-height divider: a separator here would grow without bound inside the modal.
                let (div, _) = ui.allocate_exact_size(vec2(17.0, 460.0), Sense::hover());
                ui.painter().vline(div.center().x, div.y_range(), Stroke::new(1.0, pal.border));

                // ---- Right: appearance and details
                ui.vertical(|ui| {
                    ui.set_width(500.0);
                    ui.horizontal(|ui| {
                        theme::caption(ui, "Appearance");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("sign-style").width(150.0).selected_text(self.preset.label()).show_ui(ui, |ui| {
                                for p in AppearancePreset::ALL {
                                    ui.selectable_value(&mut self.preset, p, p.label());
                                }
                            });
                        });
                    });
                    if self.preset.needs_logo() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Logo").small().color(pal.muted));
                            let current = self.logo.as_ref().map(|l| l.label.clone()).unwrap_or_else(|| "None".into());
                            egui::ComboBox::from_id_salt("sign-logo").width(200.0).selected_text(current).show_ui(ui, |ui| {
                                for b in &self.branding {
                                    let on = self.logo.as_ref().is_some_and(|l| l.path == b.path);
                                    if ui.selectable_label(on, &b.name).clicked() {
                                        pick_logo = Some(Some(b.path.clone()));
                                    }
                                }
                                if let Some(l) = self.logo.as_ref().filter(|l| !self.branding.iter().any(|b| b.path == l.path)) {
                                    let _ = ui.selectable_label(true, &l.label);
                                }
                                if ui.selectable_label(self.logo.is_none(), "None").clicked() {
                                    pick_logo = Some(None);
                                }
                            });
                            if ui.button("Choose image...").clicked() {
                                choose_logo = true;
                            }
                        });
                    }
                    ui.add_space(4.0);
                    // Preview
                    let placement = self.sign_dialog.as_ref().and_then(|d| d.placement);
                    let (bw, bh) = placement.map_or((240.0, 80.0), |p| (p.rect[2] - p.rect[0], p.rect[3] - p.rect[1]));
                    let cn = self.current_signer();
                    let text = self.appearance_text(cn.as_deref(), crate::dialogs::now_iso(self.settings.local_time));
                    let (pw, ph) = (500.0f32, 150.0f32);
                    let scale = ((pw - 24.0) / bw as f32).min((ph - 24.0) / bh as f32);
                    let (rect, _) = ui.allocate_exact_size(vec2(pw, ph), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(8), pal.chrome_deep);
                    let paper = Rect::from_center_size(rect.center(), vec2(bw as f32 * scale, bh as f32 * scale));
                    // Standard draws straight on the page, so it is shown on a sheet of
                    // paper; the other styles bring their own panel and frame.
                    let on_paper = self.preset == AppearancePreset::Standard;
                    if on_paper {
                        ui.painter().rect_filled(paper.expand(6.0), CornerRadius::same(2), Color32::WHITE);
                    }
                    let aspect = if self.preset.needs_logo() { self.logo.as_ref().map(|l| l.image.aspect()) } else { None };
                    let shapes = signer_core::appearance::compose(bw, bh, &text, self.preset, aspect);
                    crate::paint::paint_shapes(ui.painter(), paper, bh, scale, &shapes, logo_tex);
                    if on_paper {
                        ui.painter().rect_stroke(paper.expand(6.0), CornerRadius::same(2), Stroke::new(1.0, pal.border), egui::StrokeKind::Outside);
                    }
                    if self.preset.needs_logo() && self.logo.is_none() {
                        ui.label(RichText::new("This style shows a logo: choose an image.").small().color(pal.warn));
                    }

                    ui.add_space(8.0);
                    theme::caption(ui, "Details shown in the signature");
                    ui.add_space(2.0);
                    let busy = self.sign_dialog.as_ref().is_some_and(|d| d.location_rx.is_some());
                    let s = &mut self.settings;
                    ui.horizontal(|ui| {
                        field(ui, "Name", &mut s.name, "certificate name", 172.0);
                        field(ui, "Email", &mut s.email, "optional", 172.0);
                    });
                    ui.horizontal(|ui| {
                        field(ui, "Mobile", &mut s.mobile, "optional", 172.0);
                        field(ui, "Location", &mut s.location, "optional", 136.0);
                        if busy {
                            ui.spinner();
                        } else if ui
                            .add(egui::Button::new(theme::icon(icons::ICON_MY_LOCATION, 16.0)))
                            .on_hover_text("Detect my location")
                            .clicked()
                        {
                            detect = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        field(ui, "Reason", &mut s.reason, "e.g. I approve this document", 418.0);
                    });
                    if let Some(note) = self.sign_dialog.as_ref().and_then(|d| d.location_note.clone()) {
                        ui.label(RichText::new(note).small().color(pal.muted));
                    }
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.settings.local_time, "Show the date in local time (with UTC offset)");
                    let d = self.sign_dialog.as_mut().expect("dialog open");
                    if d.certifying {
                        ui.checkbox(&mut d.lock, "Lock document after signing")
                            .on_hover_text("Certifies with \"no changes allowed\" (DocMDP P=1). No further signatures or form filling are possible.");
                    }
                });
            });

            ui.add_space(8.0);
            if let Some(e) = self.sign_dialog.as_ref().and_then(|d| d.error.clone()) {
                egui::Frame::new()
                    .fill(theme::tint(pal.bad, 0.10))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(theme::icon_filled(icons::ICON_ERROR, 16.0).color(pal.bad));
                            ui.label(RichText::new(e).color(pal.bad));
                        });
                    });
                ui.add_space(6.0);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let d = self.sign_dialog.as_ref().expect("dialog open");
                let note = if d.certifying && d.lock {
                    "This signature certifies and locks the document: no further changes or signatures."
                } else if d.certifying {
                    "This first signature certifies the document (DocMDP P=2): only form filling and further signatures are allowed afterwards."
                } else {
                    "The document is already signed: this approval signature is appended as a new revision."
                };
                ui.add(egui::Label::new(RichText::new(note).small().color(pal.muted)).wrap()).rect.width();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = self.settings.last_id.is_some();
                    if theme::primary_button(ui, "Sign", Some(icons::ICON_SIGNATURE), ready).clicked() {
                        action = Action::Sign;
                    }
                    if ui.add(egui::Button::new("Cancel").min_size(vec2(0.0, 30.0))).clicked() {
                        action = Action::Cancel;
                    }
                });
            });
        });
        if resp.should_close() && self.keygen.is_none() && self.error.is_none() {
            action = Action::Cancel;
        }

        if let Some(p) = select_id {
            self.settings.last_id = Some(p);
            if let Some(d) = &mut self.sign_dialog {
                d.password.clear();
                d.error = None;
            }
        }
        if let Some(l) = pick_logo {
            match l {
                Some(p) => {
                    self.set_logo(p, true);
                }
                None => self.logo = None,
            }
        }
        if choose_logo {
            if let Some(p) = rfd::FileDialog::new()
                .add_filter("Images", &["png", "jpg", "jpeg", "tif", "tiff"])
                .pick_file()
            {
                self.set_logo(p, true);
            }
        }
        if detect {
            if let Some(d) = &mut self.sign_dialog {
                d.location_rx = Some(location::detect());
                d.location_note = None;
            }
        }
        match action {
            Action::None => {}
            Action::Cancel => {
                let id = self.sign_dialog.take().map(|d| d.tab_id);
                if let Some(i) = id.and_then(|id| self.tab_index_by_id(id)) {
                    self.tabs[i].pending = None;
                }
            }
            Action::AddId => self.add_digital_id_dialog(),
            Action::CreateId => self.keygen = Some(crate::dialogs::KeygenForm::default()),
            Action::Unlock => {
                self.try_unlock_selected();
            }
            Action::Sign => self.sign_from_dialog(ctx),
        }
    }

    fn try_unlock_selected(&mut self) -> bool {
        let Some(path) = self.settings.last_id.clone() else {
            return false;
        };
        let password = self
            .sign_dialog
            .as_ref()
            .map(|d| d.password.clone())
            .unwrap_or_default();
        let result = self.unlock_id(&path, &password);
        if let Some(d) = &mut self.sign_dialog {
            match &result {
                Ok(()) => {
                    d.error = None;
                    d.password.clear();
                }
                Err(e) => d.error = Some(e.clone()),
            }
        }
        result.is_ok()
    }

    fn sign_from_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &self.sign_dialog else {
            return;
        };
        let tab_id = dialog.tab_id;
        let placement = dialog.placement;
        let lock = dialog.certifying && dialog.lock;
        let Some(path) = self.settings.last_id.clone() else {
            if let Some(d) = &mut self.sign_dialog {
                d.error = Some("Choose a digital ID, or create a test ID.".into());
            }
            return;
        };
        if !self.unlocked.contains_key(&path) && !self.try_unlock_selected() {
            return;
        }
        if placement.is_some() && self.preset.needs_logo() && self.logo.is_none() {
            if let Some(d) = &mut self.sign_dialog {
                d.error = Some(format!(
                    "The \"{}\" style shows a logo. Choose an image or another style.",
                    self.preset.label()
                ));
            }
            return;
        }
        let Some(ti) = self.tab_index_by_id(tab_id) else {
            self.sign_dialog = None;
            return;
        };
        let doc_path = self.tabs[ti].doc.path.clone();
        let stem = doc_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save signed PDF")
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{}-signed.pdf", stem.trim_end_matches("-signed")));
        if let Some(dir) = doc_path.parent() {
            dialog = dialog.set_directory(dir);
        }
        let Some(out) = dialog.save_file() else {
            return;
        };
        self.sign_to(ctx, tab_id, out, placement, lock);
    }

    /// Sign the tab's document, save it to `out` and show the result in the same tab.
    pub(crate) fn sign_to(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        out: PathBuf,
        placement: Option<Placement>,
        lock: bool,
    ) {
        let Some(ti) = self.tab_index_by_id(tab_id) else {
            return;
        };
        let Some(id_path) = self.settings.last_id.clone() else {
            return;
        };
        let Some(identity) = self.unlocked.get(&id_path) else {
            return;
        };
        let (page, rect) = match placement {
            Some(p) => (
                p.page as u32,
                Some(SignatureRect {
                    x: p.rect[0],
                    y: p.rect[1],
                    width: p.rect[2] - p.rect[0],
                    height: p.rect[3] - p.rect[1],
                }),
            ),
            None => (0, None),
        };
        let s = &self.settings;
        let req = SignRequest {
            page,
            rect,
            reason: Some(s.reason.clone()),
            location: Some(s.location.clone()),
            contact_info: None,
            name: Some(s.name.clone()),
            email: Some(s.email.clone()),
            mobile: Some(s.mobile.clone()),
            preset: self.preset,
            logo: self.logo.as_ref().map(|l| l.image.clone()),
            certify: CertifyMode::Auto,
            docmdp_permission: if lock { 1 } else { 2 },
            local_time: s.local_time,
            field_name: None,
            signing_time: None,
        };
        let bytes = &self.tabs[ti].doc.bytes;
        let outcome = match guarded(|| sign_pdf(bytes, identity, &req)) {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => {
                if let Some(d) = &mut self.sign_dialog {
                    d.error = Some(e.to_string());
                } else {
                    self.show_error("Signing failed", e.to_string());
                }
                return;
            }
            Err(p) => return self.show_error("Signing failed", p),
        };
        if let Err(e) = write_atomic(&out, &outcome.pdf) {
            return self.show_error(
                "Could not save the signed PDF",
                format!("{}\n\n{e}", out.display()),
            );
        }
        let Ok(pdfium) = self.pdfium else { return };
        match Document::from_bytes(pdfium, out.clone(), outcome.pdf, None, false) {
            Ok(doc) => {
                let tab = &mut self.tabs[ti];
                tab.replace_document(doc);
                tab.nav = Some(Nav::Signatures);
                tab.selected_sig = Some(tab.doc.signature_count().saturating_sub(1));
                self.active = Some(ti);
                self.sign_dialog = None;
                let kind = if outcome.certified {
                    "Certified and signed"
                } else {
                    "Signed"
                };
                self.notify(ctx, format!("{kind}. Saved {}.", file_label(&out)));
            }
            Err(e) => self.show_error(e.title, e.message),
        }
    }
}

/// A label of fixed width followed by a text field.
fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(58.0, 24.0), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        theme::p().text,
    );
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(width),
    );
}

fn id_card(ui: &mut Ui, d: &IdEntry, selected: bool, unlocked: bool) -> bool {
    let pal = theme::p();
    let frame = egui::Frame::new()
        .fill(if selected {
            pal.accent_soft
        } else {
            pal.surface
        })
        .stroke(Stroke::new(
            if selected { 1.5 } else { 1.0 },
            if selected { pal.accent } else { pal.border },
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(9));
    let r = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(theme::icon(icons::ICON_BADGE, 22.0).color(if selected {
                pal.accent
            } else {
                pal.muted
            }));
            ui.vertical(|ui| {
                let name = d.cn.clone().unwrap_or_else(|| file_label(&d.path));
                ui.label(RichText::new(name).strong());
                let mut sub = Vec::new();
                if let Some(o) = &d.org {
                    sub.push(o.clone());
                }
                if let Some(e) = &d.expires {
                    sub.push(format!("Expires {}", &e[..e.len().min(10)]));
                }
                if d.cn.is_none() {
                    sub.push("Locked: enter the password".into());
                }
                ui.label(RichText::new(sub.join("  |  ")).small().color(pal.muted));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (i, c) = if unlocked {
                    (icons::ICON_CHECK_CIRCLE, pal.ok)
                } else {
                    (icons::ICON_LOCK, pal.muted)
                };
                ui.label(theme::icon(i, 16.0).color(c));
            });
        });
    });
    let resp = r
        .response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(d.path.display().to_string());
    resp.clicked()
}
