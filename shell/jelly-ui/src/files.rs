//! Files as apps name them to each other and to people: `file://` URIs and
//! sizes.

use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// Bytes a URI keeps as they are; everything else is `%XX`.
fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(&byte)
}

/// A path as it is written in a URI or a `.trashinfo` file: any byte, even
/// one that is not UTF-8, survives.
pub fn escape(path: &Path) -> String {
    let mut out = String::new();
    for &byte in path.as_os_str().as_bytes() {
        if plain(byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The other way; `None` for a broken escape.
pub fn unescape(text: &str) -> Option<PathBuf> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    Some(PathBuf::from(OsString::from_vec(out)))
}

pub fn to_uri(path: &Path) -> String {
    format!("file://{}", escape(path))
}

/// Only local files: `file:///x` or `file://localhost/x`.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    rest.starts_with('/').then(|| unescape(rest)).flatten()
}

/// A size as people read it: "1.4 GB".
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut size, mut unit) = (bytes as f64, 0);
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        (size, unit) = (size / 1000.0, unit + 1);
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if size < 10.0 => format!("{size:.1} {}", UNITS[unit]),
        _ => format!("{size:.0} {}", UNITS[unit]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_escape_and_come_back_whatever_the_name() {
        assert_eq!(to_uri(Path::new("/a b/c%d")), "file:///a%20b/c%25d");
        for path in [
            PathBuf::from("/home/a/My Files/100% done #1?.txt"),
            PathBuf::from("/tmp/日本語 ünïcode"),
            PathBuf::from(OsString::from_vec(b"/tmp/not\xffutf8\n".to_vec())),
        ] {
            assert_eq!(from_uri(&to_uri(&path)), Some(path.clone()), "{path:?}");
        }
        assert_eq!(from_uri("file://localhost/x%2Fy"), Some(PathBuf::from("/x/y")));
        assert_eq!(from_uri("https://example.com/x"), None);
        assert_eq!(from_uri("file://otherhost/x"), None);
        assert_eq!(unescape("bad%zz"), None);
        assert_eq!(unescape("cut%2"), None);
    }
}
