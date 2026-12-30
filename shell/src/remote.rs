//! Keyboard and mouse across computers, as Deskflow does it: the input
//! capture portal lets an app take this computer's keys and pointer once the
//! pointer leaves a screen edge, and the remote desktop portal lets an app
//! control this computer. Either way the user is asked first, once per app
//! while the shell runs, and the input goes by libei straight between the
//! app and the compositor. The pill shows a chip meanwhile, which stops it.
//!
//! Sessions that ask for it share the clipboard too, through the clipboard
//! portal, so copying on one computer pastes on the other.

use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::channel::oneshot;
use jelly_core::ipc::{Barrier, Captured, Reply, Request, eis_path};
use zbus::{
    blocking::Connection,
    fdo, interface,
    message::Header,
    zvariant::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    copies::{self, Copy, Keeper},
    link::{News, Requests, Teller},
    portal::{self, Sharing},
    share::{Asked, Consenting},
};

const PATH: &str = "/org/freedesktop/portal/desktop";
const CAPTURE: &str = "org.freedesktop.impl.portal.InputCapture";
const CLIPBOARD: &str = "org.freedesktop.impl.portal.Clipboard";
/// A clipboard transfer that takes longer has hung.
const TRANSFER: Duration = Duration::from_secs(5);
const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;
/// Restore data of ours carries this name and version.
const VENDOR: &str = "jelly";
/// Devices, as both portals count them.
const KEYBOARD: u32 = 1;
const POINTER: u32 = 2;

/// Clipboard transfers waiting for an app's answer at most.
const MOST_TRANSFERS: u32 = 16;

#[derive(Default)]
struct Session {
    capture: bool,
    app: String,
    devices: u32,
    /// Whether the app wants the yes remembered, and one it was given.
    persist: u32,
    restore: Option<String>,
    started: bool,
    /// The connections handed to the app: closing them cuts it off.
    links: Vec<UnixStream>,
    zones: Vec<[i32; 4]>,
    zone_set: u32,
    barriers: Vec<Barrier>,
    enabled: bool,
    /// Asked to share the clipboard; it does once started.
    clipboard: bool,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    /// Apps the user allowed while the shell runs: by app id and whether to
    /// capture.
    allowed: HashSet<(String, bool)>,
    /// The capture that is on now, and the number of its last activation.
    capturing: Option<String>,
    activation: u32,
    /// Clipboard transfers asked of apps: by serial, the session and kind.
    /// At most [`MOST_TRANSFERS`].
    serial: u32,
    transfers: HashMap<u32, (String, String)>,
}

/// Every session of both portals. Shared with the pill, whose chip stops
/// them all.
#[derive(Clone)]
pub struct Inputs {
    inner: Arc<Mutex<Inner>>,
    requests: Requests,
    tell: Teller,
    bus: Option<Connection>,
    keeper: Keeper,
    sharing: Sharing,
}

impl Inputs {
    /// Cuts every app off. Their sessions close as the apps notice.
    pub fn stop_all(&self) {
        let mut inner = self.inner.lock().unwrap();
        for session in inner.sessions.values_mut() {
            session.links.drain(..).for_each(|link| drop(link.shutdown(Shutdown::Both)));
            session.enabled = false;
            session.clipboard = false;
        }
        inner.capturing = None;
        drop(inner);
        self.requests.send(Request::Capture(Vec::new()));
        self.told();
    }

    /// The compositor began or ended a capture: the app hears of it.
    pub fn captured(&self, captured: Option<Captured>) {
        let (Some(bus), mut inner) = (&self.bus, self.inner.lock().unwrap()) else { return };
        let Some(key) = inner.capturing.clone() else { return };
        let Ok(path) = ObjectPath::try_from(key.as_str()) else { return };
        let mut options: HashMap<&str, Value> = HashMap::new();
        let signal = match captured {
            Some(Captured { barrier, at, activation }) => {
                inner.activation = activation;
                options.insert("barrier_id", barrier.into());
                options.insert("cursor_position", (at[0], at[1]).into());
                "Activated"
            }
            None => "Deactivated",
        };
        options.insert("activation_id", inner.activation.into());
        drop(inner);
        let _ = bus.emit_signal(None::<&str>, PATH, CAPTURE, signal, &(path, options));
    }

