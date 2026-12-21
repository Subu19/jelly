//! Wi-Fi and Bluetooth as the panels show them. `netman.rs` and `bluez.rs`
//! talk to NetworkManager and BlueZ on the system bus and say what changed,
//! as it changes; this keeps what the user asked for on screen meanwhile.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

use crate::{
    bluez,
    link::{News, Teller},
    netman,
};

/// How a Wi-Fi network keeps strangers out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Security {
    #[default]
    Open,
    /// WPA or WPA2 with a password, or WPA3 in its mixed mode.
    Psk,
    /// WPA3 alone.
    Sae,
    /// Open, but enciphered: no password.
    Owe,
    /// A company login (802.1X).
    Enterprise,
    Wep,
}

impl Security {
    pub fn needs_password(self) -> bool {
        matches!(self, Security::Psk | Security::Sae | Security::Wep)
    }
}

/// A Wi-Fi network in reach.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u8,
    pub security: Security,
    pub active: bool,
    /// Has a saved connection, so needs no password.
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    pub battery: Option<u8>,
    /// In dBm, while it is seen nearby.
    pub signal: Option<i16>,
    /// Headphones or speakers: sound goes there once connected.
    pub audio: bool,
    /// Says its own name; nameless ones only show an address.
    pub named: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub on: bool,
    pub networks: Vec<Network>,
    /// The cable: `None` without a port, else whether it is connected.
    pub wired: Option<bool>,
    /// Saved VPNs, and whether each is up.
    pub vpns: Vec<(String, bool)>,
    /// The network wants a sign-in page first: where to open it.
    pub portal: Option<String>,
    /// What there is to know about the connection in use.
    pub details: Vec<(&'static str, String)>,
    /// `None` where the card cannot be an access point.
    pub hotspot: Option<Hotspot>,
}

/// This computer's own Wi-Fi network, for devices nearby.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hotspot {
    pub on: bool,
    /// A second interface exists, so the network it is on is shared too.
    pub shares_wifi: bool,
    /// Shown while on.
    pub name: String,
    pub password: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub on: bool,
    /// Turned off by rfkill, as airplane mode does.
    pub blocked: bool,
    pub scanning: bool,
    pub devices: Vec<Device>,
}

/// What there is. `None` where the service or the hardware is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Radios {
    pub loaded: bool,
    pub wifi: Option<Wifi>,
    pub bluetooth: Option<Bluetooth>,
    /// The last thing that went wrong, to show.
    pub trouble: Option<String>,
    /// The job that runs, if any.
    pub job: Option<Job>,
    /// Asked of the user, in the panel.
    pub question: Option<Question>,
    /// Devices nearby that say no name are shown too.
    pub unnamed: bool,
}

/// Something to ask the user, in the panel's own glass.
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    Password {
        ssid: String,
        hidden: bool,
        again: bool,
    },
    /// The name of a network that does not say it.
    Hidden,
    Rename {
        address: String,
        name: String,
    },
    /// A device being paired asks, through our BlueZ agent.
    Pairing {
        id: u64,
        device: String,
        ask: Pairing,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pairing {
    Pin,
    Passkey,
    /// Does the device show this number too?
    Confirm(u32),
    /// Type this on the device.
    Type(String),
    /// May it pair?
    Allow,
    /// May it connect?
    Service,
}

/// The row for a network that does not say its name.
pub const OTHER: &str = "Other network…";

/// How a question is answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    Text {
        secret: bool,
    },
    YesNo,
    /// Only shown; Esc cancels.
    Shown,
}

impl Question {
    pub fn prompt(&self) -> String {
        match self {
            Question::Password { ssid, again: true, .. } => {
                format!("Wrong password for {ssid}: try again")
            }
            Question::Password { ssid, .. } => format!("Password for {ssid}"),
            Question::Hidden => "Name of the network".into(),
            Question::Rename { name, .. } => format!("New name for {name}"),
            Question::Pairing { device, ask, .. } => match ask {
                Pairing::Pin => format!("PIN for {device} (often 0000)"),
                Pairing::Passkey => format!("The code {device} shows"),
                Pairing::Confirm(code) => format!("Does {device} show {code:06}?"),
                Pairing::Type(code) => format!("Type {code} on {device}, then Enter"),
                Pairing::Allow => format!("Let {device} pair with this computer?"),
                Pairing::Service => format!("Let {device} connect?"),
            },
        }
    }

