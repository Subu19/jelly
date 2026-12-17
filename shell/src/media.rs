//! What plays, from any player that speaks MPRIS.

use std::collections::HashMap;

use jelly_core::desktop::Adjust;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    message::Type,
    zvariant::OwnedValue,
};

use crate::link::{News, Teller};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Its name on the bus.
    pub player: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

fn property(bus: &Connection, player: &str, name: &str) -> Option<OwnedValue> {
    let reply = bus.call_method(Some(player), PATH, Some(PROPERTIES), "Get", &(PLAYER, name));
    reply.ok()?.body().deserialize().ok()
}

fn track(bus: &Connection, player: &str) -> Option<Track> {
    let status = String::try_from(property(bus, player, "PlaybackStatus")?).ok()?;
    let details: HashMap<String, OwnedValue> =
        property(bus, player, "Metadata")?.try_into().ok()?;
    let title = details.get("xesam:title").and_then(|title| title.downcast_ref::<String>().ok());
    let artist = details.get("xesam:artist").and_then(|artists| {
        let artists = artists.try_clone().ok()?;
        Vec::<String>::try_from(artists).ok()?.into_iter().next()
    });
    Some(Track {
        player: player.into(),
        title: title.filter(|title| !title.is_empty())?,
        artist: artist.unwrap_or_default(),
        playing: status == "Playing",
    })
}

/// The one that plays, else one that is paused.
fn current(bus: &Connection) -> Option<Track> {
    let names = DBusProxy::new(bus).ok()?.list_names().ok()?;
    let players = names.iter().filter(|name| name.starts_with(PREFIX));
    let mut tracks: Vec<Track> = players.filter_map(|player| track(bus, player)).collect();
    tracks.sort_by_key(|track| !track.playing);
    tracks.into_iter().next()
}

pub fn watch(tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = listen(&tell) {
            log::warn!("no music controls: {error}");
        }
    });
}

fn listen(tell: &Teller) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let changes =
        MatchRule::builder().msg_type(Type::Signal).interface(PROPERTIES)?.path(PATH)?.build();
    let comings = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg0ns("org.mpris.MediaPlayer2")?
        .build();
    let (wake, woken) = std::sync::mpsc::channel();
    for rule in [changes, comings] {
        let (signals, wake) = (MessageIterator::for_match_rule(rule, &bus, None)?, wake.clone());
        std::thread::spawn(move || {
            signals.into_iter().all(|_| wake.send(()).is_ok());
        });
    }
    let mut last = None;
    loop {
        let now = current(&bus);
        if now != last {
            last = now.clone();
            if tell.unbounded_send(News::Track(now)).is_err() {
                return Ok(());
            }
        }
        if woken.recv().is_err() {
            return Ok(());
        }
        // Players send several changes at once.
        std::thread::sleep(std::time::Duration::from_millis(80));
        while woken.try_recv().is_ok() {}
    }
}

/// Blocks, so not for the main thread.
pub fn control(what: Adjust, track: &Track) {
    let method = match what {
        Adjust::PlayPause => "PlayPause",
        Adjust::NextTrack => "Next",
        Adjust::PreviousTrack => "Previous",
        _ => return,
    };
    let call = Connection::session().and_then(|bus| {
        bus.call_method(Some(track.player.as_str()), PATH, Some(PLAYER), method, &()).map(drop)
    });
    if let Err(error) = call {
        log::warn!("{} did not listen: {error}", track.player);
    }
}
