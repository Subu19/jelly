//! Jelly's own password dialog for GNOME Keyring, in place of gcr-prompter's
//! GTK one: the shell is the session's "system prompter".
//!
//! gnome-keyring asks over the session bus, one prompt at a time. The
//! password goes back to it encrypted, by gcr's secret exchange; never to a
//! file or the log. When the shell is not running, the bus starts
//! gcr-prompter as before.

use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, channel},
    },
};

use base64::{Engine, engine::general_purpose::STANDARD};
use cbc::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::Sha256;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    fdo::RequestNameFlags,
    message::{Message, Type},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    link::{News, Teller},
    polkit::{Asking, Secret},
};

const NAME: &str = "org.gnome.keyring.SystemPrompter";
const PATH: &str = "/org/gnome/keyring/Prompter";
const PROMPTER: &str = "org.gnome.keyring.internal.Prompter";
const CALLBACK: &str = "org.gnome.keyring.internal.Prompter.Callback";
const FAILED: &str = "org.freedesktop.DBus.Error.Failed";
const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
/// The keyring asks one prompt at a time; more than this queued is a flood.
const MOST_WAITING: usize = 16;

/// Who asks: a bus name, and the path of its callback object there.
type Caller = (String, String);

/// The one prompt that may ask now.
struct Prompt {
    id: u64,
    caller: Caller,
    exchange: Exchange,
    /// gnome-keyring sends only what changed: all it said so far.
    props: HashMap<String, OwnedValue>,
    /// The dialog's cookie and answers, while it is up.
    dialog: Option<(String, Arc<Mutex<Receiver<Secret>>>)>,
    /// A PerformPrompt waits for the dialog's answer.
    asked: bool,
}

#[derive(Default)]
struct Prompts {
    active: Option<Prompt>,
    waiting: VecDeque<Caller>,
    /// For prompt ids, never used twice.
    count: u64,
}

struct Prompter {
    bus: Connection,
    tell: Teller,
    prompts: Mutex<Prompts>,
    /// For dialog cookies, never used twice.
    dialogs: AtomicU64,
}

/// Asks for keyring passwords, unless gcr-prompter already does.
pub fn serve(tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = Connection::session().and_then(|bus| serve_on(bus, tell)) {
            log::warn!("gcr-prompter asks for keyring passwords: {error}");
        }
    });
}

/// Takes the prompter's name, then answers on this thread while the bus lasts.
fn serve_on(bus: Connection, tell: Teller) -> zbus::Result<()> {
    // Not zbus's interface macro: gnome-keyring drops a PromptReady that comes
    // before the reply to BeginPrompting, so the order of replies and calls
    // is ours to keep. Listening before the name is ours misses no call.
    let messages = MessageIterator::from(&bus);
    let vanished = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .build();
    DBusProxy::new(&bus)?.add_match_rule(vanished)?;
    // shortcut: if gcr-prompter holds the name when the shell starts, it keeps
    // it for the session; take it over with ReplaceExisting if that is seen.
    bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())?;
    let me =
        Arc::new(Prompter { bus, tell, prompts: Mutex::default(), dialogs: AtomicU64::new(0) });
    for message in messages.flatten() {
        match message.message_type() {
            Type::MethodCall => me.called(&message),
            Type::Signal => me.vanished(&message),
            _ => {}
        }
    }
    Ok(())
}

impl Prompter {
    fn say(&self, cookie: &str, asking: Asking) {
        let _ = self.tell.unbounded_send(News::Ask(cookie.to_string(), asking));
    }