    pub fn field(&self) -> Field {
        match self {
            Question::Password { .. } => Field::Text { secret: true },
            Question::Pairing {
                ask: Pairing::Confirm(_) | Pairing::Allow | Pairing::Service,
                ..
            } => Field::YesNo,
            Question::Pairing { ask: Pairing::Type(_), .. } => Field::Shown,
            _ => Field::Text { secret: false },
        }
    }

    /// The row it belongs under.
    pub fn about(&self) -> Option<&str> {
        match self {
            Question::Password { ssid, hidden: false, .. } => Some(ssid),
            Question::Password { .. } | Question::Hidden => Some(OTHER),
            Question::Pairing { device, .. } => Some(device),
            Question::Rename { name, .. } => Some(name),
        }
    }

    /// Shown in the Bluetooth panel, else in the Wi-Fi one.
    pub fn bluetooth(&self) -> bool {
        matches!(self, Question::Rename { .. } | Question::Pairing { .. })
    }
}

/// An answer. Not `Debug`: it may be a password.
#[derive(Clone, PartialEq)]
pub enum Answer {
    Text(String),
    Yes,
    No,
}

/// What the services said.
#[derive(Debug)]
pub enum Heard {
    /// Read at this stamp: older reads than the last one shown are stale.
    Wifi(Option<Wifi>, u64),
    Bluetooth(Option<Bluetooth>, u64),
    /// A job ended; fresh reads came just before.
    Done {
        job: Job,
        trouble: Option<String>,
    },
    Ask(Question),
    /// The pairing question with this id is over.
    Over(u64),
}

static READS: AtomicU64 = AtomicU64::new(1);

/// Taken just before a read: a read with a later stamp saw a later state.
pub fn stamp() -> u64 {
    READS.fetch_add(1, Ordering::Relaxed)
}

/// What NetworkManager says to a password that did not work.
pub const WRONG_PASSWORD: &str = "wrong password";

/// The radios as the panels show them. While a job runs they show what it
/// is meant to do, and nothing read before a newer read is shown after it:
/// a switch must never flip back to the old state and forward again.
#[derive(Default)]
pub struct Watch {
    said: Radios,
    /// The stamps of the reads shown: Wi-Fi, Bluetooth.
    seen: [u64; 2],
    running: Option<Job>,
    /// Asked for while another ran: it comes next, the last ask wins.
    next: Option<Job>,
    /// Rows in the order first shown, so a scan never shuffles them.
    order: Vec<String>,
}

impl Watch {
    /// A job to start now; or none, as it waits for the running one.
    pub fn ask(&mut self, job: Job) -> Option<Job> {
        self.said.trouble = None;
        if self.running.is_some() {
            self.next = Some(job);
            return None;
        }
        self.running = Some(job.clone());
        Some(job)
    }

    /// Gives the job to start next, if one waits.
    pub fn heard(&mut self, heard: Heard) -> Option<Job> {
        match heard {
            Heard::Wifi(mut wifi, at) if at > self.seen[0] => {
                self.seen[0] = at;
                if let Some(wifi) = &mut wifi {
                    let key = |n: &Network| format!("w{}", n.ssid);
                    settle(&mut self.order, &mut wifi.networks, key, |n| !n.active as u8);
                }
                self.said.wifi = wifi;
            }
            Heard::Bluetooth(mut bluetooth, at) if at > self.seen[1] => {
                self.seen[1] = at;
                if let Some(bluetooth) = &mut bluetooth {
                    let key = |d: &Device| format!("b{}", d.address);
                    let group = |d: &Device| if d.connected { 0 } else { 1 + !d.paired as u8 };
                    settle(&mut self.order, &mut bluetooth.devices, key, group);
                }
                self.said.bluetooth = bluetooth;
            }
            Heard::Wifi(..) | Heard::Bluetooth(..) => {}
            Heard::Done { job, trouble } => {
                let finished = self.running.take();
                // What a device showed during pairing is over with it.
                if matches!(job, Job::Pair(_)) {
                    self.over(None);
                }
                if let (Some(WRONG_PASSWORD), Job::Join { ssid, hidden, .. }) =
                    (trouble.as_deref(), &job)
                {
                    let (ssid, hidden) = (ssid.clone(), *hidden);
                    self.said.question = Some(Question::Password { ssid, hidden, again: true });
                }
                self.said.trouble = trouble;
                let next = self.next.take().filter(|next| Some(next) != finished.as_ref());
                return next.and_then(|job| self.ask(job));
            }
            Heard::Ask(question) => self.said.question = Some(question),
            Heard::Over(id) => self.over(Some(id)),
        }
        self.said.loaded = self.seen.iter().all(|seen| *seen > 0);
        None
    }