    /// Something new is on the clipboard: sessions that share it hear what
    /// kinds it has.
    pub fn copied(&self, copy: &Copy) {
        let Some(bus) = &self.bus else { return };
        let keys: Vec<String> = {
            let inner = self.inner.lock().unwrap();
            inner.sessions.keys().filter(|key| inner.shares(key)).cloned().collect()
        };
        for key in keys {
            owner_changed(bus, &key, Some(copy));
        }
    }

    /// Tells a session that just started what the clipboard holds.
    fn announce(&self, key: String) {
        let (Some(bus), keeper) = (self.bus.clone(), self.keeper.clone()) else { return };
        // shortcut: waits for the portal to hear our answer to Start, which
        // turns its clipboard on; a slower portal misses it until the next copy.
        std::thread::spawn(move || {
            // cost: one sleep of 500 ms per remote session started.
            std::thread::sleep(Duration::from_millis(500));
            owner_changed(&bus, &key, keeper.now().as_ref());
        });
    }

    fn told(&self) {
        let on = self.inner.lock().unwrap().sessions.values().any(|s| !s.links.is_empty());
        let _ = self.tell.unbounded_send(News::Inputs(on));
    }

    /// Asks the user, unless they allowed this app already.
    async fn ask(&self, app: &str, capture: bool) -> bool {
        let key = (app.to_string(), capture);
        if self.inner.lock().unwrap().allowed.contains(&key) || kept_allowed(app, capture) {
            return true;
        }
        let (answer, heard) = oneshot::channel();
        let asked = if capture { Asked::Capture } else { Asked::Control };
        let consenting = Consenting { app: app.to_string(), asked, answer };
        let _ = self.tell.unbounded_send(News::Consent(consenting));
        let allowed = heard.await.unwrap_or(false);
        // Apps without an id are told apart by nothing: they ask every time.
        if allowed && !app.is_empty() {
            self.inner.lock().unwrap().allowed.insert(key);
            keep_allowed(app, capture);
        }
        allowed
    }

    /// Puts up the session object and remembers it.
    async fn open(&self, key: &str, session: Session, server: &zbus::ObjectServer) -> bool {
        let object = InputSession { key: key.to_string(), inputs: self.clone() };
        if let Err(error) = server.at(key, object).await {
            log::warn!("no input session: {error}");
            return false;
        }
        self.inner.lock().unwrap().sessions.insert(key.to_string(), session);
        true
    }

    /// Drops a session: its input, its picture and its capture.
    fn forget(&self, key: &str) {
        let session = {
            let mut inner = self.inner.lock().unwrap();
            inner.transfers.retain(|_, (owner, _)| owner != key);
            inner.sessions.remove(key)
        };
        for link in session.iter().flat_map(|s| &s.links) {
            let _ = link.shutdown(Shutdown::Both);
        }
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.capturing.as_deref() == Some(key) {
                inner.capturing = None;
            }
        }
        self.sharing.end(key);
        // The pill goes with the picture; nobody else says it ended.
        let _ = self.tell.unbounded_send(News::Sharing(self.sharing.shown()));
        self.arm();
        self.told();
    }

    /// A connection to the compositor's libei for the app, if its session
    /// may have one.
    fn connect(&self, key: &str, capture: bool) -> fdo::Result<OwnedFd> {
        let mut inner = self.inner.lock().unwrap();
        let session = inner.sessions.get_mut(key).filter(|s| s.started && s.capture == capture);
        let Some(session) = session else {
            return Err(fdo::Error::AccessDenied("the session is not started".into()));
        };
        let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
        let path =
            eis_path(&display, capture).ok_or(fdo::Error::Failed("no runtime dir".into()))?;
        let link = UnixStream::connect(path).map_err(|e| fdo::Error::Failed(e.to_string()))?;
        // A capturing app's link is not kept: a copy here would hold its
        // socket open after it dies, and the compositor would keep the
        // input for it. Cutting it off clears the barriers instead.
        if !capture {
            session.links.push(link.try_clone().map_err(|e| fdo::Error::Failed(e.to_string()))?);
        }
        drop(inner);
        self.told();
        Ok(std::os::fd::OwnedFd::from(link).into())
    }

    /// Arms the barriers of the capture that is on, or none.
    fn arm(&self) {
        let inner = self.inner.lock().unwrap();
        let session = inner.capturing.as_ref().and_then(|key| inner.sessions.get(key));
        let barriers = session.filter(|s| s.enabled).map(|s| s.barriers.clone());
        self.requests.send(Request::Capture(barriers.unwrap_or_default()));
    }
}

