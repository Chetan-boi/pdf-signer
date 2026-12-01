//! Modal dialogs: errors, test digital IDs, properties, certificate details,
//! shortcuts and About, plus the verification report export.

use std::sync::mpsc::{channel, Receiver};

use egui::{vec2, Align, Align2, Color32, FontId, Id, Key, Layout, Modal, RichText, Sense, Ui};
use egui_material_icons::icons;
use signer_core::{KeyAlgorithm, KeygenOptions, SignatureStatus, VerificationReport};

use crate::app::{file_label, App};
use crate::document::guarded;
use crate::theme;

pub struct ErrorPopup {
    pub title: String,
    pub message: String,
}

pub struct KeygenForm {
    pub cn: String,
    pub org: String,
    pub email: String,
    pub country: String,
    pub algorithm: KeyAlgorithm,
    pub days: u32,
    pub password: String,
    pub confirm: String,
    pub(crate) working: Option<Receiver<Result<Vec<u8>, String>>>,
    pub error: Option<String>,
}

impl Default for KeygenForm {
    fn default() -> Self {
        Self {
            cn: String::new(),
            org: String::new(),
            email: String::new(),
            country: String::new(),
            algorithm: KeyAlgorithm::Rsa2048,
            days: 365 * 3,
            password: String::new(),
            confirm: String::new(),
            working: None,
            error: None,
        }
    }
}

/// Current time as ISO-8601 with milliseconds, in UTC or local time.
pub fn now_iso(local: bool) -> String {
    let now = chrono::Utc::now();
    if local {
        now.with_timezone(&chrono::Local)
            .format("%Y-%m-%dT%H:%M:%S%.3f%:z")
            .to_string()
    } else {
        now.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
    }
}

fn dialog_header(
    ui: &mut Ui,
    icon: egui_material_icons::MaterialIcon,
    color: Color32,
    title: &str,
) {
    ui.horizontal(|ui| {
        ui.label(theme::icon_filled(icon, 24.0).color(color));
        ui.label(RichText::new(title).size(18.0).strong());
    });
    ui.add_space(8.0);
}

fn kv(ui: &mut Ui, key: &str, value: &str) {
    ui.label(RichText::new(key).color(theme::p().muted));
    ui.add(egui::Label::new(value).wrap());
    ui.end_row();
}

fn close_row(ui: &mut Ui) -> bool {
    let mut close = false;
    ui.add_space(10.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui
            .add(egui::Button::new("Close").min_size(vec2(84.0, 28.0)))
            .clicked()
        {
            close = true;
        }
    });
    close
}

