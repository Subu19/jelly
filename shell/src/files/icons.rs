//! Pictures for files, drawn by Jelly: soft folders in the palette's
//! colours, sheets that say their kind by colour and ending, and the
//! Phosphor glyphs of the window's buttons and places.

use gpui::{Div, FontWeight, Hsla, div, prelude::*, px};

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
        .when(size >= 32.0, |b| b.shadow(crate::theme::folder_shadows()));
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
    let sheet = div()
        .w(px(size * 0.64))
        .h(px(size * 0.8))
        .flex()
        .flex_col()
        .justify_end()
        .overflow_hidden()
        .rounded(px((size * 0.1).max(2.0)))
        .bg(crate::theme::paper())
        .shadow(crate::theme::pill_shadows())
        .child(
            div()
                .h(px(size * 0.36))
                .flex()
                .items_center()
                .justify_center()
                .bg(kind_colour(name, kind))
                .text_color(crate::theme::pure_white())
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

/// The window's glyphs: Phosphor, as the rest of the shell's icons.
pub mod glyph {
    pub use crate::theme::icons::{BACK, CLOSE, FILE, FIND, FOLDER, GRID, HOME, PAUSE, PLAY, PLUS};
    use jelly_ui::phosphor;
    phosphor! {
        DESKTOP = r#"<path d="M208,40H48A24,24,0,0,0,24,64V176a24,24,0,0,0,24,24h72v16H96a8,8,0,0,0,0,16h64a8,8,0,0,0,0-16H136V200h72a24,24,0,0,0,24-24V64A24,24,0,0,0,208,40ZM48,56H208a8,8,0,0,1,8,8v80H40V64A8,8,0,0,1,48,56ZM208,184H48a8,8,0,0,1-8-8V160H216v16A8,8,0,0,1,208,184Z"/>"#; // desktop
        DOCUMENTS = r#"<path d="M213.66,82.34l-56-56A8,8,0,0,0,152,24H56A16,16,0,0,0,40,40V216a16,16,0,0,0,16,16H200a16,16,0,0,0,16-16V88A8,8,0,0,0,213.66,82.34ZM160,51.31,188.69,80H160ZM200,216H56V40h88V88a8,8,0,0,0,8,8h48V216Zm-32-80a8,8,0,0,1-8,8H96a8,8,0,0,1,0-16h64A8,8,0,0,1,168,136Zm0,32a8,8,0,0,1-8,8H96a8,8,0,0,1,0-16h64A8,8,0,0,1,168,168Z"/>"#; // file-text
        DOWNLOADS = r#"<path d="M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm0,192a88,88,0,1,1,88-88A88.1,88.1,0,0,1,128,216Zm37.66-85.66a8,8,0,0,1,0,11.32l-32,32a8,8,0,0,1-11.32,0l-32-32a8,8,0,0,1,11.32-11.32L120,148.69V88a8,8,0,0,1,16,0v60.69l18.34-18.35A8,8,0,0,1,165.66,130.34Z"/>"#; // arrow-circle-down
        PICTURES = r#"<path d="M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40Zm0,16V158.75l-26.07-26.06a16,16,0,0,0-22.63,0l-20,20-44-44a16,16,0,0,0-22.62,0L40,149.37V56ZM40,172l52-52,80,80H40Zm176,28H194.63l-36-36,20-20L216,181.38V200ZM144,100a12,12,0,1,1,12,12A12,12,0,0,1,144,100Z"/>"#; // image
        MUSIC = r#"<path d="M212.92,17.69a8,8,0,0,0-6.86-1.45l-128,32A8,8,0,0,0,72,56V166.08A36,36,0,1,0,88,196V110.25l112-28v51.83A36,36,0,1,0,216,164V24A8,8,0,0,0,212.92,17.69ZM52,216a20,20,0,1,1,20-20A20,20,0,0,1,52,216ZM88,93.75V62.25l112-28v31.5ZM180,184a20,20,0,1,1,20-20A20,20,0,0,1,180,184Z"/>"#; // music-notes
        VIDEOS = r#"<path d="M216,40H40A16,16,0,0,0,24,56V200a16,16,0,0,0,16,16H216a16,16,0,0,0,16-16V56A16,16,0,0,0,216,40ZM40,88h80v80H40Zm96-16V56h32V72Zm-16,0H88V56h32Zm0,112v16H88V184Zm16,0h32v16H136Zm0-16V88h80v80Zm80-96H184V56h32ZM72,56V72H40V56ZM40,184H72v16H40Zm176,16H184V184h32v16Z"/>"#; // film-strip
        RECENT = r#"<path d="M136,80v43.47l36.12,21.67a8,8,0,0,1-8.24,13.72l-40-24A8,8,0,0,1,120,128V80a8,8,0,0,1,16,0Zm-8-48A95.44,95.44,0,0,0,60.08,60.15C52.81,67.51,46.35,74.59,40,82V64a8,8,0,0,0-16,0v40a8,8,0,0,0,8,8H72a8,8,0,0,0,0-16H49c7.15-8.42,14.27-16.35,22.39-24.57a80,80,0,1,1,1.66,114.75,8,8,0,1,0-11,11.64A96,96,0,1,0,128,32Z"/>"#; // clock-counter-clockwise
        TRASH = r#"<path d="M216,48H176V40a24,24,0,0,0-24-24H104A24,24,0,0,0,80,40v8H40a8,8,0,0,0,0,16h8V208a16,16,0,0,0,16,16H192a16,16,0,0,0,16-16V64h8a8,8,0,0,0,0-16ZM96,40a8,8,0,0,1,8-8h48a8,8,0,0,1,8,8v8H96Zm96,168H64V64H192ZM112,104v64a8,8,0,0,1-16,0V104a8,8,0,0,1,16,0Zm48,0v64a8,8,0,0,1-16,0V104a8,8,0,0,1,16,0Z"/>"#; // trash
        DRIVE = r#"<path d="M224,64H32A16,16,0,0,0,16,80v96a16,16,0,0,0,16,16H224a16,16,0,0,0,16-16V80A16,16,0,0,0,224,64Zm0,112H32V80H224v96Zm-24-48a12,12,0,1,1-12-12A12,12,0,0,1,200,128Z"/>"#; // hard-drive
        PIN = r#"<path d="M235.32,81.37,174.63,20.69a16,16,0,0,0-22.63,0L98.37,74.49c-10.66-3.34-35-7.37-60.4,13.14a16,16,0,0,0-1.29,23.78L85,159.71,42.34,202.34a8,8,0,0,0,11.32,11.32L96.29,171l48.29,48.29A16,16,0,0,0,155.9,224c.38,0,.75,0,1.13,0a15.93,15.93,0,0,0,11.64-6.33c19.64-26.1,17.75-47.32,13.19-60L235.33,104A16,16,0,0,0,235.32,81.37ZM224,92.69h0l-57.27,57.46a8,8,0,0,0-1.49,9.22c9.46,18.93-1.8,38.59-9.34,48.62L48,100.08c12.08-9.74,23.64-12.31,32.48-12.31A40.13,40.13,0,0,1,96.81,91a8,8,0,0,0,9.25-1.51L163.32,32,224,92.68Z"/>"#; // push-pin
        FORWARD = r#"<path d="M181.66,133.66l-80,80a8,8,0,0,1-11.32-11.32L164.69,128,90.34,53.66a8,8,0,0,1,11.32-11.32l80,80A8,8,0,0,1,181.66,133.66Z"/>"#; // caret-right
        LIST = r#"<path d="M80,64a8,8,0,0,1,8-8H216a8,8,0,0,1,0,16H88A8,8,0,0,1,80,64Zm136,56H88a8,8,0,0,0,0,16H216a8,8,0,0,0,0-16Zm0,64H88a8,8,0,0,0,0,16H216a8,8,0,0,0,0-16ZM44,52A12,12,0,1,0,56,64,12,12,0,0,0,44,52Zm0,64a12,12,0,1,0,12,12A12,12,0,0,0,44,116Zm0,64a12,12,0,1,0,12,12A12,12,0,0,0,44,180Z"/>"#; // list-bullets
        COLUMNS = r#"<path d="M104,32H64A16,16,0,0,0,48,48V208a16,16,0,0,0,16,16h40a16,16,0,0,0,16-16V48A16,16,0,0,0,104,32Zm0,176H64V48h40ZM192,32H152a16,16,0,0,0-16,16V208a16,16,0,0,0,16,16h40a16,16,0,0,0,16-16V48A16,16,0,0,0,192,32Zm0,176H152V48h40Z"/>"#; // columns
        EJECT = r#"<path d="M208,152H48a16,16,0,0,0-16,16v24a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V168A16,16,0,0,0,208,152Zm0,40H48V168H208ZM48.24,136H207.76a16.18,16.18,0,0,0,14.93-9.76,15.59,15.59,0,0,0-3.1-17.12L145.86,31.61a24.76,24.76,0,0,0-35.72,0L36.41,109.12h0a15.59,15.59,0,0,0-3.1,17.12A16.18,16.18,0,0,0,48.24,136Zm73.49-93.36a8.77,8.77,0,0,1,12.54,0L207.85,120H48.14Z"/>"#; // eject
        STORAGE = r#"<path d="M100,116.43a8,8,0,0,0,4-6.93v-72A8,8,0,0,0,93.34,30,104.06,104.06,0,0,0,25.73,147a8,8,0,0,0,4.52,5.81,7.86,7.86,0,0,0,3.35.74,8,8,0,0,0,4-1.07ZM88,49.62v55.26L40.12,132.51C40,131,40,129.48,40,128A88.12,88.12,0,0,1,88,49.62ZM128,24a8,8,0,0,0-8,8v91.82L41.19,169.73a8,8,0,0,0-2.87,11A104,104,0,1,0,128,24Zm0,192a88.47,88.47,0,0,1-71.49-36.68l75.52-44a8,8,0,0,0,4-6.92V40.36A88,88,0,0,1,128,216Z"/>"#; // chart-pie-slice
        DOTS = r#"<path d="M140,128a12,12,0,1,1-12-12A12,12,0,0,1,140,128Zm56-12a12,12,0,1,0,12,12A12,12,0,0,0,196,116ZM60,116a12,12,0,1,0,12,12A12,12,0,0,0,60,116Z"/>"#; // dots-three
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
