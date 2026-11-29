//! Application state and UI.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use egui::{
    vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Layout, Modal, Pos2,
    Rect, RichText, Sense, Stroke, StrokeKind, Ui,
};
use pdfium_render::prelude::Pdfium;
use signer_core::{
    appearance, sign_pdf, CertifyMode, KeyAlgorithm, KeygenOptions, SignRequest, SignatureInfo,
    SignatureRect, SignatureStatus, SignerError, SigningIdentity,
};
use signer_core::{AppearancePreset, LogoImage};

use crate::branding::{self, BrandLogo};
use crate::document::{guarded, Document};
use crate::pdfium_loader;
use crate::theme;

/// Scripted scenarios used to capture the README screenshots (`--features screenshots`).
#[cfg(feature = "screenshots")]
#[path = "scenario.rs"]
mod scenario;

const ZOOM_STEPS: [f32; 13] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0, 3.0, 4.0,
];
const PAGE_GAP: f32 = 18.0;
const PAGE_MARGIN: f32 = 24.0;
/// Pages rasterised per frame at most, so scrolling stays responsive.
const RENDER_BUDGET: usize = 2;
const MIN_BOX: (f64, f64) = (40.0, 18.0);

/// A visible signature box chosen by the user.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    page: usize,
    /// `[llx, lly, urx, ury]` in PDF user space.
    rect: [f64; 4],
}

/// An in-progress rectangle drag, in display points relative to the page's top-left.
#[derive(Clone, Copy)]
struct Drag {
    page: usize,
    start: (f64, f64),
    current: (f64, f64),
}

/// The logo chosen for the logo presets.
struct LoadedLogo {
    label: String,
    path: PathBuf,
    image: LogoImage,
    texture: Option<egui::TextureHandle>,
}

/// Preferences remembered between launches (never the certificate password).
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Settings {
    name: String,
    email: String,
    mobile: String,
    reason: String,
    location: String,
    preset: String,
    logo_path: Option<PathBuf>,
    p12_path: Option<PathBuf>,
}

struct ErrorPopup {
    title: String,
    message: String,
}

struct KeygenForm {
    cn: String,
    org: String,
    email: String,
    country: String,
    algorithm: KeyAlgorithm,
    days: u32,
    password: String,
    confirm: String,
    working: Option<Receiver<Result<Vec<u8>, String>>>,
    error: Option<String>,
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

pub struct SignerApp {
    #[cfg(feature = "screenshots")]
    pub(crate) scenario: Option<scenario::Scenario>,
    pdfium: Result<&'static Pdfium, String>,
    doc: Option<Document>,
    zoom: f32,
    fit_width: bool,
    scroll_to: Option<f32>,
    last_title: String,

    // Signing form
    p12_path: Option<PathBuf>,
    p12_bytes: Option<Vec<u8>>,
    password: String,
    identity: Option<SigningIdentity>,
    reason: String,
    location: String,
    name: String,
    email: String,
    mobile: String,
    preset: AppearancePreset,
    branding: Vec<BrandLogo>,
    logo: Option<LoadedLogo>,
    invisible: bool,
    placement: Option<Placement>,
    drag: Option<Drag>,
    placing_hint: bool,

