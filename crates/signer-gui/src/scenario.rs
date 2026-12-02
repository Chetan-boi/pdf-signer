//! Scripted scenarios for reproducible screenshots.
//!
//! Compiled only with `--features screenshots`. Each step calls the same
//! methods the UI uses (open, unlock, sign, search, select), then the window
//! is captured with egui's own screenshot command and the app exits.
//!
//! Environment variables (all optional except `SCN_OUT`):
//! `SCN_OUT` PNG path; `SCN_PDF` comma-separated PDFs to open in tabs;
//! `SCN_RECENT` comma-separated PDFs for the recent list; `SCN_HOME` show Home;
//! `SCN_ID` + `SCN_PASSWORD` digital ID to add and unlock; `SCN_NAME`,
//! `SCN_EMAIL`, `SCN_MOBILE`, `SCN_REASON`, `SCN_LOCATION`; `SCN_PRESET`;
//! `SCN_LOGO` (path or `none`); `SCN_PLACE` = `page,x,y,w,h` (opens the sign
//! dialog); `SCN_SIGN_TO` sign to this path; `SCN_LOCK`; `SCN_LOCAL_TIME`;
//! `SCN_NAV` (pages, bookmarks, signatures, none); `SCN_SELECT` signature;
//! `SCN_PAGE`; `SCN_SEARCH`; `SCN_TEXT` = `page,from,to`; `SCN_ZOOM` percent;
//! `SCN_DARK`; `SCN_NIGHT`; `SCN_PROPS`; `SCN_SIGPROPS`; `SCN_KEYGEN`;
//! `SCN_BAD_PASSWORD`; `SCN_REVISION`; `SCN_PLACING`; `SCN_BORDER`;
//! `SCN_SETTINGS` = preview shape (0, 1 or 2) to show the Settings tab;
//! `SCN_EDIT` = edits to apply (see `setup`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{App, IdEntry, RecentFile};
use crate::dialogs::KeygenForm;
use crate::editing::{EditAction, TextDialog};
use crate::sign_dialog::SignDialog;
use crate::viewer::{Nav, Placement, Selection};

pub struct Scenario {
    out: PathBuf,
    frame: u32,
    requested: bool,
    done: Arc<AtomicBool>,
}