impl App {
    pub(crate) fn error_ui(&mut self, ctx: &egui::Context) {
        let Some(err) = &self.error else { return };
        let pal = theme::p();
        let mut close = false;
        let resp = Modal::new(Id::unique("error-modal")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 13.0, pal.bad);
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    FontId::proportional(17.0),
                    Color32::WHITE,
                );
                ui.label(RichText::new(&err.title).size(17.0).strong());
            });
            ui.add_space(8.0);
            ui.label(&err.message);
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new("OK").min_size(vec2(84.0, 28.0)))
                    .clicked()
                {
                    close = true;
                }
            });
        });
        if close || resp.should_close() || ctx.input(|i| i.key_pressed(Key::Enter)) {
            self.error = None;
        }
    }

    pub(crate) fn keygen_ui(&mut self, ctx: &egui::Context) {
        let mut finished = None;
        if let Some(form) = &mut self.keygen {
            if let Some(rx) = &form.working {
                match rx.try_recv() {
                    Ok(r) => finished = Some(r),
                    Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
                    Err(_) => finished = Some(Err("key generation stopped unexpectedly".into())),
                }
            }
        }
        match finished {
            Some(Ok(p12)) => return self.finish_keygen(ctx, p12),
            Some(Err(e)) => {
                if let Some(f) = &mut self.keygen {
                    f.working = None;
                    f.error = Some(e);
                }
            }
            None => {}
        }

        let pal = theme::p();
        let Some(form) = &mut self.keygen else { return };
        let busy = form.working.is_some();
        let mut cancel = false;
        let mut generate = false;
        let resp = Modal::new(Id::unique("keygen-modal")).show(ctx, |ui| {
            ui.set_width(460.0);
            dialog_header(ui, icons::ICON_BADGE, pal.accent, "Create a Test Digital ID");
            ui.label(
                RichText::new(
                    "Creates a self-signed digital ID and saves it as a password-protected .p12 file. Self-signed IDs are for \
                     testing: readers show the signer as unverified until the certificate is trusted manually.",
                )
                .small()
                .color(pal.muted),
            );
            ui.add_space(10.0);
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("keygen-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    let w = 290.0;
                    ui.label("Name *");
                    ui.add(egui::TextEdit::singleline(&mut form.cn).hint_text("Jane Doe").desired_width(w));
                    ui.end_row();
                    ui.label("Organization");
                    ui.add(egui::TextEdit::singleline(&mut form.org).hint_text("optional").desired_width(w));
                    ui.end_row();
                    ui.label("Email");
                    ui.add(egui::TextEdit::singleline(&mut form.email).hint_text("optional").desired_width(w));
                    ui.end_row();
                    ui.label("Country");
                    ui.add(egui::TextEdit::singleline(&mut form.country).hint_text("e.g. DE").char_limit(2).desired_width(60.0));
                    ui.end_row();
                    ui.label("Key type");
                    egui::ComboBox::from_id_salt("keygen-alg").selected_text(form.algorithm.label()).show_ui(ui, |ui| {
                        for a in KeyAlgorithm::ALL {
                            ui.selectable_value(&mut form.algorithm, a, a.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Valid for");
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut form.days).range(1..=3650).speed(5));
                        ui.label("days");
                    });
                    ui.end_row();
                    ui.label("Password *");
                    ui.add(egui::TextEdit::singleline(&mut form.password).password(true).desired_width(w));
                    ui.end_row();
                    ui.label("Confirm *");
                    ui.add(egui::TextEdit::singleline(&mut form.confirm).password(true).desired_width(w));
                    ui.end_row();
                });
            });
            if let Some(e) = &form.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(pal.bad));
            }
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::primary_button(ui, "Create and save...", None, !busy).clicked() {
                    generate = true;
                }
                if ui.add_enabled(!busy, egui::Button::new("Cancel").min_size(vec2(0.0, 30.0))).clicked() {
                    cancel = true;
                }
                if busy {
                    ui.spinner();
                    ui.label(RichText::new("Generating key...").color(pal.muted));
                }
            });
        });
        if cancel || (resp.should_close() && !busy) {
            self.keygen = None;
        } else if generate {
            self.start_keygen();
        }
    }

    fn start_keygen(&mut self) {
        let Some(form) = &mut self.keygen else { return };
        form.error = None;
        let error = if form.cn.trim().is_empty() {
            Some("Enter a name for the digital ID.")
        } else if form.password.is_empty() {
            Some("Choose a password to protect the .p12 file.")
        } else if form.password != form.confirm {
            Some("The passwords do not match.")
        } else if !form.country.trim().is_empty() && form.country.trim().len() != 2 {
            Some("Country must be a two-letter code such as DE or US.")
        } else {
            None
        };
        if let Some(e) = error {
            form.error = Some(e.into());
            return;
        }
        let opts = KeygenOptions {
            common_name: form.cn.trim().into(),
            organization: Some(form.org.clone()),
            organizational_unit: None,
            country: Some(form.country.trim().to_uppercase()),
            email: Some(form.email.trim().into()),
            valid_days: form.days.max(1),
            algorithm: form.algorithm,
        };
        let password = form.password.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = guarded(|| signer_core::generate_self_signed_p12(&opts, &password))
                .and_then(|r| r.map_err(|e| e.to_string()));
            let _ = tx.send(r);
        });
        form.working = Some(rx);
    }

    fn finish_keygen(&mut self, ctx: &egui::Context, p12: Vec<u8>) {
        let Some(form) = self.keygen.take() else {
            return;
        };
        let file_name = format!("{}.p12", sanitize_file_name(&form.cn));
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save digital ID")
            .add_filter("Digital ID (PKCS#12)", &["p12", "pfx"])
            .set_file_name(file_name)
            .save_file()
        else {
            self.keygen = Some(KeygenForm {
                working: None,
                ..form
            });
            return;
        };
        if let Err(e) = std::fs::write(&path, &p12) {
            self.keygen = Some(KeygenForm {
                working: None,
                ..form
            });
            return self.show_error(
                "Could not save the digital ID",
                format!("{}\n\n{e}", path.display()),
            );
        }
        self.add_digital_id(path.clone());
        match self.unlock_id(&path, &form.password) {
            Ok(()) => self.notify(
                ctx,
                format!(
                    "Created digital ID {} ({}).",
                    form.cn.trim(),
                    file_label(&path)
                ),
            ),
            Err(e) => self.show_error("Digital ID created but could not be opened", e),
        }
    }

    pub(crate) fn properties_ui(&mut self, ctx: &egui::Context) {
        if !self.properties {
            return;
        }
        let pal = theme::p();
        let Some(tab) = self.tab() else {
            self.properties = false;
            return;
        };
        let doc = &tab.doc;
        let mut close = false;
        let resp = Modal::new(Id::unique("props")).show(ctx, |ui| {
            ui.set_width(520.0);
            dialog_header(
                ui,
                icons::ICON_DESCRIPTION,
                pal.accent,
                "Document Properties",
            );
            egui::Grid::new("props-grid")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    kv(ui, "File", &doc.path.display().to_string());
                    let i = &doc.info;
                    let or = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
                    kv(ui, "Title", &or(&i.title));
                    kv(ui, "Author", &or(&i.author));
                    kv(ui, "Subject", &or(&i.subject));
                    kv(ui, "Keywords", &or(&i.keywords));
                    kv(ui, "Created", &or(&i.created).replace('T', " "));
                    kv(ui, "Modified", &or(&i.modified).replace('T', " "));
                    kv(ui, "Application", &or(&i.creator));
                    kv(ui, "PDF producer", &or(&i.producer));
                    kv(ui, "PDF version", &i.version);
                    kv(ui, "File size", &human_size(i.file_size));
                    kv(ui, "Pages", &doc.page_count().to_string());
                    let (w, h) = doc.display_size(tab.current_page);
                    kv(
                        ui,
                        "Page size",
                        &format!(
                            "{w:.0} x {h:.0} pt ({:.1} x {:.1} mm)",
                            w / 72.0 * 25.4,
                            h / 72.0 * 25.4
                        ),
                    );
                    kv(ui, "Signatures", &doc.signature_count().to_string());
                    let cert = doc.report.as_ref().ok().and_then(|r| r.docmdp_permission);
                    kv(
                        ui,
                        "Certification",
                        &cert.map_or("Not certified".to_string(), |p| {
                            format!("P={p}: {}", signer_core::verify::docmdp_label(p))
                        }),
                    );
                    kv(
                        ui,
                        "Can be signed",
                        &match &doc.signable {
                            Ok(()) if doc.is_locked() => "No (locked by certification)".to_string(),
                            Ok(()) => "Yes".to_string(),
                            Err(e) => format!("No: {e}"),
                        },
                    );
                });
            close = close_row(ui);
        });
        if close || resp.should_close() {
            self.properties = false;
        }
    }

    pub(crate) fn sig_properties_ui(&mut self, ctx: &egui::Context) {
        let Some(index) = self.sig_properties else {
            return;
        };
        let pal = theme::p();
        let Some(sig) = self
            .tab()
            .and_then(|t| t.doc.report.as_ref().ok())
            .and_then(|r| r.signatures.get(index))
            .cloned()
        else {
            self.sig_properties = None;
            return;
        };
        let mut close = false;
        let mut export = false;
        let resp = Modal::new(Id::unique("sig-props")).show(ctx, |ui| {
            ui.set_width(600.0);
            let (icon, color) = match sig.status {
                SignatureStatus::Valid => (icons::ICON_VERIFIED, pal.ok),
                SignatureStatus::Tampered => (icons::ICON_GPP_BAD, pal.bad),
                SignatureStatus::Invalid => (icons::ICON_WARNING, pal.warn),
            };
            dialog_header(
                ui,
                icon,
                color,
                &format!("Signature Properties: {}", sig.signer_cn),
            );
            ui.label(
                RichText::new(format!("Status: {}", sig.status.label()))
                    .color(color)
                    .strong(),
            );
            ui.add_space(6.0);
            egui::Grid::new("sig-grid")
                .num_columns(2)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    kv(ui, "Signed by", &sig.signer_cn);
                    if let Some(t) = &sig.signing_time {
                        kv(
                            ui,
                            "Signing time",
                            &t.replace('T', " ").replace('Z', " UTC"),
                        );
                    }
                    if let Some(r) = &sig.reason {
                        kv(ui, "Reason", r);
                    }
                    if let Some(l) = &sig.location {
                        kv(ui, "Location", l);
                    }
                    kv(
                        ui,
                        "Format",
                        &sig.sub_filter
                            .replace("Pades", "PAdES (ETSI.CAdES.detached)"),
                    );
                    kv(
                        ui,
                        "Type",
                        &match sig.certification {
                            Some(p) => format!("Certification, DocMDP P={p}"),
                            None => "Approval".into(),
                        },
                    );
                    kv(
                        ui,
                        "Covers",
                        if sig.covers_whole_document {
                            "The entire document"
                        } else {
                            "An earlier revision"
                        },
                    );
                    if let Some(c) = &sig.certificate {
                        kv(ui, "Subject", &c.subject);
                        kv(ui, "Issuer", &c.issuer);
                        kv(ui, "Valid from", &c.not_before);
                        kv(ui, "Valid until", &c.not_after);
                        kv(ui, "Serial number", &c.serial);
                        kv(ui, "Public key", &c.public_key);
                        kv(ui, "Signature", &c.signature_algorithm);
                        kv(ui, "SHA-256", &c.sha256_fingerprint);
                    }
                    kv(
                        ui,
                        "Trust",
                        if sig.trusted {
                            "Chains to a trusted certificate"
                        } else if sig.self_signed {
                            "Self-signed: identity not verified by a certificate authority"
                        } else {
                            "Not chained to a trusted certificate"
                        },
                    );
                });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if sig.certificate.is_some() && ui.button("Export certificate...").clicked() {
                    export = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new("Close").min_size(vec2(84.0, 28.0)))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });
        if export {
            if let Some(c) = &sig.certificate {
                let name = format!("{}.cer", sanitize_file_name(&sig.signer_cn));
                if let Some(out) = rfd::FileDialog::new()
                    .add_filter("Certificate", &["cer", "der"])
                    .set_file_name(name)
                    .save_file()
                {
                    if let Err(e) = std::fs::write(&out, &c.der) {
                        self.show_error("Could not export the certificate", e.to_string());
                    } else {
                        self.notify(ctx, format!("Exported certificate {}", file_label(&out)));
                    }
                }
            }
        }
        if close || resp.should_close() {
            self.sig_properties = None;
        }
    }

    pub(crate) fn about_ui(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let pal = theme::p();
        let mut close = false;
        let resp = Modal::new(Id::unique("about")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("PDF Signer").size(22.0).strong());
                ui.label(
                    RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                        .color(pal.muted),
                );
                ui.add_space(8.0);
                ui.label("A PDF reader with PAdES certificate signatures, written in Rust.");
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Released under the MIT License. Uses PDFium, egui, lopdf and underskrift.",
                    )
                    .small()
                    .color(pal.muted),
                );
                ui.hyperlink_to(
                    "github.com/Chetan-boi/pdf-signer",
                    "https://github.com/Chetan-boi/pdf-signer",
                );
            });
            close = close_row(ui);
        });
        if close || resp.should_close() {
            self.about = false;
        }
    }

    pub(crate) fn shortcuts_ui(&mut self, ctx: &egui::Context) {
        if !self.shortcuts {
            return;
        }
        let pal = theme::p();
        let mut close = false;
        let resp = Modal::new(Id::unique("shortcuts")).show(ctx, |ui| {
            ui.set_width(440.0);
            dialog_header(ui, icons::ICON_TUNE, pal.accent, "Keyboard Shortcuts");
            egui::Grid::new("sc-grid")
                .num_columns(2)
                .spacing([24.0, 6.0])
                .striped(true)
                .show(ui, |ui| {
                    for (label, sc) in crate::app::shortcut_list() {
                        ui.label(label);
                        ui.label(RichText::new(ctx.format_shortcut(&sc)).monospace());
                        ui.end_row();
                    }
                    for (label, keys) in [
                        ("Next / previous page", "PageDown / PageUp, Right / Left"),
                        ("First / last page", "Home / End"),
                        ("Zoom", "Ctrl/Cmd + scroll, pinch"),
                        ("Cancel placement or selection", "Esc"),
                    ] {
                        ui.label(label);
                        ui.label(RichText::new(keys).monospace());
                        ui.end_row();
                    }
                });
            close = close_row(ui);
        });
        if close || resp.should_close() {
            self.shortcuts = false;
        }
    }
}