    selected_sig: Option<usize>,
    /// One-shot scroll offset for the sidebar (used by scripted scenarios).
    sidebar_scroll: Option<f32>,
    keygen: Option<KeygenForm>,
    error: Option<ErrorPopup>,
    status: String,
}

impl SignerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        let pdfium = guarded(pdfium_loader::bind).and_then(|r| r);
        let mut app = Self {
            #[cfg(feature = "screenshots")]
            scenario: scenario::Scenario::from_env(),
            error: pdfium.as_ref().err().map(|_| ErrorPopup {
                title: "PDFium library not found".into(),
                message: format!(
                    "PDF Signer needs the PDFium library ({}) to display documents. Place it next to the \
                     application, set the PDFIUM_DYNAMIC_LIB_PATH environment variable, or click \
                     \"Locate PDFium...\" to choose the file.",
                    pdfium_loader::library_file_name()
                ),
            }),
            pdfium,
            doc: None,
            zoom: 1.0,
            fit_width: true,
            scroll_to: None,
            last_title: String::new(),
            p12_path: None,
            p12_bytes: None,
            password: String::new(),
            identity: None,
            reason: String::new(),
            location: String::new(),
            name: String::new(),
            email: String::new(),
            mobile: String::new(),
            preset: AppearancePreset::Classic,
            branding: branding::discover(),
            logo: None,
            invisible: false,
            placement: None,
            drag: None,
            placing_hint: false,
            selected_sig: None,
            sidebar_scroll: None,
            keygen: None,
            status: "Open a PDF to begin.".into(),
        };
        #[cfg(feature = "screenshots")]
        let restore = app.scenario.is_none();
        #[cfg(not(feature = "screenshots"))]
        let restore = true;
        let settings: Option<Settings> = if restore {
            cc.storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
        } else {
            None
        };
        app.apply_settings(settings.unwrap_or_default());
        if let Some(p) = initial {
            app.open_path(p);
        }
        app
    }

    fn apply_settings(&mut self, s: Settings) {
        self.name = s.name;
        self.email = s.email;
        self.mobile = s.mobile;
        self.reason = s.reason;
        self.location = s.location;
        self.preset = s.preset.parse().unwrap_or_default();
        // The last logo if it still exists, otherwise the first branding logo.
        let logo = s
            .logo_path
            .filter(|p| p.is_file())
            .or_else(|| self.branding.first().map(|b| b.path.clone()));
        if let Some(p) = logo {
            self.set_logo(p, false);
        }
        if let Some(p) = s.p12_path.filter(|p| p.is_file()) {
            if let Ok(bytes) = std::fs::read(&p) {
                self.p12_path = Some(p);
                self.p12_bytes = Some(bytes);
            }
        }
    }

    fn settings(&self) -> Settings {
        Settings {
            name: self.name.clone(),
            email: self.email.clone(),
            mobile: self.mobile.clone(),
            reason: self.reason.clone(),
            location: self.location.clone(),
            preset: self.preset.id().into(),
            logo_path: self.logo.as_ref().map(|l| l.path.clone()),
            p12_path: self.p12_path.clone(),
        }
    }

    /// Load a logo image. Errors are shown in a dialog when `report` is set.
    pub(crate) fn set_logo(&mut self, path: PathBuf, report: bool) -> bool {
        match guarded(|| LogoImage::from_file(&path)) {
            Ok(Ok(image)) => {
                let label = self
                    .branding
                    .iter()
                    .find(|b| b.path == path)
                    .map(|b| b.name.clone())
                    .unwrap_or_else(|| branding::display_name(&path));
                self.logo = Some(LoadedLogo {
                    label,
                    path,
                    image,
                    texture: None,
                });
                true
            }
            Ok(Err(e)) => {
                if report {
                    self.show_error("Cannot use this image", e.to_string());
                }
                false
            }
            Err(p) => {
                if report {
                    self.show_error("Cannot use this image", p);
                }
                false
            }
        }
    }

    fn choose_logo_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Choose a logo")
            .add_filter("Images", &["png", "jpg", "jpeg", "tif", "tiff"])
            .pick_file();
        if let Some(p) = picked {
            if self.set_logo(p, true) && !self.preset.needs_logo() {
                self.preset = AppearancePreset::LogoSide;
            }
        }
    }

    /// Texture of the current logo for on-screen previews (created on first use).
    fn logo_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        let logo = self.logo.as_mut()?;
        if logo.texture.is_none() {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [logo.image.width as usize, logo.image.height as usize],
                &logo.image.rgba(),
            );
            logo.texture = Some(ctx.load_texture("logo", img, egui::TextureOptions::LINEAR));
        }
        logo.texture.as_ref().map(|t| t.id())
    }

    fn appearance_text(&self, date_iso: String) -> appearance::AppearanceText {
        appearance::AppearanceText {
            signer_cn: self
                .identity
                .as_ref()
                .map(|i| i.common_name.clone())
                .unwrap_or_else(|| "Your Name".into()),
            date_iso,
            name: Some(self.name.clone()),
            email: Some(self.email.clone()),
            mobile: Some(self.mobile.clone()),
            reason: Some(self.reason.clone()),
            location: Some(self.location.clone()),
        }
    }

    // ---------------------------------------------------------------- actions

    pub(crate) fn show_error(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.error = Some(ErrorPopup {
            title: title.into(),
            message: message.into(),
        });
    }

    fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new()
            .set_title("Open PDF")
            .add_filter("PDF", &["pdf"])
            .pick_file()
        {
            self.open_path(p);
        }
    }

    pub(crate) fn open_path(&mut self, path: PathBuf) {
        let Ok(pdfium) = self.pdfium else {
            self.show_error(
                "PDFium library not found",
                "Load the PDFium library before opening documents.",
            );
            return;
        };
        match Document::open(pdfium, path) {
            Ok(doc) => self.install_document(doc, None),
            Err(e) => self.show_error(e.title, e.message),
        }
    }

    fn install_document(&mut self, doc: Document, message: Option<String>) {
        self.status = message.unwrap_or_else(|| match &doc.report {
            Ok(r) if r.signatures.is_empty() => format!(
                "Opened {} ({} pages, unsigned).",
                doc.file_name(),
                doc.page_count()
            ),
            Ok(r) => format!(
                "Opened {} ({} pages, {} signature(s)).",
                doc.file_name(),
                doc.page_count(),
                r.signatures.len()
            ),
            Err(_) => format!("Opened {}.", doc.file_name()),
        });
        if let Err(reason) = &doc.signable {
            self.error = Some(ErrorPopup {
                title: "This PDF cannot be signed".into(),
                message: reason.clone(),
            });
        }
        self.doc = Some(doc);
        self.placement = None;
        self.drag = None;
        self.selected_sig = None;
        self.fit_width = true;
        self.scroll_to = Some(0.0);
    }

    fn locate_pdfium(&mut self) {
        let lib = pdfium_loader::library_file_name();
        if let Some(p) = rfd::FileDialog::new()
            .set_title(format!("Locate {lib}"))
            .pick_file()
        {
            match guarded(|| pdfium_loader::bind_path(&p)).and_then(|r| r) {
                Ok(pdfium) => {
                    self.pdfium = Ok(pdfium);
                    self.error = None;
                    self.status = format!("Loaded PDFium from {}.", p.display());
                }
                Err(e) => self.show_error("Could not load PDFium", e),
            }
        }
    }

    fn load_p12_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Choose signing certificate")
            .add_filter("PKCS#12 certificate", &["p12", "pfx"])
            .pick_file();
        if let Some(p) = picked {
            match std::fs::read(&p) {
                Ok(bytes) => {
                    self.p12_path = Some(p);
                    self.p12_bytes = Some(bytes);
                    self.identity = None;
                    if !self.password.is_empty() {
                        self.unlock(false);
                    }
                }
                Err(e) => {
                    self.show_error("Cannot read certificate", format!("{}\n\n{e}", p.display()))
                }
            }
        }
    }

    /// Try to open the PKCS#12 with the entered password. Returns success.
    pub(crate) fn unlock(&mut self, report_errors: bool) -> bool {
        let Some(bytes) = &self.p12_bytes else {
            if report_errors {
                self.show_error(
                    "No certificate",
                    "Load a .p12 or .pfx file first, or generate a test certificate.",
                );
            }
            return false;
        };
        let result = guarded(|| SigningIdentity::from_p12_bytes(bytes, &self.password));
        match result {
            Ok(Ok(id)) => {
                self.status = format!("Certificate unlocked: {}.", id.common_name);
                self.identity = Some(id);
                true
            }
            Ok(Err(SignerError::BadPassword)) => {
                self.identity = None;
                self.status = "Certificate locked: incorrect password.".into();
                if report_errors {
                    self.show_error(
                        "Incorrect password",
                        "The password does not open this certificate file. Check the password and try again.",
                    );
                }
                false
            }
            Ok(Err(e)) => {
                self.identity = None;
                if report_errors {
                    self.show_error("Certificate problem", e.to_string());
                }
                false
            }
            Err(p) => {
                self.identity = None;
                if report_errors {
                    self.show_error("Certificate problem", p);
                }
                false
            }
        }
    }

    fn sign_and_save(&mut self) {
        if self.identity.is_none() && !self.unlock(true) {
            return;
        }
        let Some(doc) = &self.doc else { return };
        if let Err(reason) = &doc.signable {
            let reason = reason.clone();
            self.show_error("This PDF cannot be signed", reason);
            return;
        }
        let (page, rect) = match (self.invisible, self.placement) {
            (true, _) => (0, None),
            (false, Some(p)) => (
                p.page,
                Some(SignatureRect {
                    x: p.rect[0],
                    y: p.rect[1],
                    width: p.rect[2] - p.rect[0],
                    height: p.rect[3] - p.rect[1],
                }),
            ),
            (false, None) => {
                self.placing_hint = true;
                self.show_error(
                    "Place the signature",
                    "Drag a rectangle on a page to choose where the signature appears, or tick \"Invisible signature\".",
                );
                return;
            }
        };
        let stem = doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let dir = doc.path.parent().map(Path::to_path_buf);
        let mut dialog = rfd::FileDialog::new()
            .set_title("Save signed PDF")
            .add_filter("PDF", &["pdf"])
            .set_file_name(format!("{}-signed.pdf", stem.trim_end_matches("-signed")));
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        let Some(out_path) = dialog.save_file() else {
            return;
        };
        self.sign_to(out_path, page, rect);
    }

    /// Sign the open document, write it to `out_path` and reload it in the viewer.
    pub(crate) fn sign_to(&mut self, out_path: PathBuf, page: usize, rect: Option<SignatureRect>) {
        let Some(doc) = &self.doc else { return };
        let req = SignRequest {
            page: page as u32,
            rect,
            reason: Some(self.reason.clone()),
            location: Some(self.location.clone()),
            contact_info: None,
            name: Some(self.name.clone()),
            email: Some(self.email.clone()),
            mobile: Some(self.mobile.clone()),
            preset: self.preset,
            logo: self.logo.as_ref().map(|l| l.image.clone()),
            certify: CertifyMode::Auto,
            field_name: None,
            signing_time: None,
        };
        if rect.is_some() && self.preset.needs_logo() && self.logo.is_none() {
            return self.show_error(
                "Choose a logo",
                format!(
                    "The \"{}\" style shows a logo. Choose an image under Appearance, or pick another style.",
                    self.preset.label()
                ),
            );
        }
        let identity = self.identity.as_ref().expect("unlocked above");
        let bytes = &doc.bytes;
        let outcome = match guarded(|| sign_pdf(bytes, identity, &req)) {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return self.show_error("Signing failed", e.to_string()),
            Err(p) => return self.show_error("Signing failed", p),
        };
        if let Err(e) = write_atomic(&out_path, &outcome.pdf) {
            return self.show_error(
                "Could not save the signed PDF",
                format!("{}\n\n{e}", out_path.display()),
            );
        }
        let kind = if outcome.certified {
            "Certified (DocMDP P=2)"
        } else {
            "Approval signature added"
        };
        let pdfium = *self
            .pdfium
            .as_ref()
            .expect("a document is open, so PDFium is loaded");
        match Document::from_bytes(pdfium, out_path.clone(), outcome.pdf) {
            Ok(new_doc) => {
                let msg = format!(
                    "{kind}: saved {}.",
                    out_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                );
                self.install_document(new_doc, Some(msg));
                self.selected_sig = self
                    .doc
                    .as_ref()
                    .map(|d| d.signature_count().saturating_sub(1));
            }
            Err(e) => self.show_error(e.title, e.message),
        }
    }

    fn start_keygen(&mut self) {
        let Some(form) = &mut self.keygen else { return };
        form.error = None;
        if form.cn.trim().is_empty() {
            form.error = Some("Enter a name (common name) for the certificate.".into());
            return;
        }
        if form.password.is_empty() {
            form.error = Some("Choose a password to protect the .p12 file.".into());
            return;
        }
        if form.password != form.confirm {
            form.error = Some("The passwords do not match.".into());
            return;
        }
        if !form.country.trim().is_empty() && form.country.trim().len() != 2 {
            form.error = Some("Country must be a two-letter code such as DE or US.".into());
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

    fn finish_keygen(&mut self, p12: Vec<u8>) {
        let Some(form) = self.keygen.take() else {
            return;
        };
        let file_name = format!("{}.p12", sanitize_file_name(&form.cn));
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save test certificate")
            .add_filter("PKCS#12 certificate", &["p12", "pfx"])
            .set_file_name(file_name)
            .save_file()
        else {
            // Keep the form so the user can save again.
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
                "Could not save certificate",
                format!("{}\n\n{e}", path.display()),
            );
        }
        self.p12_path = Some(path.clone());
        self.p12_bytes = Some(p12);
        self.password = form.password;
        if self.unlock(true) {
            self.status = format!(
                "Generated and loaded test certificate {}.",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
        }
    }

    // ---------------------------------------------------------------- UI

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (open, zin, zout, fit, dropped) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && i.key_pressed(Key::O),
                cmd && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)),
                cmd && i.key_pressed(Key::Minus),
                cmd && i.key_pressed(Key::Num0),
                i.raw
                    .dropped_files
                    .first()
                    .map(|f| f.path().to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty()),
            )
        });
        if open {
            self.open_dialog();
        }
        if zin {
            self.step_zoom(1);
        }
        if zout {
            self.step_zoom(-1);
        }
        if fit {
            self.fit_width = true;
        }
        if let Some(p) = dropped {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                self.open_path(p);
            } else if p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("p12") || e.eq_ignore_ascii_case("pfx"))
            {
                if let Ok(b) = std::fs::read(&p) {
                    self.p12_path = Some(p);
                    self.p12_bytes = Some(b);
                    self.identity = None;
                }
            }
        }
    }

    fn step_zoom(&mut self, dir: i32) {
        self.fit_width = false;
        let cur = self.zoom;
        self.zoom = if dir > 0 {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|z| *z > cur + 0.001)
                .unwrap_or(*ZOOM_STEPS.last().unwrap())
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|z| *z < cur - 0.001)
                .unwrap_or(ZOOM_STEPS[0])
        };
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui
                .button(RichText::new("Open PDF...").strong())
                .on_hover_text("Ctrl/Cmd + O")
                .clicked()
            {
                self.open_dialog();
            }
            if self.pdfium.is_err() && ui.button("Locate PDFium...").clicked() {
                self.locate_pdfium();
            }
            if let Some(doc) = &self.doc {
                ui.separator();
                ui.label(RichText::new(doc.file_name()).strong());
                ui.label(
                    RichText::new(format!("{} page(s)", doc.page_count())).color(theme::MUTED),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.doc.is_none() {
                    return;
                }
                if ui.selectable_label(self.fit_width, "Fit width").clicked() {
                    self.fit_width = true;
                }
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    self.step_zoom(1);
                }
                ui.label(RichText::new(format!("{:>3.0}%", self.zoom * 100.0)).monospace());
                if ui.button("-").on_hover_text("Zoom out").clicked() {
                    self.step_zoom(-1);
                }
            });
        });
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = self.sidebar_scroll.take() {
            area = area.vertical_scroll_offset(y);
        }
        area.show(ui, |ui| {
            ui.add_space(6.0);
            self.signatures_section(ui);
            ui.add_space(14.0);
            self.sign_section(ui);
            ui.add_space(10.0);
        });
    }

    fn signatures_section(&mut self, ui: &mut Ui) {
        theme::section_header(ui, "Signatures");
        let Some(doc) = &self.doc else {
            ui.label(RichText::new("No document open.").color(theme::MUTED));
            return;
        };
        let mut jump_to: Option<(usize, usize)> = None;
        match &doc.report {
            Err(e) => {
                theme::banner(ui, theme::WARN, "Signatures could not be verified", e);
            }
            Ok(r) if r.signatures.is_empty() => {
                theme::banner(
                    ui,
                    theme::MUTED,
                    "Unsigned document",
                    "This PDF has no digital signatures yet.",
                );
            }
            Ok(r) => {
                let bad = r
                    .signatures
                    .iter()
                    .filter(|s| s.status != SignatureStatus::Valid)
                    .count();
                if bad == 0 {
                    let detail = match r.docmdp_permission {
                        Some(p) => format!(
                            "Certified, DocMDP P={p}: {}.",
                            signer_core::verify::docmdp_label(p)
                        ),
                        None => "No changes since signing that invalidate a signature.".into(),
                    };
                    theme::banner(
                        ui,
                        theme::OK,
                        &format!("All {} signature(s) valid", r.signatures.len()),
                        &detail,
                    );
                } else {
                    theme::banner(
                        ui,
                        theme::BAD,
                        &format!("{bad} of {} signature(s) not valid", r.signatures.len()),
                        "The document was modified after signing or a signature is damaged.",
                    );
                }
                ui.add_space(6.0);
                for (i, s) in r.signatures.iter().enumerate() {
                    let selected = self.selected_sig == Some(i);
                    if signature_card(ui, i, s, selected) {
                        self.selected_sig = if selected { None } else { Some(i) };
                        if let Some(p) = s.page {
                            if s.rect.is_some() {
                                jump_to = Some((i, p as usize));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, page)) = jump_to {
            self.scroll_to = Some(self.page_offset(page));
        }
        ui.add_space(6.0);
        let can_add = doc.signable.is_ok() && !doc.is_locked();
        let resp = ui.add_enabled(
            can_add,
            egui::Button::new("Add new signature").min_size(vec2(ui.available_width(), 28.0)),
        );
        if resp.clicked() {
            self.placing_hint = true;
            self.invisible = false;
            self.status = "Drag a rectangle on any page to place the new signature.".into();
        }
        if doc.is_locked() {
            ui.label(
                RichText::new(
                    "Certified with \"no changes allowed\": no further signatures can be added.",
                )
                .color(theme::BAD)
                .small(),
            );
        }
    }

    fn sign_section(&mut self, ui: &mut Ui) {
        theme::section_header(ui, "Sign Document");
        let has_doc = self.doc.is_some();

        // Certificate
        ui.label(
            RichText::new("Signing certificate")
                .color(theme::MUTED)
                .small(),
        );
        ui.horizontal(|ui| {
            if ui.button("Load .p12 / .pfx...").clicked() {
                self.load_p12_dialog();
            }
            if ui.button("Generate Test Cert...").clicked() {
                self.keygen = Some(KeygenForm::default());
            }
        });
        if let Some(p) = &self.p12_path {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            ui.label(RichText::new(name).monospace().small())
                .on_hover_text(p.display().to_string());
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Password").color(theme::MUTED).small());
        let mut unlock_now = false;
        ui.horizontal(|ui| {
            let w = ui.available_width() - 72.0;
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .desired_width(w)
                    .hint_text("Certificate password"),
            );
            if resp.changed() {
                self.identity = None;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                unlock_now = true;
            }
            if ui
                .add_enabled(self.p12_bytes.is_some(), egui::Button::new("Unlock"))
                .clicked()
            {
                unlock_now = true;
            }
        });
        if unlock_now {
            self.unlock(true);
        }
        match &self.identity {
            Some(id) => {
                let mut text = format!("Signer: {}", id.common_name);
                if let Some(o) = &id.organization {
                    text.push_str(&format!(", {o}"));
                }
                ui.label(RichText::new(text).color(theme::OK).strong());
                ui.label(
                    RichText::new(format!("Certificate valid until {}", id.not_after))
                        .color(theme::MUTED)
                        .small(),
                );
            }
            None if self.p12_bytes.is_some() => {
                ui.label(
                    RichText::new("Enter the password and press Unlock.")
                        .color(theme::MUTED)
                        .small(),
                );
            }
            None => {}
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new("Shown in the signature box. Leave a field empty to omit it.")
                .color(theme::MUTED)
                .small(),
        );
        ui.add_space(2.0);
        for (label, value, hint) in [
            ("Name", &mut self.name, "defaults to the certificate name"),
            ("Email", &mut self.email, "e.g. jane.doe@example.com"),
            ("Mobile", &mut self.mobile, "e.g. +49 30 1234 5678"),
            ("Reason", &mut self.reason, "e.g. I approve this document"),
            ("Location", &mut self.location, "e.g. Berlin, Germany"),
        ] {
            ui.label(RichText::new(label).color(theme::MUTED).small());
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(2.0);
        }

        ui.add_space(8.0);
        self.appearance_picker(ui);

        ui.add_space(8.0);
        ui.label(RichText::new("Placement").color(theme::MUTED).small());
        ui.checkbox(
            &mut self.invisible,
            "Invisible signature (no box on the page)",
        );
        if !self.invisible {
            match self.placement {
                Some(p) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Page {}  x {:.1}  y {:.1}  {:.0} x {:.0} pt",
                                p.page + 1,
                                p.rect[0],
                                p.rect[1],
                                p.rect[2] - p.rect[0],
                                p.rect[3] - p.rect[1]
                            ))
                            .monospace()
                            .small(),
                        );
                        if ui.small_button("Clear").clicked() {
                            self.placement = None;
                        }
                    });
                }
                None => {
                    ui.label(
                        RichText::new("Drag a rectangle on any page to place the signature.")
                            .color(theme::ACCENT)
                            .small(),
                    );
                }
            }
        }

        // Signature type
        if let Some(doc) = &self.doc {
            ui.add_space(6.0);
            let (text, color) = match &doc.report {
                _ if doc.is_locked() => ("The document is locked by its certification; signing is disabled.".to_string(), theme::BAD),
                Ok(r) if r.signatures.is_empty() => (
                    "First signature: this will certify the document with DocMDP P=2. Afterwards only form filling and further signatures are allowed.".to_string(),
                    theme::MUTED,
                ),
                Ok(_) => ("The document is already signed: an approval signature will be appended as a new revision.".to_string(), theme::MUTED),
                Err(_) => ("A new signature will be appended as an incremental update.".to_string(), theme::MUTED),
            };
            ui.label(RichText::new(text).color(color).small());
        }

        ui.add_space(10.0);
        let ready = has_doc
            && self.p12_bytes.is_some()
            && (self.invisible || self.placement.is_some())
            && self
                .doc
                .as_ref()
                .is_some_and(|d| d.signable.is_ok() && !d.is_locked());
        let button = egui::Button::new(
            RichText::new("Sign & Save PDF")
                .strong()
                .color(Color32::WHITE)
                .size(15.0),
        )
        .fill(if ready {
            theme::ACCENT
        } else {
            theme::ACCENT.gamma_multiply(0.45)
        })
        .min_size(vec2(ui.available_width(), 36.0));
        let resp = ui.add_enabled(has_doc, button);
        if resp.clicked() {
            if self.p12_bytes.is_none() {
                self.show_error(
                    "No certificate",
                    "Load a .p12 or .pfx file first, or use \"Generate Test Cert\" to create one.",
                );
            } else {
                self.sign_and_save();
            }
        }
        if !has_doc {
            ui.label(
                RichText::new("Open a PDF to sign it.")
                    .color(theme::MUTED)
                    .small(),
            );
        }
    }

    fn appearance_picker(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Appearance").color(theme::MUTED).small());
        let ctx = ui.ctx().clone();
        let logo_tex = self.logo_texture(&ctx);
        let logo_aspect = self.logo.as_ref().map(|l| l.image.aspect());
        let sample = appearance::AppearanceText {
            signer_cn: "Your Name".into(),
            date_iso: "2026-01-01T12:00:00.000Z".into(),
            reason: Some("Approved".into()),
            ..Default::default()
        };
        let cols = 3;
        let gap = 6.0;
        let tile_w = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let tile_h = (tile_w * 0.62).round();
        let mut clicked = None;
        for row in AppearancePreset::ALL.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &preset in row {
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(tile_w, tile_h + 16.0), Sense::click());
                    let selected = self.preset == preset;
                    let tile = Rect::from_min_size(rect.min, vec2(tile_w, tile_h));
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(
                        tile,
                        CornerRadius::same(5),
                        theme::CANVAS.gamma_multiply(0.6),
                    );
                    // Draw a 150 x 60 pt box scaled into the tile.
                    let (bw, bh) = (150.0f64, 60.0f64);
                    let scale = ((tile_w - 10.0) / bw as f32).min((tile_h - 10.0) / bh as f32);
                    let inner = Rect::from_center_size(
                        tile.center(),
                        vec2(bw as f32 * scale, bh as f32 * scale),
                    );
                    let aspect = if preset.needs_logo() {
                        logo_aspect.or(Some(2.4))
                    } else {
                        None
                    };
                    let shapes = appearance::compose(bw, bh, &sample, preset, aspect);
                    paint_shapes(&painter, inner, bh, scale, &shapes, logo_tex);
                    let stroke = if selected {
                        Stroke::new(2.0, theme::ACCENT)
                    } else if resp.hovered() {
                        Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.5))
                    } else {
                        Stroke::new(1.0, theme::BORDER)
                    };
                    painter.rect_stroke(tile, CornerRadius::same(5), stroke, StrokeKind::Inside);
                    painter.text(
                        Pos2::new(tile.center().x, tile.max.y + 9.0),
                        Align2::CENTER_CENTER,
                        preset.label(),
                        FontId::proportional(11.0),
                        if selected {
                            theme::ACCENT
                        } else {
                            theme::MUTED
                        },
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        clicked = Some(preset);
                    }
                }
            });
            ui.add_space(4.0);
        }
        if let Some(p) = clicked {
            self.preset = p;
        }

        // Logo selection
        let mut choose = false;
        let mut pick: Option<PathBuf> = None;
        let mut clear = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Logo").small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Choose image...").clicked() {
                    choose = true;
                }
                let current = self
                    .logo
                    .as_ref()
                    .map(|l| l.label.clone())
                    .unwrap_or_else(|| "None".into());
                egui::ComboBox::from_id_salt("logo-choice")
                    .selected_text(current)
                    .width((ui.available_width() - 4.0).max(60.0))
                    .show_ui(ui, |ui| {
                        for b in &self.branding {
                            let sel = self.logo.as_ref().is_some_and(|l| l.path == b.path);
                            if ui.selectable_label(sel, &b.name).clicked() {
                                pick = Some(b.path.clone());
                            }
                        }
                        if let Some(l) = self
                            .logo
                            .as_ref()
                            .filter(|l| !self.branding.iter().any(|b| b.path == l.path))
                        {
                            let _ = ui.selectable_label(true, &l.label);
                        }
                        if self.branding.is_empty() && self.logo.is_none() {
                            ui.label(
                                RichText::new("No logos in the branding folder")
                                    .color(theme::MUTED)
                                    .small(),
                            );
                        }
                        if ui.selectable_label(self.logo.is_none(), "None").clicked() {
                            clear = true;
                        }
                    });
            });
        });
        if clear {
            self.logo = None;
        }
        if let Some(p) = pick {
            self.set_logo(p, true);
        }
        if choose {
            self.choose_logo_dialog();
        }
        if self.preset.needs_logo() && self.logo.is_none() {
            ui.label(
                RichText::new("This style needs a logo: choose an image.")
                    .color(theme::WARN)
                    .small(),
            );
        }
    }

    /// Vertical offset of a page's top edge in the scrolled content.
    fn page_offset(&self, page: usize) -> f32 {
        let Some(doc) = &self.doc else { return 0.0 };
        let mut y = PAGE_MARGIN;
        for i in 0..page.min(doc.page_count()) {
            y += doc.display_size(i).1 * self.zoom + PAGE_GAP;
        }
        (y - PAGE_MARGIN).max(0.0)
    }

    fn viewer(&mut self, ui: &mut Ui) {
        if let Err(e) = &self.pdfium {
            let e = e.clone();
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.25);
                ui.heading("PDFium is required to display documents");
                ui.add_space(8.0);
                let summary = e.split("\n\n").next().unwrap_or_default().to_string();
                ui.label(RichText::new(summary).color(theme::MUTED));
                ui.add_space(12.0);
                if ui.button("Locate PDFium...").clicked() {
                    self.locate_pdfium();
                }
                ui.add_space(12.0);
                ui.allocate_ui(vec2(ui.available_width().min(640.0), 200.0), |ui| {
                    egui::CollapsingHeader::new("Locations searched").show(ui, |ui| {
                        for line in e.lines().filter(|l| l.trim_start().starts_with("- ")) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line.trim())
                                        .monospace()
                                        .small()
                                        .color(theme::MUTED),
                                )
                                .wrap(),
                            );
                        }
                    });
                });
            });
            return;
        }
        // Appearance inputs for the live preview, gathered before borrowing the document.
        let preview_text = self.appearance_text(chrono_now_iso());
        let preset = self.preset;
        let logo_tex = self.logo_texture(&ui.ctx().clone());
        let logo_aspect = self.logo.as_ref().map(|l| l.image.aspect());
        let Some(doc) = &mut self.doc else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.3);
                ui.heading(RichText::new("PDF Signer").size(28.0));
                ui.add_space(6.0);
                ui.label(
                    RichText::new("PAdES certificate signatures for PDF documents")
                        .color(theme::MUTED),
                );
                ui.add_space(18.0);
                if ui
                    .add(
                        egui::Button::new(RichText::new("Open PDF...").size(16.0))
                            .min_size(vec2(160.0, 36.0)),
                    )
                    .clicked()
                {
                    self.open_dialog();
                }
                ui.add_space(8.0);
                ui.label(
                    RichText::new("or drop a PDF file onto this window")
                        .color(theme::MUTED)
                        .small(),
                );
            });
            return;
        };

        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let max_w = (0..doc.page_count())
            .map(|i| doc.display_size(i).0)
            .fold(1.0, f32::max);
        if self.fit_width {
            let avail = ui.available_width() - 2.0 * PAGE_MARGIN - 16.0;
            self.zoom = (avail / max_w).clamp(0.25, 4.0);
        }
        let zoom = self.zoom;
        let total_h: f32 = (0..doc.page_count())
            .map(|i| doc.display_size(i).1 * zoom)
            .sum::<f32>()
            + PAGE_GAP * (doc.page_count().saturating_sub(1)) as f32
            + 2.0 * PAGE_MARGIN;
        let content_w = (max_w * zoom + 2.0 * PAGE_MARGIN).max(ui.available_width());

        let mut area = egui::ScrollArea::both()
            .id_salt("pages")
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..egui::scroll_area::ScrollSource::ALL
            });
        if let Some(y) = self.scroll_to.take() {
            area = area.vertical_scroll_offset(y);
        }

        let mut new_placement: Option<Placement> = None;
        let mut drag = self.drag;
        let placement = if self.invisible { None } else { self.placement };
        let selected_sig = self.selected_sig;
        let can_place = doc.signable.is_ok() && !doc.is_locked();
        let placing_hint = self.placing_hint;
        let mut clicked_sig: Option<usize> = None;

        area.show_viewport(ui, |ui, viewport| {
            ui.set_min_size(vec2(content_w, total_h));
            let origin = ui.max_rect().min;
            let mut budget = RENDER_BUDGET;
            let mut y = PAGE_MARGIN;
            let sigs: Vec<SignatureInfo> = doc
                .report
                .as_ref()
                .map(|r| r.signatures.clone())
                .unwrap_or_default();

            for page in 0..doc.page_count() {
                let (pw, ph) = doc.display_size(page);
                let size = vec2(pw * zoom, ph * zoom);
                let x = ((content_w - size.x) / 2.0).max(PAGE_MARGIN);
                let local = Rect::from_min_size(Pos2::new(x, y), size);
                y += size.y + PAGE_GAP;
                if !viewport.expand(200.0).intersects(local) {
                    continue;
                }
                let rect = local.translate(origin.to_vec2());
                let painter = ui.painter_at(rect.expand(12.0));

                // Shadow and paper
                painter.rect_filled(
                    rect.translate(vec2(0.0, 2.0)).expand(2.0),
                    CornerRadius::same(3),
                    Color32::from_black_alpha(28),
                );
                painter.rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);

                if !doc.has_texture(page, zoom) && budget > 0 {
                    budget -= 1;
                    doc.render(&ctx, page, zoom, ppp);
                }
                let tex = doc
                    .cached_texture(page, zoom)
                    .or_else(|| doc.any_texture(page))
                    .map(|t| t.id());
                match tex {
                    Some(id) => {
                        painter.image(
                            id,
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    None => {
                        let msg = doc
                            .render_errors
                            .get(&page)
                            .cloned()
                            .unwrap_or_else(|| "Rendering...".into());
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            msg,
                            FontId::proportional(13.0),
                            theme::MUTED,
                        );
                    }
                }
                if !doc.has_texture(page, zoom) {
                    ctx.request_repaint();
                }

                let geom = doc.pages[page];
                let to_screen =
                    |u: f64, v: f64| -> Pos2 { rect.min + vec2(u as f32 * zoom, v as f32 * zoom) };

                // Existing signature widgets
                for (i, s) in sigs.iter().enumerate() {
                    let (Some(p), Some(r)) = (s.page, s.rect) else {
                        continue;
                    };
                    if p as usize != page {
                        continue;
                    }
                    let (u, v, w, h) = geom.user_rect_to_display(r);
                    let srect = Rect::from_min_max(to_screen(u, v), to_screen(u + w, v + h));
                    let color = theme::status_color(s.status);
                    let resp =
                        ui.interact(srect, ui.scope_id().with(("sig-widget", i)), Sense::click());
                    let emphasized = selected_sig == Some(i) || resp.hovered();
                    if emphasized {
                        painter.rect_filled(
                            srect,
                            CornerRadius::same(2),
                            color.gamma_multiply(0.10),
                        );
                    }
                    painter.rect_stroke(
                        srect.expand(2.0),
                        CornerRadius::same(3),
                        Stroke::new(
                            if emphasized { 2.0 } else { 1.0 },
                            color.gamma_multiply(if emphasized { 1.0 } else { 0.6 }),
                        ),
                        StrokeKind::Outside,
                    );
                    if resp.clicked() {
                        clicked_sig = Some(i);
                    }
                    resp.on_hover_ui(|ui| {
                        ui.label(RichText::new(&s.signer_cn).strong());
                        ui.label(RichText::new(s.status.label()).color(color));
                        if let Some(t) = &s.signing_time {
                            ui.label(t);
                        }
                    });
                }

                // Placement interaction
                if can_place {
                    let resp =
                        ui.interact(rect, ui.scope_id().with(("page-drag", page)), Sense::drag());
                    if resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::Crosshair);
                    }
                    let to_disp = |pos: Pos2| -> (f64, f64) {
                        let p = (pos - rect.min) / zoom;
                        (
                            f64::from(p.x).clamp(0.0, f64::from(pw)),
                            f64::from(p.y).clamp(0.0, f64::from(ph)),
                        )
                    };
                    if resp.drag_started() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let d = to_disp(pos);
                            drag = Some(Drag {
                                page,
                                start: d,
                                current: d,
                            });
                        }
                    }
                    if resp.dragged() {
                        if let (Some(pos), Some(d)) = (resp.interact_pointer_pos(), drag.as_mut()) {
                            if d.page == page {
                                d.current = to_disp(pos);
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        if let Some(d) = drag.take().filter(|d| d.page == page) {
                            let (u0, v0) = (d.start.0.min(d.current.0), d.start.1.min(d.current.1));
                            let (w, h) = (
                                (d.start.0 - d.current.0).abs(),
                                (d.start.1 - d.current.1).abs(),
                            );
                            if w >= MIN_BOX.0 && h >= MIN_BOX.1 {
                                new_placement = Some(Placement {
                                    page,
                                    rect: geom.display_rect_to_user(u0, v0, w, h),
                                });
                            } else if w < 3.0 && h < 3.0 {
                                // A click: drop a default-sized box centred on the pointer.
                                let (bw, bh) = (
                                    220.0f64.min(f64::from(pw) - 4.0),
                                    64.0f64.min(f64::from(ph) - 4.0),
                                );
                                let u = (d.start.0 - bw / 2.0).clamp(0.0, f64::from(pw) - bw);
                                let v = (d.start.1 - bh / 2.0).clamp(0.0, f64::from(ph) - bh);
                                new_placement = Some(Placement {
                                    page,
                                    rect: geom.display_rect_to_user(u, v, bw, bh),
                                });
                            }
                        }
                    }
                }

                // Live preview of the in-progress drag or the chosen placement
                let preview: Option<(f64, f64, f64, f64, bool)> = match drag {
                    Some(d) if d.page == page => Some((
                        d.start.0.min(d.current.0),
                        d.start.1.min(d.current.1),
                        (d.start.0 - d.current.0).abs(),
                        (d.start.1 - d.current.1).abs(),
                        true,
                    )),
                    _ => placement.filter(|p| p.page == page).map(|p| {
                        let (u, v, w, h) = geom.user_rect_to_display(p.rect);
                        (u, v, w, h, false)
                    }),
                };
                if let Some((u, v, w, h, live)) = preview {
                    let prect = Rect::from_min_max(to_screen(u, v), to_screen(u + w, v + h));
                    let aspect = if preset.needs_logo() {
                        logo_aspect
                    } else {
                        None
                    };
                    let shapes = appearance::compose(w, h, &preview_text, preset, aspect);
                    paint_shapes(&painter, prect, h, zoom, &shapes, logo_tex);
                    if live {
                        painter.rect_stroke(
                            prect,
                            CornerRadius::ZERO,
                            Stroke::new(1.5, theme::ACCENT),
                            StrokeKind::Outside,
                        );
                    } else if w >= MIN_BOX.0
                        && h >= MIN_BOX.1
                        && preset.needs_logo()
                        && logo_aspect.is_none()
                    {
                        painter.rect_stroke(
                            prect,
                            CornerRadius::ZERO,
                            Stroke::new(1.5, theme::WARN),
                            StrokeKind::Outside,
                        );
                    }
                }
            }

            if placing_hint && can_place {
                let hint = Rect::from_center_size(
                    Pos2::new(viewport.center().x, viewport.min.y + 26.0) + origin.to_vec2(),
                    vec2(360.0, 30.0),
                );
                let painter = ui.painter();
                painter.rect_filled(
                    hint,
                    CornerRadius::same(15),
                    theme::ACCENT.gamma_multiply(0.92),
                );
                painter.text(
                    hint.center(),
                    Align2::CENTER_CENTER,
                    "Drag a rectangle on a page to place the signature",
                    FontId::proportional(13.0),
                    Color32::WHITE,
                );
            }
        });

        self.drag = drag;
        if let Some(p) = new_placement {
            self.placement = Some(p);
            self.placing_hint = false;
            self.invisible = false;
            self.status = format!(
                "Signature box on page {}: {:.0} x {:.0} pt at ({:.1}, {:.1}).",
                p.page + 1,
                p.rect[2] - p.rect[0],
                p.rect[3] - p.rect[1],
                p.rect[0],
                p.rect[1]
            );
        }
        if let Some(i) = clicked_sig {
            self.selected_sig = if self.selected_sig == Some(i) {
                None
            } else {
                Some(i)
            };
        }
    }

    fn error_modal(&mut self, ctx: &egui::Context) {
        let Some(err) = &self.error else { return };
        let mut close = false;
        let resp = Modal::new(Id::unique("error-modal")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 12.0, theme::BAD);
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    FontId::proportional(16.0),
                    Color32::WHITE,
                );
                ui.heading(&err.title);
            });
            ui.add_space(8.0);
            ui.label(&err.message);
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new("OK").min_size(vec2(80.0, 26.0)))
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

    fn keygen_modal(&mut self, ctx: &egui::Context) {
        // Poll the worker thread.
        let mut finished = None;
        if let Some(form) = &mut self.keygen {
            if let Some(rx) = &form.working {
                match rx.try_recv() {
                    Ok(r) => finished = Some(r),
                    Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        finished = Some(Err("key generation stopped unexpectedly".into()))
                    }
                }
            }
        }
        match finished {
            Some(Ok(p12)) => return self.finish_keygen(p12),
            Some(Err(e)) => {
                if let Some(f) = &mut self.keygen {
                    f.working = None;
                    f.error = Some(e);
                }
            }
            None => {}
        }

        let Some(form) = &mut self.keygen else { return };
        let busy = form.working.is_some();
        let mut cancel = false;
        let mut generate = false;
        let resp = Modal::new(Id::unique("keygen-modal")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading("Generate Test Certificate");
            ui.label(
                RichText::new("Creates a self-signed signing certificate and saves it as a password-protected .p12 file. Self-signed certificates are for testing: readers show the signer as untrusted until the certificate is trusted manually.")
                    .color(theme::MUTED)
                    .small(),
            );
            ui.add_space(10.0);
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("keygen-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    let w = 280.0;
                    ui.label("Name (CN) *");
                    ui.add(egui::TextEdit::singleline(&mut form.cn).hint_text("Jane Doe").desired_width(w));
                    ui.end_row();
                    ui.label("Organization");
                    ui.add(egui::TextEdit::singleline(&mut form.org).hint_text("optional").desired_width(w));
                    ui.end_row();
                    ui.label("E-mail");
                    ui.add(egui::TextEdit::singleline(&mut form.email).hint_text("optional").desired_width(w));
                    ui.end_row();
                    ui.label("Country");
                    ui.add(egui::TextEdit::singleline(&mut form.country).hint_text("two letters, e.g. DE").char_limit(2).desired_width(60.0));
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
                ui.label(RichText::new(e).color(theme::BAD));
            }
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let gen = egui::Button::new(RichText::new("Generate & Save...").color(Color32::WHITE).strong()).fill(theme::ACCENT);
                if ui.add_enabled(!busy, gen).clicked() {
                    generate = true;
                }
                if ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked() {
                    cancel = true;
                }
                if busy {
                    ui.spinner();
                    ui.label(RichText::new("Generating key...").color(theme::MUTED));
                }
            });
        });
        if cancel || (resp.should_close() && !busy) {
            self.keygen = None;
        } else if generate {
            self.start_keygen();
        }
    }
}

