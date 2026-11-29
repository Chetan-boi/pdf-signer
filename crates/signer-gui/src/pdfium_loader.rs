//! Locating and binding the PDFium shared library at runtime.
//!
//! Search order:
//! 1. `PDFIUM_DYNAMIC_LIB_PATH` (a directory or the library file itself)
//! 2. next to the executable (`pdfium.dll` on Windows, `libpdfium.dylib` on macOS)
//! 3. the macOS app bundle's `Contents/Frameworks` directory
//! 4. `libs/<platform>/` in the working directory or the source checkout
//! 5. the system library search path

use std::path::{Path, PathBuf};

use pdfium_render::prelude::*;

/// Subdirectory of `libs/` for the running platform.
pub fn platform_dir() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("macos", _) => "macos-x64",
        ("windows", "aarch64") => "windows-arm64",
        ("windows", _) => "windows-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => "linux-x64",
    }
}

pub fn library_file_name() -> String {
    Pdfium::pdfium_platform_library_name()
        .to_string_lossy()
        .into_owned()
}

/// Candidate paths, most specific first.
pub fn candidates() -> Vec<PathBuf> {
    let lib = library_file_name();
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("PDFIUM_DYNAMIC_LIB_PATH").map(PathBuf::from) {
        if p.is_dir() {
            out.push(p.join(&lib));
        } else {
            out.push(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join(&lib));
            out.push(dir.join("../Frameworks").join(&lib));
            out.push(dir.join("lib").join(&lib));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("libs").join(platform_dir()).join(&lib));
    }
    // Development builds also look in the source checkout.
    #[cfg(debug_assertions)]
    out.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../libs")
            .join(platform_dir())
            .join(&lib),
    );
    out
}

/// Bind PDFium from a specific file.
pub fn bind_path(path: &Path) -> Result<&'static Pdfium, String> {
    let bindings = Pdfium::bind_to_library(path).map_err(|e| describe(path, e))?;
    Ok(Box::leak(Box::new(Pdfium::new(bindings))))
}

/// Try every candidate location, then the system library.
pub fn bind() -> Result<&'static Pdfium, String> {
    let mut tried = Vec::new();
    for c in candidates() {
        if c.is_file() {
            match bind_path(&c) {
                Ok(p) => return Ok(p),
                Err(e) => tried.push(e),
            }
        } else {
            tried.push(format!("not found: {}", c.display()));
        }
    }
    match Pdfium::bind_to_system_library() {
        Ok(b) => Ok(Box::leak(Box::new(Pdfium::new(b)))),
        Err(_) => {
            tried.push("not found on the system library path".into());
            Err(format!(
                "The PDFium library ({}) could not be loaded.\n\nLocations tried:\n{}",
                library_file_name(),
                tried
                    .iter()
                    .map(|t| format!("  - {t}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ))
        }
    }
}

fn describe(path: &Path, e: PdfiumError) -> String {
    format!("{}: {e}", path.display())
}
