//! Answers the desktop portal for what only the desktop can do: pictures of
//! the screen, so tools like Flameshot work in Jelly, and screen sharing,
//! for video calls and recorders.
//!
//! Sharing: the app asks, Jelly's chooser shows the monitors and windows,
//! and the compositor streams the chosen one to PipeWire for as long as the
//! connection we hold for it is open. The pill shows a dot meanwhile, which
//! stops it.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use jelly_core::ipc::{CastInfo, CastTarget, Reply, Request, WindowInfo};
use zbus::{
    blocking::{Connection, connection::Builder},
    interface,
    message::Header,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::link::{News, Requests, Teller};

const NAME: &str = "org.freedesktop.impl.portal.desktop.jelly";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SESSION: &str = "org.freedesktop.impl.portal.Session";
/// Long enough for a frame on a busy screen.
const WAIT: Duration = Duration::from_secs(3);

struct Screenshot {
    requests: Requests,
}

/// The portal's answers: done, cancelled by the user, and failed.
const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

/// What can be shared, as the portal counts: monitors and windows.
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
/// How the pointer shows: not at all, or drawn into the picture.
const HIDDEN: u32 = 1;
const EMBEDDED: u32 = 2;
/// Restore data of ours carries this name and version.
const VENDOR: &str = "jelly";

#[interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Screenshot {
    async fn screenshot(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: HashMap<&str, Value<'_>>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        // The wait for the file goes to a thread: this executor serves every
        // other portal call meanwhile.
        let (send, taken) = futures::channel::oneshot::channel();
        let requests = self.requests.clone();
        std::thread::spawn(move || send.send(Screenshot::take(&requests)));
        let Some(path) = taken.await.ok().flatten() else { return (FAILED, HashMap::new()) };
        let uri = Value::from(format!("file://{}", path.display()));
        let mut results = HashMap::new();
        if let Ok(uri) = OwnedValue::try_from(uri) {
            results.insert("uri".to_string(), uri);
        }
        // The app copies it at once; the file need not stay.
        std::thread::spawn(move || {
            // cost: one sleeping thread per screenshot, gone after 2 minutes.
            std::thread::sleep(Duration::from_secs(120));
            let _ = std::fs::remove_file(path);
        });
        (DONE, results)
    }

    // ponytail: no colour picker yet; apps get "cancelled".
    fn pick_color(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: HashMap<&str, Value<'_>>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        (FAILED, HashMap::new())
    }

    // The portal spec spells it in lower case; zbus would say `Version`.
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}

impl Screenshot {
    /// Asks Jelly for a picture of the monitor in use, and waits for it.
    fn take(requests: &Requests) -> Option<PathBuf> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
        let path = Path::new(&dir).join(format!("jelly-screenshot-{}.png", stamp.as_millis()));
        requests.send(Request::Screenshot(path.clone()));
        // Jelly writes it whole and then names it, so seen is finished.
        let start = Instant::now();
        while start.elapsed() < WAIT {
            if path.exists() {
                return Some(path);
            }
            // cost: Jelly does not say when the file is there; every 15 ms on
            // a thread of its own, for at most WAIT, once per screenshot asked.
            std::thread::sleep(Duration::from_millis(15));
        }
        log::warn!("no screenshot for the portal");
        None
    }
}

// Screen sharing

/// What an app asked for in one session, and what it got.
#[derive(Default)]
struct Asked {
    types: u32,
    cursor: u32,
    persist: u32,
    /// From an earlier share the user allowed to be remembered.
    restore: Option<String>,
    /// One connection to the compositor per stream: closing it ends it.
    links: Vec<UnixStream>,
    shown: Vec<CastTarget>,
}

/// Every session of every app, by its object path. Shared with the pill,
/// whose dot stops them all.
#[derive(Clone, Default)]
pub struct Sharing(Arc<Mutex<HashMap<String, Asked>>>);

impl Sharing {
    /// A session that may come to share: a share's own, or a remote
    /// desktop's, which asks for the screen on the session it already has.
    pub(crate) fn open(&self, key: &str) {
        self.0.lock().unwrap().insert(key.to_string(), Asked::default());
    }