pub fn human_size(n: usize) -> String {
    match n {
        0..=1023 => format!("{n} bytes"),
        1024..=1_048_575 => format!("{:.1} KB ({n} bytes)", n as f64 / 1024.0),
        _ => format!("{:.1} MB ({n} bytes)", n as f64 / 1_048_576.0),
    }
}

pub fn sanitize_file_name(s: &str) -> String {
    let cleaned: String = s
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim().replace(' ', "-");
    if cleaned.is_empty() {
        "certificate".into()
    } else {
        cleaned
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A self-contained HTML verification report.
pub fn report_html(file: &str, report: &VerificationReport) -> String {
    let mut rows = String::new();
    for (i, s) in report.signatures.iter().enumerate() {
        let color = match s.status {
            SignatureStatus::Valid => "#16804a",
            SignatureStatus::Tampered => "#c82828",
            SignatureStatus::Invalid => "#c46e00",
        };
        let cert = s.certificate.as_ref();
        let notes: String = s
            .notes
            .iter()
            .map(|n| format!("<li>{}</li>", esc(n)))
            .collect();
        rows.push_str(&format!(
            "<section><h2>Revision {} &middot; {}</h2>\
             <p class=status style=\"color:{color}\">{}</p>\
             <table>\
             <tr><th>Signing time</th><td>{}</td></tr>\
             <tr><th>Reason</th><td>{}</td></tr>\
             <tr><th>Location</th><td>{}</td></tr>\
             <tr><th>Type</th><td>{}</td></tr>\
             <tr><th>Subject</th><td>{}</td></tr>\
             <tr><th>Issuer</th><td>{}</td></tr>\
             <tr><th>Certificate SHA-256</th><td class=mono>{}</td></tr>\
             <tr><th>Covers whole document</th><td>{}</td></tr>\
             <tr><th>Pages changed after signing</th><td>{}</td></tr>\
             </table><ul>{notes}</ul></section>",
            i + 1,
            esc(&s.signer_cn),
            s.status.label(),
            esc(s.signing_time.as_deref().unwrap_or("-")),
            esc(s.reason.as_deref().unwrap_or("-")),
            esc(s.location.as_deref().unwrap_or("-")),
            s.certification.map_or("Approval".to_string(), |p| format!(
                "Certification (DocMDP P={p})"
            )),
            esc(cert.map_or("-", |c| c.subject.as_str())),
            esc(cert.map_or("-", |c| c.issuer.as_str())),
            esc(cert.map_or("-", |c| c.sha256_fingerprint.as_str())),
            if s.covers_whole_document { "Yes" } else { "No" },
            if s.changed_pages.is_empty() {
                "None".to_string()
            } else {
                s.changed_pages
                    .iter()
                    .map(|p| (p + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        ));
    }
    let overall = if report.all_valid() {
        "All signatures are valid."
    } else {
        "At least one signature has problems."
    };
    format!(
        "<!doctype html><html><head><meta charset=utf-8><title>Verification report: {f}</title><style>\
         body{{font-family:-apple-system,Segoe UI,Helvetica,Arial,sans-serif;max-width:860px;margin:40px auto;color:#1d2129;padding:0 20px}}\
         h1{{font-size:22px}} h2{{font-size:16px;margin:0 0 6px}} section{{border:1px solid #dee1e7;border-radius:10px;padding:16px 18px;margin:16px 0}}\
         table{{border-collapse:collapse;width:100%}} th{{text-align:left;color:#6b7280;font-weight:500;width:220px;padding:4px 0;vertical-align:top}}\
         td{{padding:4px 0}} .mono{{font-family:ui-monospace,Menlo,monospace;font-size:12px;word-break:break-all}} .status{{font-weight:600;margin:0 0 8px}}\
         ul{{color:#374151;font-size:14px}} footer{{color:#6b7280;font-size:12px;margin-top:24px}}</style></head><body>\
         <h1>Signature verification report</h1><p><b>{f}</b><br>{overall}{cert}</p>{rows}\
         <footer>Generated by PDF Signer {v} on {now}.</footer></body></html>",
        f = esc(file),
        cert = report
            .docmdp_permission
            .map(|p| format!("<br>Certified document: DocMDP P={p} ({}).", signer_core::verify::docmdp_label(p)))
            .unwrap_or_default(),
        v = env!("CARGO_PKG_VERSION"),
        now = now_iso(false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(sanitize_file_name("Jane Doe"), "Jane-Doe");
        assert_eq!(sanitize_file_name("a/b:c"), "a_b_c");
        assert_eq!(sanitize_file_name("  "), "certificate");
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(10), "10 bytes");
        assert!(human_size(2048).starts_with("2.0 KB"));
    }

    #[test]
    fn report_escapes_html() {
        let html = report_html("<x>.pdf", &VerificationReport::default());
        assert!(html.contains("&lt;x&gt;.pdf"));
    }
}
