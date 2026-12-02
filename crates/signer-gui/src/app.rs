//! Application shell: menu bar, tabs, toolbar, panels and global actions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    vec2, Align, Color32, CornerRadius, Id, Key, KeyboardShortcut, Layout, Modifiers, RichText,
    Sense, Stroke, Ui,
};
use egui_material_icons::icons;
use pdfium_render::prelude::Pdfium;
use signer_core::{AppearanceOptions, AppearancePreset, LogoImage, SigningIdentity};

use crate::branding::{self, BrandLogo};
use crate::dialogs::{ErrorPopup, KeygenForm};
use crate::document::{guarded, Document};
use crate::editing::{self, EditAction, TextDialog};
use crate::navpane::{self, NavEvent};
use crate::sign_dialog::SignDialog;
use crate::theme;
use crate::viewer::{DocTab, Fit, Nav, Preview, Tool, ViewerEvent, ZOOM_STEPS};
use crate::{home, pdfium_loader, settings_view};

/// Scripted scenarios used to capture the README screenshots (`--features screenshots`).
#[cfg(feature = "screenshots")]
#[path = "scenario.rs"]
pub(crate) mod scenario;

/// A digital ID file the user has added. The certificate is encrypted in the
/// file, so its name is remembered from the last time it was unlocked.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct IdEntry {
    pub path: PathBuf,
    pub cn: Option<String>,
    pub org: Option<String>,
    pub expires: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct RecentFile {
    pub path: PathBuf,
    pub opened: u64,
    pub page: usize,
    pub pages: usize,
}

/// Preferences remembered between launches (never passwords).
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub email: String,
    pub mobile: String,
    pub reason: String,
    pub location: String,
    pub preset: String,
    pub logo_path: Option<PathBuf>,
    pub local_time: bool,
    pub digital_ids: Vec<IdEntry>,
    pub last_id: Option<PathBuf>,
    pub recent: Vec<RecentFile>,
    pub dark: bool,
    pub night: bool,
    pub nav_default: bool,
    /// Signature appearance: draw a frame around the box.
    pub sig_border: bool,
    /// Text size in percent of the largest that fits the box.
    pub sig_text_scale: f32,
    /// Largest detail text size in points.
    pub sig_max_text: f32,
    /// Name size relative to the detail text.
    pub sig_name_scale: f32,
    /// `auto`, `left` or `top`.
    pub sig_name_position: String,
    /// Watermark logo opacity in percent.
    pub sig_watermark_opacity: f32,
    pub sig_name_color: Option<[u8; 3]>,
    pub sig_text_color: Option<[u8; 3]>,
    /// Size and colour of text boxes added with the Add Text tool.
    pub text_box_size: f32,
    pub text_box_color: [u8; 3],
    /// From version 0.2: migrated into `digital_ids`.
    pub p12_path: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        let defaults = AppearanceOptions::default();
        Self {
            name: String::new(),
            email: String::new(),
            mobile: String::new(),
            reason: String::new(),
            location: String::new(),
            preset: AppearancePreset::Standard.id().into(),
            logo_path: None,
            local_time: false,
            digital_ids: Vec::new(),
            last_id: None,
            recent: Vec::new(),
            dark: false,
            night: false,
            nav_default: true,
            sig_border: defaults.border,
            sig_text_scale: (defaults.text_scale * 100.0) as f32,
            sig_max_text: defaults.max_text_size as f32,
            sig_name_scale: defaults.name_scale as f32,
            sig_name_position: defaults.name_position.id().into(),
            sig_watermark_opacity: (defaults.watermark_opacity * 100.0) as f32,
            sig_name_color: None,
            sig_text_color: None,
            text_box_size: 12.0,
            text_box_color: [20, 20, 20],
            p12_path: None,
        }
    }
}

impl Settings {
    /// The signature appearance options chosen in Settings.
    pub fn appearance(&self) -> AppearanceOptions {
        let rgb = |c: [u8; 3]| c.map(|v| f64::from(v) / 255.0);
        AppearanceOptions {
            border: self.sig_border,
            text_scale: f64::from(self.sig_text_scale) / 100.0,
            max_text_size: f64::from(self.sig_max_text),
            name_scale: f64::from(self.sig_name_scale),
            name_position: self.sig_name_position.parse().unwrap_or_default(),
            watermark_opacity: f64::from(self.sig_watermark_opacity) / 100.0,
            name_color: self.sig_name_color.map(rgb),
            text_color: self.sig_text_color.map(rgb),
        }
        .sanitized()
    }

    /// Put the signature appearance options back to the built-in look.
    pub fn reset_appearance(&mut self) {
        let d = Settings::default();
        self.sig_border = d.sig_border;
        self.sig_text_scale = d.sig_text_scale;
        self.sig_max_text = d.sig_max_text;
        self.sig_name_scale = d.sig_name_scale;
        self.sig_name_position = d.sig_name_position;
        self.sig_watermark_opacity = d.sig_watermark_opacity;
        self.sig_name_color = None;
        self.sig_text_color = None;
    }
}

/// The logo chosen for the logo styles.
pub struct LoadedLogo {
    pub label: String,
    pub path: PathBuf,
    pub image: LogoImage,
    pub texture: Option<egui::TextureHandle>,
}

pub struct App {
    #[cfg(feature = "screenshots")]
    pub(crate) scenario: Option<scenario::Scenario>,
    pub(crate) pdfium: Result<&'static Pdfium, String>,
    pub(crate) tabs: Vec<DocTab>,
    /// `None` shows the Home view (or Settings, see `on_settings`).
    pub(crate) active: Option<usize>,
    /// The Settings tab is selected. Only meaningful while `active` is `None`.
    pub(crate) on_settings: bool,
    /// Box shape shown in the Settings preview.
    pub(crate) preview_shape: usize,
    next_id: u64,
    pub(crate) settings: Settings,
    pub(crate) preset: AppearancePreset,
    pub(crate) branding: Vec<BrandLogo>,
    pub(crate) logo: Option<LoadedLogo>,
    /// Digital IDs unlocked in this session, by file.
    pub(crate) unlocked: HashMap<PathBuf, SigningIdentity>,
    pub(crate) sign_dialog: Option<SignDialog>,
    pub(crate) text_dialog: Option<TextDialog>,
    pub(crate) keygen: Option<KeygenForm>,
    pub(crate) error: Option<ErrorPopup>,
    pub(crate) properties: bool,
    pub(crate) sig_properties: Option<usize>,
    pub(crate) about: bool,
    pub(crate) shortcuts: bool,
    toast: Option<(String, f64)>,
    pub(crate) status: String,
    last_title: String,
    applied_dark: Option<bool>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const SC_OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SC_CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const SC_FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const SC_SIGN: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const SC_PROPS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);