impl Inner {
    /// Whether the session may use the clipboard now.
    fn shares(&self, key: &str) -> bool {
        self.sessions.get(key).is_some_and(|s| s.clipboard && s.started)
    }
}

/// Tells a session what kinds the clipboard has, which are not its own.
fn owner_changed(bus: &Connection, key: &str, copy: Option<&Copy>) {
    let Ok(path) = ObjectPath::try_from(key) else { return };
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("mime_types", copy.map(Copy::offers).unwrap_or_default().into());
    options.insert("session_is_owner", false.into());
    let signal = "SelectionOwnerChanged";
    let _ = bus.emit_signal(None::<&str>, PATH, CLIPBOARD, signal, &(path, options));
}

fn put(results: &mut HashMap<String, OwnedValue>, key: &str, value: Value) {
    if let Ok(value) = OwnedValue::try_from(value) {
        results.insert(key.to_string(), value);
    }
}

fn number(options: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    u32::try_from(&**options.get(key)?).ok()
}

fn tuple<T: TryFrom<Value<'static>>>(value: &OwnedValue) -> Option<T> {
    T::try_from(Value::from(value.try_clone().ok()?)).ok()
}

/// The barriers an app asked for, and the ids of those that are refused:
/// any not on an edge of the zones, or not understood.
fn check_barriers(
    asked: &[HashMap<String, OwnedValue>],
    zones: &[[i32; 4]],
) -> (Vec<Barrier>, Vec<u32>) {
    let (mut good, mut failed) = (Vec::new(), Vec::new());
    for barrier in asked {
        let Some(id) = number(barrier, "barrier_id") else { continue };
        let line = barrier.get("position").and_then(tuple::<(i32, i32, i32, i32)>);
        match line.map(|(x1, y1, x2, y2)| Barrier { id, line: [x1, y1, x2, y2] }) {
            Some(barrier) if barrier.fits(zones) => good.push(barrier),
            _ => failed.push(id),
        }
    }
    (good, failed)
}

/// The monitors that are on, as the portal's zones: `[x, y, w, h]`.
async fn zones() -> Vec<[i32; 4]> {
    let (known, heard) = oneshot::channel();
    std::thread::spawn(move || {
        let outputs = match crate::portal::ask(&Request::Outputs) {
            Ok((_, Reply::Outputs(outputs))) => outputs,
            _ => Vec::new(),
        };
        let on = outputs.into_iter().filter(|o| o.details.enabled);
        let _ = known.send(on.map(|o| o.rect).collect());
    });
    heard.await.unwrap_or_default()
}

/// The session object the portal talks to while one lasts.
/// Apps allowed once stay allowed, across restarts: one line each, the app
/// id and "capture" or "control". Deleting the line takes it back.
const ALLOWED: &str = "allowed-input";

fn allowed_line(app: &str, capture: bool) -> String {
    format!("{app} {}", if capture { "capture" } else { "control" })
}

fn kept_allowed(app: &str, capture: bool) -> bool {
    let Some(path) = crate::state_path(ALLOWED) else { return false };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    !app.is_empty() && text.lines().any(|line| line.trim() == allowed_line(app, capture))
}

fn keep_allowed(app: &str, capture: bool) {
    let Some(path) = crate::state_path(ALLOWED) else { return };
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    text.push_str(&allowed_line(app, capture));
    text.push('\n');
    if let Err(error) = crate::write_whole(&path, text.as_bytes()) {
        log::warn!("cannot remember that {app} is allowed: {error}");
    }
}

