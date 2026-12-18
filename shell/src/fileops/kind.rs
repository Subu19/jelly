//! What kind of file something is: a MIME type from its name, else from its
//! first bytes, and a name for people ("PNG image").

use std::{ffi::OsStr, fs, io::Read, os::unix::ffi::OsStrExt, path::Path};

pub const FOLDER: &str = "inode/directory";
pub const TEXT: &str = "text/plain";
pub const BINARY: &str = "application/octet-stream";

/// Ending, type, and what people call it.
const KNOWN: &[(&str, &str, &str)] = &[
    ("png", "image/png", "PNG image"),
    ("jpg", "image/jpeg", "JPEG image"),
    ("jpeg", "image/jpeg", "JPEG image"),
    ("gif", "image/gif", "GIF image"),
    ("webp", "image/webp", "WebP image"),
    ("svg", "image/svg+xml", "SVG image"),
    ("bmp", "image/bmp", "BMP image"),
    ("ico", "image/vnd.microsoft.icon", "Icon"),
    ("heic", "image/heif", "HEIC image"),
    ("avif", "image/avif", "AVIF image"),
    ("tif", "image/tiff", "TIFF image"),
    ("tiff", "image/tiff", "TIFF image"),
    ("psd", "image/vnd.adobe.photoshop", "Photoshop image"),
    ("mp4", "video/mp4", "MP4 video"),
    ("m4v", "video/mp4", "MP4 video"),
    ("mkv", "video/x-matroska", "Matroska video"),
    ("webm", "video/webm", "WebM video"),
    ("mov", "video/quicktime", "QuickTime video"),
    ("avi", "video/x-msvideo", "AVI video"),
    ("mp3", "audio/mpeg", "MP3 audio"),
    ("flac", "audio/flac", "FLAC audio"),
    ("ogg", "audio/ogg", "Ogg audio"),
    ("opus", "audio/ogg", "Opus audio"),
    ("wav", "audio/x-wav", "WAV audio"),
    ("m4a", "audio/mp4", "MPEG-4 audio"),
    ("aac", "audio/aac", "AAC audio"),
    ("pdf", "application/pdf", "PDF document"),
    ("epub", "application/epub+zip", "EPUB book"),
    ("txt", "text/plain", "Plain text"),
    ("md", "text/markdown", "Markdown"),
    ("log", "text/x-log", "Log"),
    ("csv", "text/csv", "CSV table"),
    ("html", "text/html", "Web page"),
    ("htm", "text/html", "Web page"),
    ("css", "text/css", "CSS stylesheet"),
    ("xml", "application/xml", "XML document"),
    ("json", "application/json", "JSON"),
    ("toml", "application/toml", "TOML"),
    ("yaml", "application/yaml", "YAML"),
    ("yml", "application/yaml", "YAML"),
    ("ini", "text/plain", "Settings"),
    ("conf", "text/plain", "Settings"),
    ("rs", "text/rust", "Rust source"),
    ("py", "text/x-python", "Python script"),
    ("js", "text/javascript", "JavaScript"),
    ("ts", "text/x-typescript", "TypeScript"),
    ("c", "text/x-csrc", "C source"),
    ("h", "text/x-chdr", "C header"),
    ("cpp", "text/x-c++src", "C++ source"),
    ("go", "text/x-go", "Go source"),
    ("java", "text/x-java", "Java source"),
    ("sh", "application/x-shellscript", "Shell script"),
    ("fish", "application/x-shellscript", "Shell script"),
    ("desktop", "application/x-desktop", "App launcher"),
    ("zip", "application/zip", "ZIP archive"),
    ("tar", "application/x-tar", "Tar archive"),
    ("gz", "application/gzip", "Gzip archive"),
    ("tgz", "application/x-compressed-tar", "Tar archive"),
    ("xz", "application/x-xz", "XZ archive"),
    ("zst", "application/zstd", "Zstandard archive"),
    ("bz2", "application/x-bzip2", "Bzip2 archive"),
    ("7z", "application/x-7z-compressed", "7-Zip archive"),
    ("rar", "application/vnd.rar", "RAR archive"),
    ("deb", "application/vnd.debian.binary-package", "Debian package"),
    ("rpm", "application/x-rpm", "RPM package"),
    ("appimage", "application/vnd.appimage", "AppImage app"),
    ("iso", "application/x-cd-image", "Disk image"),
    ("odt", "application/vnd.oasis.opendocument.text", "Text document"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet", "Spreadsheet"),
    ("odp", "application/vnd.oasis.opendocument.presentation", "Presentation"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "Word document",
    ),
    ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "Excel sheet"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "PowerPoint",
    ),
    ("doc", "application/msword", "Word document"),
    ("ttf", "font/ttf", "Font"),
    ("otf", "font/otf", "Font"),
    ("woff2", "font/woff2", "Font"),
    ("exe", "application/x-msdownload", "Windows program"),
];