const SC_ZOOM_IN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals);
const SC_ZOOM_IN2: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus);
const SC_ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const SC_FIT_W: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
const SC_ACTUAL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const SC_FIT_P: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2);
const SC_SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
const SC_NEXT_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::Tab);
const SC_SETTINGS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
const SC_SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SC_UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);

/// All shortcuts, for the help dialog.
pub fn shortcut_list() -> Vec<(&'static str, KeyboardShortcut)> {
    vec![
        ("Open a PDF", SC_OPEN),
        ("Close tab", SC_CLOSE),
        ("Next tab", SC_NEXT_TAB),
        ("Find in document", SC_FIND),
        ("Sign with certificate", SC_SIGN),
        ("Document properties", SC_PROPS),
        ("Zoom in", SC_ZOOM_IN),
        ("Zoom out", SC_ZOOM_OUT),
        ("Fit width", SC_FIT_W),
        ("Actual size", SC_ACTUAL),
        ("Fit page", SC_FIT_P),
        ("Select all text on page", SC_SELECT_ALL),
        ("Settings", SC_SETTINGS),
        ("Save edits", SC_SAVE),
        ("Undo edit", SC_UNDO),
    ]
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Vec<PathBuf>) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let pdfium = guarded(pdfium_loader::bind).and_then(|r| r);
        #[cfg(feature = "screenshots")]
        let scenario = scenario::Scenario::from_env();
        #[cfg(feature = "screenshots")]
        let restore = scenario.is_none();
        #[cfg(not(feature = "screenshots"))]
        let restore = true;
        let mut settings: Settings = if restore {
            cc.storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
                .unwrap_or_default()
        } else {
            Settings::default()
        };
        if let Some(p) = settings.p12_path.take() {
            if !settings.digital_ids.iter().any(|d| d.path == p) {
                settings.digital_ids.push(IdEntry {
                    path: p.clone(),
                    cn: None,
                    org: None,
                    expires: None,
                });
                settings.last_id = Some(p);
            }
        }
        settings.digital_ids.retain(|d| d.path.is_file());
        theme::apply(&cc.egui_ctx, settings.dark);

        let mut app = Self {
            #[cfg(feature = "screenshots")]
            scenario,
            error: pdfium.as_ref().err().map(|_| ErrorPopup {
                title: "PDFium library not found".into(),
                message: format!(
                    "PDF Signer needs the PDFium library ({}) to display documents. Place it next to the \
                     application, set the PDFIUM_DYNAMIC_LIB_PATH environment variable, or choose \
                     File > Locate PDFium to select the file.",
                    pdfium_loader::library_file_name()
                ),
            }),
            pdfium,
            tabs: Vec::new(),
            active: None,
            on_settings: false,
            preview_shape: 0,
            next_id: 1,
            preset: settings.preset.parse().unwrap_or_default(),
            settings,
            branding: branding::discover(),
            logo: None,
            unlocked: HashMap::new(),
            sign_dialog: None,
            text_dialog: None,
            keygen: None,
            properties: false,
            sig_properties: None,
            about: false,
            shortcuts: false,
            toast: None,
            status: String::new(),
            last_title: String::new(),
            applied_dark: None,
        };
        let logo = app
            .settings
            .logo_path
            .clone()
            .filter(|p| p.is_file())
            .or_else(|| app.branding.first().map(|b| b.path.clone()));
        if let Some(p) = logo {
            app.set_logo(p, false);
        }
        for p in initial {
            app.open_path(p);
        }
        app
    }

    // ------------------------------------------------------------ messages

    pub(crate) fn show_error(&mut self, title: impl Into<String>, message: impl Into<String>) {
        self.error = Some(ErrorPopup {
            title: title.into(),
            message: message.into(),
        });
    }

    pub(crate) fn notify(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        let t = text.into();
        self.status = t.clone();
        self.toast = Some((t, ctx.input(|i| i.time)));
    }

    // ------------------------------------------------------------ tabs

    /// Show the Settings tab.
    pub(crate) fn open_settings(&mut self) {
        self.active = None;
        self.on_settings = true;
    }

    pub(crate) fn tab(&self) -> Option<&DocTab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub(crate) fn tab_mut(&mut self) -> Option<&mut DocTab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    pub(crate) fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub(crate) fn open_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Open PDF")
            .add_filter("PDF", &["pdf"])
            .pick_files();
        for p in picked.unwrap_or_default() {
            self.open_path(p);
        }
    }

    pub(crate) fn open_path(&mut self, path: PathBuf) {
        // Switch to an already open tab.
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.doc.path == path && !t.doc.read_only)
        {
            self.active = Some(i);
            return;
        }
        let Ok(pdfium) = self.pdfium else {
            self.show_error(
                "PDFium library not found",
                "Load the PDFium library before opening documents (File > Locate PDFium).",
            );
            return;
        };
        match Document::open(pdfium, path.clone()) {
            Ok(doc) => {
                let start = self
                    .settings
                    .recent
                    .iter()
                    .find(|r| r.path == path)
                    .map(|r| r.page)
                    .unwrap_or(0);
                if let Err(reason) = &doc.signable {
                    self.status = format!("Read-only: {reason}");
                }
                let pages = doc.page_count();
                self.add_tab(doc, start);
                self.remember_recent(&path, start, pages);
            }
            Err(e) => self.show_error(e.title, e.message),
        }
    }

    pub(crate) fn add_tab(&mut self, doc: Document, start_page: usize) {
        let mut tab = DocTab::new(self.next_id, doc, start_page);
        self.next_id += 1;
        if self.settings.nav_default {
            tab.nav = Some(if tab.doc.signature_count() > 0 {
                Nav::Signatures
            } else {
                Nav::Pages
            });
        }
        self.tabs.push(tab);
        self.active = Some(self.tabs.len() - 1);
    }

    fn remember_recent(&mut self, path: &Path, page: usize, pages: usize) {
        self.settings.recent.retain(|r| r.path != path);
        self.settings.recent.insert(
            0,
            RecentFile {
                path: path.to_path_buf(),
                opened: now_secs(),
                page,
                pages,
            },
        );
        self.settings.recent.truncate(15);
    }

    fn update_reading_positions(&mut self) {
        for t in &self.tabs {
            if t.doc.read_only {
                continue;
            }
            if let Some(r) = self
                .settings
                .recent
                .iter_mut()
                .find(|r| r.path == t.doc.path)
            {
                r.page = t.current_page;
                r.pages = t.doc.page_count();
            }
        }
    }

    pub(crate) fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || !self.confirm_discard(i) {
            return;
        }
        self.update_reading_positions();
        if self
            .text_dialog
            .as_ref()
            .is_some_and(|d| d.tab_id == self.tabs[i].id)
        {
            self.text_dialog = None;
        }
        if self
            .sign_dialog
            .as_ref()
            .is_some_and(|d| d.tab_id == self.tabs[i].id)
        {
            self.sign_dialog = None;
        }
        self.tabs.remove(i);
        self.active = if self.tabs.is_empty() {
            None
        } else {
            Some(match self.active {
                Some(a) if a > i => a - 1,
                Some(a) => a.min(self.tabs.len() - 1),
                None => self.tabs.len() - 1,
            })
        };
        self.properties = false;
        self.sig_properties = None;
    }

    // ------------------------------------------------------------ logos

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
                self.settings.logo_path = Some(path.clone());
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

    pub(crate) fn logo_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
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

    /// The appearance text for previews and signing.
    pub(crate) fn appearance_text(
        &self,
        cn: Option<&str>,
        date_iso: String,
    ) -> signer_core::AppearanceText {
        signer_core::AppearanceText {
            signer_cn: cn.map(str::to_string).unwrap_or_else(|| "Your Name".into()),
            date_iso,
            name: Some(self.settings.name.clone()),
            email: Some(self.settings.email.clone()),
            mobile: Some(self.settings.mobile.clone()),
            reason: Some(self.settings.reason.clone()),
            location: Some(self.settings.location.clone()),
        }
    }

    /// Name of the digital ID that would sign now.
    pub(crate) fn current_signer(&self) -> Option<String> {
        let path = self.settings.last_id.as_ref()?;
        self.unlocked
            .get(path)
            .map(|i| i.common_name.clone())
            .or_else(|| {
                self.settings
                    .digital_ids
                    .iter()
                    .find(|d| &d.path == path)
                    .and_then(|d| d.cn.clone())
            })
    }

    // ------------------------------------------------------------ actions

    pub(crate) fn start_signing(&mut self, ctx: &egui::Context, invisible: bool) {
        if self.active.is_none() {
            // From Home: open a document first.
            self.open_dialog();
            if self.active.is_none() {
                return;
            }
        }
        let Some(tab) = self.tab_mut() else { return };
        if let Err(reason) = &tab.doc.signable {
            let reason = reason.clone();
            return self.show_error("This PDF cannot be signed", reason);
        }
        if tab.doc.is_locked() {
            return self.show_error(
                "Document is locked",
                "This document was certified with \"no changes allowed\". Adding a signature would invalidate the certification.",
            );
        }
        if invisible {
            tab.placing = false;
            tab.pending = None;
            let id = tab.id;
            self.sign_dialog = Some(SignDialog::new(self, id, None));
        } else {
            tab.placing = true;
            tab.tool = Tool::Select;
            self.notify(ctx, "Drag a rectangle where the signature should appear.");
        }
    }

    fn export_text(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab_mut() else { return };
        let stem = tab
            .doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(out) = rfd::FileDialog::new()
            .add_filter("Text", &["txt"])
            .set_file_name(format!("{stem}.txt"))
            .save_file()
        else {
            return;
        };
        let text = tab.doc.all_text();
        match std::fs::write(&out, text) {
            Ok(()) => self.notify(ctx, format!("Exported text to {}", file_label(&out))),
            Err(e) => self.show_error("Could not export text", e.to_string()),
        }
    }

    fn export_page_png(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab() else { return };
        let page = tab.current_page;
        let stem = tab
            .doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(out) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name(format!("{stem}-page-{}.png", page + 1))
            .save_file()
        else {
            return;
        };
        let result = self.tab().map(|t| t.doc.export_png(page, 200.0, &out));
        match result {
            Some(Ok(())) => self.notify(
                ctx,
                format!("Exported page {} to {}", page + 1, file_label(&out)),
            ),
            Some(Err(e)) => self.show_error("Could not export the page", e),
            None => {}
        }
    }

    fn save_copy(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab() else { return };
        let name = tab.doc.file_name();
        let bytes = tab.doc.bytes.clone();
        let Some(out) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        match write_atomic(&out, &bytes) {
            Ok(()) => self.notify(ctx, format!("Saved a copy as {}", file_label(&out))),
            Err(e) => self.show_error("Could not save", e.to_string()),
        }
    }

    pub(crate) fn reverify(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab_mut() else { return };
        let bytes = tab.doc.bytes.clone();
        tab.doc.report = match guarded(|| signer_core::verify_pdf(&bytes)) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(e.to_string()),
            Err(p) => Err(p),
        };
        let n = tab.doc.signature_count();
        tab.nav = Some(Nav::Signatures);
        self.notify(ctx, format!("Validated {n} signature(s)."));
    }

    pub(crate) fn view_revision(&mut self, index: usize) {
        let Ok(pdfium) = self.pdfium else { return };
        let Some(tab) = self.tab() else { return };
        let Ok(report) = &tab.doc.report else { return };
        let Some(sig) = report.signatures.get(index) else {
            return;
        };
        let end = sig.revision_end.min(tab.doc.bytes.len());
        let bytes = tab.doc.bytes[..end].to_vec();
        let title = format!(
            "{} (signed version, rev. {})",
            tab.doc.file_name(),
            index + 1
        );
        let path = tab.doc.path.clone();
        let page = tab.current_page;
        match Document::from_bytes(pdfium, path, bytes, Some(title), true) {
            Ok(doc) => {
                self.add_tab(doc, page);
                if let Some(t) = self.tab_mut() {
                    t.nav = Some(Nav::Signatures);
                }
            }
            Err(e) => self.show_error(e.title, e.message),
        }
    }

    fn export_report(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab() else { return };
        let Ok(report) = &tab.doc.report else { return };
        let html = crate::dialogs::report_html(&tab.doc.file_name(), report);
        let stem = tab
            .doc
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(out) = rfd::FileDialog::new()
            .add_filter("HTML report", &["html"])
            .set_file_name(format!("{stem}-verification.html"))
            .save_file()
        else {
            return;
        };
        match std::fs::write(&out, html) {
            Ok(()) => self.notify(
                ctx,
                format!("Saved verification report {}", file_label(&out)),
            ),
            Err(e) => self.show_error("Could not save the report", e.to_string()),
        }
    }

    pub(crate) fn locate_pdfium(&mut self) {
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

    // ------------------------------------------------------------ input

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let take = |sc: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(sc));
        let open = take(&SC_OPEN);
        let close = take(&SC_CLOSE);
        let find = take(&SC_FIND);
        // Sign is Ctrl/Cmd+Shift+S: test it before plain Ctrl/Cmd+S.
        let sign = take(&SC_SIGN);
        let save = take(&SC_SAVE);
        let props = take(&SC_PROPS);
        let zin = take(&SC_ZOOM_IN) | take(&SC_ZOOM_IN2);
        let zout = take(&SC_ZOOM_OUT);
        let fitw = take(&SC_FIT_W);
        let actual = take(&SC_ACTUAL);
        let fitp = take(&SC_FIT_P);
        let next_tab = take(&SC_NEXT_TAB);
        if take(&SC_SETTINGS) {
            self.open_settings();
        }
        let text_focus = ctx.memory(|m| m.focused().is_some());
        let select_all = !text_focus && take(&SC_SELECT_ALL);
        let modal_open = self.sign_dialog.is_some()
            || self.text_dialog.is_some()
            || self.keygen.is_some()
            || self.error.is_some();
        // In a text field Ctrl/Cmd+Z belongs to the field.
        let undo = !text_focus && take(&SC_UNDO);

        if open {
            self.open_dialog();
        }
        if next_tab && !self.tabs.is_empty() {
            self.active = Some(self.active.map_or(0, |a| (a + 1) % self.tabs.len()));
        }
        if modal_open {
            return;
        }
        if close {
            if let Some(i) = self.active {
                self.close_tab(i);
            }
        }
        if sign {
            self.start_signing(ctx, false);
        }
        if save {
            self.edit_action(ctx, EditAction::Save);
        }
        if undo {
            self.edit_action(ctx, EditAction::Undo);
        }
        if props && self.active.is_some() {
            self.properties = true;
        }
        if let Some(tab) = self.tab_mut() {
            if find {
                tab.search.open = true;
                tab.search.focus = true;
            }
            if zin {
                tab.step_zoom(1);
            }
            if zout {
                tab.step_zoom(-1);
            }
            if fitw {
                tab.set_fit(Fit::Width);
            }
            if fitp {
                tab.set_fit(Fit::Page);
            }
            if actual {
                tab.set_zoom(1.0);
            }
            if select_all {
                tab.select_all_on_page();
            }
            tab.handle_keys(ctx);
        }
        // Files dropped onto the window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            match ext.as_deref() {
                Some("pdf") => self.open_path(p),
                Some("p12" | "pfx") => self.add_digital_id(p),
                Some("png" | "jpg" | "jpeg" | "tif" | "tiff") if self.set_logo(p.clone(), true) => {
                    self.notify(ctx, "Logo loaded for the logo styles.");
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------ chrome

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let sc = |s: &KeyboardShortcut| ctx.format_shortcut(s);
        let has_doc = self.active.is_some();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui
                    .add(egui::Button::new("Open...").shortcut_text(sc(&SC_OPEN)))
                    .clicked()
                {
                    ui.close();
                    self.open_dialog();
                }
                ui.menu_button("Open Recent", |ui| {
                    if self.settings.recent.is_empty() {
                        ui.label(RichText::new("No recent files").color(theme::p().muted));
                    }
                    let recent: Vec<PathBuf> = self
                        .settings
                        .recent
                        .iter()
                        .map(|r| r.path.clone())
                        .collect();
                    for p in recent {
                        if ui
                            .button(file_label(&p))
                            .on_hover_text(p.display().to_string())
                            .clicked()
                        {
                            ui.close();
                            self.open_path(p);
                        }
                    }
                });
                ui.separator();
                let dirty = self.tab().is_some_and(|t| t.dirty);
                if ui
                    .add_enabled(dirty, egui::Button::new("Save").shortcut_text(sc(&SC_SAVE)))
                    .clicked()
                {
                    ui.close();
                    self.edit_action(&ctx, EditAction::Save);
                }
                if ui
                    .add_enabled(has_doc, egui::Button::new("Save a Copy..."))
                    .clicked()
                {
                    ui.close();
                    self.save_copy(&ctx);
                }
                ui.menu_button("Export", |ui| {
                    if ui
                        .add_enabled(has_doc, egui::Button::new("Current Page as PNG..."))
                        .clicked()
                    {
                        ui.close();
                        self.export_page_png(&ctx);
                    }
                    if ui
                        .add_enabled(has_doc, egui::Button::new("Text..."))
                        .clicked()
                    {
                        ui.close();
                        self.export_text(&ctx);
                    }
                });
                ui.separator();
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new("Document Properties...").shortcut_text(sc(&SC_PROPS)),
                    )
                    .clicked()
                {
                    ui.close();
                    self.properties = true;
                }
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new("Close Tab").shortcut_text(sc(&SC_CLOSE)),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(i) = self.active {
                        self.close_tab(i);
                    }
                }
                if self.pdfium.is_err() && ui.button("Locate PDFium...").clicked() {
                    ui.close();
                    self.locate_pdfium();
                }
                ui.separator();
                if ui
                    .add(egui::Button::new("Settings...").shortcut_text(sc(&SC_SETTINGS)))
                    .clicked()
                {
                    ui.close();
                    self.open_settings();
                }
                if ui.button("Quit").clicked() {
                    ui.close();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| {
                let can_undo = self.tab().is_some_and(|t| !t.history.is_empty());
                let can_edit = self.editable().is_ok();
                let page = self.tab().map_or(0, |t| t.current_page);
                let pages = self.tab().map_or(0, |t| t.doc.page_count());
                let mut action = None;
                if ui
                    .add_enabled(
                        can_undo,
                        egui::Button::new("Undo Edit").shortcut_text(sc(&SC_UNDO)),
                    )
                    .clicked()
                {
                    action = Some(EditAction::Undo);
                }
                ui.separator();
                if ui
                    .add_enabled(can_edit, egui::Button::new("Add Text..."))
                    .clicked()
                {
                    action = Some(EditAction::AddText);
                }
                ui.add_enabled_ui(can_edit, |ui| {
                    ui.menu_button(format!("Page {}", page + 1), |ui| {
                        if let Some(a) = editing::page_menu(ui, page, pages) {
                            action = Some(a);
                        }
                    });
                });
                if let Some(a) = action {
                    ui.close();
                    self.edit_action(&ctx, a);
                }
                ui.separator();
                let has_sel = self.tab().is_some_and(|t| t.selection.is_some());
                let copy_sc =
                    ctx.format_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::C));
                if ui
                    .add_enabled(has_sel, egui::Button::new("Copy").shortcut_text(copy_sc))
                    .clicked()
                {
                    ui.close();
                    if let Some(t) = self.tab_mut().and_then(DocTab::selected_text) {
                        ctx.copy_text(t.clone());
                        self.notify(&ctx, format!("Copied {} characters.", t.chars().count()));
                    }
                }
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new("Select All on Page").shortcut_text(sc(&SC_SELECT_ALL)),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(t) = self.tab_mut() {
                        t.select_all_on_page();
                    }
                }
                ui.separator();
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new("Find...").shortcut_text(sc(&SC_FIND)),
                    )
                    .clicked()
                {
                    ui.close();
                    if let Some(t) = self.tab_mut() {
                        t.search.open = true;
                        t.search.focus = true;
                    }
                }
            });
            ui.menu_button("View", |ui| {
                let enabled = has_doc;
                let act = |ui: &mut Ui, label: &str, s: Option<&KeyboardShortcut>| -> bool {
                    let mut b = egui::Button::new(label);
                    if let Some(s) = s {
                        b = b.shortcut_text(sc(s));
                    }
                    let clicked = ui.add_enabled(enabled, b).clicked();
                    if clicked {
                        ui.close();
                    }
                    clicked
                };
                if act(ui, "Zoom In", Some(&SC_ZOOM_IN)) {
                    if let Some(t) = self.tab_mut() {
                        t.step_zoom(1);
                    }
                }
                if act(ui, "Zoom Out", Some(&SC_ZOOM_OUT)) {
                    if let Some(t) = self.tab_mut() {
                        t.step_zoom(-1);
                    }
                }
                if act(ui, "Fit Width", Some(&SC_FIT_W)) {
                    if let Some(t) = self.tab_mut() {
                        t.set_fit(Fit::Width);
                    }
                }
                if act(ui, "Fit Page", Some(&SC_FIT_P)) {
                    if let Some(t) = self.tab_mut() {
                        t.set_fit(Fit::Page);
                    }
                }
                if act(ui, "Actual Size", Some(&SC_ACTUAL)) {
                    if let Some(t) = self.tab_mut() {
                        t.set_zoom(1.0);
                    }
                }
                ui.separator();
                for (n, label) in [
                    (Nav::Pages, "Page Thumbnails"),
                    (Nav::Bookmarks, "Bookmarks"),
                    (Nav::Signatures, "Signature Panel"),
                ] {
                    if act(ui, label, None) {
                        if let Some(t) = self.tab_mut() {
                            t.nav = Some(n);
                        }
                    }
                }
                ui.separator();
                let mut night = self.settings.night;
                if ui.checkbox(&mut night, "Night Reading Mode").changed() {
                    self.settings.night = night;
                    ui.close();
                }
                let mut dark = self.settings.dark;
                if ui.checkbox(&mut dark, "Dark Theme").changed() {
                    self.settings.dark = dark;
                    ui.close();
                }
            });
            ui.menu_button("Sign", |ui| {
                if ui
                    .add(egui::Button::new("Sign with Certificate...").shortcut_text(sc(&SC_SIGN)))
                    .clicked()
                {
                    ui.close();
                    self.start_signing(&ctx, false);
                }
                if ui
                    .add_enabled(has_doc, egui::Button::new("Sign Invisibly..."))
                    .clicked()
                {
                    ui.close();
                    self.start_signing(&ctx, true);
                }
                ui.separator();
                if ui.button("Add Digital ID File...").clicked() {
                    ui.close();
                    self.add_digital_id_dialog();
                }
                if ui.button("Create Test Digital ID...").clicked() {
                    ui.close();
                    self.keygen = Some(KeygenForm::default());
                }
                ui.separator();
                if ui
                    .add_enabled(has_doc, egui::Button::new("Validate All Signatures"))
                    .clicked()
                {
                    ui.close();
                    self.reverify(&ctx);
                }
                let signed = self.tab().is_some_and(|t| t.doc.signature_count() > 0);
                if ui
                    .add_enabled(signed, egui::Button::new("Export Verification Report..."))
                    .clicked()
                {
                    ui.close();
                    self.export_report(&ctx);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard Shortcuts").clicked() {
                    ui.close();
                    self.shortcuts = true;
                }
                if ui.button("About PDF Signer").clicked() {
                    ui.close();
                    self.about = true;
                }
            });
        });
    }

    fn tab_strip(&mut self, ui: &mut Ui) {
        let pal = theme::p();
        let mut activate = None;
        let mut close = None;
        let mut open = false;
        let mut settings = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let home_sel = self.active.is_none() && !self.on_settings;
            let (rect, resp) = ui.allocate_exact_size(vec2(86.0, 34.0), Sense::click());
            paint_tab_bg(ui, rect, home_sel, resp.hovered());
            paint_icon(
                ui,
                rect.left_center() + vec2(14.0, 0.0),
                icons::ICON_HOME,
                18.0,
                if home_sel { pal.accent } else { pal.muted },
            );
            ui.painter().text(
                rect.left_center() + vec2(32.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Home",
                egui::FontId::proportional(13.0),
                pal.text,
            );
            if resp.clicked() {
                activate = Some(None);
            }
            let settings_sel = self.active.is_none() && self.on_settings;
            let (rect, resp) = ui.allocate_exact_size(vec2(104.0, 34.0), Sense::click());
            paint_tab_bg(ui, rect, settings_sel, resp.hovered());
            paint_icon(
                ui,
                rect.left_center() + vec2(14.0, 0.0),
                icons::ICON_SETTINGS,
                18.0,
                if settings_sel { pal.accent } else { pal.muted },
            );
            ui.painter().text(
                rect.left_center() + vec2(32.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Settings",
                egui::FontId::proportional(13.0),
                pal.text,
            );
            if resp.clicked() {
                settings = true;
            }
            for (i, t) in self.tabs.iter().enumerate() {
                let sel = self.active == Some(i);
                let title = if t.dirty {
                    format!("\u{2022} {}", truncate(&t.doc.title, 30))
                } else {
                    truncate(&t.doc.title, 30)
                };
                let text_w = ui.fonts_mut(|f| {
                    f.layout_no_wrap(title.clone(), egui::FontId::proportional(13.0), pal.text)
                        .size()
                        .x
                });
                let w = (text_w + 72.0).clamp(120.0, 300.0);
                let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
                paint_tab_bg(ui, rect, sel, resp.hovered());
                let (icon, icon_color) = if t.doc.read_only {
                    (icons::ICON_HISTORY, pal.warn)
                } else {
                    (icons::ICON_PICTURE_AS_PDF, Color32::from_rgb(214, 48, 49))
                };
                paint_icon(
                    ui,
                    rect.left_center() + vec2(16.0, 0.0),
                    icon,
                    17.0,
                    icon_color,
                );
                ui.painter().text(
                    rect.left_center() + vec2(32.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    title,
                    egui::FontId::proportional(13.0),
                    if sel {
                        pal.text
                    } else {
                        pal.text.gamma_multiply(0.8)
                    },
                );
                let close_rect = egui::Rect::from_center_size(
                    rect.right_center() - vec2(16.0, 0.0),
                    vec2(20.0, 20.0),
                );
                let close_resp = ui.interact(
                    close_rect,
                    ui.scope_id().with(("tab-close", t.id)),
                    Sense::click(),
                );
                if sel || resp.hovered() || close_resp.hovered() {
                    if close_resp.hovered() {
                        ui.painter()
                            .rect_filled(close_rect, CornerRadius::same(4), pal.hover);
                    }
                    paint_icon(ui, close_rect.center(), icons::ICON_CLOSE, 15.0, pal.muted);
                }
                if close_resp.clicked() || resp.middle_clicked() {
                    close = Some(i);
                } else if resp.clicked() {
                    activate = Some(Some(i));
                }
                resp.on_hover_text(t.doc.path.display().to_string());
            }
            if theme::tool_button(ui, icons::ICON_ADD, "Open a PDF", false).clicked() {
                open = true;
            }
        });
        if let Some(a) = activate {
            self.active = a;
            self.on_settings = false;
        }
        if settings {
            self.open_settings();
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if open {
            self.open_dialog();
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let pal = theme::p();
        let mut sign = false;
        let mut verify = false;
        let Some(tab) = self.tab_mut() else { return };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if theme::tool_button(
                ui,
                icons::ICON_VIEW_SIDEBAR,
                "Navigation pane",
                tab.nav.is_some(),
            )
            .clicked()
            {
                tab.nav = if tab.nav.is_some() {
                    None
                } else {
                    Some(Nav::Pages)
                };
            }
            ui.separator();
            if theme::tool_button(
                ui,
                icons::ICON_ARROW_SELECTOR_TOOL,
                "Select text",
                tab.tool == Tool::Select && !tab.placing,
            )
            .clicked()
            {
                tab.tool = Tool::Select;
                tab.placing = false;
            }
            if theme::tool_button(
                ui,
                icons::ICON_PAN_TOOL,
                "Hand tool",
                tab.tool == Tool::Hand && !tab.placing,
            )
            .clicked()
            {
                tab.tool = Tool::Hand;
                tab.placing = false;
            }
            if !tab.doc.read_only
                && theme::tool_button(ui, icons::ICON_TEXT_FIELDS, "Add text", tab.placing_text)
                    .clicked()
            {
                tab.placing_text = !tab.placing_text;
                tab.placing = false;
            }
            ui.separator();
            let n = tab.doc.page_count();
            if theme::tool_button(ui, icons::ICON_CHEVRON_LEFT, "Previous page", false).clicked()
                && tab.current_page > 0
            {
                tab.go_to_page(tab.current_page - 1);
            }
            let resp = ui.add(
                egui::TextEdit::singleline(&mut tab.page_input)
                    .desired_width(34.0)
                    .align(egui::Align2::CENTER_CENTER),
            );
            if resp.lost_focus() {
                if let Ok(p) = tab.page_input.trim().parse::<usize>() {
                    tab.go_to_page(p.clamp(1, n) - 1);
                } else {
                    tab.page_input = (tab.current_page + 1).to_string();
                }
            }
            ui.label(RichText::new(format!("/ {n}")).color(pal.muted));
            if theme::tool_button(ui, icons::ICON_CHEVRON_RIGHT, "Next page", false).clicked()
                && tab.current_page + 1 < n
            {
                tab.go_to_page(tab.current_page + 1);
            }
            ui.separator();
            if theme::tool_button(ui, icons::ICON_ZOOM_OUT, "Zoom out", false).clicked() {
                tab.step_zoom(-1);
            }
            egui::ComboBox::from_id_salt(("zoom", tab.id))
                .width(70.0)
                .selected_text(format!("{:.0}%", tab.zoom * 100.0))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(tab.fit == Fit::Width, "Fit width")
                        .clicked()
                    {
                        tab.set_fit(Fit::Width);
                    }
                    if ui
                        .selectable_label(tab.fit == Fit::Page, "Fit page")
                        .clicked()
                    {
                        tab.set_fit(Fit::Page);
                    }
                    ui.separator();
                    for z in ZOOM_STEPS {
                        let on = tab.fit == Fit::Custom && (tab.zoom - z).abs() < 0.001;
                        if ui
                            .selectable_label(on, format!("{:.0}%", z * 100.0))
                            .clicked()
                        {
                            tab.set_zoom(z);
                        }
                    }
                });
            if theme::tool_button(ui, icons::ICON_ZOOM_IN, "Zoom in", false).clicked() {
                tab.step_zoom(1);
            }
            if theme::tool_button(ui, icons::ICON_FIT_SCREEN, "Fit page", tab.fit == Fit::Page)
                .clicked()
            {
                tab.set_fit(if tab.fit == Fit::Page {
                    Fit::Width
                } else {
                    Fit::Page
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let signable = tab.doc.signable.is_ok() && !tab.doc.is_locked();
                let label = if tab.placing {
                    "Drag a box on the page"
                } else {
                    "Sign with certificate"
                };
                if theme::primary_button(
                    ui,
                    label,
                    Some(icons::ICON_SIGNATURE),
                    signable && !tab.placing,
                )
                .on_hover_text("Sign with a digital ID (Ctrl/Cmd+Shift+S)")
                .clicked()
                {
                    sign = true;
                }
                if theme::tool_button(ui, icons::ICON_VERIFIED, "Validate all signatures", false)
                    .clicked()
                {
                    verify = true;
                }
                if tab.search.open {
                    if theme::tool_button(ui, icons::ICON_CLOSE, "Close search", false).clicked() {
                        tab.search.open = false;
                        tab.search.query.clear();
                        tab.search_reset();
                    }
                    if theme::tool_button(ui, icons::ICON_EXPAND_MORE, "Next result (Enter)", false)
                        .clicked()
                    {
                        tab.search_step(1);
                    }
                    let total = tab.search.hits.len();
                    let label = if tab.search.query.trim().is_empty() {
                        String::new()
                    } else if !tab.search.done(tab.doc.page_count()) {
                        format!("{total}...")
                    } else if total == 0 {
                        "No results".into()
                    } else {
                        format!("{} of {total}", tab.search.current.map_or(0, |c| c + 1))
                    };
                    ui.label(RichText::new(label).small().color(pal.muted));
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut tab.search.query)
                            .hint_text("Find in document")
                            .desired_width(170.0),
                    );
                    if tab.search.focus {
                        resp.request_focus();
                        tab.search.focus = false;
                    }
                    if resp.changed() {
                        tab.search_reset();
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        let back = ui.input(|i| i.modifiers.shift);
                        tab.search_step(if back { -1 } else { 1 });
                        resp.request_focus();
                    }
                } else if theme::tool_button(ui, icons::ICON_SEARCH, "Find (Ctrl/Cmd+F)", false)
                    .clicked()
                {
                    tab.search.open = true;
                    tab.search.focus = true;
                }
            });
        });
        if sign {
            self.start_signing(&ctx, false);
        }
        if verify {
            self.reverify(&ctx);
        }
    }

    /// The coloured bar under the toolbar, like Acrobat's signature message bar.
    fn signature_bar(&mut self, ui: &mut Ui) {
        let Some(tab) = self.tab_mut() else { return };
        let pal = theme::p();
        let (color, text, icon) = if tab.doc.read_only {
            (
                pal.warn,
                "You are viewing an earlier signed version of this document. It is read-only."
                    .to_string(),
                icons::ICON_HISTORY,
            )
        } else if let Some((c, t)) = navpane::summary(tab) {
            let i = if c == pal.ok {
                icons::ICON_VERIFIED
            } else {
                icons::ICON_GPP_BAD
            };
            (c, t, i)
        } else {
            return;
        };
        egui::Frame::new()
            .fill(theme::tint(color, 0.10))
            .inner_margin(egui::Margin::symmetric(12, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(theme::icon_filled(icon, 18.0).color(color));
                    ui.label(RichText::new(text).color(color).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Signature Panel").clicked() {
                            tab.nav = Some(Nav::Signatures);
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let pal = theme::p();
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.status).small().color(pal.muted));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(tab) = self.tab() {
                    let (w, h) = tab.doc.display_size(tab.current_page);
                    ui.label(
                        RichText::new(format!(
                            "{:.0} x {:.0} pt  ({:.2} x {:.2} in)",
                            w,
                            h,
                            w / 72.0,
                            h / 72.0
                        ))
                        .small()
                        .color(pal.muted),
                    );
                }
                if let Some(cn) = self.current_signer() {
                    ui.label(
                        RichText::new(format!("Digital ID: {cn}"))
                            .small()
                            .color(pal.muted),
                    );
                }
            });
        });
    }

    fn document_view(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let pal = theme::p();
        let mut nav_events = Vec::new();
        if let Some(tab) = self.tab_mut() {
            egui::Panel::left(("rail", tab.id))
                .exact_size(46.0)
                .resizable(false)
                .frame(
                    egui::Frame::new()
                        .fill(pal.chrome_deep)
                        .stroke(Stroke::new(1.0, pal.border)),
                )
                .show(ui, |ui| navpane::rail(ui, tab));
            if tab.nav.is_some() {
                egui::Panel::left(("nav", tab.id))
                    .default_size(270.0)
                    .size_range(200.0..=460.0)
                    .frame(
                        egui::Frame::new()
                            .fill(pal.chrome)
                            .inner_margin(egui::Margin::symmetric(10, 8)),
                    )
                    .show(ui, |ui| navpane::panel(ui, tab, &mut nav_events));
            }
        }
        for e in nav_events {
            match e {
                NavEvent::ShowProperties(i) => self.sig_properties = Some(i),
                NavEvent::ViewRevision(i) => self.view_revision(i),
                NavEvent::ExportReport => self.export_report(&ctx),
                NavEvent::Edit(a) => self.edit_action(&ctx, a),
            }
        }

        // Preview of the signature being placed
        let cn = self.current_signer();
        let date = crate::dialogs::now_iso(self.settings.local_time);
        let preview = Preview {
            text: self.appearance_text(cn.as_deref(), date),
            preset: self.preset,
            options: self.settings.appearance(),
            logo_tex: self.logo_texture(&ctx),
            logo_aspect: self.logo.as_ref().map(|l| l.image.aspect()),
        };
        let night = self.settings.night;
        let mut events = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.canvas))
            .show(ui, |ui| {
                if let Some(tab) = self.tab_mut() {
                    events = tab.canvas(ui, night, &preview);
                    if tab.placing {
                        placing_hint(ui, tab);
                    }
                    if tab.placing_text {
                        editing::text_hint(ui, tab);
                    }
                }
            });
        for e in events {
            match e {
                ViewerEvent::Placed(p) => {
                    let id = {
                        let Some(tab) = self.tab_mut() else { continue };
                        tab.placing = false;
                        tab.pending = Some(p);
                        tab.id
                    };
                    self.sign_dialog = Some(SignDialog::new(self, id, Some(p)));
                }
                ViewerEvent::TextAt { page, x, y } => {
                    let Some(tab) = self.tab_mut() else { continue };
                    tab.placing_text = false;
                    self.text_dialog = Some(TextDialog {
                        tab_id: tab.id,
                        page,
                        x,
                        y,
                        text: String::new(),
                        focus: true,
                    });
                }
                ViewerEvent::SelectSignature(i) => {
                    if let Some(tab) = self.tab_mut() {
                        tab.selected_sig = Some(i);
                        tab.nav = Some(Nav::Signatures);
                    }
                }
                ViewerEvent::Copy(text) => {
                    ctx.copy_text(text.clone());
                    self.notify(&ctx, format!("Copied {} characters.", text.chars().count()));
                }
            }
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some((text, t0)) = self.toast.clone() else {
            return;
        };
        let age = ctx.input(|i| i.time) - t0;
        if age > 3.5 {
            self.toast = None;
            return;
        }
        ctx.request_repaint();
        let alpha = if age > 3.0 {
            ((3.5 - age) / 0.5) as f32
        } else {
            1.0
        };
        egui::Area::new(Id::unique("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -44.0))
            .interactable(false)
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgb(33, 37, 46).gamma_multiply(alpha))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).color(Color32::WHITE.gamma_multiply(alpha)));
                    });
            });
    }
}

