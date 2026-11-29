//! Scripted scenarios for reproducible screenshots.
//!
//! Compiled only with `--features screenshots`. Every step goes through the
//! same methods the buttons call (open, unlock, sign, select), then the window
//! is captured with egui's own screenshot command and the app exits.
//!
//! Environment variables:
//! * `SCN_OUT`       PNG to write (required to enable the scenario)
//! * `SCN_PDF`       PDF to open
//! * `SCN_P12`, `SCN_PASSWORD`  certificate to load and unlock
//! * `SCN_REASON`, `SCN_LOCATION`, `SCN_NAME`, `SCN_EMAIL`, `SCN_MOBILE`
//! * `SCN_PRESET`    appearance preset id; `SCN_LOGO` logo image path or `none`
//! * `SCN_PLACE`     `page,x,y,w,h` (1-based page, PDF points)
//! * `SCN_SIGN_TO`   sign with the placement and save to this path, then reload
//! * `SCN_SELECT`    1-based signature to select
//! * `SCN_PAGE`      1-based page to scroll to
//! * `SCN_KEYGEN`    open the "Generate Test Cert" dialog with sample values
//! * `SCN_BAD_PASSWORD`  try to unlock with a wrong password (shows the error popup)

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{KeygenForm, Placement, SignerApp};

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

fn setup(app: &mut SignerApp) {
    if let Some(p) = var("SCN_PDF") {
        app.open_path(p.into());
    }
    if let Some(p12) = var("SCN_P12") {
        app.p12_bytes = std::fs::read(&p12).ok();
        app.p12_path = Some(p12.into());
        app.password = var("SCN_PASSWORD").unwrap_or_default();
        app.unlock(true);
    }
    for (key, field) in [
        ("SCN_NAME", &mut app.name),
        ("SCN_EMAIL", &mut app.email),
        ("SCN_MOBILE", &mut app.mobile),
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
    if let Some(r) = var("SCN_REASON") {
        app.reason = r;
    }
    if let Some(l) = var("SCN_LOCATION") {
        app.location = l;
    }
    if let Some(p) = var("SCN_PLACE") {
        let v: Vec<f64> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 5 {
            app.placement = Some(Placement {
                page: v[0] as usize - 1,
                rect: [v[1], v[2], v[1] + v[3], v[2] + v[4]],
            });
        }
    }
    if let Some(out) = var("SCN_SIGN_TO") {
        if let Some(p) = app.placement {
            let rect = signer_core::SignatureRect {
                x: p.rect[0],
                y: p.rect[1],
                width: p.rect[2] - p.rect[0],
                height: p.rect[3] - p.rect[1],
            };
            app.sign_to(out.into(), p.page, Some(rect));
        }
    }
    if let Some(i) = var("SCN_SELECT").and_then(|v| v.parse::<usize>().ok()) {
        app.selected_sig = Some(i - 1);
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
    if var("SCN_BAD_PASSWORD").is_some() {
        app.password = "not-the-password".into();
        app.identity = None;
        app.unlock(true);
    }
}

pub fn drive(app: &mut SignerApp, ctx: &egui::Context) {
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
        setup(app);
    }
    if let (Some(y), 8) = (
        var("SCN_SIDEBAR_SCROLL").and_then(|v| v.parse::<f32>().ok()),
        frame,
    ) {
        app.sidebar_scroll = Some(y);
    }
    if let (Some(page), 6) = (var("SCN_PAGE").and_then(|v| v.parse::<usize>().ok()), frame) {
        app.scroll_to = Some(app.page_offset(page - 1));
    }
    let sc = app.scenario.as_mut().expect("checked above");
    // Give PDFium a few frames to rasterise the visible pages first.
    if frame >= 40 && !sc.requested {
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