struct InputSession {
    key: String,
    inputs: Inputs,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl InputSession {
    async fn close(&self, #[zbus(connection)] bus: &zbus::Connection) {
        self.inputs.forget(&self.key);
        // Not from inside its own call: the object is busy with it.
        let (bus, key) = (Connection::from(bus.clone()), self.key.clone());
        std::thread::spawn(move || bus.object_server().remove::<InputSession, _>(key.as_str()));
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }
}

struct InputCapture(Inputs);

#[interface(name = "org.freedesktop.impl.portal.InputCapture")]
impl InputCapture {
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let devices = number(&options, "capabilities").unwrap_or(0) & (KEYBOARD | POINTER);
        if devices == 0 {
            return (FAILED, HashMap::new());
        }
        if !self.0.ask(&app_id, true).await {
            return (CANCELLED, HashMap::new());
        }
        let key = session_handle.to_string();
        let session =
            Session { capture: true, app: app_id, devices, started: true, ..Default::default() };
        if !self.0.open(&key, session, server).await {
            return (FAILED, HashMap::new());
        }
        let mut results = HashMap::new();
        put(&mut results, "session_id", Value::from(key));
        put(&mut results, "capabilities", Value::from(devices));
        (DONE, results)
    }

    /// As CreateSession, but started later, so the clipboard can be asked
    /// for in between.
    #[zbus(name = "CreateSession2")]
    async fn create_session2(
        &self,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<HashMap<String, OwnedValue>> {
        crate::polkit::portal_calls(bus, &header).await?;
        let session = Session { capture: true, app: app_id, ..Default::default() };
        if !self.0.open(session_handle.as_str(), session, server).await {
            return Err(fdo::Error::Failed("no input session".into()));
        }
        Ok(HashMap::new())
    }

    async fn start(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let devices = number(&options, "capabilities").unwrap_or(0) & (KEYBOARD | POINTER);
        if devices == 0 {
            return (FAILED, HashMap::new());
        }
        if !self.0.ask(&app_id, true).await {
            return (CANCELLED, HashMap::new());
        }
        let key = session_handle.to_string();
        let clipboard = {
            let mut inner = self.0.inner.lock().unwrap();
            // The app gave up while the user chose.
            let Some(session) = inner.sessions.get_mut(&key).filter(|s| s.capture) else {
                return (CANCELLED, HashMap::new());
            };
            session.devices = devices;
            session.started = true;
            session.clipboard
        };
        if clipboard {
            self.0.announce(key);
        }
        let mut results = HashMap::new();
        put(&mut results, "capabilities", Value::from(devices));
        put(&mut results, "clipboard_enabled", Value::from(clipboard));
        (DONE, results)
    }

    async fn get_zones(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let found = zones().await;
        let mut inner = self.0.inner.lock().unwrap();
        let Some(session) = inner.sessions.get_mut(session_handle.as_str()) else {
            return (FAILED, HashMap::new());
        };
        session.zone_set += 1;
        session.zones = found;
        // shortcut: ZonesChanged is never sent; the app finds out when its
        // barriers no longer fit. Watch the monitors if that bites.
        let zones: Vec<(u32, u32, i32, i32)> =
            session.zones.iter().map(|&[x, y, w, h]| (w as u32, h as u32, x, y)).collect();
        let mut results = HashMap::new();
        put(&mut results, "zones", Value::from(zones));
        put(&mut results, "zone_set", Value::from(session.zone_set));
        (DONE, results)
    }

    async fn set_pointer_barriers(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        barriers: Vec<HashMap<String, OwnedValue>>,
        zone_set: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let failed = {
            let mut inner = self.0.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(session_handle.as_str()) else {
                return (FAILED, HashMap::new());
            };
            if zone_set != session.zone_set {
                return (FAILED, HashMap::new());
            }
            let (good, failed) = check_barriers(&barriers, &session.zones);
            session.barriers = good;
            failed
        };
        self.0.arm();
        let mut results = HashMap::new();
        put(&mut results, "failed_barriers", Value::from(failed));
        (DONE, results)
    }

    async fn enable(
        &self,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        {
            let mut inner = self.0.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(session_handle.as_str()) else {
                return (FAILED, HashMap::new());
            };
            session.enabled = true;
            // shortcut: one capture at a time, the last one enabled.
            inner.capturing = Some(session_handle.to_string());
        }
        self.0.arm();
        (DONE, HashMap::new())
    }

    async fn disable(
        &self,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        {
            let mut inner = self.0.inner.lock().unwrap();
            let Some(session) = inner.sessions.get_mut(session_handle.as_str()) else {
                return (FAILED, HashMap::new());
            };
            session.enabled = false;
        }
        self.0.arm();
        (DONE, HashMap::new())
    }

    async fn release(
        &self,
        session_handle: OwnedObjectPath,
        _app_id: String,
        options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let ours =
            self.0.inner.lock().unwrap().capturing.as_deref() == Some(session_handle.as_str());
        if !ours {
            return (FAILED, HashMap::new());
        }
        let at = options.get("cursor_position").and_then(tuple::<(f64, f64)>);
        self.0.requests.send(Request::CaptureRelease(at.map(|(x, y)| [x, y])));
        (DONE, HashMap::new())
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(
        &self,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<OwnedFd> {
        crate::polkit::portal_calls(bus, &header).await?;
        self.0.connect(session_handle.as_str(), true)
    }

    #[zbus(property)]
    fn supported_capabilities(&self) -> u32 {
        KEYBOARD | POINTER
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        2
    }
}

struct RemoteDesktop(Inputs);

#[interface(name = "org.freedesktop.impl.portal.RemoteDesktop")]
impl RemoteDesktop {
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let key = session_handle.to_string();
        let session = Session { app: app_id, devices: KEYBOARD | POINTER, ..Default::default() };
        if !self.0.open(&key, session, server).await {
            return (FAILED, HashMap::new());
        }
        self.0.sharing.open(&key);
        let mut results = HashMap::new();
        put(&mut results, "session_id", Value::from(key));
        (DONE, results)
    }

    async fn select_devices(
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
        let mut inner = self.0.inner.lock().unwrap();
        let Some(session) = inner.sessions.get_mut(session_handle.as_str()) else {
            return (FAILED, HashMap::new());
        };
        session.devices =
            number(&options, "types").unwrap_or(KEYBOARD | POINTER) & (KEYBOARD | POINTER);
        session.persist = number(&options, "persist_mode").unwrap_or(0).min(2);
        session.restore = options.get("restore_data").and_then(|data| portal::restore_text(data));
        (DONE, HashMap::new())
    }

    async fn start(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, HashMap<String, OwnedValue>) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return (FAILED, HashMap::new());
        }
        let key = session_handle.to_string();
        let found = self
            .0
            .inner
            .lock()
            .unwrap()
            .sessions
            .get(&key)
            .map(|s| (s.app.clone(), s.devices, s.persist, s.restore.clone()));
        let Some((app, devices, persist, restore)) = found else {
            return (FAILED, HashMap::new());
        };
        // Said yes before, to this much: not asked again, so it works with
        // nobody at the machine.
        let before = restore.and_then(|text| remembered(&text, devices));
        if before.is_none() && !self.0.ask(&app, false).await {
            return (CANCELLED, HashMap::new());
        }
        let mut streams = None;
        let mut shown = String::new();
        if self.0.sharing.wanted(&key) {
            let (sharing, tell) = (&self.0.sharing, &self.0.tell);
            match portal::begin(sharing, tell, bus, &key, app, before).await {
                Ok((begun, text)) => (streams, shown) = (Some(begun), text),
                Err(code) => return (code, HashMap::new()),
            }
        }
        let mut inner = self.0.inner.lock().unwrap();
        // The app gave up while the user chose.
        let Some(session) = inner.sessions.get_mut(&key) else {
            return (CANCELLED, HashMap::new());
        };
        session.started = true;
        let clipboard = session.clipboard;
        drop(inner);
        if clipboard {
            self.0.announce(key);
        }
        let mut results = HashMap::new();
        put(&mut results, "devices", Value::from(devices));
        put(&mut results, "clipboard_enabled", Value::from(clipboard));
        if let Some(streams) = streams {
            put(&mut results, "streams", Value::from(streams));
        }
        if persist > 0 {
            let data = format!("devices:{devices}\n{shown}");
            put(&mut results, "persist_mode", Value::from(persist));
            put(
                &mut results,
                "restore_data",
                Value::from((VENDOR.to_string(), 1u32, Value::from(data))),
            );
        }
        (DONE, results)
    }

