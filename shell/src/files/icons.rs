//! Which of Jelly's pictures a file or folder wears, and in what colour;
//! and the Phosphor glyphs of the window's buttons and places.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use gpui::Div;
use jelly_ui::art::{Kind as Shape, Rgb};

use super::{
    model::{Kind, extension},
    places::Place,
    preview::peek_text,
};
use crate::{fileops::thumbs, ui};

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

/// A folder as Jelly draws it, `size` wide, with what it holds looking out.
pub fn folder_art(size: f32, name: &str, inside: Vec<ui::Inside>) -> Div {
    ui::folder_art(size, folder_colour(name), inside, None)
}

/// A file as Jelly draws it, `size` wide: a shape for its kind.
pub fn file_art(size: f32, name: &str, kind: Kind) -> Div {
    ui::file_art(size, shape(name, kind), kind_colour(name, kind), &extension(name))
}

/// The shape a file is drawn in, by its ending where that says more than its
/// kind does.
pub fn shape(name: &str, kind: Kind) -> Shape {
    match extension(name).as_str() {
        "xls" | "xlsx" | "ods" | "csv" | "tsv" => Shape::Sheet,
        "ppt" | "pptx" | "odp" | "key" => Shape::Slides,
        "epub" | "mobi" | "azw3" | "cbz" | "cbr" => Shape::Book,
        "appimage" | "deb" | "rpm" | "exe" | "msi" | "apk" | "flatpak" | "flatpakref" | "snap"
        | "jar" => Shape::Package,
        "iso" | "img" | "dmg" | "qcow2" | "vdi" | "vmdk" => Shape::Disc,
        "ttf" | "otf" | "woff" | "woff2" => Shape::Font,
        "pem" | "crt" | "cer" | "gpg" | "asc" | "p12" | "pfx" | "pub" | "kdbx" => Shape::Key,
        _ => match kind {
            Kind::Pdf => Shape::Pdf,
            Kind::Document => Shape::Document,
            Kind::Text => Shape::Text,
            Kind::Code => Shape::Code,
            Kind::Image => Shape::Picture,
            Kind::Video => Shape::Film,
            Kind::Audio => Shape::Music,
            Kind::Archive => Shape::Archive,
            Kind::Program => Shape::Package,
            Kind::Folder | Kind::Other => Shape::Unknown,
        },
    }
}

/// What colour a file wears: Jelly's palette, by what it is.
pub fn kind_colour(name: &str, kind: Kind) -> Rgb {
    use crate::theme::{AMBER, HONEY, LEAF, LILAC, MINT, ROSE, SKY, SLATE};
    match shape(name, kind) {
        Shape::Pdf | Shape::Font => ROSE,
        Shape::Sheet | Shape::Picture => LEAF,
        Shape::Slides | Shape::Package => AMBER,
        Shape::Document | Shape::Text => SKY,
        Shape::Code => MINT,
        Shape::Film | Shape::Book => LILAC,
        Shape::Music | Shape::Key => HONEY,
        Shape::Archive | Shape::Disc | Shape::Unknown => SLATE,
    }
}

/// A folder's colour and the glyph on its front: a place everyone has wears
/// its sidebar's, any folder the colour the user gave it.
pub fn wears(places: &[Place], given: Option<usize>, path: &Path) -> (Rgb, Option<&'static [u8]>) {
    let place = places.iter().find(|p| p.path == path && p.icon != glyph::HOME);
    let glyph = place.map(|p| p.icon);
    let own = given.and_then(|at| crate::theme::PALETTE.get(at).copied());
    (own.unwrap_or_else(|| glyph.map_or_else(|| folder_colour(""), place_colour)), glyph)
}

/// The most things in a folder whose dates are asked for, to find the newest.
const DATED: usize = 4000;

/// One thing in a folder that may look out of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub name: std::ffi::OsString,
    pub dir: bool,
    pub modified: Option<SystemTime>,
}

/// Which up to three things look out of a folder: the newest files,
/// then the newest folders, hidden ones left out, the nearest last.
pub fn look_out(mut held: Vec<Held>) -> Vec<Held> {
    held.retain(|h| !h.name.as_encoded_bytes().starts_with(b"."));
    let age = |h: &Held| (!h.dir, h.modified);
    held.sort_by(|a, b| age(a).cmp(&age(b)).then_with(|| b.name.cmp(&a.name)));
    held.split_off(held.len().saturating_sub(3))
}