impl eframe::App for SignerApp {
    /// Scenario mode keeps painting even when the window is hidden or
    /// occluded (for example on a locked screen), so captures always finish.
    #[cfg(feature = "screenshots")]
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.scenario.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(feature = "screenshots")]
        if self.scenario.is_some() {
            return;
        }
        eframe::set_value(storage, eframe::APP_KEY, &self.settings());
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);

        let title = match &self.doc {
            Some(d) => format!("{} - PDF Signer", d.file_name()),
            None => "PDF Signer".into(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(12, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status).color(theme::MUTED).small());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(id) = &self.identity {
                            ui.label(
                                RichText::new(format!("Signing as {}", id.common_name))
                                    .small()
                                    .color(theme::OK),
                            );
                        }
                    });
                });
            });
        egui::Panel::right("sidebar")
            .resizable(true)
            .default_size(360.0)
            .size_range(300.0..=520.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::CANVAS))
            .show(ui, |ui| self.viewer(ui));

        self.keygen_modal(&ctx);
        self.error_modal(&ctx);

        #[cfg(feature = "screenshots")]
        scenario::drive(self, &ctx);
    }
}

/// Paint appearance shapes (box coordinates, origin bottom-left, PDF points)
/// into `rect` on screen, `scale` screen points per PDF point.
fn paint_shapes(
    painter: &egui::Painter,
    rect: Rect,
    box_h: f64,
    scale: f32,
    shapes: &[appearance::Shape],
    logo: Option<egui::TextureId>,
) {
    use appearance::Shape;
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

fn signature_card(ui: &mut Ui, index: usize, s: &SignatureInfo, selected: bool) -> bool {
    let color = theme::status_color(s.status);
    let frame = egui::Frame::new()
        .fill(if selected {
            color.gamma_multiply(0.07)
        } else {
            Color32::WHITE
        })
        .stroke(Stroke::new(
            if selected { 1.5 } else { 1.0 },
            if selected { color } else { theme::BORDER },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(10));
    let inner = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::pill(ui, s.status.label(), color);
            if let Some(p) = s.certification {
                theme::pill(ui, &format!("Certified P={p}"), theme::ACCENT);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("#{}", index + 1))
                        .color(theme::MUTED)
                        .small(),
                );
            });
        });
        ui.add_space(2.0);
        ui.label(RichText::new(&s.signer_cn).strong().size(14.0));
        if let Some(t) = &s.signing_time {
            ui.label(
                RichText::new(t.replace('T', " ").replace('Z', " UTC"))
                    .color(theme::MUTED)
                    .small(),
            );
        }
        if let Some(r) = &s.reason {
            ui.label(RichText::new(format!("Reason: {r}")).small());
        }
        if let Some(l) = &s.location {
            ui.label(RichText::new(format!("Location: {l}")).small());
        }
        let place = match (s.page, s.rect) {
            (Some(p), Some(_)) => format!("Page {}  -  {}", p + 1, s.field_name),
            _ => format!("Invisible  -  {}", s.field_name),
        };
        ui.label(RichText::new(place).color(theme::MUTED).small());
        if selected {
            ui.add_space(4.0);
            ui.separator();
            for n in &s.notes {
                ui.label(RichText::new(format!("- {n}")).small());
            }
        }
    });
    inner
        .response
        .interact(Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}

fn chrono_now_iso() -> String {
    // Avoid a direct chrono dependency in the GUI: format via std.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64;
    let millis = now.subsec_millis();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn sanitize_file_name(s: &str) -> String {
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

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("pdf.partial");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_786), (2026, 11, 29));
    }

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(sanitize_file_name("Jane Doe"), "Jane-Doe");
        assert_eq!(sanitize_file_name("a/b:c"), "a_b_c");
        assert_eq!(sanitize_file_name("  "), "certificate");
    }
}