    /// Whether the session asked for something to see.
    pub(crate) fn wanted(&self, key: &str) -> bool {
        self.0.lock().unwrap().get(key).is_some_and(|asked| asked.types != 0)
    }

    /// Forgets a session and ends its streams.
    pub(crate) fn end(&self, key: &str) {
        let asked = self.0.lock().unwrap().remove(key);
        for link in asked.iter().flat_map(|asked| &asked.links) {
            let _ = link.shutdown(Shutdown::Both);
        }
    }

    /// Ends every share. Each session then closes as if the compositor had
    /// ended it.
    pub fn stop_all(&self) {
        let sessions = self.0.lock().unwrap();
        for link in sessions.values().flat_map(|asked| &asked.links) {
            let _ = link.shutdown(Shutdown::Both);
        }
    }

    pub(crate) fn shown(&self) -> Vec<CastTarget> {
        let sessions = self.0.lock().unwrap();
        sessions.values().flat_map(|asked| asked.shown.clone()).collect()
    }
}

struct ScreenCast {
    sharing: Sharing,
    tell: Teller,
}

/// The session object the portal talks to while a share lasts.
struct ShareSession {
    key: String,
    sharing: Sharing,
    tell: Teller,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl ShareSession {
    /// The app is done: its streams end.
    async fn close(&self, #[zbus(connection)] bus: &zbus::Connection) {
        self.sharing.end(&self.key);
        let _ = self.tell.unbounded_send(News::Sharing(self.sharing.shown()));
        // Not from inside its own call: the object is busy with it.
        let (bus, key) = (Connection::from(bus.clone()), self.key.clone());
        std::thread::spawn(move || bus.object_server().remove::<ShareSession, _>(key.as_str()));
    }

    #[zbus(signal)]
    async fn closed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    // The portal spec spells it in lower case; zbus would say `Version`.
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

fn number(options: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    u32::try_from(&**options.get(key)?).ok()
}

/// The text inside restore data, if it is ours.
pub(crate) fn restore_text(value: &Value) -> Option<String> {
    let Value::Structure(fields) = value else { return None };
    let fields = fields.fields();
    let ours = matches!(fields.first(), Some(Value::Str(vendor)) if vendor.as_str() == VENDOR);
    let current = matches!(fields.get(1), Some(Value::U32(1)));
    fn text(value: &Value) -> Option<String> {
        match value {
            Value::Str(text) => Some(text.to_string()),
            Value::Value(inner) => text(inner),
            _ => None,
        }
    }
    text(fields.get(2)?).filter(|_| ours && current)
}

/// What was shared, to be found again next time: the monitor by its name,
/// a window by its app, since window numbers do not outlive the session.
fn remember(shown: &[CastTarget], windows: &[WindowInfo]) -> String {
    let line = |target: &CastTarget| match target {
        CastTarget::Monitor(name) => format!("monitor:{name}"),
        CastTarget::Window(id) => {
            let app = windows.iter().find(|w| w.id == *id).map_or("", |w| w.app_id.as_str());
            format!("window:{app}")
        }
    };
    shown.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// What was remembered, if all of it is still there: the first window of
/// the app it was, a monitor of that name.
fn recall(text: &str, monitors: &[String], windows: &[WindowInfo]) -> Option<Vec<CastTarget>> {
    let find = |line: &str| match line.split_once(':')? {
        ("monitor", name) => {
            monitors.iter().any(|m| m == name).then(|| CastTarget::Monitor(name.into()))
        }
        ("window", app) if !app.is_empty() => {
            windows.iter().find(|w| w.app_id == app).map(|w| CastTarget::Window(w.id))
        }
        _ => None,
    };
    let found: Option<Vec<_>> = text.lines().map(find).collect();
    found.filter(|found| !found.is_empty())
}

/// What the portal hands the app for each stream.
fn stream_properties(target: &CastTarget, info: &CastInfo) -> HashMap<String, OwnedValue> {
    let mut properties = HashMap::new();
    let mut put = |key: &str, value: Value| {
        if let Ok(value) = OwnedValue::try_from(value) {
            properties.insert(key.to_string(), value);
        }
    };
    put("size", Value::from((info.size[0], info.size[1])));
    match target {
        CastTarget::Monitor(name) => {
            put("source_type", Value::from(MONITOR));
            put("id", Value::from(name.clone()));
            put("mapping_id", Value::from(name.clone()));
            if let Some([x, y]) = info.position {
                put("position", Value::from((x, y)));
            }
        }
        CastTarget::Window(id) => {
            put("source_type", Value::from(WINDOW));
            put("id", Value::from(id.to_string()));
        }
    }
    properties
}

/// Asks the compositor once and waits for the answer.
pub(crate) fn ask(request: &Request) -> Result<(UnixStream, Reply), String> {
    let mut link = crate::link::connect().map_err(|error| error.to_string())?;
    link.set_read_timeout(Some(Duration::from_secs(5))).map_err(|error| error.to_string())?;
    let line = serde_json::to_string(request).map_err(|error| error.to_string())? + "\n";
    link.write_all(line.as_bytes()).map_err(|error| error.to_string())?;
    let mut reply = String::new();
    BufReader::new(&link).read_line(&mut reply).map_err(|error| error.to_string())?;
    let reply = serde_json::from_str(&reply).map_err(|error| error.to_string())?;
    Ok((link, reply))
}

fn monitors_and_windows() -> Option<(Vec<String>, Vec<WindowInfo>)> {
    let Ok((_, Reply::Outputs(outputs))) = ask(&Request::Outputs) else { return None };
    let Ok((_, Reply::Windows(windows))) = ask(&Request::Windows) else { return None };
    let on = outputs.into_iter().filter(|output| output.details.enabled);
    Some((on.map(|output| output.name).collect(), windows))
}

/// Starts a stream of each, each on its own connection. Blocks.
fn cast_all(
    shown: &[CastTarget],
    cursor: bool,
) -> Result<Vec<(UnixStream, CastInfo, CastTarget)>, String> {
    let mut started = Vec::new();
    for target in shown {
        let (link, reply) = ask(&Request::Cast { target: target.clone(), cursor })?;
        match reply {
            Reply::Cast(info) => started.push((link, info, target.clone())),
            Reply::Error(why) => return Err(why),
            other => return Err(format!("the compositor said {other:?}")),
        }
    }
    Ok(started)
}

/// Streams to hand the app, and what to remember them by.
pub(crate) type Begun = (Vec<(u32, HashMap<String, OwnedValue>)>, String);

/// Starts what the session asked to see: what `restore` remembers if it is
/// all still there, else what the user picks. The error is the portal's code.
pub(crate) async fn begin(
    sharing: &Sharing,
    tell: &Teller,
    bus: &zbus::Connection,
    key: &str,
    app_id: String,
    restore: Option<String>,
) -> Result<Begun, u32> {
    let (types, cursor) = {
        let sessions = sharing.0.lock().unwrap();
        let asked = sessions.get(key).ok_or(FAILED)?;
        (asked.types, asked.cursor == EMBEDDED)
    };
    // Talking to the compositor blocks: not on the bus's own thread.
    let (known, heard) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = known.send(monitors_and_windows());
    });
    let (monitors, windows) = heard.await.ok().flatten().unwrap_or_default();
    // Allowed before and still there: no need to ask again.
    let recalled = restore.and_then(|text| recall(&text, &monitors, &windows));
    let shown = match recalled {
        Some(shown) => shown,
        None => {
            let (answer, chosen) = oneshot::channel();
            let choosing = crate::share::Choosing {
                app: app_id,
                monitors: types & MONITOR != 0,
                windows: types & WINDOW != 0,
                answer,
            };
            let _ = tell.unbounded_send(News::Choose(choosing));
            match chosen.await {
                Ok(Some(target)) => vec![target],
                _ => return Err(CANCELLED),
            }
        }
    };
    let (done, started) = oneshot::channel();
    let asked = shown.clone();
    std::thread::spawn(move || {
        let _ = done.send(cast_all(&asked, cursor));
    });
    let started = match started.await {
        Ok(Ok(started)) => started,
        Ok(Err(why)) => {
            log::warn!("could not share the screen: {why}");
            return Err(FAILED);
        }
        Err(_) => return Err(FAILED),
    };
    let mut streams = Vec::new();
    {
        let mut sessions = sharing.0.lock().unwrap();
        // The app gave up while the user chose: the streams end at once.
        let asked = sessions.get_mut(key).ok_or(CANCELLED)?;
        for (link, info, target) in started {
            streams.push((info.node, stream_properties(&target, &info)));
            if let Ok(copy) = link.try_clone() {
                asked.links.push(copy);
            }
            asked.shown.push(target);
            let blocking = Connection::from(bus.clone());
            watch(link, key.to_string(), sharing.clone(), tell.clone(), blocking);
        }
    }
    let _ = tell.unbounded_send(News::Sharing(sharing.shown()));
    Ok((streams, remember(&shown, &windows)))
}

/// Waits for a stream to end, from either side, then ends its session.
fn watch(mut link: UnixStream, key: String, sharing: Sharing, tell: Teller, bus: Connection) {
    std::thread::spawn(move || {
        let _ = link.set_read_timeout(None);
        let mut byte = [0; 64];
        while matches!(link.read(&mut byte), Ok(n) if n > 0) {}
        let asked = sharing.0.lock().unwrap().remove(&key);
        // Closed by the app already, or by another of its streams.
        let Some(asked) = asked else { return };
        for link in &asked.links {
            let _ = link.shutdown(Shutdown::Both);
        }
        let _ = tell.unbounded_send(News::Sharing(sharing.shown()));
        let _ = bus.emit_signal(None::<&str>, key.as_str(), SESSION, "Closed", &());
        let _ = bus.object_server().remove::<ShareSession, _>(key.as_str());
        // A remote desktop's session ends whole: input with picture.
        crate::remote::ended(&bus, &key);
    });
}

#[interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let key = session_handle.to_string();
        let session = ShareSession {
            key: key.clone(),
            sharing: self.sharing.clone(),
            tell: self.tell.clone(),
        };
        if let Err(error) = server.at(key.as_str(), session).await {
            log::warn!("no screen sharing session: {error}");
            return (FAILED, HashMap::new());
        }
        self.sharing.open(&key);
        let mut results = HashMap::new();
        if let Ok(id) = OwnedValue::try_from(Value::from(key)) {
            results.insert("session_id".to_string(), id);
        }
        (DONE, results)
    }

    async fn select_sources(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let mut sessions = self.sharing.0.lock().unwrap();
        let Some(asked) = sessions.get_mut(session_handle.as_str()) else {
            return (FAILED, HashMap::new());
        };
        asked.types = number(&options, "types").unwrap_or(MONITOR) & (MONITOR | WINDOW);
        asked.cursor = number(&options, "cursor_mode").unwrap_or(HIDDEN);
        asked.persist = number(&options, "persist_mode").unwrap_or(0).min(2);
        asked.restore = options.get("restore_data").and_then(|data| restore_text(data));
        (DONE, HashMap::new())
    }

    async fn start(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let key = session_handle.to_string();
        let (persist, restore) = {
            let sessions = self.sharing.0.lock().unwrap();
            let Some(asked) = sessions.get(&key) else { return (FAILED, HashMap::new()) };
            (asked.persist, asked.restore.clone())
        };
        let begun = begin(&self.sharing, &self.tell, bus, &key, app_id, restore).await;
        let (streams, remembered) = match begun {
            Ok(begun) => begun,
            Err(code) => return (code, HashMap::new()),
        };
        let mut results = HashMap::new();
        let mut put = |name: &str, value: Value| {
            if let Ok(value) = OwnedValue::try_from(value) {
                results.insert(name.to_string(), value);
            }
        };
        put("streams", Value::from(streams));
        if persist > 0 {
            let data = (VENDOR.to_string(), 1u32, Value::from(remembered));
            put("persist_mode", Value::from(persist));
            put("restore_data", Value::from(data));
        }
        (DONE, results)
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        MONITOR | WINDOW
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        HIDDEN | EMBEDDED
    }

    // The portal spec spells it in lower case; zbus would say `Version`.
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        5
    }
}

