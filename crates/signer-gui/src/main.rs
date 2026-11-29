//! PDF Signer desktop application (egui + PDFium).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod branding;
mod document;
mod pdfium_loader;
mod theme;

use std::path::PathBuf;

fn main() -> eframe::Result {
    // A PDF passed on the command line (or via "Open With") is opened at start-up.
    let initial = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.is_file());

    let mut viewport = egui::ViewportBuilder::default();
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png"))
    {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("PDF Signer")
            .with_inner_size([1320.0, 880.0])
            .with_min_inner_size([900.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "PDF Signer",
        options,
        Box::new(move |cc| Ok(Box::new(app::SignerApp::new(cc, initial)))),
    )
}