impl Scenario {
    pub fn from_env() -> Option<Self> {
        let out = std::env::var_os("SCN_OUT")?;
        Some(Self {
            out: out.into(),
            frame: 0,
            requested: false,
            done: Arc::new(AtomicBool::new(false)),
        })
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn nums(v: &str) -> Vec<f64> {
    v.split(',').filter_map(|x| x.trim().parse().ok()).collect()
}

fn setup(app: &mut App, ctx: &egui::Context) {
    app.settings.dark = var("SCN_DARK").is_some();
    app.settings.night = var("SCN_NIGHT").is_some();
    app.settings.local_time = var("SCN_LOCAL_TIME").is_some();
    for (i, p) in var("SCN_RECENT")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .enumerate()
    {
        let path = PathBuf::from(p);
        let pages = lopdf::Document::load(&path)
            .map(|d| d.get_pages().len())
            .unwrap_or(0);
        app.settings.recent.push(RecentFile {
            path,
            opened: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
                - 3600 * (i as u64 * 7 + 1),
            page: i % 2,
            pages,
        });
    }
    if let Some(list) = var("SCN_PDF") {
        for p in list.split(',') {
            app.open_path(p.into());
        }
    }
    if let Some(id) = var("SCN_ID") {
        let path = PathBuf::from(id);
        app.settings.digital_ids.push(IdEntry {
            path: path.clone(),
            cn: None,
            org: None,
            expires: None,
        });
        app.settings.last_id = Some(path.clone());
        let pw = var("SCN_PASSWORD").unwrap_or_default();
        let _ = app.unlock_id(&path, &pw);
    }
    for (key, field) in [
        ("SCN_NAME", &mut app.settings.name),
        ("SCN_EMAIL", &mut app.settings.email),
        ("SCN_MOBILE", &mut app.settings.mobile),
        ("SCN_REASON", &mut app.settings.reason),
        ("SCN_LOCATION", &mut app.settings.location),
    ] {
        if let Some(v) = var(key) {
            *field = v;
        }
    }
    if let Some(p) = var("SCN_PRESET") {
        app.preset = p.parse().unwrap_or_default();
    }
    match var("SCN_LOGO") {
        Some(l) if l == "none" => app.logo = None,
        Some(l) => {
            app.set_logo(l.into(), true);
        }
        None => {}
    }
    if let Some(z) = var("SCN_ZOOM").and_then(|z| z.parse::<f32>().ok()) {
        if let Some(t) = app.tab_mut() {
            t.set_zoom(z / 100.0);
        }
    }
    if let Some(n) = var("SCN_NAV") {
        if let Some(t) = app.tab_mut() {
            t.nav = match n.as_str() {
                "pages" => Some(Nav::Pages),
                "bookmarks" => Some(Nav::Bookmarks),
                "signatures" => Some(Nav::Signatures),
                _ => None,
            };
        }
    }
    if let Some(i) = var("SCN_SELECT").and_then(|v| v.parse::<usize>().ok()) {
        if let Some(t) = app.tab_mut() {
            t.selected_sig = Some(i - 1);
        }
    }
    if let Some(q) = var("SCN_SEARCH") {
        if let Some(t) = app.tab_mut() {
            t.search.open = true;
            t.search.query = q;
            t.search_reset();
        }
    }
    if let Some(v) = var("SCN_TEXT") {
        let n = nums(&v);
        if n.len() == 3 {
            if let Some(t) = app.tab_mut() {
                t.selection = Some(Selection {
                    page: n[0] as usize - 1,
                    anchor: n[1] as usize,
                    head: n[2] as usize,
                });
            }
        }
    }
    if var("SCN_PLACING").is_some() {
        app.start_signing(ctx, false);
    }
    if let Some(v) = var("SCN_PLACE") {
        let n = nums(&v);
        if n.len() == 5 {
            let p = Placement {
                page: n[0] as usize - 1,
                rect: [n[1], n[2], n[1] + n[3], n[2] + n[4]],
            };
            let lock = var("SCN_LOCK").is_some();
            if let Some(out) = var("SCN_SIGN_TO") {
                let id = app.tab().map(|t| t.id).unwrap_or(0);
                app.sign_to(ctx, id, out.into(), Some(p), lock);
            } else {
                let id = {
                    let Some(t) = app.tab_mut() else { return };
                    t.pending = Some(p);
                    t.id
                };
                let mut d = SignDialog::new(app, id, Some(p));
                d.lock = lock;
                app.sign_dialog = Some(d);
            }
        }
    }
    if var("SCN_BAD_PASSWORD").is_some() {
        let id = app.tab().map(|t| t.id).unwrap_or(0);
        let mut d = SignDialog::new(app, id, app.tab().and_then(|t| t.pending));
        d.password = "not-the-password".into();
        app.sign_dialog = Some(d);
        if let Some(path) = app.settings.last_id.clone() {
            app.unlocked.remove(&path);
            if let Err(e) = app.unlock_id(&path, "not-the-password") {
                if let Some(d) = &mut app.sign_dialog {
                    d.error = Some(e);
                }
            }
        }
    }
    if let Some(i) = var("SCN_REVISION").and_then(|v| v.parse::<usize>().ok()) {
        app.view_revision(i - 1);
    }
    if var("SCN_PROPS").is_some() {
        app.properties = true;
    }
    if let Some(i) = var("SCN_SIGPROPS").and_then(|v| v.parse::<usize>().ok()) {
        app.sig_properties = Some(i - 1);
    }
    if var("SCN_KEYGEN").is_some() {
        app.keygen = Some(KeygenForm {
            cn: "Jane Doe".into(),
            org: "Northwind Analytics GmbH".into(),
            email: "jane.doe@example.com".into(),
            country: "DE".into(),
            password: "correct horse".into(),
            confirm: "correct horse".into(),
            ..Default::default()
        });
    }
    if var("SCN_HOME").is_some() {
        app.active = None;
    }
    // Edits, separated by `;`: `rotate:N`, `delete:N`, `blank:N` (after page
    // N), `up:N`, `down:N`, `text:N,x,y,words` and `textdialog:N,x,y`.
    for op in var("SCN_EDIT").unwrap_or_default().split(';') {
        let Some((kind, arg)) = op.split_once(':') else {
            continue;
        };
        let n = nums(arg);
        let page = n.first().map_or(0, |p| (*p as usize).saturating_sub(1));
        match kind {
            "rotate" => app.edit_action(ctx, EditAction::RotateRight(page)),
            "delete" => app.edit_action(ctx, EditAction::Delete(page)),
            "blank" => app.edit_action(ctx, EditAction::InsertBlankAfter(page)),
            "up" => app.edit_action(ctx, EditAction::MoveUp(page)),
            "down" => app.edit_action(ctx, EditAction::MoveDown(page)),
            "text" | "textdialog" => {
                let mut parts = arg.splitn(4, ',');
                let (x, y) = (
                    parts.nth(1).and_then(|v| v.parse().ok()).unwrap_or(72.0),
                    parts.next().and_then(|v| v.parse().ok()).unwrap_or(400.0),
                );
                let text = parts.next().unwrap_or_default().replace("\\n", "\n");
                if kind == "text" {
                    app.apply_edit(
                        ctx,
                        signer_core::Edit::AddText(signer_core::TextBox {
                            page,
                            x,
                            y,
                            size: f64::from(app.settings.text_box_size),
                            color: app.settings.text_box_color.map(|v| f64::from(v) / 255.0),
                            text,
                        }),
                        format!("Added text to page {}.", page + 1),
                        None,
                    );
                } else if let Some(tab_id) = app.tab().map(|t| t.id) {
                    app.text_dialog = Some(TextDialog {
                        tab_id,
                        page,
                        x,
                        y,
                        text,
                        focus: true,
                    });
                }
            }
            _ => {}
        }
    }
    if var("SCN_BORDER").is_some() {
        app.settings.sig_border = true;
    }
    if let Some(v) = var("SCN_SETTINGS") {
        app.open_settings();
        app.preview_shape = v.parse().unwrap_or(0);
    }
}

pub fn drive(app: &mut App, ctx: &egui::Context) {
    let Some(sc) = app.scenario.as_mut() else {
        return;
    };
    sc.frame += 1;
    let frame = sc.frame;

    if sc.done.load(Ordering::SeqCst) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return;
    }
    if frame == 3 {
        setup(app, ctx);
    }
    if frame == 8 {
        if let Some(page) = var("SCN_PAGE").and_then(|v| v.parse::<usize>().ok()) {
            if let Some(t) = app.tab_mut() {
                t.go_to_page(page - 1);
            }
        }
    }
    let sc = app.scenario.as_mut().expect("checked above");
    if var("SCN_HEADLESS").is_some() {
        // The headless renderer captures the frame itself.
        ctx.request_repaint();
        return;
    }
    // Give PDFium time to rasterise visible pages and thumbnails first.
    if frame >= 60 && !sc.requested {
        sc.requested = true;
        let out = sc.out.clone();
        let done = sc.done.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
            egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.size;
                let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, raw) {
                    let _ = buf.save(&out);
                }
                done.store(true, Ordering::SeqCst);
            }),
        ));
    }
    ctx.request_repaint();
}