pub fn serve(requests: Requests, tell: Teller) -> (Option<Connection>, Sharing) {
    let sharing = Sharing::default();
    let cast = ScreenCast { sharing: sharing.clone(), tell };
    let start = || {
        let bus = Builder::session()?
            .serve_at(PATH, Screenshot { requests })?
            .serve_at(PATH, crate::awake::Inhibit)?
            .serve_at(PATH, cast)?
            .build()?;
        bus.request_name(NAME)?;
        zbus::Result::Ok(bus)
    };
    (start().inspect_err(|error| log::warn!("no desktop portal: {error}")).ok(), sharing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app_id: &str) -> WindowInfo {
        WindowInfo {
            id,
            app_id: app_id.into(),
            title: String::new(),
            focused: false,
            urgent: false,
            role: "tile".into(),
            rect: None,
            size: [0, 0],
            frames: 0,
        }
    }

    #[test]
    fn a_remembered_share_is_found_again() {
        let monitors = ["eDP-1".to_string(), "HDMI-A-1".to_string()];
        let windows = [window(3, "firefox"), window(9, "obsidian")];
        let shown = [CastTarget::Monitor("HDMI-A-1".into()), CastTarget::Window(9)];
        let text = remember(&shown, &windows);
        assert_eq!(text, "monitor:HDMI-A-1\nwindow:obsidian");
        // Next session the window has another number.
        let later = [window(4, "firefox"), window(12, "obsidian")];
        let found = recall(&text, &monitors, &later).unwrap();
        assert_eq!(found, [CastTarget::Monitor("HDMI-A-1".into()), CastTarget::Window(12)]);
        // Something gone: the user is asked again.
        assert_eq!(recall(&text, &monitors[..1], &later), None);
        assert_eq!(recall(&text, &monitors, &later[..1]), None);
        assert_eq!(recall("", &monitors, &later), None);
        assert_eq!(recall("window:", &monitors, &later), None);
    }

    #[test]
    fn only_our_restore_data_is_read() {
        let ours = Value::from((VENDOR.to_string(), 1u32, Value::from("monitor:eDP-1")));
        assert_eq!(restore_text(&ours).as_deref(), Some("monitor:eDP-1"));
        let theirs = Value::from(("gnome".to_string(), 1u32, Value::from("monitor:eDP-1")));
        assert_eq!(restore_text(&theirs), None);
        let newer = Value::from((VENDOR.to_string(), 2u32, Value::from("monitor:eDP-1")));
        assert_eq!(restore_text(&newer), None);
        assert_eq!(restore_text(&Value::from(7u32)), None);
    }

    #[test]
    fn streams_say_what_they_show() {
        let info = CastInfo { node: 42, size: [1920, 1080], position: Some([1920, 0]) };
        let monitor = stream_properties(&CastTarget::Monitor("DP-1".into()), &info);
        assert_eq!(u32::try_from(&*monitor["source_type"]).unwrap(), MONITOR);
        let pair = |value: &OwnedValue| {
            <(i32, i32)>::try_from(Value::from(value.try_clone().unwrap())).unwrap()
        };
        assert_eq!(pair(&monitor["size"]), (1920, 1080));
        let at = pair(&monitor["position"]);
        assert_eq!(at, (1920, 0));
        let info = CastInfo { node: 43, size: [800, 600], position: None };
        let window = stream_properties(&CastTarget::Window(5), &info);
        assert_eq!(u32::try_from(&*window["source_type"]).unwrap(), WINDOW);
        assert!(!window.contains_key("position"));
    }
}