/// From the name alone, when its ending is known.
pub fn from_name(name: &OsStr) -> Option<&'static str> {
    let name = name.as_bytes();
    let dot = name.iter().rposition(|&b| b == b'.').filter(|&at| at > 0)?;
    let ending = std::str::from_utf8(&name[dot + 1..]).ok()?.to_ascii_lowercase();
    KNOWN.iter().find(|(known, ..)| *known == ending).map(|(_, mime, _)| *mime)
}

/// From the first bytes: a few common signatures, else text or not.
pub fn from_bytes(head: &[u8]) -> &'static str {
    const MAGIC: &[(&[u8], &str)] = &[
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"%PDF-", "application/pdf"),
        (b"PK\x03\x04", "application/zip"),
        (b"PK\x05\x06", "application/zip"),
        (b"\x7fELF", "application/x-executable"),
    ];
    if let Some((_, mime)) = MAGIC.iter().find(|(magic, _)| head.starts_with(magic)) {
        return mime;
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return "image/webp";
    }
    // Text has no NUL and is UTF-8, allowing for a character cut at the end.
    let text = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none() && head.len() - error.valid_up_to() < 4,
    };
    if text && !head.contains(&0) { TEXT } else { BINARY }
}

/// The type of a file: folders are folders, then the name, then its first bytes.
pub fn guess(path: &Path) -> &'static str {
    let Ok(meta) = fs::metadata(path) else { return BINARY };
    if meta.is_dir() {
        return FOLDER;
    }
    if let Some(mime) = path.file_name().and_then(from_name) {
        return mime;
    }
    if meta.len() == 0 {
        return TEXT;
    }
    let mut head = Vec::with_capacity(512);
    let read = fs::File::open(path).and_then(|file| file.take(512).read_to_end(&mut head));
    if read.is_err() { BINARY } else { from_bytes(&head) }
}

/// What people call it: "PNG image", "Folder", "Image".
pub fn name(mime: &str) -> String {
    if mime == FOLDER {
        return "Folder".into();
    }
    if let Some((.., name)) = KNOWN.iter().find(|(_, known, _)| *known == mime) {
        return (*name).into();
    }
    let general = match mime.split('/').next().unwrap_or_default() {
        "image" => "Image",
        "video" => "Video",
        "audio" => "Audio",
        "text" => "Text",
        "font" => "Font",
        _ if mime == "application/x-executable" => "Program",
        _ => "Document",
    };
    general.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_first_then_bytes() {
        assert_eq!(from_name(OsStr::new("photo.JPG")), Some("image/jpeg"));
        assert_eq!(from_name(OsStr::new("report.docx")).map(name), Some("Word document".into()));
        assert_eq!(from_name(OsStr::new(".bashrc")), None, "a dot file has no ending");
        assert_eq!(from_name(OsStr::new("README")), None);
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(from_bytes(png), "image/png");
        assert_eq!(from_bytes(b"\xff\xd8\xff\xe0\0\x10JFIF"), "image/jpeg");
        assert_eq!(from_bytes(b"GIF89a.."), "image/gif");
        assert_eq!(from_bytes(b"RIFF\0\0\0\0WEBPVP8 "), "image/webp");
        assert_eq!(from_bytes(b"%PDF-1.7\n"), "application/pdf");
        assert_eq!(from_bytes(b"PK\x03\x04\x14\0"), "application/zip");
        assert_eq!(from_bytes(b"\x7fELF\x02\x01\x01"), "application/x-executable");
        assert_eq!(from_bytes("plain words, ünïcode too\n".as_bytes()), TEXT);
        assert_eq!(from_bytes(&"日本語".as_bytes()[..7]), TEXT, "cut mid-character");
        assert_eq!(from_bytes(b"ab\0cd"), BINARY);
        assert_eq!(from_bytes(b"\xff\xfe\xfd\x80abc"), BINARY);
        assert_eq!(name("image/x-whatever"), "Image");
        assert_eq!(name(FOLDER), "Folder");
        assert_eq!(name("application/x-executable"), "Program");
    }
}
