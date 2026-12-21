//! Reel's media controls: `org.mpris.MediaPlayer2.jelly-reel` on the
//! session bus, the door every player opens, so the island's controls and
//! the media keys drive it. Served on the same connection as `org.jelly.Reel`
//! ([`super::bus`]); the window tells it what plays ([`tell`]), and a
//! thread sends the changes on (`PropertiesChanged`, `Seeked`).

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, mpsc},
    time::{Duration, Instant},
};

use futures::channel::mpsc::UnboundedSender;
use zbus::{
    blocking::Connection,
    interface,
    zvariant::{ObjectPath, OwnedObjectPath, Value},
};

pub const NAME: &str = "org.mpris.MediaPlayer2.jelly-reel";
pub const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// What the controls ask of the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Forward (or back, below zero) by this many microseconds.
    Seek(i64),
    /// To this many microseconds.
    SetPosition(i64),
    Rate(f64),
    Raise,
}

/// What plays, as the window last told it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// "Playing", "Paused" or "Stopped".
    pub status: &'static str,
    /// Counts films, so each has its own track id.
    pub track: u64,
    pub title: String,
    pub artist: Option<String>,
    pub length: Option<Duration>,
    /// Its cover, a `file://` URL.
    pub art: Option<String>,
    pub rate: f64,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    /// Where it was when told; it moves on from `since` while it plays.
    pub at: Duration,
    pub since: Option<Instant>,
}

impl Now {
    fn position(&self) -> Duration {
        match (self.status, self.since) {
            ("Playing", Some(since)) => self.at + since.elapsed().mul_f64(self.rate.max(0.0)),
            _ => self.at,
        }
    }

    /// The properties that differ from `old`, by name; where it is is not
    /// one, as MPRIS asks.
    fn changed(&self, old: &Now) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.status != old.status {
            names.push("PlaybackStatus");
        }
        let track = |now: &Now| {
            (now.track, now.title.clone(), now.artist.clone(), now.length, now.art.clone())
        };
        if track(self) != track(old) {
            names.push("Metadata");
        }
        if self.rate != old.rate {
            names.push("Rate");
        }
        if self.can_next != old.can_next {
            names.push("CanGoNext");
        }
        if self.can_previous != old.can_previous {
            names.push("CanGoPrevious");
        }
        if self.can_seek != old.can_seek {
            names.push("CanSeek");
        }
        names
    }
}

fn micros(at: Duration) -> i64 {
    i64::try_from(at.as_micros()).unwrap_or(i64::MAX)
}

static NOW: Mutex<Option<Now>> = Mutex::new(None);
static TOLD: OnceLock<mpsc::Sender<Change>> = OnceLock::new();

enum Change {
    Properties(Vec<&'static str>),
    Seeked(i64),
}

fn now() -> Now {
    NOW.lock()
        .ok()
        .and_then(|now| now.clone())
        .unwrap_or(Now { status: "Stopped", ..Now::default() })
}

/// Tells the controls what plays now. Only what changed goes out; the
/// window calls it on every change of its own, and most change nothing.
pub fn tell(new: Now, seeked: bool) {
    let Ok(mut kept) = NOW.lock() else { return };
    let old = kept.clone().unwrap_or(Now { status: "Stopped", ..Now::default() });
    let names = new.changed(&old);
    let at = micros(new.at);
    *kept = Some(new);
    drop(kept);
    let Some(told) = TOLD.get() else { return };
    if !names.is_empty() {
        let _ = told.send(Change::Properties(names));
    }
    if seeked {
        let _ = told.send(Change::Seeked(at));
    }
}

/// Starts sending the changes on `bus`, which serves [`Root`] and
/// [`Control`] at [`PATH`].
pub fn start(bus: Connection) {
    let (told, changes) = mpsc::channel::<Change>();
    if TOLD.set(told).is_err() {
        return;
    }
    // cost: none while nothing changes: it sleeps on the channel, woken by
    // the window for a new film, a play or pause, a seek. Ends with Reel.
    let spawned = std::thread::Builder::new().name("reel-mpris".into()).spawn(move || {
        for change in changes {
            let sent = match change {
                Change::Properties(names) => {
                    let now = now();
                    let values: HashMap<&str, Value> =
                        names.into_iter().map(|name| (name, property(&now, name))).collect();
                    let gone: Vec<&str> = Vec::new();
                    bus.emit_signal(
                        None::<&str>,
                        PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(PLAYER, values, gone),
                    )
                }
                Change::Seeked(at) => bus.emit_signal(None::<&str>, PATH, PLAYER, "Seeked", &(at,)),
            };
            if let Err(error) = sent {
                log::warn!("reel: the media controls did not hear: {error}");
            }
        }
    });
    if let Err(error) = spawned {
        log::warn!("reel: no media controls: {error}");
    }
}

fn property(now: &Now, name: &str) -> Value<'static> {
    match name {
        "PlaybackStatus" => Value::from(now.status),
        "Metadata" => Value::from(metadata(now)),
        "Rate" => Value::from(now.rate),
        "CanGoNext" => Value::from(now.can_next),
        "CanGoPrevious" => Value::from(now.can_previous),
        _ => Value::from(now.can_seek),
    }
}

