//! Files on the clipboard, in the forms other file managers write and read:
//! `text/uri-list` for everyone, `x-special/gnome-copied-files` for GNOME
//! (which also says copy or cut), and KDE's cut marker beside the list.

use std::{os::unix::ffi::OsStrExt, path::PathBuf};

pub use jelly_ui::files::{escape, from_uri, to_uri, unescape};

pub const URI_LIST: &str = "text/uri-list";
pub const GNOME: &str = "x-special/gnome-copied-files";
pub const KDE_CUT: &str = "application/x-kde-cutselection";

/// Files copied or cut, to be pasted somewhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCopy {
    pub paths: Vec<PathBuf>,
    /// Pasting moves them instead of copying.
    pub cut: bool,
}

/// One URI a line, ended by CRLF as RFC 2483 says.
pub fn uri_list(paths: &[PathBuf]) -> String {
    paths.iter().map(|path| to_uri(path) + "\r\n").collect()
}

/// The files in a URI list; `None` when it names anything that is not a local
/// file (a web link, say), so it is pasted as text instead.
pub fn parse_uri_list(text: &str) -> Option<Vec<PathBuf>> {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let paths: Option<Vec<PathBuf>> = lines.map(from_uri).collect();
    paths.filter(|paths| !paths.is_empty())
}

pub fn gnome(copy: &FileCopy) -> String {
    let uris: Vec<String> = copy.paths.iter().map(|path| to_uri(path)).collect();
    format!("{}\n{}", if copy.cut { "cut" } else { "copy" }, uris.join("\n"))
}

pub fn parse_gnome(text: &str) -> Option<FileCopy> {
    let mut lines = text.lines();
    let cut = match lines.next()?.trim() {
        "cut" => true,
        "copy" => false,
        _ => return None,
    };
    Some(FileCopy { paths: parse_uri_list(&lines.collect::<Vec<_>>().join("\n"))?, cut })
}

/// KDE writes "1" beside the list when the files were cut.
pub fn parse_kde_cut(bytes: &[u8]) -> bool {
    bytes.first() == Some(&b'1')
}

/// Every kind the copy is offered as, text last for apps that only paste text.
pub const OFFERS: [&str; 6] =
    [GNOME, URI_LIST, KDE_CUT, "text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// What to send for one of [`OFFERS`].
pub fn bytes(copy: &FileCopy, kind: &str) -> Vec<u8> {
    match kind {
        GNOME => gnome(copy).into_bytes(),
        URI_LIST => uri_list(&copy.paths).into_bytes(),
        KDE_CUT => {
            if copy.cut {
                b"1".to_vec()
            } else {
                b"0".to_vec()
            }
        }
        _ => {
            let lines: Vec<&[u8]> = copy.paths.iter().map(|p| p.as_os_str().as_bytes()).collect();
            lines.join(&b'\n')
        }
    }
}

/// Reads what another app offered: GNOME's list first (it says cut), then a
/// URI list with KDE's marker. `fetch` reads one kind from the offer.
pub fn read(kinds: &[String], mut fetch: impl FnMut(&str) -> Option<Vec<u8>>) -> Option<FileCopy> {
    let has = |kind: &str| kinds.iter().any(|offered| offered == kind);
    if has(GNOME)
        && let Some(copy) = fetch(GNOME).and_then(|b| parse_gnome(&String::from_utf8_lossy(&b)))
    {
        return Some(copy);
    }
    if !has(URI_LIST) {
        return None;
    }
    let paths = parse_uri_list(&String::from_utf8_lossy(&fetch(URI_LIST)?))?;
    let cut = has(KDE_CUT) && fetch(KDE_CUT).is_some_and(|b| parse_kde_cut(&b));
    Some(FileCopy { paths, cut })
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};

    use super::*;

    fn odd() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/home/a/My Files/100% done #1?.txt"),
            PathBuf::from("/tmp/日本語 ünïcode"),
            PathBuf::from(OsString::from_vec(b"/tmp/not\xffutf8\n".to_vec())),
        ]
    }

    #[test]
    fn a_uri_list_round_trips_and_web_links_are_not_files() {
        let paths = odd();
        let text = uri_list(&paths);
        assert!(text.ends_with("\r\n"));
        assert_eq!(parse_uri_list(&text), Some(paths));
        assert_eq!(parse_uri_list("# comment\r\nfile:///a\r\n\r\n"), Some(vec!["/a".into()]));
        assert_eq!(parse_uri_list("file:///a\nhttps://x.org/"), None);
        assert_eq!(parse_uri_list(""), None);
    }

    #[test]
    fn gnome_and_kde_forms_say_copy_or_cut() {
        for cut in [false, true] {
            let copy = FileCopy { paths: odd(), cut };
            assert_eq!(parse_gnome(&gnome(&copy)), Some(copy.clone()));
            let kinds: Vec<String> = OFFERS.iter().map(|k| k.to_string()).collect();
            assert_eq!(read(&kinds, |kind| Some(bytes(&copy, kind))), Some(copy.clone()));
            // As Dolphin offers it: a list and the marker, no GNOME form.
            let kde = [URI_LIST.to_string(), KDE_CUT.to_string()];
            assert_eq!(read(&kde, |kind| Some(bytes(&copy, kind))), Some(copy.clone()));
        }
        assert_eq!(gnome(&FileCopy { paths: vec!["/a".into()], cut: true }), "cut\nfile:///a");
        assert_eq!(parse_gnome("move\nfile:///a"), None);
        let text = ["text/plain".to_string()];
        assert_eq!(read(&text, |_| Some(b"file:///a".to_vec())), None, "plain text stays text");
        let copy = FileCopy { paths: vec!["/a".into(), "/b".into()], cut: false };
        assert_eq!(bytes(&copy, "text/plain"), b"/a\n/b");
    }
}
