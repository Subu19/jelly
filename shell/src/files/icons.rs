//! Pictures for files, drawn by Jelly: soft folders in the palette's
//! colours, sheets that say their kind by colour and ending, and the
//! round-stroke glyphs of the window's buttons.

use gpui::{BoxShadow, Div, FontWeight, Hsla, div, prelude::*, px};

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

/// A folder as Jelly draws it, `size` wide: a soft tab behind a rounded
/// body, in `colour`.
pub fn folder_art(size: f32, colour: Hsla) -> Div {
    let tab = Hsla { l: colour.l * 0.84, ..colour };
    let body = div()
        .absolute()
        .left_0()
        .bottom(px(size * 0.1))
        .w(px(size))
        .h(px(size * 0.64))
        .rounded(px((size * 0.13).max(2.5)))
        .bg(colour)
        .when(size >= 32.0, |b| {
            b.shadow(vec![
                BoxShadow::new(px(0.0), px(1.5), gpui::white().opacity(0.4)).inset(),
                BoxShadow::new(px(0.0), px(2.0), gpui::black().opacity(0.1)).blur_radius(px(6.0)),
            ])
        });
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            div()
                .absolute()
                .left_0()
                .bottom(px(size * 0.62))
                .w(px(size * 0.42))
                .h(px(size * 0.2))
                .rounded(px((size * 0.07).max(1.5)))
                .bg(tab),
        )
        .child(body)
}

/// A file as Jelly draws it, `size` high: a sheet with its kind's colour
/// along the bottom and its ending written on it.
pub fn file_art(size: f32, name: &str, kind: Kind) -> Div {
    let ext = extension(name).to_uppercase();
    let words = (size >= 40.0 && !ext.is_empty() && ext.chars().count() <= 4).then_some(ext);
    let paper = if crate::theme::tone() == crate::theme::Tone::Light {
        gpui::white()
    } else {
        gpui::white().opacity(0.92)
    };
    let sheet = div()
        .w(px(size * 0.64))
        .h(px(size * 0.8))
        .flex()
        .flex_col()
        .justify_end()
        .overflow_hidden()
        .rounded(px((size * 0.1).max(2.0)))
        .bg(paper)
        .shadow(vec![
            BoxShadow::new(px(0.0), px(1.0), gpui::black().opacity(0.12)).blur_radius(px(3.0)),
        ])
        .child(
            div()
                .h(px(size * 0.36))
                .flex()
                .items_center()
                .justify_center()
                .bg(kind_colour(name, kind))
                .text_color(gpui::white())
                .text_size(px((size * 0.12).max(9.0)))
                .font_weight(FontWeight::BOLD)
                .children(words),
        );
    div().flex_none().size(px(size)).flex().items_center().justify_center().child(sheet)
}

/// What colour a kind of file wears: Jelly's palette, by what it is.
pub fn kind_colour(name: &str, kind: Kind) -> Hsla {
    use crate::theme::{AMBER, HONEY, LEAF, LILAC, MINT, ROSE, SKY, SLATE};
    let ext = extension(name);
    color(match kind {
        Kind::Pdf => ROSE,
        _ if matches!(ext.as_str(), "xls" | "xlsx" | "ods" | "csv") => LEAF,
        _ if matches!(ext.as_str(), "ppt" | "pptx" | "odp" | "key") => AMBER,
        Kind::Document | Kind::Text => SKY,
        Kind::Code => MINT,
        Kind::Image => LEAF,
        Kind::Video => LILAC,
        Kind::Audio => HONEY,
        Kind::Folder | Kind::Archive | Kind::Program | Kind::Other => SLATE,
    })
}

/// A folder's colour: one of the palette, picked by its name, so the same
/// folder is the same colour everywhere.
pub fn folder_colour(name: &str) -> Hsla {
    use crate::theme::{HONEY, LEAF, LILAC, MINT, ROSE, SKY};
    const COLOURS: [[u8; 3]; 7] = [SKY, LILAC, MINT, SKY, ROSE, HONEY, LEAF];
    let hash = name.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    color(COLOURS[hash as usize % COLOURS.len()])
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
        MUSIC = r#"<path d="M8 15V4.500l8-2V13"/><circle cx="5.800" cy="15" r="2.200"/><circle cx="13.800" cy="13" r="2.200"/>"#;
        VIDEOS = r#"<rect x="2.500" y="4.500" width="11" height="11" rx="2.500"/><path d="M13.500 8.500l4-2.500v8l-4-2.500"/>"#;
        RECENT = r#"<circle cx="10" cy="10" r="7"/><path d="M10 6v4l2.500 2"/>"#;
        TRASH = r#"<path d="M3.500 5.500h13M8 5.500V3.500h4v2M5 5.500l1 11h8l1-11"/>"#;
        DRIVE = r#"<rect x="2.500" y="6" width="15" height="8" rx="2.500"/><circle cx="14" cy="10" r=".7"/>"#;
        PIN = r#"<path d="M7 3h6l-1 5 3 3H5l3-3zM10 11v6"/>"#;
        BACK = r#"<path d="M12.500 4.500L7 10l5.500 5.500"/>"#;
        FORWARD = r#"<path d="M7.500 4.500L13 10l-5.500 5.500"/>"#;
        GRID = r#"<rect x="3" y="3" width="5.500" height="5.500" rx="1.500"/><rect x="11.500" y="3" width="5.500" height="5.500" rx="1.500"/><rect x="3" y="11.500" width="5.500" height="5.500" rx="1.500"/><rect x="11.500" y="11.500" width="5.500" height="5.500" rx="1.500"/>"#;
        LIST = r#"<path d="M7 5h10M7 10h10M7 15h10"/><circle cx="3.500" cy="5" r=".6"/><circle cx="3.500" cy="10" r=".6"/><circle cx="3.500" cy="15" r=".6"/>"#;
        COLUMNS = r#"<rect x="2.500" y="3.500" width="15" height="13" rx="2.500"/><path d="M7.500 3.500v13M12.500 3.500v13"/>"#;
        PLUS = r#"<path d="M10 4v12M4 10h12"/>"#;
        EJECT = r#"<path d="M10 4l6 7H4zM4 15h12"/>"#;
        DOTS = r#"<path d="M4.500 10h0M10 10h0M15.500 10h0" stroke-width="2.600"/>"#;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_keeps_its_colour_and_files_wear_their_kind() {
        assert_eq!(folder_colour("Receipts"), folder_colour("Receipts"));
        let pdf = kind_colour("a.pdf", Kind::Pdf);
        assert_eq!(pdf, color(crate::theme::ROSE));
        assert_eq!(kind_colour("b.xlsx", Kind::Document), color(crate::theme::LEAF));
        assert_ne!(kind_colour("c.txt", Kind::Text), pdf);
    }
}
