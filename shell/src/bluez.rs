//! Bluetooth through BlueZ on the system bus: what there is, live, the jobs,
//! and an agent that turns a pairing device's questions into ours.

use std::{
    cmp::Reverse,
    collections::HashMap,
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::channel::oneshot;
use zbus::{
    blocking::Connection,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    link::{News, Teller},
    radio::{
        self, Answer, Bluetooth, Device, Heard, PROPERTIES, Pairing, Question, Tree, get, objects,
    },
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENT: &str = "/org/jelly/agent";
/// How long a question waits for the user.
const ASK_FOR: Duration = Duration::from_secs(60);

const NOT_RUNNING: &str = "Bluetooth is not running";

type Props = HashMap<String, OwnedValue>;

fn adapter(tree: &Tree) -> Option<(&OwnedObjectPath, &Props)> {
    let adapters = tree.iter().filter_map(|(path, all)| Some((path, all.get(ADAPTER)?)));
    adapters.min_by_key(|(path, _)| path.as_str())
}

/// The first adapter and its devices: connected first, then paired, then
/// the nearest.
pub fn bluetooth(tree: &Tree) -> Option<Bluetooth> {
    let (path, adapter) = adapter(tree)?;
    let under = format!("{}/", path.as_str());
    let mut devices: Vec<Device> = tree
        .iter()
        .filter(|(path, _)| path.as_str().starts_with(&under))
        .filter_map(|(_, all)| {
            let device = all.get(DEVICE)?;
            let address: String = get(device, "Address")?;
            let name: Option<String> = get(device, "Name");
            Some(Device {
                name: get(device, "Alias").or(name.clone()).unwrap_or(address.clone()),
                named: name.is_some(),
                connected: get(device, "Connected").unwrap_or(false),
                paired: get(device, "Paired").unwrap_or(false),
                battery: all.get(BATTERY).and_then(|battery| get(battery, "Percentage")),
                signal: get(device, "RSSI"),
                audio: get::<String>(device, "Icon").is_some_and(|icon| icon.starts_with("audio-")),
                address,
            })
        })
        .collect();
    devices.sort_by_cached_key(|d| {
        (!d.connected, !d.paired, Reverse(d.signal.unwrap_or(i16::MIN)), d.name.to_lowercase())
    });
    Some(Bluetooth {
        on: get(adapter, "Powered").unwrap_or(false),
        blocked: get::<String>(adapter, "PowerState").as_deref() == Some("off-blocked"),
        scanning: get(adapter, "Discovering").unwrap_or(false),
        devices,
    })
}

/// What there is now; `None` without BlueZ or an adapter.
pub fn read(bus: &Connection) -> Option<Bluetooth> {
    bluetooth(&objects(bus, BLUEZ, "/")?)
}

/// Says what there is whenever BlueZ says something changed.
pub fn watch(bus: Connection, tell: Teller) {
    let mut registered = false;
    let read = move |bus: &Connection| {
        let now = read(bus);
        // BlueZ came, or came back: our agent answers its questions.
        if now.is_none() {
            registered = false;
        } else if !registered {
            registered = register(bus).inspect_err(|e| log::warn!("no pairing agent: {e}")).is_ok();
        }
        now
    };
    let say = move |now, at| tell.unbounded_send(News::Radio(Heard::Bluetooth(now, at))).is_ok();
    radio::follow(bus, BLUEZ, read, say);
}

fn register(bus: &Connection) -> zbus::Result<()> {
    let manager = Some("org.bluez.AgentManager1");
    let path = ObjectPath::try_from(AGENT)?;
    // Already there after a restart of the shell's watch: that is fine.
    let _ = bus.call_method(
        Some(BLUEZ),
        "/org/bluez",
        manager,
        "RegisterAgent",
        &(&path, "KeyboardDisplay"),
    );
    bus.call_method(Some(BLUEZ), "/org/bluez", manager, "RequestDefaultAgent", &(&path,))?;
    Ok(())
}

/// What a BlueZ error means, in plain words.
pub fn plain(error: zbus::Error) -> String {
    match &error {
        zbus::Error::MethodError(name, text, _) => {
            words(name.as_str().rsplit('.').next().unwrap_or_default(), text.as_deref())
        }
        _ => error.to_string(),
    }
}

fn words(name: &str, text: Option<&str>) -> String {
    let text = text.unwrap_or_default();
    let has = |part: &str| text.to_lowercase().contains(part);
    match name {
        "AuthenticationFailed" => "wrong PIN or code",
        "AuthenticationCanceled" => "pairing was cancelled",
        "AuthenticationRejected" => "pairing was turned down",
        "AuthenticationTimeout" => "it did not answer in time",
        "ConnectionAttemptFailed" => "it did not answer: is it on and nearby?",
        "InProgress" => "already connecting",
        "AlreadyConnected" => "already connected",
        "AlreadyExists" => "already paired",
        "NotReady" => "Bluetooth is not ready yet",
        "DoesNotExist" | "UnknownObject" => "it is gone",
        "NotSupported" | "ProfileUnavailable" => "it has nothing this computer can use",
        "Blocked" => "Bluetooth is blocked",
        "ServiceUnknown" | "NameHasNoOwner" => NOT_RUNNING,
        _ if has("timeout") || has("host is down") => "it did not answer: is it on and nearby?",
        _ if has("profile-unavailable") => "it has nothing this computer can use",
        _ if has("busy") => "it is busy: try again in a moment",
        _ if has("refused") => "it refused",
        _ if has("rfkill") || has("blocked") => "Bluetooth is blocked",
        _ if text.is_empty() => "it did not work",
        _ => text,
    }
    .to_string()
}

fn device(bus: &Connection, address: &str) -> Result<OwnedObjectPath, String> {
    let tree = objects(bus, BLUEZ, "/").ok_or(NOT_RUNNING)?;
    let mut devices = tree.iter().filter(|(_, all)| {
        let address_of = all.get(DEVICE).and_then(|device| get::<String>(device, "Address"));
        address_of.as_deref() == Some(address)
    });
    devices.next().map(|(path, _)| path.clone()).ok_or_else(|| "it is gone".into())
}

fn call(bus: &Connection, path: &str, interface: &str, method: &str) -> zbus::Result<()> {
    bus.call_method(Some(BLUEZ), path, Some(interface), method, &()).map(drop)
}

/// Lifts the soft block on Bluetooth, as `rfkill unblock bluetooth` does.
fn unblock() -> std::io::Result<()> {
    // struct rfkill_event: index (u32), type (2: Bluetooth), op (3: change
    // all), soft, hard.
    let event = [0u8, 0, 0, 0, 2, 3, 0, 0];
    std::fs::OpenOptions::new().write(true).open("/dev/rfkill")?.write_all(&event)
}

/// Turns the adapter on or off. With `rfkill`, a block is lifted first.
pub fn power(bus: &Connection, on: bool, rfkill: bool) -> Result<(), String> {
    let tree = objects(bus, BLUEZ, "/").ok_or(NOT_RUNNING)?;
    let (path, adapter) = adapter(&tree).ok_or("there is no Bluetooth adapter")?;
    let blocked = get::<String>(adapter, "PowerState").as_deref() == Some("off-blocked");
    let set = || radio::set(bus, BLUEZ, path.as_str(), ADAPTER, "Powered", Value::from(on));
    if !(on && blocked) {
        return set().map_err(plain);
    }
    if !rfkill {
        return Err("Bluetooth is blocked: airplane mode is on".into());
    }
    unblock().map_err(|error| format!("Bluetooth is blocked, and stays so: {error}"))?;
    // The adapter needs a moment after the block is lifted.
    let mut tried = set();
    for _ in 0..5 {
        if tried.is_ok() {
            break;
        }
        // cost: no event for the adapter being ready; at most 5 tries, 3 s.
        std::thread::sleep(Duration::from_millis(600));
        tried = set();
    }
    tried.map_err(plain)
}

/// Starts or stops looking for devices, while the adapter is on.
pub fn discover(bus: &Connection, on: bool) -> Result<(), String> {
    let tree = objects(bus, BLUEZ, "/").ok_or(NOT_RUNNING)?;
    let (path, adapter) = adapter(&tree).ok_or("there is no Bluetooth adapter")?;
    if on && !get::<bool>(adapter, "Powered").unwrap_or(false) {
        return Ok(());
    }
    let method = if on { "StartDiscovery" } else { "StopDiscovery" };
    call(bus, path.as_str(), ADAPTER, method).map_err(plain)
}

/// Pairs, trusts so it may come back by itself, and connects: one click.
pub fn pair(bus: &Connection, address: &str) -> Result<(), String> {
    let path = device(bus, address)?;
    if let Err(error) = call(bus, path.as_str(), DEVICE, "Pair") {
        let paired = matches!(&error, zbus::Error::MethodError(name, ..)
            if name.as_str() == "org.bluez.Error.AlreadyExists");
        if !paired {
            return Err(plain(error));
        }
    }
    radio::set(bus, BLUEZ, path.as_str(), DEVICE, "Trusted", Value::from(true)).map_err(plain)?;
    call(bus, path.as_str(), DEVICE, "Connect").map_err(plain)
}

pub fn connect(bus: &Connection, address: &str) -> Result<(), String> {
    call(bus, device(bus, address)?.as_str(), DEVICE, "Connect").map_err(plain)
}

pub fn disconnect(bus: &Connection, address: &str) -> Result<(), String> {
    call(bus, device(bus, address)?.as_str(), DEVICE, "Disconnect").map_err(plain)
}

/// Forgets it: it must pair again to come back.
pub fn remove(bus: &Connection, address: &str) -> Result<(), String> {
    let path = device(bus, address)?;
    let tree = objects(bus, BLUEZ, "/").ok_or(NOT_RUNNING)?;
    let (adapter, _) = adapter(&tree).ok_or("there is no Bluetooth adapter")?;
    bus.call_method(Some(BLUEZ), adapter.as_str(), Some(ADAPTER), "RemoveDevice", &(&path,))
        .map(drop)
        .map_err(plain)
}

pub fn rename(bus: &Connection, address: &str, name: &str) -> Result<(), String> {
    let path = device(bus, address)?;
    let name = Value::from(name.trim());
    radio::set(bus, BLUEZ, path.as_str(), DEVICE, "Alias", name).map_err(plain)
}

/// The question waiting for the user, if any.
#[derive(Default)]
struct Waiting {
    id: u64,
    reply: Option<oneshot::Sender<Answer>>,
    /// Being paired, for a cancel of what is only shown.
    device: Option<OwnedObjectPath>,
}

/// Where the user's answers go.
#[derive(Clone)]
pub struct Answers {
    waiting: Arc<Mutex<Waiting>>,
    bus: Connection,
}

impl Answers {
    /// A new question replaces the last one, which is turned down.
    fn open(
        &self,
        device: &OwnedObjectPath,
        wait: bool,
    ) -> (u64, Option<oneshot::Receiver<Answer>>) {
        let mut waiting = self.waiting.lock().unwrap();
        if let Some(old) = waiting.reply.take() {
            let _ = old.send(Answer::No);
        }
        waiting.id += 1;
        waiting.device = Some(device.clone());
        let (reply, answer) = match wait {
            true => {
                let (reply, answer) = oneshot::channel();
                (Some(reply), Some(answer))
            }
            false => (None, None),
        };
        waiting.reply = reply;
        (waiting.id, answer)
    }

    pub fn answer(&self, id: u64, answer: Answer) {
        let mut waiting = self.waiting.lock().unwrap();
        if waiting.id != id {
            return;
        }
        if let Some(reply) = waiting.reply.take() {
            waiting.device = None;
            let _ = reply.send(answer);
        } else if answer == Answer::No
            && let Some(device) = waiting.device.take()
        {
            // Only shown: the pairing itself is called off.
            let bus = self.bus.clone();
            std::thread::spawn(move || call(&bus, device.as_str(), DEVICE, "CancelPairing"));
        }
    }

    /// BlueZ gave up on the question.
    fn cancel(&self) -> u64 {
        let mut waiting = self.waiting.lock().unwrap();
        if let Some(reply) = waiting.reply.take() {
            let _ = reply.send(Answer::No);
        }
        waiting.device = None;
        waiting.id
    }
}

/// Serves the agent on the bus; the watch registers it with BlueZ.
pub fn serve_agent(bus: &Connection, tell: Teller) -> Answers {
    let answers = Answers { waiting: Arc::default(), bus: bus.clone() };
    let agent = Agent { answers: answers.clone(), tell };
    if let Err(error) = bus.object_server().at(AGENT, agent) {
        log::warn!("no pairing agent: {error}");
    }
    answers
}

struct Agent {
    answers: Answers,
    tell: Teller,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
}

fn turned_down() -> Refused {
    Refused::Rejected("turned down".into())
}

async fn alias(bus: &zbus::Connection, device: &OwnedObjectPath) -> String {
    let body = (DEVICE, "Alias");
    let reply = bus.call_method(Some(BLUEZ), device.as_str(), Some(PROPERTIES), "Get", &body);
    let value = reply.await.ok().and_then(|reply| reply.body().deserialize::<OwnedValue>().ok());
    value.and_then(|value| String::try_from(value).ok()).unwrap_or_else(|| "the device".into())
}

impl Agent {
    /// Puts the question in the panel and waits for the answer, or for
    /// BlueZ or the clock to call it off. Questions only shown return at once.
    async fn ask(&self, bus: &zbus::Connection, device: &OwnedObjectPath, ask: Pairing) -> Answer {
        let name = alias(bus, device).await;
        let wait = !matches!(ask, Pairing::Type(_));
        let (id, answer) = self.answers.open(device, wait);
        let question = Question::Pairing { id, device: name, ask };
        let _ = self.tell.unbounded_send(News::Radio(Heard::Ask(question)));
        let Some(answer) = answer else { return Answer::Yes };
        let answers = self.answers.clone();
        std::thread::spawn(move || {
            // cost: one sleeping thread per pairing question, gone after ASK_FOR.
            std::thread::sleep(ASK_FOR);
            answers.answer(id, Answer::No);
        });
        let answer = answer.await.unwrap_or(Answer::No);
        let _ = self.tell.unbounded_send(News::Radio(Heard::Over(id)));
        answer
    }
}

fn yes(answer: Answer) -> Result<(), Refused> {
    if answer == Answer::Yes { Ok(()) } else { Err(turned_down()) }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    async fn request_pin_code(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
    ) -> Result<String, Refused> {
        match self.ask(bus, &device, Pairing::Pin).await {
            Answer::Text(pin) if (1..=16).contains(&pin.trim().len()) => Ok(pin.trim().into()),
            _ => Err(turned_down()),
        }
    }

    async fn display_pin_code(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
        pincode: String,
    ) {
        self.ask(bus, &device, Pairing::Type(pincode)).await;
    }

    async fn request_passkey(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
    ) -> Result<u32, Refused> {
        match self.ask(bus, &device, Pairing::Passkey).await {
            Answer::Text(code) => {
                code.trim().parse().ok().filter(|code| *code <= 999_999).ok_or_else(turned_down)
            }
            _ => Err(turned_down()),
        }
    }

    async fn display_passkey(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
        passkey: u32,
        entered: u16,
    ) {
        // Called again for each key typed on the device: the question stays.
        if entered == 0 {
            self.ask(bus, &device, Pairing::Type(format!("{passkey:06}"))).await;
        }
    }

    async fn request_confirmation(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> Result<(), Refused> {
        yes(self.ask(bus, &device, Pairing::Confirm(passkey)).await)
    }

    async fn request_authorization(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
    ) -> Result<(), Refused> {
        yes(self.ask(bus, &device, Pairing::Allow).await)
    }

    async fn authorize_service(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        device: OwnedObjectPath,
        _uuid: String,
    ) -> Result<(), Refused> {
        yes(self.ask(bus, &device, Pairing::Service).await)
    }

    fn cancel(&self) {
        let id = self.answers.cancel();
        let _ = self.tell.unbounded_send(News::Radio(Heard::Over(id)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        fakebus::{Bus, Fake, next, v},
        radio::{Job, Radio},
    };

    const HCI: &str = "/org/bluez/hci0";
    const BUDS: &str = "11:11:11:11:11:11";
    const PHONE: &str = "22:22:22:22:22:22";
    const KEYS: &str = "33:33:33:33:33:33";
    const GONE: &str = "44:44:44:44:44:44";
    const BOARD: &str = "55:55:55:55:55:55";
    const FAR: &str = "66:66:66:66:66:66";

    fn path(address: &str) -> String {
        format!("{HCI}/dev_{}", address.replace(':', "_"))
    }

    fn put_device(fake: &Fake, address: &str, name: &str, paired: bool) {
        let props = vec![
            ("Address", v(address)),
            ("Name", v(name)),
            ("Alias", v(name)),
            ("Paired", v(paired)),
            ("Connected", v(false)),
            ("Trusted", v(false)),
            ("Icon", v(if address == BUDS { "audio-headphones" } else { "phone" })),
            ("RSSI", v(-50i16)),
        ];
        fake.put(&path(address), DEVICE, props);
    }

    fn agent_call<B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType>(
        fake: &Fake,
        method: &str,
        body: &B,
    ) -> zbus::Result<zbus::message::Message> {
        let notes = fake.notes.lock().unwrap().clone();
        let (who, at) = (&notes["agent"], &notes["agent path"]);
        fake.bus.call_method(
            Some(who.as_str()),
            at.as_str(),
            Some("org.bluez.Agent1"),
            method,
            body,
        )
    }

    /// A BlueZ with one adapter, on, and paired headphones.
    fn bluez(bus: &Bus) -> Arc<Fake> {
        let fake = Fake::serve(bus, BLUEZ, "/", |fake, call| {
            let header = call.header();
            let member = header.member().map(|m| m.to_string()).unwrap_or_default();
            let at = header.path().map(|p| p.to_string()).unwrap_or_default();
            let address_at =
                at.rsplit("dev_").next().unwrap_or_default().replace('_', ":").to_string();
            let paired = |fake: &Fake| fake.set(&at, DEVICE, "Paired", v(true));
            match member.as_str() {
                "RegisterAgent" => {
                    let (agent, _): (OwnedObjectPath, String) = call.body().deserialize().unwrap();
                    let mut notes = fake.notes.lock().unwrap();
                    notes.insert("agent".into(), header.sender().unwrap().to_string());
                    notes.insert("agent path".into(), agent.to_string());
                }
                "RequestDefaultAgent" => {}
                "StartDiscovery" => {
                    fake.set(HCI, ADAPTER, "Discovering", v(true));
                    for (address, name) in
                        [(PHONE, "Phone"), (KEYS, "Keys"), (GONE, "Gone"), (BOARD, "Board")]
                    {
                        put_device(fake, address, name, false);
                    }
                }
                "StopDiscovery" => fake.set(HCI, ADAPTER, "Discovering", v(false)),
                "RemoveDevice" => {
                    let (device,): (OwnedObjectPath,) = call.body().deserialize().unwrap();
                    fake.remove(device.as_str());
                }
                "CancelPairing" => {
                    fake.notes.lock().unwrap().insert("cancelled".into(), at.clone());
                }
                "Pair" => {
                    let device = ObjectPath::try_from(at.as_str()).unwrap();
                    let answer = match address_at.as_str() {
                        PHONE => agent_call(fake, "RequestConfirmation", &(&device, 123456u32))
                            .map(drop)
                            .map_err(|_| "AuthenticationRejected"),
                        KEYS => match agent_call(fake, "RequestPinCode", &(&device,)) {
                            Ok(reply)
                                if reply.body().deserialize::<String>().unwrap() == "0000" =>
                            {
                                Ok(())
                            }
                            _ => Err("AuthenticationFailed"),
                        },
                        GONE => {
                            let fake2 = fake.bus.clone();
                            let notes = fake.notes.lock().unwrap().clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(300));
                                let (who, at) = (&notes["agent"], &notes["agent path"]);
                                let agent = Some("org.bluez.Agent1");
                                let _ = fake2.call_method(
                                    Some(who.as_str()),
                                    at.as_str(),
                                    agent,
                                    "Cancel",
                                    &(),
                                );
                            });
                            let _ = agent_call(fake, "RequestConfirmation", &(&device, 1u32));
                            Err("AuthenticationCanceled")
                        }
                        BOARD => {
                            agent_call(fake, "DisplayPasskey", &(&device, 4821u32, 0u16)).unwrap();
                            let start = std::time::Instant::now();
                            loop {
                                if fake.notes.lock().unwrap().contains_key("cancelled") {
                                    break Err("AuthenticationCanceled");
                                }
                                if start.elapsed() > Duration::from_secs(3) {
                                    break Ok(());
                                }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        }
                        _ => Ok(()),
                    };
                    match answer {
                        Ok(()) => paired(fake),
                        Err(name) => {
                            return fake.fail(call, &format!("org.bluez.Error.{name}"), "");
                        }
                    }
                }
                "Connect" if address_at == FAR => {
                    return fake.fail(call, "org.bluez.Error.Failed", "br-connection-page-timeout");
                }
                "Connect" => fake.set(&at, DEVICE, "Connected", v(true)),
                "Disconnect" => fake.set(&at, DEVICE, "Connected", v(false)),
                _ => return false,
            }
            fake.ok(call, &());
            true
        });
        let adapter = vec![
            ("Address", v("AA:AA:AA:AA:AA:AA")),
            ("Powered", v(true)),
            ("PowerState", v("on")),
            ("Discovering", v(false)),
        ];
        fake.put(HCI, ADAPTER, adapter);
        put_device(&fake, BUDS, "Buds", true);
        fake.put(&path(BUDS), BATTERY, vec![("Percentage", v(80u8))]);
        put_device(&fake, FAR, "Far", true);
        fake
    }

    type News = futures::channel::mpsc::UnboundedReceiver<crate::link::News>;

    fn start() -> (Bus, Arc<Fake>, Radio, News) {
        let bus = Bus::new();
        let fake = bluez(&bus);
        let (tell, mut news) = futures::channel::mpsc::unbounded();
        let radio = Radio::on(bus.connect(), tell, false);
        // Ready once the agent is there.
        devices(&mut news, |b| b.on);
        let start = std::time::Instant::now();
        while !fake.notes.lock().unwrap().contains_key("agent") {
            assert!(start.elapsed() < Duration::from_secs(5), "the agent never came");
            std::thread::sleep(Duration::from_millis(10));
        }
        (bus, fake, radio, news)
    }

    fn devices(news: &mut News, want: impl Fn(&Bluetooth) -> bool) -> Bluetooth {
        let Heard::Bluetooth(Some(b), _) =
            next(news, |h| matches!(h, Heard::Bluetooth(Some(b), _) if want(b)))
        else {
            unreachable!()
        };
        b
    }

    fn done(news: &mut News) -> Option<String> {
        let Heard::Done { trouble, .. } = next(news, |h| matches!(h, Heard::Done { .. })) else {
            unreachable!()
        };
        trouble
    }

    fn asked(news: &mut News) -> (u64, String, Pairing) {
        let Heard::Ask(Question::Pairing { id, device, ask }) =
            next(news, |h| matches!(h, Heard::Ask(_)))
        else {
            unreachable!()
        };
        (id, device, ask)
    }

    fn find<'b>(b: &'b Bluetooth, address: &str) -> Option<&'b Device> {
        b.devices.iter().find(|d| d.address == address)
    }

    #[test]
    fn power_and_discovery_show_live() {
        let (bus, fake, radio, mut news) = start();
        let first = read(&bus.connect()).unwrap();
        let buds = find(&first, BUDS).unwrap();
        assert!(buds.paired && buds.audio && buds.battery == Some(80));
        radio.start(Job::BluetoothPower(false));
        assert_eq!(done(&mut news), None);
        assert!(!fake.read::<bool>(HCI, ADAPTER, "Powered").unwrap());
        radio.start(Job::BluetoothPower(true));
        assert_eq!(done(&mut news), None);
        let scan = radio.scan();
        let found = devices(&mut news, |b| b.scanning && find(b, PHONE).is_some());
        assert_eq!(found.devices.last().map(|d| d.paired), Some(false), "nearby ones go last");
        drop(scan);
        devices(&mut news, |b| !b.scanning);
    }

    #[test]
    fn a_blocked_adapter_says_so() {
        let (_bus, fake, radio, mut news) = start();
        fake.set(HCI, ADAPTER, "PowerState", v("off-blocked"));
        fake.set(HCI, ADAPTER, "Powered", v(false));
        assert!(devices(&mut news, |b| b.blocked).blocked);
        radio.start(Job::BluetoothPower(true));
        assert_eq!(done(&mut news).as_deref(), Some("Bluetooth is blocked: airplane mode is on"));
    }

    #[test]
    fn pairing_with_a_number_to_confirm() {
        let (_bus, fake, radio, mut news) = start();
        let _scan = radio.scan();
        devices(&mut news, |b| find(b, PHONE).is_some());
        radio.start(Job::Pair(PHONE.into()));
        let (id, device, ask) = asked(&mut news);
        assert_eq!((device.as_str(), ask), ("Phone", Pairing::Confirm(123456)));
        radio.answer(id, Answer::Yes);
        assert_eq!(done(&mut news), None);
        let phone = path(PHONE);
        assert!(fake.read::<bool>(&phone, DEVICE, "Trusted").unwrap(), "trusted");
        devices(&mut news, |b| find(b, PHONE).is_some_and(|d| d.paired && d.connected));
    }

    #[test]
    fn a_number_turned_down_does_not_pair() {
        let (_bus, _fake, radio, mut news) = start();
        let _scan = radio.scan();
        devices(&mut news, |b| find(b, PHONE).is_some());
        radio.start(Job::Pair(PHONE.into()));
        let (id, ..) = asked(&mut news);
        radio.answer(id, Answer::No);
        assert_eq!(done(&mut news).as_deref(), Some("pairing was turned down"));
    }

    #[test]
    fn a_pin_typed_right_and_wrong() {
        let (_bus, _fake, radio, mut news) = start();
        let _scan = radio.scan();
        devices(&mut news, |b| find(b, KEYS).is_some());
        radio.start(Job::Pair(KEYS.into()));
        let (id, _, ask) = asked(&mut news);
        assert_eq!(ask, Pairing::Pin);
        radio.answer(id, Answer::Text("1234".into()));
        assert_eq!(done(&mut news).as_deref(), Some("wrong PIN or code"));
        radio.start(Job::Pair(KEYS.into()));
        let (id, ..) = asked(&mut news);
        radio.answer(id, Answer::Text("0000".into()));
        assert_eq!(done(&mut news), None);
    }

    #[test]
    fn pairing_called_off_by_the_device_and_by_the_user() {
        let (_bus, _fake, radio, mut news) = start();
        let _scan = radio.scan();
        devices(&mut news, |b| find(b, BOARD).is_some());
        radio.start(Job::Pair(GONE.into()));
        let (id, ..) = asked(&mut news);
        assert!(
            matches!(next(&mut news, |h| matches!(h, Heard::Over(_))), Heard::Over(over) if over == id)
        );
        assert_eq!(done(&mut news).as_deref(), Some("pairing was cancelled"));

        radio.start(Job::Pair(BOARD.into()));
        let (id, _, ask) = asked(&mut news);
        assert_eq!(ask, Pairing::Type("004821".into()));
        radio.answer(id, Answer::No);
        assert_eq!(done(&mut news).as_deref(), Some("pairing was cancelled"));
    }

    #[test]
    fn connect_fails_in_plain_words_and_forget_and_rename_work() {
        let (_bus, fake, radio, mut news) = start();
        radio.start(Job::Connect(FAR.into()));
        assert_eq!(done(&mut news).as_deref(), Some("it did not answer: is it on and nearby?"));
        radio.start(Job::Connect(BUDS.into()));
        assert_eq!(done(&mut news), None);
        radio.start(Job::Rename(BUDS.into(), "My buds".into()));
        assert_eq!(done(&mut news), None);
        devices(&mut news, |b| find(b, BUDS).is_some_and(|d| d.name == "My buds" && d.connected));
        // The battery changes, and the panel hears without asking.
        fake.set(&path(BUDS), BATTERY, "Percentage", v(55u8));
        devices(&mut news, |b| find(b, BUDS).is_some_and(|d| d.battery == Some(55)));
        radio.start(Job::Remove(BUDS.into()));
        assert_eq!(done(&mut news), None);
        devices(&mut news, |b| find(b, BUDS).is_none());
    }

    #[test]
    fn errors_in_plain_words() {
        assert_eq!(words("InProgress", None), "already connecting");
        assert_eq!(
            words("Failed", Some("br-connection-profile-unavailable")),
            "it has nothing this computer can use"
        );
        assert_eq!(
            words("Failed", Some("Host is down")),
            "it did not answer: is it on and nearby?"
        );
        assert_eq!(words("Failed", None), "it did not work");
        assert_eq!(words("Failed", Some("Something odd")), "Something odd");
    }
}