/// One of the things looking out, as read off the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Peeking {
    pub path: PathBuf,
    pub dir: bool,
    /// A picture or a film, which shows as itself once it has a thumbnail.
    pub picture: bool,
    pub thumb: Option<PathBuf>,
    /// Its thumbnail is worth making: any picture, but a film only where it
    /// is the newest, as that takes a decoder.
    pub make: bool,
    /// A file of words: the shape of its first lines.
    pub lines: Vec<[u8; 2]>,
    pub colour: Rgb,
}

/// How many things a folder holds and, where `look`, which look out of it:
/// one read for both. On a share only the count. Slow: off the UI thread.
pub fn holds(dir: &Path, cache: &Path, large: bool, look: bool) -> Option<(usize, Vec<Peeking>)> {
    let shown = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."));
    if !look || remote(dir) {
        return Some((shown.count(), Vec::new()));
    }
    let all: Vec<std::fs::DirEntry> = shown.collect();
    let held = all.iter().take(DATED).map(|e| {
        let meta = std::fs::metadata(e.path()).ok();
        Held {
            name: e.file_name(),
            dir: meta.as_ref().is_some_and(|m| m.is_dir()),
            modified: meta.and_then(|m| m.modified().ok()),
        }
    });
    let mut peeks: Vec<Peeking> = look_out(held.collect())
        .into_iter()
        .map(|h| {
            let path = dir.join(&h.name);
            let name = h.name.to_string_lossy();
            let kind = Kind::of(&name, h.dir);
            let picture = matches!(kind, Kind::Image | Kind::Video);
            let thumb = picture.then(|| kept(cache, &path, large)).flatten();
            let colour = kind_colour(&name, kind);
            let make = kind == Kind::Image && thumb.is_none();
            let lines = match kind {
                Kind::Text | Kind::Code => peek_text(&path).map_or_else(Vec::new, |t| shape_of(&t)),
                _ => Vec::new(),
            };
            Peeking { path, dir: h.dir, picture, thumb, make, lines, colour }
        })
        .collect();
    if let Some(newest) = peeks.iter_mut().rev().find(|p| p.picture) {
        newest.make = newest.thumb.is_none();
    }
    // What shows itself stands in front, where most of it is seen.
    peeks.sort_by_key(|p| p.picture as u8 * 2 + !p.lines.is_empty() as u8);
    Some((all.len(), peeks))
}

/// Where a text's first lines begin and how long they are, in hundredths of
/// a page 60 letters wide: all that is left to see of it on a folder.
fn shape_of(text: &str) -> Vec<[u8; 2]> {
    let part = |letters: usize| (letters.min(60) * 100 / 60) as u8;
    let line = |line: &str| {
        let from = part(line.chars().take_while(|c| c.is_whitespace()).count().min(30));
        [from, part(line.trim().chars().take(60).count()).min(100 - from)]
    };
    text.lines().take(12).map(line).collect()
}

/// A picture's thumbnail already made and still true, of either size.
fn kept(cache: &Path, source: &Path, large: bool) -> Option<PathBuf> {
    let (uri, mtime) = (thumbs::uri(source), thumbs::mtime(source)?);
    [large, !large]
        .map(|large| thumbs::cache_path(cache, &uri, large))
        .into_iter()
        .find(|thumb| thumbs::fresh(thumb, &uri, mtime))
}

/// Whether a folder is on a share, where looking into every folder shown
/// would be a trip each: NFS, SMB, CIFS, FUSE (sshfs, rclone), 9p, Ceph, AFS.
// ponytail: FUSE takes local drives (ntfs-3g) with it; read mountinfo if that matters.
pub fn remote(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return true };
    // SAFETY: a struct of plain numbers, filled by the call below.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a struct of the right type to fill.
    if unsafe { libc::statfs(path.as_ptr(), &mut stat) } != 0 {
        return true;
    }
    matches!(
        stat.f_type as u32,
        0x6969
            | 0x517B
            | 0xFF53_4D42
            | 0xFE53_4D42
            | 0x6573_5546
            | 0x0102_1997
            | 0x00C3_6400
            | 0x5346_414F
    )
}

/// A folder's colour until the user gives it one: all alike, so that a
/// colour means something once it is there.
pub fn folder_colour(_name: &str) -> Rgb {
    crate::theme::SKY
}