fn placing_hint(ui: &mut Ui, tab: &mut DocTab) {
    let pal = theme::p();
    let rect = ui.max_rect();
    egui::Area::new(Id::unique(("placing-hint", tab.id)))
        .fixed_pos(egui::pos2(rect.center().x - 250.0, rect.top() + 12.0))
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(pal.accent)
                .corner_radius(CornerRadius::same(18))
                .inner_margin(egui::Margin::symmetric(16, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(theme::icon(icons::ICON_SIGNATURE, 18.0).color(Color32::WHITE));
                        ui.label(
                            RichText::new(
                                "Drag to create a signature field, or click to place one",
                            )
                            .color(Color32::WHITE),
                        );
                        let cancel =
                            egui::Button::new(RichText::new("Cancel").color(Color32::WHITE))
                                .fill(Color32::from_white_alpha(40));
                        if ui.add(cancel).clicked() {
                            tab.placing = false;
                        }
                    });
                });
        });
}

fn paint_icon(
    ui: &Ui,
    center: egui::Pos2,
    i: egui_material_icons::MaterialIcon,
    size: f32,
    color: Color32,
) {
    ui.painter().text(
        center,
        egui::Align2::CENTER_CENTER,
        i.codepoint,
        egui::FontId::new(size, i.outlined().font_family()),
        color,
    );
}