    /// Takes a pairing question away: this one, or any.
    fn over(&mut self, id: Option<u64>) {
        if let Some(Question::Pairing { id: asked, .. }) = &self.said.question
            && id.is_none_or(|id| id == *asked)
        {
            self.said.question = None;
        }
    }

    pub fn shown(&self) -> Radios {
        let mut shown = Radios { job: self.running.clone(), ..self.said.clone() };
        for job in self.running.iter().chain(&self.next) {
            let (wifi, bluetooth) = match job {
                Job::WifiPower(on) => (Some(*on), None),
                Job::BluetoothPower(on) => (None, Some(*on)),
                Job::Airplane(on) => (Some(!on), Some(!on)),
                _ => (None, None),
            };
            if let (Some(on), Some(shown)) = (wifi, &mut shown.wifi) {
                shown.on = on;
            }
            if let Job::Hotspot(on) = job
                && let Some(hotspot) = shown.wifi.as_mut().and_then(|w| w.hotspot.as_mut())
            {
                hotspot.on = *on;
            }
            if let (Some(on), Some(shown)) = (bluetooth, &mut shown.bluetooth) {
                shown.on = on;
            }
        }
        shown
    }

    pub fn put(&mut self, question: Option<Question>) {
        self.said.question = question;
    }

    pub fn take(&mut self) -> Option<Question> {
        self.said.question.take()
    }

    /// A panel opens: its rows are sorted afresh, once.
    pub fn fresh(&mut self) {
        self.order.clear();
    }

    pub fn show_unnamed(&mut self) {
        self.said.unnamed = !self.said.unnamed;
    }
}

/// Keeps rows where they were: new ones go after those shown, in the order
/// given, and only a change of group moves one.
pub fn settle<T>(
    order: &mut Vec<String>,
    items: &mut [T],
    key: impl Fn(&T) -> String,
    group: impl Fn(&T) -> u8,
) {
    for item in items.iter() {
        let key = key(item);
        if !order.contains(&key) {
            order.push(key);
        }
    }
    items.sort_by_cached_key(|item| {
        let key = key(item);
        (group(item), order.iter().position(|seen| *seen == key))
    });
}

/// Something to do, which takes a moment.
#[derive(Clone, PartialEq)]
pub enum Job {
    WifiPower(bool),
    Join {
        ssid: String,
        password: Option<String>,
        hidden: bool,
    },
    Leave(String),
    /// Forgets a saved network.
    Forget(String),
    Vpn(String, bool),
    Airplane(bool),
    /// This computer's own network, for devices nearby.
    Hotspot(bool),
    BluetoothPower(bool),
    /// Pairs, trusts and connects, by address.
    Pair(String),
    Connect(String),
    Disconnect(String),
    /// Forgets a device.
    Remove(String),
    Rename(String, String),
}

impl std::fmt::Debug for Job {
    // Never prints the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Job::Join { ssid, .. } => write!(f, "Join({ssid})"),
            Job::WifiPower(on) => write!(f, "WifiPower({on})"),
            Job::Leave(ssid) => write!(f, "Leave({ssid})"),
            Job::Forget(ssid) => write!(f, "Forget({ssid})"),
            Job::Vpn(name, on) => write!(f, "Vpn({name}, {on})"),
            Job::Airplane(on) => write!(f, "Airplane({on})"),
            Job::Hotspot(on) => write!(f, "Hotspot({on})"),
            Job::BluetoothPower(on) => write!(f, "BluetoothPower({on})"),
            Job::Pair(at) => write!(f, "Pair({at})"),
            Job::Connect(at) => write!(f, "Connect({at})"),
            Job::Disconnect(at) => write!(f, "Disconnect({at})"),
            Job::Remove(at) => write!(f, "Remove({at})"),
            Job::Rename(at, name) => write!(f, "Rename({at}, {name})"),
        }
    }
}