    fn called(self: &Arc<Self>, message: &Message) {
        let header = message.header();
        let fail = |name: &str, text: &str| {
            let _ = self.bus.reply_error(&header, name, &text);
        };
        let mine = header.path().is_some_and(|path| path.as_str() == PATH)
            && header.interface().is_some_and(|interface| interface.as_str() == PROMPTER);
        let member = header.member().map(|member| member.to_string()).unwrap_or_default();
        let Some(sender) = header.sender().map(|sender| sender.to_string()) else { return };
        if mine && member == "BeginPrompting" && !self.keyring_calls(&sender) {
            return fail("org.freedesktop.DBus.Error.AccessDenied", "Only the keyring may ask");
        }
        let mut prompts = self.prompts.lock().unwrap();
        match (mine, member.as_str()) {
            (true, "BeginPrompting") => {
                let Ok(path) = message.body().deserialize::<OwnedObjectPath>() else {
                    return fail(INVALID, "Invalid arguments");
                };
                let caller = (sender, path.to_string());
                let active = prompts.active.as_ref().is_some_and(|prompt| prompt.caller == caller);
                if active || prompts.waiting.contains(&caller) {
                    return fail(FAILED, "Already begun prompting for this prompt callback");
                }
                if prompts.waiting.len() >= MOST_WAITING {
                    return fail(FAILED, "Too many prompts waiting");
                }
                // First the reply, then its PromptReady: see serve_on.
                let _ = self.bus.reply(&header, &());
                prompts.waiting.push_back(caller);
                self.next(&mut prompts);
            }
            (true, "PerformPrompt") => {
                type Asked = (OwnedObjectPath, String, HashMap<String, OwnedValue>, String);
                let Ok((path, kind, props, sent)) = message.body().deserialize::<Asked>() else {
                    return fail(INVALID, "Invalid arguments");
                };
                let caller = (sender, path.to_string());
                let Some(prompt) = prompts.active.as_mut().filter(|prompt| prompt.caller == caller)
                else {
                    return fail(FAILED, "Not begun prompting for this prompt callback");
                };
                if prompt.asked {
                    return fail(FAILED, "Already performing a prompt for this prompt callback");
                }
                prompt.props.extend(props);
                if !prompt.exchange.receive(&sent) {
                    return fail(INVALID, "Invalid secret exchange received");
                }
                match kind.as_str() {
                    // shortcut: a yes/no question (gnome-keyring asks one to
                    // store a keyring unencrypted) is answered no, unseen;
                    // give the dialog Continue and Cancel when one matters.
                    "confirm" => {
                        let _ = self.bus.reply(&header, &());
                        self.ready(prompt.id, &caller, "no", prompt.exchange.send(None));
                    }
                    "password" => {
                        let _ = self.bus.reply(&header, &());
                        self.ask(prompt);
                    }
                    _ => fail(INVALID, "Invalid type argument"),
                }
            }
            (true, "StopPrompting") => {
                let Ok(path) = message.body().deserialize::<OwnedObjectPath>() else {
                    return fail(INVALID, "Invalid arguments");
                };
                let caller = (sender, path.to_string());
                let _ = self.bus.reply(&header, &());
                if self.forget(&mut prompts, |other| *other == caller) {
                    self.done(caller);
                }
                self.next(&mut prompts);
            }
            _ => fail("org.freedesktop.DBus.Error.UnknownMethod", "Unknown method"),
        }
    }

    /// Whether `sender` is the process that owns the keyring: no other
    /// program may raise the dialog with its own words.
    fn keyring_calls(&self, sender: &str) -> bool {
        let Ok(dbus) = DBusProxy::new(&self.bus) else { return false };
        let pid = |name: &str| {
            let name = zbus::names::BusName::try_from(name).ok()?;
            dbus.get_connection_unix_process_id(name).ok()
        };
        let Some(caller) = pid(sender) else { return false };
        ["org.gnome.keyring", "org.freedesktop.secrets"]
            .iter()
            .any(|name| pid(name) == Some(caller))
    }

    /// A gnome-keyring that went away holds up no one.
    fn vanished(self: &Arc<Self>, message: &Message) {
        let header = message.header();
        let from_bus =
            header.sender().is_some_and(|sender| sender.as_str() == "org.freedesktop.DBus");
        let changed = header.member().is_some_and(|member| member.as_str() == "NameOwnerChanged");
        let Ok((name, _, owner)) = message.body().deserialize::<(String, String, String)>() else {
            return;
        };
        if from_bus && changed && owner.is_empty() {
            let mut prompts = self.prompts.lock().unwrap();
            self.forget(&mut prompts, |(caller, _)| *caller == name);
            self.next(&mut prompts);
        }
    }

    /// Drops the prompts `which` picks, closing the dialog; whether any was.
    fn forget(&self, prompts: &mut Prompts, which: impl Fn(&Caller) -> bool) -> bool {
        let before = prompts.waiting.len();
        prompts.waiting.retain(|caller| !which(caller));
        let active = prompts.active.take_if(|prompt| which(&prompt.caller));
        if let Some((cookie, _)) = active.as_ref().and_then(|prompt| prompt.dialog.as_ref()) {
            self.say(cookie, Asking::Close);
        }
        active.is_some() || prompts.waiting.len() != before
    }

