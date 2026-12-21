//! Who keeps the screens on: apps that play a video ask over D-Bus
//! (`org.freedesktop.ScreenSaver`, and the portal's Inhibit), and a video in
//! full screen counts by itself. The compositor owns the idle timer; this
//! only tells it the list, now and then, so a dead shell cannot hold it.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use jelly_core::ipc::Request;
use zbus::{
    MatchRule, ObjectServer,
    blocking::{Connection, MessageIterator, connection::Builder},
    interface,
    message::{Header, Type},
    zvariant::{ObjectPath, Value},
};

use crate::link::Requests;

const NAME: &str = "org.freedesktop.ScreenSaver";
/// The portal's flags: suspend and idle both mean the screens stay on.
const SUSPEND_OR_IDLE: u32 = 4 | 8;
/// What the compositor forgets after a minute, so say it more often.
const REPEAT: Duration = Duration::from_secs(20);

struct Hold {
    cookie: u32,
    /// The bus name that asked, to let go when it leaves.
    owner: String,
    who: String,
}

/// The bookkeeping, without any bus in it.
#[derive(Default)]
pub struct Holds {
    last: u32,
    list: Vec<Hold>,
    /// A video plays in full screen.
    video: bool,
    /// Reel plays a film where it can be seen.
    film: bool,
}

impl Holds {
    const fn new() -> Self {
        Holds { last: 0, list: Vec::new(), video: false, film: false }
    }

    /// Cookies are never 0 and never in use twice.
    /// 0, holding nothing, once [`MOST_HOLDS`] are held.
    pub fn add(&mut self, owner: &str, who: &str) -> u32 {
        if self.list.len() >= MOST_HOLDS {
            return 0;
        }
        loop {
            self.last = self.last.wrapping_add(1).max(1);
            if !self.list.iter().any(|hold| hold.cookie == self.last) {
                break;
            }
        }
        let who = if who.is_empty() { "an app" } else { who };
        self.list.push(Hold { cookie: self.last, owner: owner.into(), who: who.into() });
        self.last
    }

    /// Only the one that asked can let go.
    pub fn remove(&mut self, owner: &str, cookie: u32) -> bool {
        let before = self.list.len();
        self.list.retain(|hold| !(hold.cookie == cookie && hold.owner == owner));
        self.list.len() != before
    }

    /// The app left the bus, so what it held is let go.
    pub fn drop_owner(&mut self, owner: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|hold| hold.owner != owner);
        self.list.len() != before
    }

    /// Names of what holds, once each.
    pub fn who(&self) -> Vec<String> {
        let mut who: Vec<String> = Vec::new();
        for name in self.list.iter().map(|hold| hold.who.as_str()) {
            if !who.iter().any(|known| known == name) {
                who.push(name.into());
            }
        }
        if self.film {
            who.push("Reel".into());
        }
        if self.video && who.is_empty() {
            who.push("a video in full screen".into());
        }
        who
    }
}

static HOLDS: Mutex<Holds> = Mutex::new(Holds::new());
/// Woken whenever the holds change, so the repeat sleeps while none are.
static CHANGED: std::sync::Condvar = std::sync::Condvar::new();
/// Holds at most at once: a looping app cannot grow the list for ever.
const MOST_HOLDS: usize = 64;
static COMPOSITOR: OnceLock<Requests> = OnceLock::new();

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Who keeps the screens on now, for the settings to show.
pub fn reasons() -> Vec<String> {
    holds().who()
}

/// Tells Jelly the list as it is.
fn tell() {
    CHANGED.notify_all();
    if let Some(requests) = COMPOSITOR.get() {
        requests.send(Request::KeepAwake(reasons()));
    }
}

/// A video plays in full screen, or stopped doing so. Music alone does not
/// count: the screens may lock while it plays in the background.
pub fn video(playing: bool) {
    let changed = std::mem::replace(&mut holds().video, playing) != playing;
    if changed {
        tell();
    }
}

/// Reel plays a film that can be seen, or stopped doing so.
pub fn film(playing: bool) {
    let changed = std::mem::replace(&mut holds().film, playing) != playing;
    if changed {
        tell();
    }
}

struct ScreenSaver;

fn sender(header: &Header<'_>) -> String {
    header.sender().map(|name| name.to_string()).unwrap_or_default()
}

#[interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn inhibit(&self, #[zbus(header)] header: Header<'_>, application: &str, _why: &str) -> u32 {
        let cookie = holds().add(&sender(&header), application);
        tell();
        cookie
    }

    fn un_inhibit(&self, #[zbus(header)] header: Header<'_>, cookie: u32) {
        if holds().remove(&sender(&header), cookie) {
            tell();
        }
    }

    // ponytail: the screens are never "active" (shown by a screensaver) here.
    fn get_active(&self) -> bool {
        false
    }

    // ponytail: no-op; a holding app is repeating this to stay awake, and
    // holding already does that. Add a compositor request if apps need more.
    fn simulate_user_activity(&self) {}
}

