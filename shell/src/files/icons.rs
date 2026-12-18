//! Pictures for files. The installed icon theme's own, in colour, when it
//! has them (Breeze or Adwaita: the ones a Linux desktop ships); else our
//! own round-stroke glyphs, tinted per kind, so the window never shows a
//! blank square.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::Hsla;

use super::model::{Kind, extension};
use crate::theme::color;

/// The MIME type a name's ending stands for, as far as the views need it:
/// the icon to show and the apps that open it.
pub fn mime(name: &str, dir: bool) -> &'static str {
    if dir {
        return "inode/directory";
    }
    match extension(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "ico" => "image/vnd.microsoft.icon",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/x-wav",
        "m4a" | "aac" => "audio/mp4",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "tgz" => "application/x-compressed-tar",
        "xz" => "application/x-xz",
        "zst" => "application/zstd",
        "bz2" => "application/x-bzip2",
        "tar" => "application/x-tar",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "iso" => "application/x-cd-image",
        "deb" => "application/vnd.debian.binary-package",
        "rpm" => "application/x-rpm",
        "appimage" => "application/vnd.appimage",
        "desktop" => "application/x-desktop",
        "rs" => "text/rust",
        "py" => "text/x-python",
        "js" => "application/javascript",
        "ts" | "tsx" => "text/x-typescript",
        "c" => "text/x-csrc",
        "h" => "text/x-chdr",
        "cpp" | "cc" => "text/x-c++src",
        "go" => "text/x-go",
        "java" => "text/x-java",
        "sh" | "zsh" | "fish" => "application/x-shellscript",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "json" => "application/json",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/x-yaml",
        "xml" => "application/xml",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "txt" | "log" => "text/plain",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "epub" => "application/epub+zip",
        _ => "",
    }
}

/// The theme's names to try for a file, best first.
fn names(name: &str, dir: bool, kind: Kind, special: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(special) = special {
        names.push(special.to_string());
    }
    let mime = mime(name, dir);
    if !mime.is_empty() && !dir {
        names.push(mime.replace('/', "-"));
    }
    let generic = match kind {
        Kind::Folder => "folder",
        Kind::Image => "image-x-generic",
        Kind::Video => "video-x-generic",
        Kind::Audio => "audio-x-generic",
        Kind::Text => "text-x-generic",
        Kind::Code => "text-x-script",
        Kind::Archive => "package-x-generic",
        Kind::Document => "x-office-document",
        Kind::Pdf => "application-pdf",
        Kind::Program => "application-x-executable",
        Kind::Other => "text-x-generic",
    };
    names.push(generic.into());
    names.push("unknown".into());
    names
}

/// The installed theme's pictures by name: a small one for lists, a large
/// one for the grid. Read once, off the UI thread.
#[derive(Default)]
pub struct Theme {
    small: HashMap<String, PathBuf>,
    large: HashMap<String, PathBuf>,
}

impl Theme {
    pub fn load(share: &[PathBuf]) -> Theme {
        let mut theme = Theme::default();
        // First found wins: a dark theme's own before the light one's.
        let add = |into: &mut HashMap<String, PathBuf>, folder: &Path| {
            for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = file.path();
                let svg = path.extension().is_some_and(|e| e == "svg" || e == "png");
                let Some(name) = path.file_stem().and_then(|n| n.to_str()) else { continue };
                if svg && !into.contains_key(name) {
                    into.insert(name.into(), path.clone());
                }
            }
        };
        for dir in share {
            for theme_name in ["breeze-dark", "breeze", "Adwaita"] {
                let root = dir.join("icons").join(theme_name);
                for kind in ["places", "mimetypes"] {
                    add(&mut theme.small, &root.join(kind).join("16"));
                    add(&mut theme.small, &root.join("16x16").join(kind));
                    add(&mut theme.large, &root.join(kind).join("64"));
                    add(&mut theme.large, &root.join("scalable").join(kind));
                }
            }
        }
        theme
    }

    /// The picture for a file, if the theme has one.
    pub fn find(
        &self,
        name: &str,
        dir: bool,
        kind: Kind,
        special: Option<&str>,
        large: bool,
    ) -> Option<PathBuf> {
        let (first, then) =
            if large { (&self.large, &self.small) } else { (&self.small, &self.large) };
        let names = names(name, dir, kind, special);
        // The right picture at the wrong size beats a vaguer one.
        names.iter().find_map(|n| first.get(n).or_else(|| then.get(n))).cloned()
    }
}