    /// One prompt at a time: the next caller waiting is told it may ask.
    fn next(self: &Arc<Self>, prompts: &mut Prompts) {
        if prompts.active.is_some() {
            return;
        }
        let Some(caller) = prompts.waiting.pop_front() else { return };
        prompts.count += 1;
        let exchange = Exchange::new();
        self.ready(prompts.count, &caller, "", exchange.send(None));
        let (id, props, dialog, asked) = (prompts.count, HashMap::new(), None, false);
        prompts.active = Some(Prompt { id, caller, exchange, props, dialog, asked });
    }

    /// Shows the dialog, or says on the one up why it asks again, and
    /// answers when the password is typed.
    fn ask(self: &Arc<Self>, prompt: &mut Prompt) {
        let text = |key: &str| match prompt.props.get(key).map(|value| &**value) {
            Some(Value::Str(text)) if !text.is_empty() => Some(text.to_string()),
            _ => None,
        };
        let new = matches!(
            prompt.props.get("password-new").map(|value| &**value),
            Some(Value::Bool(true))
        );
        let typed = match &prompt.dialog {
            Some((cookie, typed)) => {
                // A wrong password: gnome-keyring says so and asks again.
                self.say(cookie, Asking::Note(text("warning").unwrap_or("Try again".into())));
                typed.clone()
            }
            None => {
                let heading = text("title").or(text("message"));
                let heading = heading.unwrap_or_else(|| "Unlock your keyring".into());
                let message = text("description").unwrap_or_default();
                let (answers, typed) = channel();
                // A cookie of its own: one closed is never confused with it.
                let count = self.dialogs.fetch_add(1, Ordering::Relaxed);
                let cookie = format!("keyring-{count}");
                self.say(&cookie, Asking::Open { message, heading, answers });
                let typed = Arc::new(Mutex::new(typed));
                prompt.dialog = Some((cookie, typed.clone()));
                typed
            }
        };
        prompt.asked = true;
        let (me, id) = (self.clone(), prompt.id);
        let cookie = prompt.dialog.as_ref().map(|(cookie, _)| cookie.clone()).unwrap_or_default();
        std::thread::spawn(move || {
            let note = |text: &str| me.say(&cookie, Asking::Note(text.into()));
            let password = password(&typed.lock().unwrap(), new, &note);
            let mut prompts = me.prompts.lock().unwrap();
            // Asked still: not stopped meanwhile, so the answer is wanted.
            let Some(prompt) = prompts.active.as_mut().filter(|p| p.id == id && p.asked) else {
                return;
            };
            prompt.asked = false;
            if password.is_none() {
                prompt.dialog = None;
            }
            let reply = if password.is_some() { "yes" } else { "no" };
            let sent = prompt.exchange.send(password.as_ref().map(Secret::bytes));
            me.ready(id, &prompt.caller.clone(), reply, sent);
        });
    }

    /// Tells the caller the prompt is ready, or answered. Off the loop's
    /// thread, which may not wait; a caller that fails it is dropped.
    fn ready(self: &Arc<Self>, id: u64, caller: &Caller, reply: &str, sent: String) {
        let (me, (name, path), reply) = (self.clone(), caller.clone(), reply.to_string());
        std::thread::spawn(move || {
            let props: HashMap<&str, Value> = HashMap::new();
            let body = (reply, props, sent);
            let called = me.bus.call_method(
                Some(name.as_str()),
                path.as_str(),
                Some(CALLBACK),
                "PromptReady",
                &body,
            );
            if let Err(error) = called {
                log::warn!("gnome-keyring did not take its prompt: {error}");
                let mut prompts = me.prompts.lock().unwrap();
                if prompts.active.as_ref().is_some_and(|prompt| prompt.id == id) {
                    me.forget(&mut prompts, |other| *other == (name.clone(), path.clone()));
                    me.next(&mut prompts);
                }
            }
        });
    }

    fn done(&self, (name, path): Caller) {
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let _ = bus.call_method(
                Some(name.as_str()),
                path.as_str(),
                Some(CALLBACK),
                "PromptDone",
                &(),
            );
        });
    }
}

/// The password typed; a new one twice, the same. None: the dialog went away.
fn password(typed: &Receiver<Secret>, new: bool, note: &dyn Fn(&str)) -> Option<Secret> {
    let mut first = typed.recv().ok()?;
    if !new {
        return Some(first);
    }
    note("Type it again to be sure");
    loop {
        let again = typed.recv().ok()?;
        if again.bytes() == first.bytes() {
            return Some(again);
        }
        note("Those were not the same. Type it once more");
        first = typed.recv().ok()?;
        note("Type it again to be sure");
    }
}