/// The portal's Inhibit. The portal frontend ends it with `Close` on the
/// request it made.
pub struct Inhibit;

struct Closing(u32, String);

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Closing {
    async fn close(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) {
        if holds().remove(&self.1, self.0) {
            tell();
        }
        if let Some(path) = header.path().map(|path| path.to_owned()) {
            let _ = server.remove::<Closing, _>(path).await;
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.Inhibit")]
impl Inhibit {
    async fn inhibit(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        handle: ObjectPath<'_>,
        app_id: &str,
        _window: &str,
        flags: u32,
        _options: HashMap<&str, Value<'_>>,
    ) {
        if flags & SUSPEND_OR_IDLE == 0 {
            return;
        }
        let owner = sender(&header);
        let cookie = holds().add(&owner, app_id);
        let _ = server.at(handle, Closing(cookie, owner)).await;
        tell();
    }
}

/// Serves `org.freedesktop.ScreenSaver` and lets go of what apps held when
/// they leave the bus. Held for as long as the shell runs.
pub fn serve(requests: Requests) -> Option<Connection> {
    let _ = COMPOSITOR.set(requests);
    let start = || {
        let bus = Builder::session()?
            .serve_at("/org/freedesktop/ScreenSaver", ScreenSaver)?
            .serve_at("/ScreenSaver", ScreenSaver)?
            .build()?;
        bus.request_name(NAME)?;
        zbus::Result::Ok(bus)
    };
    let bus = start().inspect_err(|error| log::warn!("no screen saver service: {error}")).ok()?;
    std::thread::spawn(|| {
        if let Err(error) = watch_leavers() {
            log::warn!("cannot see apps leave the bus: {error}");
        }
    });
    std::thread::spawn(|| {
        loop {
            let mut held = holds();
            while held.who().is_empty() {
                held = CHANGED.wait(held).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            // cost: the compositor forgets a hold after a minute and has no
            // way to ask; one wake each 20 s while something is held, none
            // while nothing is.
            let (held, _) =
                // cost: said above: every 20 s while held.
                CHANGED.wait_timeout(held, REPEAT).unwrap_or_else(|poisoned| poisoned.into_inner());
            let still = !held.who().is_empty();
            drop(held);
            if still {
                tell();
            }
        }
    });
    Some(bus)
}

fn watch_leavers() -> zbus::Result<()> {
    let bus = Connection::session()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .build();
    for signal in MessageIterator::for_match_rule(rule, &bus, None)? {
        let Ok((name, _old, new)) = signal?.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if new.is_empty() && name.starts_with(':') && holds().drop_owner(&name) {
            tell();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Holds;

    #[test]
    fn cookies_nest_and_belong_to_their_owner() {
        let mut holds = Holds::new();
        let a = holds.add(":1.5", "Firefox");
        let b = holds.add(":1.5", "Firefox");
        assert!(a != 0 && b != 0 && a != b);
        assert_eq!(holds.who(), ["Firefox"], "named once");
        assert!(!holds.remove(":1.9", a), "not by a stranger");
        assert!(holds.remove(":1.5", a));
        assert_eq!(holds.who(), ["Firefox"], "one is still held");
        assert!(holds.remove(":1.5", b));
        assert!(holds.who().is_empty());
        assert!(!holds.remove(":1.5", b), "twice is nothing");
    }

    #[test]
    fn a_film_in_reel_holds_until_it_stops() {
        let mut holds = Holds::new();
        holds.film = true;
        assert_eq!(holds.who(), ["Reel"]);
        holds.film = false;
        assert!(holds.who().is_empty());
    }

    #[test]
    fn a_looping_app_cannot_hold_for_ever_more() {
        let mut holds = Holds::new();
        for _ in 0..super::MOST_HOLDS {
            assert_ne!(holds.add(":1.5", "loop"), 0);
        }
        assert_eq!(holds.add(":1.5", "loop"), 0, "full: nothing held");
    }

    #[test]
    fn leaving_the_bus_lets_go() {
        let mut holds = Holds::new();
        holds.add(":1.5", "mpv");
        holds.add(":1.6", "Discord");
        assert!(holds.drop_owner(":1.5"));
        assert_eq!(holds.who(), ["Discord"]);
        assert!(!holds.drop_owner(":1.5"));
    }

    #[test]
    fn a_video_counts_only_when_nothing_else_is_named() {
        let mut holds = Holds::new();
        holds.video = true;
        assert_eq!(holds.who(), ["a video in full screen"]);
        holds.add(":1.5", "");
        assert_eq!(holds.who(), ["an app"]);
    }
}