    #[zbus(name = "ConnectToEIS")]
    async fn connect_to_eis(
        &self,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<OwnedFd> {
        crate::polkit::portal_calls(bus, &header).await?;
        self.0.connect(session_handle.as_str(), false)
    }

    #[zbus(property)]
    fn available_device_types(&self) -> u32 {
        KEYBOARD | POINTER
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        2
    }
}

struct Clipboard(Inputs);

#[interface(name = "org.freedesktop.impl.portal.Clipboard")]
impl Clipboard {
    /// Asked before the session starts; it shares once the user allows it.
    async fn request_clipboard(
        &self,
        session_handle: OwnedObjectPath,
        _options: HashMap<String, OwnedValue>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return;
        }
        let mut inner = self.0.inner.lock().unwrap();
        if let Some(session) = inner.sessions.get_mut(session_handle.as_str()) {
            session.clipboard = !session.started;
        }
    }

    /// The app copied something: it is fetched at once, in the kind we
    /// like best, and put on this computer's clipboard.
    async fn set_selection(
        &self,
        session_handle: OwnedObjectPath,
        options: HashMap<String, OwnedValue>,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        crate::polkit::portal_calls(bus, &header).await?;
        let kinds = options.get("mime_types").and_then(tuple::<Vec<String>>).unwrap_or_default();
        // shortcut: only text and pictures cross; files from another
        // computer name paths that are not here.
        let Some(kind) = copies::pick(&kinds) else { return Ok(()) };
        let key = session_handle.to_string();
        let serial = {
            let mut inner = self.0.inner.lock().unwrap();
            if !inner.shares(&key) {
                return Err(fdo::Error::AccessDenied("the clipboard is not shared".into()));
            }
            inner.serial = inner.serial.wrapping_add(1);
            let serial = inner.serial;
            // An app that never answers does not grow the list: only the
            // last few asked can still be answered.
            inner.transfers.retain(|asked, _| serial.wrapping_sub(*asked) < MOST_TRANSFERS);
            inner.transfers.insert(serial, (key, kind.to_string()));
            serial
        };
        let body = (session_handle, kind, serial);
        bus.emit_signal(None::<&str>, PATH, CLIPBOARD, "SelectionTransfer", &body).await?;
        Ok(())
    }