/// A place's colour in the sidebar, by what it is for.
pub fn place_colour(glyph: &[u8]) -> Rgb {
    use crate::theme::{AMBER, HONEY, LEAF, LILAC, MINT, ROSE, SKY, SLATE};
    match glyph {
        glyph::HOME => AMBER,
        glyph::DOWNLOADS => ROSE,
        glyph::DESKTOP => MINT,
        glyph::PICTURES => LEAF,
        glyph::MUSIC => HONEY,
        glyph::VIDEOS => LILAC,
        glyph::DRIVE => SLATE,
        _ => SKY,
    }
}

/// The window's glyphs: Phosphor, as the rest of the shell's icons.
pub mod glyph {
    pub use crate::theme::icons::{BACK, CLOSE, FIND, GRID, HOME, PAUSE, PLAY, PLUS};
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
    fn the_newest_three_look_out_nearest_last_and_hidden_ones_do_not() {
        let held = |name: &str, at: u64| Held {
            name: name.into(),
            dir: false,
            modified: Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at)),
        };
        let all = vec![held("old", 1), held(".new", 9), held("c", 4), held("a", 2), held("b", 3)];
        let names: Vec<_> = look_out(all).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(look_out(vec![held(".x", 1)]).is_empty());
        let folder = Held { dir: true, ..held("folder", 9) };
        let names: Vec<_> =
            look_out(vec![held("file", 1), folder]).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["folder", "file"], "a file has more to show");
    }

    #[test]
    fn a_folder_is_counted_and_what_shows_itself_stands_in_front() {
        let dir = crate::files::model::tests::scratch("holds");
        let at = |name: &str, secs: u64| {
            let file = std::fs::File::options().write(true).open(dir.join(name)).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        for (age, name) in ["a.png", "b.png", "c.txt", ".hidden"].into_iter().enumerate() {
            std::fs::write(dir.join(name), "x\n    let long").unwrap();
            at(name, 100 + age as u64);
        }
        let cache = dir.join("none");
        let (count, peeks) = holds(&dir, &cache, false, true).unwrap();
        assert_eq!(count, 3);
        let seen: Vec<_> = peeks
            .iter()
            .map(|p| (p.path.file_name().unwrap().to_str().unwrap(), p.picture, p.make))
            .collect();
        assert_eq!(seen, [("c.txt", false, false), ("a.png", true, true), ("b.png", true, true)]);
        assert_eq!(peeks[0].lines, [[0, 1], [6, 13]]);
        assert_eq!(holds(&dir, &cache, false, false).unwrap(), (3, Vec::new()));
        assert!(holds(&dir.join("gone"), &cache, false, true).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn places_wear_their_colour_and_a_given_one_wins() {
        use crate::theme::{MINT, ROSE, SKY};
        let place = |path: &str, icon| Place { name: String::new(), path: path.into(), icon };
        let places = [place("/h", glyph::HOME), place("/h/Downloads", glyph::DOWNLOADS)];
        let of = |path: &str, given| wears(&places, given, Path::new(path));
        assert_eq!(of("/h/Downloads", None), (ROSE, Some(glyph::DOWNLOADS)));
        assert_eq!(of("/h/Downloads", Some(4)), (MINT, Some(glyph::DOWNLOADS)));
        assert_eq!(of("/h", None), (SKY, None), "home is not a picture's place");
        assert_eq!(of("/h/code", None), (SKY, None));
        assert_eq!(of("/h/code", Some(99)), (SKY, None), "no such colour");
    }

    #[test]
    fn a_file_wears_the_shape_and_colour_of_what_it_is() {
        use crate::theme::{AMBER, LEAF, ROSE, SLATE};
        let of =
            |name| (shape(name, Kind::of(name, false)), kind_colour(name, Kind::of(name, false)));
        assert_eq!(of("a.pdf"), (Shape::Pdf, ROSE));
        assert_eq!(of("b.xlsx"), (Shape::Sheet, LEAF));
        assert_eq!(of("T3-Code-x86_64.AppImage"), (Shape::Package, AMBER));
        assert_eq!(of("setup.exe"), (Shape::Package, AMBER));
        assert_eq!(of("arch.iso"), (Shape::Disc, SLATE));
        assert_eq!(of("no ending"), (Shape::Unknown, SLATE));
    }
}