/// RFC 3526's 1536-bit MODP prime, the group gcr's exchange uses.
const PRIME: [u8; 192] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xC9, 0x0F, 0xDA, 0xA2, 0x21, 0x68, 0xC2, 0x34,
    0xC4, 0xC6, 0x62, 0x8B, 0x80, 0xDC, 0x1C, 0xD1, 0x29, 0x02, 0x4E, 0x08, 0x8A, 0x67, 0xCC, 0x74,
    0x02, 0x0B, 0xBE, 0xA6, 0x3B, 0x13, 0x9B, 0x22, 0x51, 0x4A, 0x08, 0x79, 0x8E, 0x34, 0x04, 0xDD,
    0xEF, 0x95, 0x19, 0xB3, 0xCD, 0x3A, 0x43, 0x1B, 0x30, 0x2B, 0x0A, 0x6D, 0xF2, 0x5F, 0x14, 0x37,
    0x4F, 0xE1, 0x35, 0x6D, 0x6D, 0x51, 0xC2, 0x45, 0xE4, 0x85, 0xB5, 0x76, 0x62, 0x5E, 0x7E, 0xC6,
    0xF4, 0x4C, 0x42, 0xE9, 0xA6, 0x37, 0xED, 0x6B, 0x0B, 0xFF, 0x5C, 0xB6, 0xF4, 0x06, 0xB7, 0xED,
    0xEE, 0x38, 0x6B, 0xFB, 0x5A, 0x89, 0x9F, 0xA5, 0xAE, 0x9F, 0x24, 0x11, 0x7C, 0x4B, 0x1F, 0xE6,
    0x49, 0x28, 0x66, 0x51, 0xEC, 0xE4, 0x5B, 0x3D, 0xC2, 0x00, 0x7C, 0xB8, 0xA1, 0x63, 0xBF, 0x05,
    0x98, 0xDA, 0x48, 0x36, 0x1C, 0x55, 0xD3, 0x9A, 0x69, 0x16, 0x3F, 0xA8, 0xFD, 0x24, 0xCF, 0x5F,
    0x83, 0x65, 0x5D, 0x23, 0xDC, 0xA3, 0xAD, 0x96, 0x1C, 0x62, 0xF3, 0x56, 0x20, 0x85, 0x52, 0xBB,
    0x9E, 0xD5, 0x29, 0x07, 0x70, 0x96, 0x96, 0x6D, 0x67, 0x0C, 0x35, 0x4E, 0x4A, 0xBC, 0x98, 0x04,
    0xF1, 0x74, 0x6C, 0x08, 0xCA, 0x23, 0x73, 0x27, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
];
const SECTION: &str = "[sx-aes-1]";

/// gcr's secret exchange, "sx-aes-1": Diffie-Hellman for a shared AES key,
/// so the password crosses the bus encrypted. A key file of one section,
/// values in base64.
struct Exchange {
    private: BigUint,
    public: BigUint,
    key: Option<[u8; 16]>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
    read.expect("/dev/urandom gives random bytes");
    bytes
}

/// The fields of an exchange, decoded; None if it is not one.
fn fields(text: &str) -> Option<HashMap<&str, Vec<u8>>> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    (lines.next()? == SECTION).then_some(())?;
    lines
        .map(|line| {
            let (key, value) = line.split_once('=')?;
            Some((key.trim(), STANDARD.decode(value.trim()).ok()?))
        })
        .collect()
}

impl Exchange {
    fn new() -> Exchange {
        let mut bytes = random::<192>();
        // Below 2^1535, as gcr's own.
        bytes[0] &= 0x7F;
        let private = BigUint::from_bytes_be(&bytes);
        bytes.fill(0);
        let public = BigUint::from(2u32).modpow(&private, &BigUint::from_bytes_be(&PRIME));
        Exchange { private, public, key: None }
    }