fn paint_tab_bg(ui: &Ui, rect: egui::Rect, selected: bool, hovered: bool) {
    let pal = theme::p();
    if selected {
        ui.painter().rect_filled(
            rect,
            CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            },
            pal.chrome,
        );
        ui.painter().hline(
            rect.x_range().shrink(6.0),
            rect.top() + 1.0,
            Stroke::new(2.0, pal.accent),
        );
    } else if hovered {
        ui.painter().rect_filled(
            rect.shrink2(vec2(0.0, 3.0)),
            CornerRadius::same(6),
            pal.hover,
        );
    }
}

pub(crate) fn file_label(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(3)).collect::<String>() + "..."
    }
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("pdf.partial");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

impl eframe::App for App {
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
        self.update_reading_positions();
        self.settings.preset = self.preset.id().into();
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.applied_dark != Some(self.settings.dark) {
            theme::apply(&ctx, self.settings.dark);
            self.applied_dark = Some(self.settings.dark);
        }
        let pal = theme::p();
        self.handle_shortcuts(&ctx);

        let title = match self.tab() {
            Some(t) => format!("{} - PDF Signer", t.doc.title),
            None => "PDF Signer".into(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        egui::Panel::top("chrome")
            .frame(
                egui::Frame::new()
                    .fill(pal.chrome_deep)
                    .inner_margin(egui::Margin {
                        left: 8,
                        right: 8,
                        top: 4,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                self.menu_bar(ui);
                ui.add_space(2.0);
                self.tab_strip(ui);
            });
        if self.active.is_some() {
            egui::Panel::top("toolbar")
                .frame(
                    egui::Frame::new()
                        .fill(pal.chrome)
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .stroke(Stroke::new(1.0, pal.border)),
                )
                .show(ui, |ui| self.toolbar(ui));
            if self
                .tab()
                .is_some_and(|t| t.doc.signature_count() > 0 || t.doc.read_only)
            {
                egui::Panel::top("sigbar")
                    .frame(egui::Frame::new())
                    .show(ui, |ui| self.signature_bar(ui));
            }
        }
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(pal.chrome_deep)
                    .inner_margin(egui::Margin::symmetric(12, 3)),
            )
            .show(ui, |ui| self.status_bar(ui));

        if self.active.is_some() {
            // Leaving a document later lands on Home, not on Settings.
            self.on_settings = false;
            self.document_view(ui);
        } else if self.on_settings {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(pal.chrome_deep))
                .show(ui, |ui| settings_view::show(self, ui));
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(pal.chrome_deep))
                .show(ui, |ui| home::show(self, ui));
        }

        // Closing the window with unsaved edits asks first.
        if ctx.input(|i| i.viewport().close_requested())
            && self.tabs.iter().any(|t| t.dirty)
            && !editing::confirm_quit()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }

        self.sign_dialog_ui(&ctx);
        self.text_dialog_ui(&ctx);
        self.keygen_ui(&ctx);
        self.properties_ui(&ctx);
        self.sig_properties_ui(&ctx);
        self.about_ui(&ctx);
        self.shortcuts_ui(&ctx);
        self.error_ui(&ctx);
        self.toast_ui(&ctx);

        #[cfg(feature = "screenshots")]
        scenario::drive(self, &ctx);
    }
}