    /// The app answers a transfer: what it writes goes on the clipboard.
    async fn selection_write(
        &self,
        session_handle: OwnedObjectPath,
        serial: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<OwnedFd> {
        crate::polkit::portal_calls(bus, &header).await?;
        let asked = self.0.inner.lock().unwrap().transfers.remove(&serial);
        let Some((_, kind)) = asked.filter(|(key, _)| key == session_handle.as_str()) else {
            return Err(fdo::Error::InvalidArgs("no such transfer".into()));
        };
        let (ours, theirs) = UnixStream::pair().map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let keeper = self.0.keeper.clone();
        std::thread::spawn(move || {
            let _ = ours.set_read_timeout(Some(TRANSFER));
            let mut bytes = Vec::new();
            let most = copies::MOST_PICTURE;
            let read = (&ours).take(most + 1).read_to_end(&mut bytes);
            if read.is_ok()
                && bytes.len() as u64 <= most
                && let Some(copy) = copies::from_bytes(&kind, bytes)
            {
                keeper.keep(copy);
            }
        });
        Ok(std::os::fd::OwnedFd::from(theirs).into())
    }

    /// The end of what the app wrote says as much.
    async fn selection_write_done(
        &self,
        _session_handle: OwnedObjectPath,
        _serial: u32,
        _success: bool,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) {
        if crate::polkit::portal_calls(bus, &header).await.is_err() {
            return;
        }
    }

    /// The app pastes what this computer copied.
    async fn selection_read(
        &self,
        session_handle: OwnedObjectPath,
        mime_type: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<OwnedFd> {
        crate::polkit::portal_calls(bus, &header).await?;
        if !self.0.inner.lock().unwrap().shares(session_handle.as_str()) {
            return Err(fdo::Error::AccessDenied("the clipboard is not shared".into()));
        }
        let copy = self.0.keeper.now().filter(|copy| copy.offers().contains(&&*mime_type));
        let Some(copy) = copy else {
            return Err(fdo::Error::Failed("nothing of that kind is copied".into()));
        };
        let (ours, theirs) = UnixStream::pair().map_err(|e| fdo::Error::Failed(e.to_string()))?;
        std::thread::spawn(move || {
            let _ = ours.set_write_timeout(Some(TRANSFER));
            let _ = (&ours).write_all(&copy.bytes(&mime_type));
        });
        Ok(std::os::fd::OwnedFd::from(theirs).into())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }
}

/// A remote session whose picture was stopped is over: its input goes too.
pub(crate) fn ended(bus: &Connection, key: &str) {
    let Ok(session) = bus.object_server().interface::<_, InputSession>(key) else { return };
    let inputs = session.get().inputs.clone();
    inputs.forget(key);
    let _ = bus.object_server().remove::<InputSession, _>(key);
}

/// What a remembered session showed, if it was allowed at least these
/// devices.
fn remembered(text: &str, devices: u32) -> Option<String> {
    let (first, shown) = text.split_once('\n').unwrap_or((text, ""));
    let allowed: u32 = first.strip_prefix("devices:")?.parse().ok()?;
    (devices & !allowed == 0).then(|| shown.to_string())
}

pub fn serve(
    bus: Option<&Connection>,
    requests: Requests,
    tell: Teller,
    keeper: Keeper,
    sharing: Sharing,
) -> Inputs {
    let inputs =
        Inputs { inner: Arc::default(), requests, tell, bus: bus.cloned(), keeper, sharing };
    if let Some(bus) = bus {
        let server = bus.object_server();
        let served = server
            .at(PATH, InputCapture(inputs.clone()))
            .and_then(|_| server.at(PATH, RemoteDesktop(inputs.clone())))
            .and_then(|_| server.at(PATH, Clipboard(inputs.clone())));
        if let Err(error) = served {
            log::warn!("no input capture, remote desktop or clipboard portal: {error}");
        }
    }
    inputs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_yes_covers_no_more_than_it_was_given() {
        assert_eq!(remembered("devices:3\nmonitor:eDP-1", 3).as_deref(), Some("monitor:eDP-1"));
        assert_eq!(remembered("devices:3\n", 1).as_deref(), Some(""));
        assert_eq!(remembered("devices:1\nmonitor:eDP-1", 3), None);
        // A share's restore data is not a yes to being controlled.
        assert_eq!(remembered("monitor:eDP-1", 1), None);
    }

    fn barrier(id: u32, line: (i32, i32, i32, i32)) -> HashMap<String, OwnedValue> {
        let mut asked = HashMap::new();
        put(&mut asked, "barrier_id", Value::from(id));
        put(&mut asked, "position", Value::from(line));
        asked
    }

    #[test]
    fn barriers_off_the_edges_are_refused() {
        let zones = [[0, 0, 1920, 1080]];
        let asked = [
            barrier(1, (1920, 0, 1920, 1079)),
            barrier(2, (500, 0, 500, 1079)),
            barrier(3, (0, 0, 0, 1079)),
        ];
        let (good, failed) = check_barriers(&asked, &zones);
        assert_eq!(good.iter().map(|b| b.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(good[0].line, [1920, 0, 1920, 1079]);
        assert_eq!(failed, [2]);
        // Without zones asked for first, nothing fits.
        assert_eq!(check_barriers(&asked, &[]).1, [1, 2, 3]);
    }

    #[test]
    fn the_clipboard_is_shared_only_once_started() {
        let mut inner = Inner::default();
        inner.sessions.insert("a".into(), Session { clipboard: true, ..Default::default() });
        assert!(!inner.shares("a"), "not before the user allowed it");
        inner.sessions.get_mut("a").unwrap().started = true;
        assert!(inner.shares("a"));
        inner.sessions.get_mut("a").unwrap().clipboard = false;
        assert!(!inner.shares("a"), "not unless asked for");
        assert!(!inner.shares("b"));
    }
}
