//! `jelly-shell --play [file or file:// URI]...` (what `jelly-reel.desktop`
//! runs for a video) asks the running shell to show them in Reel. The shell
//! serves the name on the session bus while it runs.

use std::path::PathBuf;

use zbus::{blocking::Connection, interface};

use crate::{
    fileops::clip::{from_uri, to_uri},
    link::{News, Teller},
};

const NAME: &str = "org.jelly.Reel";
const PATH: &str = "/org/jelly/Reel";

struct Reel {
    tell: Teller,
}

#[interface(name = "org.jelly.Reel")]
impl Reel {
    /// Opens the files in Reel: the first plays, the others replace it.
    /// None: just Reel, empty.
    fn open(&self, uris: Vec<String>) {
        let paths: Vec<PathBuf> = uris.iter().filter_map(|uri| from_uri(uri)).collect();
        let _ = self.tell.unbounded_send(News::Play(paths));
    }
}

/// Takes the name for as long as the connection is held.
pub fn serve(tell: Teller) -> Option<Connection> {
    let start = || {
        let bus = zbus::blocking::connection::Builder::session()?
            .serve_at(PATH, Reel { tell })?
            .build()?;
        bus.request_name(NAME)?;
        zbus::Result::Ok(bus)
    };
    start().inspect_err(|error| log::warn!("Reel cannot be asked to open files: {error}")).ok()
}

/// The client side: `--play` with what it was given. Nothing given opens
/// Reel empty.
pub fn open(args: &[String]) -> i32 {
    let uris: Vec<String> = args
        .iter()
        .filter_map(|arg| match arg.starts_with("file://") {
            true => Some(arg.clone()),
            false => std::path::absolute(arg).ok().map(|path| to_uri(&path)),
        })
        .collect();
    let call = || -> zbus::Result<()> {
        let bus = Connection::session()?;
        bus.call_method(Some(NAME), PATH, Some(NAME), "Open", &(uris,)).map(drop)
    };
    match call() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("jelly-shell: could not ask Reel to open it: {error}");
            1
        }
    }
}