fn track_id(now: &Now) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("/org/jelly/Reel/track/{}", now.track)).unwrap_or_else(|_| {
        ObjectPath::from_static_str_unchecked("/org/mpris/MediaPlayer2/TrackList/NoTrack")
    })
}

fn metadata(now: &Now) -> HashMap<String, Value<'static>> {
    let mut map = HashMap::new();
    if now.status == "Stopped" {
        let none =
            ObjectPath::from_static_str_unchecked("/org/mpris/MediaPlayer2/TrackList/NoTrack");
        map.insert("mpris:trackid".into(), Value::from(none));
        return map;
    }
    map.insert("mpris:trackid".into(), Value::from(track_id(now)));
    map.insert("xesam:title".into(), Value::from(now.title.clone()));
    if let Some(artist) = &now.artist {
        map.insert("xesam:artist".into(), Value::from(vec![artist.clone()]));
    }
    if let Some(length) = now.length {
        map.insert("mpris:length".into(), Value::from(micros(length)));
    }
    if let Some(art) = &now.art {
        map.insert("mpris:artUrl".into(), Value::from(art.clone()));
    }
    map
}

/// `org.mpris.MediaPlayer2`: who Reel is.
pub struct Root {
    pub asked: UnboundedSender<Asked>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        let _ = self.asked.unbounded_send(Asked::Raise);
    }

    /// Reel is closed with its window, not from the bar.
    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        "Reel"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        super::APP_ID
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".into()]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// `org.mpris.MediaPlayer2.Player`: play, pause, next, seek, and what plays.
pub struct Control {
    pub asked: UnboundedSender<Asked>,
}

impl Control {
    fn ask(&self, asked: Asked) {
        let _ = self.asked.unbounded_send(asked);
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Control {
    fn next(&self) {
        self.ask(Asked::Next)
    }

    fn previous(&self) {
        self.ask(Asked::Previous)
    }

    fn pause(&self) {
        self.ask(Asked::Pause)
    }

    fn play_pause(&self) {
        self.ask(Asked::PlayPause)
    }

    fn stop(&self) {
        self.ask(Asked::Stop)
    }

    fn play(&self) {
        self.ask(Asked::Play)
    }

    fn seek(&self, offset: i64) {
        self.ask(Asked::Seek(offset))
    }

    fn set_position(&self, track_id: OwnedObjectPath, position: i64) {
        // One for another film is old news, as MPRIS says.
        if *track_id == track_id_now() && position >= 0 {
            self.ask(Asked::SetPosition(position))
        }
    }

    /// Opening by URL is for Reel's own door, `org.jelly.Reel`.
    fn open_uri(&self, _uri: String) {}

    #[zbus(property)]
    fn playback_status(&self) -> String {
        now().status.into()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        now().rate
    }

    #[zbus(property)]
    fn set_rate(&mut self, rate: f64) {
        // Zero means pause, as MPRIS says.
        if rate == 0.0 {
            self.ask(Asked::Pause)
        } else if rate.is_finite() {
            self.ask(Asked::Rate(rate))
        }
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        super::engine::SPEEDS[0]
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        super::engine::SPEEDS[super::engine::SPEEDS.len() - 1]
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        metadata(&now())
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        micros(now().position())
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        now().can_next
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        now().can_previous
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        now().status != "Stopped"
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        now().status != "Stopped"
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        now().can_seek
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

fn track_id_now() -> ObjectPath<'static> {
    track_id(&now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_goes_out_and_never_the_clock() {
        let old = Now { status: "Playing", title: "Sea".into(), rate: 1.0, ..Now::default() };
        let moved = Now { at: Duration::from_secs(9), since: Some(Instant::now()), ..old.clone() };
        assert!(moved.changed(&old).is_empty(), "where it is is asked, not told");
        let paused = Now { status: "Paused", ..old.clone() };
        assert_eq!(paused.changed(&old), ["PlaybackStatus"]);
        let next = Now { track: 1, title: "Sky".into(), can_next: true, ..old.clone() };
        assert_eq!(next.changed(&old), ["Metadata", "CanGoNext"]);
    }

    #[test]
    fn the_position_moves_on_only_while_playing() {
        let since = Some(Instant::now() - Duration::from_secs(2));
        let at = Duration::from_secs(10);
        let playing = Now { status: "Playing", rate: 2.0, at, since, ..Now::default() };
        assert!(playing.position() >= Duration::from_secs(14));
        let paused = Now { status: "Paused", ..playing };
        assert_eq!(paused.position(), at);
    }

    #[test]
    fn metadata_names_the_film_in_microseconds() {
        let now = Now {
            status: "Playing",
            track: 3,
            title: "Sea".into(),
            artist: Some("Waves".into()),
            length: Some(Duration::from_secs(2)),
            ..Now::default()
        };
        let map = metadata(&now);
        assert_eq!(map.get("mpris:length"), Some(&Value::from(2_000_000i64)));
        assert_eq!(map.get("xesam:title"), Some(&Value::from("Sea")));
        assert_eq!(
            map.get("mpris:trackid"),
            Some(&Value::from(ObjectPath::try_from("/org/jelly/Reel/track/3").unwrap()))
        );
        let stopped = metadata(&Now { status: "Stopped", ..now });
        assert_eq!(stopped.len(), 1, "only the no-track id");
    }
}
