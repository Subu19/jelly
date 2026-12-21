//! One Reel at a time: the first takes the name `org.jelly.Reel` on the
//! session bus; a second, started to play a file, hands it over and ends.

use std::path::PathBuf;

use futures::channel::mpsc::UnboundedSender;
use zbus::{
    blocking::Connection,
    fdo::{RequestNameFlags, RequestNameReply},
    interface,
};

use crate::fileops::clip::{from_uri, to_uri};

const NAME: &str = "org.jelly.Reel";
const PATH: &str = "/org/jelly/Reel";

struct Reel {
    play: UnboundedSender<Vec<PathBuf>>,
}

#[interface(name = "org.jelly.Reel")]
impl Reel {
    /// Plays the last of these files. None: just brings Reel forward.
    fn open(&self, uris: Vec<String>) {
        let paths: Vec<PathBuf> = uris.iter().filter_map(|uri| from_uri(uri)).collect();
        let _ = self.play.unbounded_send(paths);
    }
}

pub enum Taken {
    /// This Reel has the name, for as long as the connection is held.
    Ours(Connection),
    /// Another Reel runs.
    Elsewhere,
    /// No session bus: this Reel runs alone, unasked.
    Alone,
}

pub fn serve(play: UnboundedSender<Vec<PathBuf>>) -> Taken {
    let start = || {
        let bus = zbus::blocking::connection::Builder::session()?
            .serve_at(PATH, Reel { play })?
            .build()?;
        let reply = bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())?;
        zbus::Result::Ok((bus, reply))
    };
    match start() {
        Ok((bus, RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)) => {
            Taken::Ours(bus)
        }
        Ok(_) => Taken::Elsewhere,
        Err(error) => {
            log::warn!("Reel cannot be asked to open files: {error}");
            Taken::Alone
        }
    }
}

/// The file or `file://` URI as a path.
pub fn path(arg: &str) -> Option<PathBuf> {
    match arg.starts_with("file://") {
        true => from_uri(arg),
        false => std::path::absolute(arg).ok(),
    }
}

/// Hands the files to the Reel that runs.
pub fn open(args: &[String]) -> i32 {
    let uris: Vec<String> = args.iter().filter_map(|arg| path(arg)).map(|p| to_uri(&p)).collect();
    let call = || -> zbus::Result<()> {
        let bus = Connection::session()?;
        bus.call_method(Some(NAME), PATH, Some(NAME), "Open", &(uris,)).map(drop)
    };
    match call() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("jelly-reel: could not ask Reel to open it: {error}");
            1
        }
    }
}
