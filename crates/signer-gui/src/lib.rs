//! PDF Signer desktop application: a PDF reader with PAdES certificate
//! signatures, built on egui and PDFium. The binary in `main.rs` only creates
//! the window; everything else lives here so tools and tests can drive the app.

pub mod app;
pub mod branding;
pub mod dialogs;
pub mod document;
pub mod editing;
pub mod home;
pub mod location;
pub mod navpane;
pub mod paint;
pub mod pdfium_loader;
pub mod settings_view;
pub mod sign_dialog;
pub mod theme;
pub mod viewer;
