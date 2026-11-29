//! Discovery of organisation logos for the logo presets.
//!
//! Any PNG, JPEG or TIFF placed in a `branding` folder is offered as a logo:
//! next to the executable, in `Contents/Resources/branding` of the macOS app
//! bundle, in the working directory, or (in development builds) in the source
//! checkout. Logos are never compiled into the binary, so private branding
//! can ship with an internal build without entering the public repository.

use std::path::{Path, PathBuf};

/// A logo found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrandLogo {
    /// Display name derived from the file name ("Control-Print.png" -> "Control Print").
    pub name: String,
    pub path: PathBuf,
}

const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "tif", "tiff"];

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(dir.join("branding"));
        dirs.push(dir.join("../Resources/branding"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("branding"));
    }
    #[cfg(debug_assertions)]
    dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../branding"));
    dirs
}

/// Display name for a logo file.
pub fn display_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let words: Vec<String> = stem
        .split(['-', '_', ' '])
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("logo"))
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        stem
    } else {
        words.join(" ")
    }
}

/// All logos in the branding folders, de-duplicated by file name.
pub fn discover() -> Vec<BrandLogo> {
    let mut out: Vec<BrandLogo> = Vec::new();
    for dir in search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
            })
            .collect();
        files.sort();
        for path in files {
            let name = display_name(&path);
            if !out.iter().any(|l| l.name == name) {
                out.push(BrandLogo { name, path });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::display_name;
    use std::path::Path;

    #[test]
    fn names_from_files() {
        assert_eq!(
            display_name(Path::new("Control-Print.png")),
            "Control Print"
        );
        assert_eq!(display_name(Path::new("acme_corp-logo.tiff")), "Acme Corp");
        assert_eq!(display_name(Path::new("logo.png")), "logo");
    }
}
