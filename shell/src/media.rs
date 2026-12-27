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
    /// Its cover, when the player keeps one on disk.
    pub art: Option<std::path::PathBuf>,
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
    // shortcut: only covers on disk; fetch http ones if players use them.
    let art = details.get("mpris:artUrl").and_then(|url| url.downcast_ref::<String>().ok());
    let art = art.as_deref().and_then(|url| url.strip_prefix("file://")).map(unescape);
    Some(Track {
        player: player.into(),
        title: title.filter(|title| !title.is_empty())?,
        artist: artist.unwrap_or_default(),
        playing: status == "Playing",
        art: art.map(Into::into),
    })
}

/// A URL's path as the file's own name: `%20` back to a space.
fn unescape(path: &str) -> String {
    let bytes = path.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.filter(|_| bytes[at] == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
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
        // cost: 80 ms once per burst of player signals, to read them as one.
        std::thread::sleep(std::time::Duration::from_millis(80));
        while woken.try_recv().is_ok() {}
    }
}

/// Where in the track it is and how long that is, in seconds, when the
/// player says so and lets it be moved. Blocks, so not for the main thread.
pub fn place(player: &str) -> Option<(f32, f32)> {
    let bus = Connection::session().ok()?;
    bool::try_from(property(&bus, player, "CanSeek")?).ok().filter(|can| *can)?;
    let details: HashMap<String, OwnedValue> =
        property(&bus, player, "Metadata")?.try_into().ok()?;
    // Some players say it unsigned.
    let long = details.get("mpris:length")?;
    let long = (long.downcast_ref::<i64>().ok())
        .or_else(|| long.downcast_ref::<u64>().ok().and_then(|long| long.try_into().ok()))?;
    let at = i64::try_from(property(&bus, player, "Position")?).ok()?;
    (long > 0).then(|| (at.clamp(0, long) as f32 / 1e6, long as f32 / 1e6))
}

/// Goes to this second of the track. Blocks, so not for the main thread.
pub fn seek(player: &str, to: f32) {
    // By how far, not to where: that needs no track number, which not every
    // player gives the same way.
    let gone = Connection::session().ok().and_then(|bus| {
        let now = i64::try_from(property(&bus, player, "Position")?).ok()?;
        let by = (f64::from(to) * 1e6) as i64 - now;
        bus.call_method(Some(player), PATH, Some(PLAYER), "Seek", &by).ok()
    });
    if gone.is_none() {
        log::warn!("the player did not move to {to:.0} s");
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_cover_url_becomes_its_file() {
        assert_eq!(super::unescape("/home/a/My%20Song%2B.png"), "/home/a/My Song+.png");
        assert_eq!(super::unescape("/a/100%"), "/a/100%", "a lone % stays");
    }
}
