//! Files as the desktop's file manager: the shell answers
//! `org.freedesktop.FileManager1`, which browsers call for "Show in
//! folder", and `jelly-shell --open` (what `jelly-files.desktop` runs for
//! a folder) calls the same.

use std::path::PathBuf;

use zbus::{blocking::Connection, interface};

use crate::{
    appimage::Offer,
    fileops::clip::from_uri,
    link::{News, Teller},
};

const NAME: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";

struct FileManager {
    tell: Teller,
}

impl FileManager {
    fn show(&self, uris: Vec<String>, items: bool) {
        let paths: Vec<PathBuf> = uris.iter().filter_map(|uri| from_uri(uri)).collect();
        if !paths.is_empty() {
            let _ = self.tell.unbounded_send(News::ShowFiles { paths, items });
        }
    }
}

#[interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, _startup_id: &str) {
        self.show(uris, false);
    }

    fn show_items(&self, uris: Vec<String>, _startup_id: &str) {
        self.show(uris, true);
    }

    // shortcut: shows the item chosen, without opening its properties.
    fn show_item_properties(&self, uris: Vec<String>, _startup_id: &str) {
        self.show(uris, true);
    }
}

/// Jelly's own, on the same connection: what FileManager1 has no word for.
struct Installer {
    tell: Teller,
}

#[interface(name = "org.jelly.Files")]
impl Installer {
    fn install(&self, uri: String) {
        if let Some(path) = from_uri(&uri) {
            let _ = self.tell.unbounded_send(News::Offer(path, Offer::Install));
        }
    }
}

/// Takes the name for as long as the connection is held. Another file
/// manager that has it keeps it.
pub fn serve(tell: Teller) -> Option<Connection> {
    let start = || {
        let bus = zbus::blocking::connection::Builder::session()?
            .serve_at(PATH, FileManager { tell: tell.clone() })?
            .serve_at(PATH, Installer { tell })?
            .build()?;
        bus.request_name(NAME)?;
        zbus::Result::Ok(bus)
    };
    start().inspect_err(|error| log::warn!("Files is not the file manager: {error}")).ok()
}

/// `jelly-shell --open [path or file:// URI]...`: folders open in Files,
/// files are shown chosen in theirs. Nothing given: the home folder.
pub fn open(args: &[String]) -> i32 {
    let mut paths: Vec<PathBuf> = args
        .iter()
        .filter_map(|arg| match arg.starts_with("file://") {
            true => from_uri(arg),
            false => std::path::absolute(arg).ok(),
        })
        .collect();
    if args.is_empty() {
        paths.extend(std::env::var_os("HOME").map(PathBuf::from));
    }
    let (folders, items): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.into_iter().partition(|p| p.is_dir());
    let uris = |paths: Vec<PathBuf>| -> Vec<String> {
        paths.iter().map(|p| crate::fileops::clip::to_uri(p)).collect()
    };
    let call = |method: &str, paths: Vec<PathBuf>| {
        if paths.is_empty() {
            return Ok(());
        }
        let bus = Connection::session()?;
        bus.call_method(Some(NAME), PATH, Some(NAME), method, &(uris(paths), "")).map(drop)
    };
    match call("ShowFolders", folders).and_then(|()| call("ShowItems", items)) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("jelly-shell: could not ask Files to open it: {error}");
            1
        }
    }
}

/// `jelly-shell --install FILE` (what `jelly-appimage.desktop` runs).
pub fn install(args: &[String]) -> i32 {
    let Some(arg) = args.first() else { return 1 };
    let path = match arg.starts_with("file://") {
        true => from_uri(arg),
        false => std::path::absolute(arg).ok(),
    };
    let Some(path) = path else { return 1 };
    let call = Connection::session().and_then(|bus| {
        let uri = crate::fileops::clip::to_uri(&path);
        bus.call_method(Some(NAME), PATH, Some("org.jelly.Files"), "Install", &uri).map(drop)
    });
    match call {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("jelly-shell: could not ask to install it: {error}");
            1
        }
    }
}
