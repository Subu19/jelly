//! One Reel at a time: the first takes the name `org.jelly.Reel` on the
//! session bus; a second, started to play files, hands them over and ends.
//! The same connection serves Reel's media controls ([`super::mpris`]).

use std::path::PathBuf;

use futures::channel::mpsc::UnboundedSender;
use zbus::{blocking::Connection, fdo::RequestNameFlags, interface};

use super::mpris::{self, Asked};
use jelly_ui::files::{from_uri, to_uri};

const NAME: &str = "org.jelly.Reel";
const PATH: &str = "/org/jelly/Reel";

struct Reel {
    play: UnboundedSender<Vec<PathBuf>>,
}

#[interface(name = "org.jelly.Reel")]
impl Reel {
    /// Adds these files to the playlist, in their order. None: just brings
    /// Reel forward.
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

pub fn serve(play: UnboundedSender<Vec<PathBuf>>, asked: UnboundedSender<Asked>) -> Taken {
    let start = || -> zbus::Result<Option<Connection>> {
        let bus = zbus::blocking::connection::Builder::session()?
            .serve_at(PATH, Reel { play })?
            .serve_at(mpris::PATH, mpris::Root { asked: asked.clone() })?
            .serve_at(mpris::PATH, mpris::Control { asked })?
            .build()?;
        // Taken by another Reel is an error to zbus.
        match bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()) {
            Ok(_) => Ok(Some(bus)),
            Err(zbus::Error::NameTaken) => Ok(None),
            Err(error) => Err(error),
        }
    };
    match start() {
        Ok(Some(bus)) => {
            // Without the controls' name Reel still plays; the island
            // just does not see it.
            match bus.request_name(mpris::NAME) {
                Ok(_) => mpris::start(bus.clone()),
                Err(error) => log::warn!("reel: no media controls: {error}"),
            }
            Taken::Ours(bus)
        }
        Ok(None) => Taken::Elsewhere,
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