/// Every object a service has, with its interfaces and their properties.
pub type Tree = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// One `GetManagedObjects`; `None` when the service is not there.
pub fn objects(bus: &Connection, service: &str, root: &str) -> Option<Tree> {
    let manager = Some("org.freedesktop.DBus.ObjectManager");
    let reply = bus.call_method(Some(service), root, manager, "GetManagedObjects", &());
    reply.ok()?.body().deserialize().ok()
}

/// A property, if there and of this type.
pub fn get<T: TryFrom<OwnedValue>>(props: &HashMap<String, OwnedValue>, name: &str) -> Option<T> {
    T::try_from(props.get(name)?.try_clone().ok()?).ok()
}

/// Sets a property of a service's object.
pub fn set(
    bus: &Connection,
    service: &str,
    path: &str,
    interface: &str,
    name: &str,
    value: zbus::zvariant::Value<'_>,
) -> zbus::Result<()> {
    let body = (interface, name, value);
    bus.call_method(Some(service), path, Some(PROPERTIES), "Set", &body).map(drop)
}

/// Reads with `read` now and again after the signals `service` sends,
/// a few at a time; `say` hears what changed and returns false to stop.
pub fn follow<T: Clone + PartialEq + Send + 'static>(
    bus: Connection,
    service: &'static str,
    mut read: impl FnMut(&Connection) -> T + Send + 'static,
    mut say: impl FnMut(T, u64) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let (wake, woken) = std::sync::mpsc::channel();
        let rules = || -> zbus::Result<[MatchRule<'static>; 2]> {
            Ok([
                MatchRule::builder().msg_type(Type::Signal).sender(service)?.build(),
                // The service starting or stopping.
                MatchRule::builder()
                    .msg_type(Type::Signal)
                    .interface("org.freedesktop.DBus")?
                    .member("NameOwnerChanged")?
                    .arg(0, service)?
                    .build(),
            ])
        };
        for rule in rules().into_iter().flatten() {
            let wake = wake.clone();
            match MessageIterator::for_match_rule(rule, &bus, None) {
                Ok(signals) => {
                    std::thread::spawn(move || signals.into_iter().all(|_| wake.send(()).is_ok()));
                }
                Err(error) => log::warn!("cannot listen to {service}: {error}"),
            }
        }
        let mut last = None;
        loop {
            let at = stamp();
            let now = read(&bus);
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                if !say(now, at) {
                    return;
                }
            }
            if woken.recv().is_err() {
                return;
            }
            // Services send several changes at once: one read per half
            // second at most, and none while nothing is seen; a burst while
            // locked is read once when it is not.
            // cost: 500 ms once per burst of signals; parked while unseen.
            std::thread::sleep(Duration::from_millis(500));
            crate::theme::wait_seen();
            while woken.try_recv().is_ok() {}
        }
    });
}

/// Works the radios on a bus: the system bus, or a test's own.
#[derive(Clone)]
pub struct Radio {
    bus: Connection,
    answers: bluez::Answers,
    tell: Teller,
    /// Lifts an rfkill block; only for the real system.
    rfkill: bool,
    /// Panels open that want devices found.
    scans: Arc<AtomicUsize>,
}

/// How long a service may take to answer, so a hung one never hangs a job.
const WAIT: Duration = Duration::from_secs(60);

impl Radio {
    pub fn system(tell: &Teller, testing: bool) -> Option<Radio> {
        let bus = match testing {
            true => Err(zbus::Error::Failure("a test".into())),
            false => zbus::blocking::connection::Builder::system()
                .map(|builder| builder.method_timeout(WAIT))
                .and_then(|builder| builder.build()),
        };
        match bus {
            Ok(bus) => Some(Radio::on(bus, tell.clone(), true)),
            Err(error) => {
                log::warn!("no system bus, so no Wi-Fi or Bluetooth: {error}");
                let _ = tell.unbounded_send(News::Radio(Heard::Wifi(None, stamp())));
                let _ = tell.unbounded_send(News::Radio(Heard::Bluetooth(None, stamp())));
                None
            }
        }
    }