/// Our own glyph and tint for a kind, when the theme has nothing.
pub fn fallback(kind: Kind) -> (&'static [u8], Hsla) {
    use glyph as g;
    match kind {
        Kind::Folder => (g::FOLDER, color([0x7c, 0xb7, 0xff])),
        Kind::Image => (g::IMAGE, color([0x6f, 0xd6, 0x9b])),
        Kind::Video => (g::VIDEO, color([0xf0, 0x8a, 0x5d])),
        Kind::Audio => (g::MUSIC, color([0xd5, 0x8c, 0xf5])),
        Kind::Text => (g::TEXT, color([0xc9, 0xd4, 0xd6])),
        Kind::Code => (g::CODE, color([0x7f, 0xe0, 0xd8])),
        Kind::Archive => (g::ARCHIVE, color([0xe8, 0xc0, 0x6a])),
        Kind::Document => (g::DOCUMENTS, color([0x77, 0xa8, 0xf0])),
        Kind::Pdf => (g::DOCUMENTS, color([0xff, 0x6f, 0x6f])),
        Kind::Program => (g::PROGRAM, color([0xa9, 0xbb, 0xbc])),
        Kind::Other => (g::FILE, color([0xa9, 0xbb, 0xbc])),
    }
}

/// Glyphs in the shell's style: round strokes on a 20 by 20 square.
pub mod glyph {
    macro_rules! glyphs {
        ($($name:ident = $body:literal;)*) => {
            $(pub const $name: &[u8] = concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" "#,
                r#"stroke="black" stroke-width="1.6" stroke-linecap="round" "#,
                r#"stroke-linejoin="round">"#, $body, "</svg>"
            ).as_bytes();)*
        };
    }
    pub use crate::theme::icons::{CLOSE, FILE, FIND, FOLDER, PAUSE, PLAY};
    glyphs! {
        HOME = r#"<path d="M3 9.500L10 3.500l7 6M5 8v8h10V8"/><path d="M8.500 16v-4h3v4"/>"#;
        DESKTOP = r#"<rect x="2.500" y="3.500" width="15" height="10" rx="2"/><path d="M7 17h6M10 13.500V17"/>"#;
        DOCUMENTS = r#"<path d="M5 2.500h6l4 4v11H5z"/><path d="M11 2.500v4h4M7.500 10.500h5M7.500 13.500h5"/>"#;
        DOWNLOADS = r#"<path d="M10 3v9M6 8.500l4 4 4-4"/><path d="M3.500 14v.5A2.500 2.500 0 0 0 6 17h8a2.500 2.500 0 0 0 2.500-2.500V14"/>"#;
        PICTURES = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><circle cx="7" cy="8" r="1.300"/><path d="M3 14l4-3.500 3 2.500 3-3 4.500 4"/>"#;
        IMAGE = r#"<rect x="3" y="3" width="14" height="14" rx="3"/><circle cx="7.500" cy="7.500" r="1.300"/><path d="M3.500 14.500l4-3.500 3 2.500 2.500-2.500 3.500 3.500"/>"#;
        MUSIC = r#"<path d="M8 15V4.500l8-2V13"/><circle cx="5.800" cy="15" r="2.200"/><circle cx="13.800" cy="13" r="2.200"/>"#;
        VIDEOS = r#"<rect x="2.500" y="4.500" width="11" height="11" rx="2.500"/><path d="M13.500 8.500l4-2.500v8l-4-2.500"/>"#;
        VIDEO = r#"<rect x="2.500" y="4.500" width="15" height="11" rx="2.500"/><path d="M8.500 7.500v5l4-2.500z"/>"#;
        TEXT = r#"<path d="M5 2.500h6l4 4v11H5z"/><path d="M11 2.500v4h4M7.500 10h5M7.500 12.500h5M7.500 15h3"/>"#;
        CODE = r#"<path d="M7 6l-4 4 4 4M13 6l4 4-4 4M11 4.500l-2 11"/>"#;
        ARCHIVE = r#"<rect x="3" y="3" width="14" height="14" rx="2.500"/><path d="M10 3v2M10 7v2M10 11v2"/><rect x="8.500" y="13" width="3" height="2.500" rx=".8"/>"#;
        PROGRAM = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><path d="M6 8l2.500 2L6 12M10.500 12.500H14"/>"#;
        RECENT = r#"<circle cx="10" cy="10" r="7"/><path d="M10 6v4l2.500 2"/>"#;
        TRASH = r#"<path d="M3.500 5.500h13M8 5.500V3.500h4v2M5 5.500l1 11h8l1-11"/>"#;
        DRIVE = r#"<rect x="2.500" y="6" width="15" height="8" rx="2.500"/><circle cx="14" cy="10" r=".7"/>"#;
        PIN = r#"<path d="M7 3h6l-1 5 3 3H5l3-3zM10 11v6"/>"#;
        BACK = r#"<path d="M12.500 4.500L7 10l5.500 5.500"/>"#;
        FORWARD = r#"<path d="M7.500 4.500L13 10l-5.500 5.500"/>"#;
        UP = r#"<path d="M4.500 12.500L10 7l5.500 5.500"/>"#;
        GRID = r#"<rect x="3" y="3" width="5.500" height="5.500" rx="1.500"/><rect x="11.500" y="3" width="5.500" height="5.500" rx="1.500"/><rect x="3" y="11.500" width="5.500" height="5.500" rx="1.500"/><rect x="11.500" y="11.500" width="5.500" height="5.500" rx="1.500"/>"#;
        LIST = r#"<path d="M7 5h10M7 10h10M7 15h10"/><circle cx="3.500" cy="5" r=".6"/><circle cx="3.500" cy="10" r=".6"/><circle cx="3.500" cy="15" r=".6"/>"#;
        COLUMNS = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><path d="M7.500 3.500v13M12.500 3.500v13"/>"#;
        SORT = r#"<path d="M6 4v12M3 13l3 3 3-3M14 16V4M11 7l3-3 3 3"/>"#;
        NEW_FOLDER = r#"<path d="M2.500 6.500a2 2 0 0 1 2-2h3l2 2h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"/><path d="M10 9v5M7.500 11.500h5"/>"#;
        INFO = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><path d="M12.500 3.500v13"/>"#;
        PLUS = r#"<path d="M10 4v12M4 10h12"/>"#;
        SPLIT = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><path d="M10 3.500v13"/>"#;
        EJECT = r#"<path d="M10 4l6 7H4zM4 15h12"/>"#;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_tries_its_own_type_then_its_kind_then_anything() {
        let png = names("a.png", false, Kind::Image, None);
        assert_eq!(png, ["image-png", "image-x-generic", "unknown"]);
        let music = names("Music", true, Kind::Folder, Some("folder-music"));
        assert_eq!(music, ["folder-music", "folder", "unknown"]);
    }

    #[test]
    fn the_theme_is_found_in_its_folders_dark_first() {
        let share = crate::files::model::tests::scratch("theme");
        for theme in ["breeze-dark", "breeze"] {
            let dir = share.join(format!("icons/{theme}/mimetypes/64"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("image-png.svg"), "<svg/>").unwrap();
        }
        let small = share.join("icons/breeze/mimetypes/16");
        std::fs::create_dir_all(&small).unwrap();
        std::fs::write(small.join("unknown.svg"), "<svg/>").unwrap();
        let theme = Theme::load(std::slice::from_ref(&share));
        let found = theme.find("a.png", false, Kind::Image, None, true).unwrap();
        assert!(found.starts_with(share.join("icons/breeze-dark")), "{found:?}");
        let small = theme.find("a.zip", false, Kind::Archive, None, false).unwrap();
        assert!(small.ends_with("unknown.svg"));
        let small = theme.find("a.png", false, Kind::Image, None, false).unwrap();
        assert!(small.ends_with("64/image-png.svg"), "a large one rather than a wrong one");
        std::fs::remove_dir_all(&share).unwrap();
    }
}