    /// Takes the other side's public key, the first time; false if `text` is
    /// not an exchange or its key is unsafe.
    fn receive(&mut self, text: &str) -> bool {
        let Some(fields) = fields(text) else { return false };
        if self.key.is_some() {
            return true;
        }
        let Some(peer) = fields.get("public").map(|bytes| BigUint::from_bytes_be(bytes)) else {
            return false;
        };
        let prime = BigUint::from_bytes_be(&PRIME);
        if peer <= BigUint::from(1u32) || peer >= &prime - 1u32 {
            return false;
        }
        let shared = peer.modpow(&self.private, &prime).to_bytes_be();
        let mut key = [0; 16];
        Hkdf::<Sha256>::new(None, &shared).expand(&[], &mut key).expect("16 bytes is short enough");
        self.key = Some(key);
        true
    }

    /// Our public key, and `secret` encrypted, once there is a shared key.
    fn send(&self, secret: Option<&[u8]>) -> String {
        let mut text =
            format!("{SECTION}\npublic={}\n", STANDARD.encode(self.public.to_bytes_be()));
        if let (Some(secret), Some(key)) = (secret, &self.key) {
            let iv = random::<16>();
            let mut blob = vec![0; secret.len() + 16];
            let blob = cbc::Encryptor::<aes::Aes128>::new_from_slices(key, &iv)
                .expect("a key and iv of 16 bytes")
                .encrypt_padded_b2b::<Pkcs7>(secret, &mut blob)
                .expect("room for the padding");
            text += &format!("secret={}\niv={}\n", STANDARD.encode(blob), STANDARD.encode(iv));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cbc::cipher::BlockModeDecrypt;
    use futures::{StreamExt, channel::mpsc::unbounded, executor::block_on};
    use zbus::zvariant::ObjectPath;

    use super::*;
    use crate::{
        fakebus::{Bus, v},
        polkit::tests::typed,
    };

    impl Exchange {
        /// What gnome-keyring does with a secret sent.
        fn open(&self, text: &str) -> Option<Vec<u8>> {
            let fields = fields(text)?;
            let mut data = fields.get("secret")?.clone();
            let decryptor =
                cbc::Decryptor::<aes::Aes128>::new_from_slices(&self.key?, fields.get("iv")?)
                    .ok()?;
            decryptor.decrypt_padded::<Pkcs7>(&mut data).ok().map(<[u8]>::to_vec)
        }
    }

    #[test]
    fn two_exchanges_share_a_secret() {
        let (mut ours, mut theirs) = (Exchange::new(), Exchange::new());
        assert!(theirs.receive(&ours.send(None)));
        assert!(ours.receive(&theirs.send(None)));
        let sent = ours.send(Some(b"hunter2"));
        assert!(sent.starts_with("[sx-aes-1]\npublic="), "{sent}");
        assert_eq!(theirs.open(&sent).unwrap(), b"hunter2");
        assert!(!Exchange::new().receive("public=AAAA\n"), "no section");
        assert!(!Exchange::new().receive("[sx-aes-1]\npublic=AQ==\n"), "a public key of 1");
    }

    #[test]
    fn a_new_password_is_typed_twice_the_same() {
        let (answers, entered) = channel();
        for text in ["a", "b", "c", "c"] {
            answers.send(typed(text)).unwrap();
        }
        let notes = Mutex::new(Vec::new());
        let got = password(&entered, true, &|note| notes.lock().unwrap().push(note.to_string()));
        assert_eq!(got.unwrap().bytes(), b"c");
        assert_eq!(notes.lock().unwrap().len(), 3);
        drop(answers);
        assert!(password(&entered, false, &|_| {}).is_none(), "put away");
    }

    const WAIT: Duration = Duration::from_secs(5);
    const CALLBACK_PATH: &str = "/org/gnome/keyring/Prompt/p1";

    /// gnome-keyring's side: what its callback object is told.
    fn keyring(bus: &Bus) -> (Connection, Receiver<(String, String)>) {
        let keyring = bus.connect();
        let messages = MessageIterator::from(&keyring);
        let (heard, hear) = channel();
        let replier = keyring.clone();
        std::thread::spawn(move || {
            for message in messages.flatten() {
                if message.message_type() != Type::MethodCall {
                    continue;
                }
                let _ = replier.reply(&message.header(), &());
                type Ready = (String, HashMap<String, OwnedValue>, String);
                let said = match message.body().deserialize::<Ready>() {
                    Ok((reply, _, sent)) => (reply, sent),
                    Err(_) => ("done".into(), String::new()),
                };
                if heard.send(said).is_err() {
                    break;
                }
            }
        });
        (keyring, hear)
    }

    fn call<B>(keyring: &Connection, method: &str, body: &B) -> zbus::Result<()>
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        keyring.call_method(Some(NAME), PATH, Some(PROMPTER), method, body).map(|_| ())
    }

    fn prompter(bus: &Bus) -> futures::channel::mpsc::UnboundedReceiver<News> {
        let (tell, news) = unbounded();
        let connection = bus.connect();
        std::thread::spawn(move || serve_on(connection, tell));
        // The keyring's name is held in this process, as gnome-keyring holds it.
        let owner = bus.connect();
        owner.request_name("org.gnome.keyring").unwrap();
        std::mem::forget(owner);
        let asker = DBusProxy::new(&bus.connect()).unwrap();
        while !asker.name_has_owner(NAME.try_into().unwrap()).unwrap() {
            std::thread::sleep(Duration::from_millis(20));
        }
        news
    }

    #[test]
    fn gnome_keyring_gets_the_password_typed() {
        let bus = Bus::new();
        let mut news = prompter(&bus);
        let (keyring, heard) = keyring(&bus);
        let path = ObjectPath::from_static_str_unchecked(CALLBACK_PATH);
        call(&keyring, "BeginPrompting", &path).unwrap();
        let (reply, begin) = heard.recv_timeout(WAIT).unwrap();
        assert_eq!(reply, "");
        let mut exchange = Exchange::new();
        assert!(exchange.receive(&begin));

        let props = HashMap::from([
            ("title", v("Unlock Login Keyring")),
            ("description", v("An app wants the login keyring")),
        ]);
        let mut perform = (path.clone(), "password", props, exchange.send(None));
        call(&keyring, "PerformPrompt", &perform).unwrap();
        let Some(News::Ask(cookie, Asking::Open { heading, message, answers })) =
            block_on(news.next())
        else {
            panic!("no dialog")
        };
        assert_eq!(
            (heading.as_str(), message.as_str()),
            ("Unlock Login Keyring", "An app wants the login keyring")
        );
        assert!(cookie.starts_with("keyring-"));
        answers.send(typed("nope")).unwrap();
        let (reply, sent) = heard.recv_timeout(WAIT).unwrap();
        assert_eq!((reply.as_str(), exchange.open(&sent).unwrap()), ("yes", b"nope".to_vec()));

        // Wrong: asked again on the same dialog, which says so.
        perform.2 = HashMap::from([("warning", v("The unlock password was incorrect"))]);
        call(&keyring, "PerformPrompt", &perform).unwrap();
        let Some(News::Ask(again, Asking::Note(note))) = block_on(news.next()) else {
            panic!("no note")
        };
        assert_eq!(
            (again.as_str(), note.as_str()),
            (cookie.as_str(), "The unlock password was incorrect")
        );
        answers.send(typed("hunter2")).unwrap();
        let (reply, sent) = heard.recv_timeout(WAIT).unwrap();
        assert_eq!((reply.as_str(), exchange.open(&sent).unwrap()), ("yes", b"hunter2".to_vec()));

        call(&keyring, "StopPrompting", &path).unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(c, Asking::Close)) if c == cookie));
        assert_eq!(heard.recv_timeout(WAIT).unwrap().0, "done");
    }

    #[test]
    fn a_keyring_gone_lets_the_next_one_ask() {
        let bus = Bus::new();
        let mut news = prompter(&bus);
        let path = ObjectPath::from_static_str_unchecked(CALLBACK_PATH);
        // Asks, then is gone without a word.
        let first = bus.connect();
        call(&first, "BeginPrompting", &path).unwrap();
        let (keyring, heard) = keyring(&bus);
        call(&keyring, "BeginPrompting", &path).unwrap();
        assert!(heard.recv_timeout(Duration::from_millis(300)).is_err(), "two at once");
        first.close().unwrap();
        let (reply, begin) = heard.recv_timeout(WAIT).unwrap();
        assert_eq!(reply, "");

        // Put away: the answer is no, and nothing secret.
        let mut exchange = Exchange::new();
        assert!(exchange.receive(&begin));
        let props: HashMap<&str, OwnedValue> = HashMap::new();
        call(&keyring, "PerformPrompt", &(path, "password", props, exchange.send(None))).unwrap();
        let Some(News::Ask(_, Asking::Open { answers, .. })) = block_on(news.next()) else {
            panic!("no dialog")
        };
        drop(answers);
        let (reply, sent) = heard.recv_timeout(WAIT).unwrap();
        assert_eq!(reply, "no");
        assert!(!sent.contains("secret="));
    }
}