    pub fn on(bus: Connection, tell: Teller, rfkill: bool) -> Radio {
        let answers = bluez::serve_agent(&bus, tell.clone());
        bluez::watch(bus.clone(), tell.clone());
        netman::watch(bus.clone(), tell.clone());
        Radio { bus, answers, tell, rfkill, scans: Arc::default() }
    }

    /// Does the job in the background, then says how things are and how it went.
    pub fn start(&self, job: Job) {
        let radio = self.clone();
        std::thread::spawn(move || {
            let trouble = radio.work(&job).err();
            if let Some(trouble) = &trouble {
                log::warn!("{job:?}: {trouble}");
            }
            let at = stamp();
            let wifi = netman::read(&radio.bus);
            let _ = radio.tell.unbounded_send(News::Radio(Heard::Wifi(wifi, at)));
            let at = stamp();
            let bluetooth = bluez::read(&radio.bus);
            let _ = radio.tell.unbounded_send(News::Radio(Heard::Bluetooth(bluetooth, at)));
            let _ = radio.tell.unbounded_send(News::Radio(Heard::Done { job, trouble }));
        });
    }

    fn work(&self, job: &Job) -> Result<(), String> {
        let bus = &self.bus;
        match job {
            Job::WifiPower(on) => netman::power(bus, *on),
            Job::Join { ssid, password, hidden } => {
                netman::join(bus, ssid, password.as_deref(), *hidden)
            }
            Job::Leave(ssid) => netman::leave(bus, ssid),
            Job::Forget(ssid) => netman::forget(bus, ssid),
            Job::Vpn(name, on) => netman::vpn(bus, name, *on),
            Job::Hotspot(on) => netman::hotspot(bus, *on),
            Job::Airplane(on) => {
                // A computer without Bluetooth still goes into airplane mode.
                let _ = bluez::power(bus, !on, self.rfkill && !on);
                netman::power(bus, !on)
            }
            Job::BluetoothPower(on) => {
                bluez::power(bus, *on, self.rfkill)?;
                if *on && self.scans.load(Ordering::Relaxed) > 0 {
                    let _ = bluez::discover(bus, true);
                }
                Ok(())
            }
            Job::Pair(address) => bluez::pair(bus, address),
            Job::Connect(address) => bluez::connect(bus, address),
            Job::Disconnect(address) => bluez::disconnect(bus, address),
            Job::Remove(address) => bluez::remove(bus, address),
            Job::Rename(address, name) => bluez::rename(bus, address, name),
        }
    }

    /// The user answered a device being paired.
    pub fn answer(&self, id: u64, answer: Answer) {
        self.answers.answer(id, answer);
    }

    /// Looks for Bluetooth devices until the guard goes. Only while they
    /// are shown: looking can make sound in headphones stutter.
    pub fn scan(&self) -> Scan {
        if self.scans.fetch_add(1, Ordering::Relaxed) == 0 {
            let bus = self.bus.clone();
            std::thread::spawn(move || bluez::discover(&bus, true));
        }
        Scan(self.clone())
    }

    /// Wi-Fi looks around once; NetworkManager says what it found.
    pub fn look(&self) {
        let bus = self.bus.clone();
        std::thread::spawn(move || netman::scan(&bus));
    }
}

/// Bluetooth looks for devices while one is held: a panel that shows them.
pub struct Scan(Radio);

impl Drop for Scan {
    fn drop(&mut self) {
        if self.0.scans.fetch_sub(1, Ordering::Relaxed) == 1 {
            let bus = self.0.bus.clone();
            std::thread::spawn(move || bluez::discover(&bus, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bluetooth(on: bool) -> Option<Bluetooth> {
        Some(Bluetooth { on, ..Bluetooth::default() })
    }

    fn on(watch: &Watch) -> bool {
        watch.shown().bluetooth.unwrap().on
    }

    fn done(job: Job, trouble: Option<&str>) -> Heard {
        Heard::Done { job, trouble: trouble.map(String::from) }
    }

    #[test]
    fn a_switch_shows_what_was_asked_until_the_job_says_how_it_went() {
        let mut watch = Watch::default();
        let old = stamp();
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        let job = watch.ask(Job::BluetoothPower(true)).unwrap();
        assert_eq!(job, Job::BluetoothPower(true));
        assert!(on(&watch), "on at the click");
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        assert!(on(&watch), "a read during the job does not undo the click");
        watch.heard(Heard::Bluetooth(bluetooth(true), stamp()));
        watch.heard(done(Job::BluetoothPower(true), None));
        assert!(on(&watch) && watch.shown().job.is_none());
        watch.heard(Heard::Bluetooth(bluetooth(false), old));
        assert!(on(&watch), "a read older than the last shown is not shown");
    }

    #[test]
    fn a_failed_job_turns_the_switch_back_once_and_says_why() {
        let mut watch = Watch::default();
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        watch.ask(Job::BluetoothPower(true)).unwrap();
        assert!(on(&watch));
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        watch.heard(done(Job::BluetoothPower(true), Some("blocked")));
        assert!(!on(&watch));
        assert_eq!(watch.shown().trouble.as_deref(), Some("blocked"));
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        assert_eq!(watch.shown().trouble.as_deref(), Some("blocked"), "a read keeps it");
    }

    #[test]
    fn clicks_while_a_job_runs_wait_and_the_last_one_wins() {
        let mut watch = Watch::default();
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        watch.ask(Job::BluetoothPower(true)).unwrap();
        assert!(watch.ask(Job::BluetoothPower(false)).is_none(), "it waits");
        assert!(!on(&watch), "but shows at once");
        assert!(watch.ask(Job::BluetoothPower(true)).is_none());
        assert!(on(&watch));
        watch.heard(Heard::Bluetooth(bluetooth(true), stamp()));
        // The last ask is what already happened: nothing more to do.
        assert_eq!(watch.heard(done(Job::BluetoothPower(true), None)), None);
        assert!(on(&watch));
        watch.ask(Job::BluetoothPower(false)).unwrap();
        assert!(watch.ask(Job::BluetoothPower(true)).is_none(), "still waiting on the first");
        watch.heard(Heard::Bluetooth(bluetooth(false), stamp()));
        let next = watch.heard(done(Job::BluetoothPower(false), None));
        assert_eq!(next, Some(Job::BluetoothPower(true)), "the last ask runs next");
        assert!(on(&watch), "and shows meanwhile, never off in between");
    }

    #[test]
    fn a_wrong_password_asks_again() {
        let mut watch = Watch::default();
        let join = Job::Join { ssid: "Home".into(), password: Some("x".into()), hidden: false };
        watch.ask(join.clone());
        watch.heard(done(join, Some(WRONG_PASSWORD)));
        let question = Question::Password { ssid: "Home".into(), hidden: false, again: true };
        assert_eq!(watch.shown().question, Some(question));
    }

    #[test]
    fn a_pairing_question_ends_with_its_own_id_only() {
        let mut watch = Watch::default();
        let ask = |id| Question::Pairing { id, device: "Keys".into(), ask: Pairing::Pin };
        watch.heard(Heard::Ask(ask(2)));
        watch.heard(Heard::Over(1));
        assert_eq!(watch.shown().question, Some(ask(2)), "an older one ending leaves it");
        watch.heard(Heard::Over(2));
        assert_eq!(watch.shown().question, None);
    }

    #[test]
    fn rows_keep_their_place_while_scanning() {
        let mut order = Vec::new();
        let key = |n: &(&str, u8)| n.0.to_string();
        let group = |n: &(&str, u8)| (n.1 > 0) as u8;
        let mut first = vec![("a", 0), ("b", 1), ("c", 1)];
        settle(&mut order, &mut first, key, group);
        assert_eq!(first, [("a", 0), ("b", 1), ("c", 1)]);
        // A stronger one appears, and the others' strength changes order.
        let mut later = vec![("a", 0), ("new", 1), ("c", 1), ("b", 1)];
        settle(&mut order, &mut later, key, group);
        assert_eq!(later, [("a", 0), ("b", 1), ("c", 1), ("new", 1)], "new ones go last");
        // Connecting moves a row to its group.
        let mut joined = vec![("c", 0), ("a", 1), ("b", 1), ("new", 1)];
        settle(&mut order, &mut joined, key, group);
        assert_eq!(joined, [("c", 0), ("a", 1), ("b", 1), ("new", 1)]);
    }

    #[test]
    fn passwords_are_not_printed() {
        let job = Job::Join { ssid: "Home".into(), password: Some("secret".into()), hidden: false };
        assert!(!format!("{job:?}").contains("secret"));
    }
}
