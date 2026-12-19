//! For tests: a bus of their own, never the system's, and services on it
//! that look like BlueZ and NetworkManager.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    export::serde::Serialize,
    message::{Message, Type},
    names::BusName,
    zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    link::News,
    radio::{Heard, PROPERTIES, Tree},
};

/// A `dbus-daemon` of the test's own, gone with it.
pub struct Bus {
    daemon: Child,
    address: String,
    config: std::path::PathBuf,
}

/// Anyone may own and call anything; nothing is started on demand.
const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

impl Bus {
    pub fn new() -> Bus {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("jelly-test-bus-{}-{n}.conf", std::process::id()));
        std::fs::write(&path, CONFIG).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", path.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon, for a bus of the test's own");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
        assert!(address.starts_with("unix:"), "dbus-daemon said {address:?}");
        Bus { daemon, address: address.trim().into(), config: path }
    }

    pub fn connect(&self) -> Connection {
        zbus::blocking::connection::Builder::address(self.address.as_str())
            .unwrap()
            .method_timeout(Duration::from_secs(10))
            .build()
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_file(&self.config);
    }
}

pub fn v<'a>(value: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(value.into()).unwrap()
}

type Handler = dyn Fn(&Fake, &Message) -> bool + Send + Sync;

/// A service whose objects are plain data. `GetManagedObjects` and the
/// properties work by themselves; the handler does the rest and says
/// whether it did.
pub struct Fake {
    pub bus: Connection,
    root: String,
    tree: Mutex<Tree>,
    /// What a test wants to remember between calls.
    pub notes: Mutex<HashMap<String, String>>,
    handler: Box<Handler>,
}

impl Fake {
    pub fn serve(
        bus: &Bus,
        name: &str,
        root: &str,
        handler: impl Fn(&Fake, &Message) -> bool + Send + Sync + 'static,
    ) -> Arc<Fake> {
        let connection = bus.connect();
        let rule = MatchRule::builder().msg_type(Type::MethodCall).build();
        let calls = MessageIterator::for_match_rule(rule, &connection, None).unwrap();
        connection.request_name(name).unwrap();
        let fake = Arc::new(Fake {
            bus: connection,
            root: root.into(),
            tree: Mutex::default(),
            notes: Mutex::default(),
            handler: Box::new(handler),
        });
        let serving = fake.clone();
        std::thread::spawn(move || {
            for call in calls.flatten() {
                // Each on its own, as a call may wait on the caller.
                let fake = serving.clone();
                std::thread::spawn(move || fake.handle(&call));
            }
        });
        fake
    }

    fn handle(&self, call: &Message) {
        if (self.handler)(self, call) {
            return;
        }
        let header = call.header();
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let at = header.path().map(|p| p.to_string()).unwrap_or_default();
        match member.as_str() {
            "GetManagedObjects" => {
                let tree = self.tree.lock().unwrap();
                let _ = self.bus.reply(&header, &*tree);
            }
            "Get" => {
                let (interface, name): (String, String) = call.body().deserialize().unwrap();
                match self.read::<OwnedValue>(&at, &interface, &name) {
                    Some(value) => self.ok(call, &value),
                    None => {
                        self.fail(call, "org.freedesktop.DBus.Error.UnknownProperty", &name);
                    }
                }
            }
            "Set" => {
                let (interface, name, value): (String, String, OwnedValue) =
                    call.body().deserialize().unwrap();
                self.set(&at, &interface, &name, value);
                self.ok(call, &());
            }
            _ => {
                self.fail(call, "org.freedesktop.DBus.Error.UnknownMethod", &member);
            }
        }
    }

    pub fn ok<B: Serialize + DynamicType>(&self, call: &Message, body: &B) {
        let _ = self.bus.reply(&call.header(), body);
    }

    pub fn fail(&self, call: &Message, name: &str, text: &str) -> bool {
        let _ = self.bus.reply_error(&call.header(), name, &text);
        true
    }

    pub fn signal<B: Serialize + DynamicType>(
        &self,
        at: &str,
        interface: &str,
        member: &str,
        body: &B,
    ) {
        self.bus.emit_signal(None::<BusName<'_>>, at, interface, member, body).unwrap();
    }

    /// Adds an interface to an object, and says so.
    pub fn put(&self, at: &str, interface: &str, props: Vec<(&str, OwnedValue)>) {
        let props: HashMap<String, OwnedValue> =
            props.into_iter().map(|(name, value)| (name.to_string(), value)).collect();
        let mut said = HashMap::new();
        let copy: HashMap<String, OwnedValue> =
            props.iter().map(|(k, v)| (k.clone(), v.try_clone().unwrap())).collect();
        said.insert(interface.to_string(), copy);
        let path = ObjectPath::try_from(at).unwrap();
        let mut tree = self.tree.lock().unwrap();
        tree.entry(path.clone().into()).or_default().insert(interface.into(), props);
        drop(tree);
        let manager = "org.freedesktop.DBus.ObjectManager";
        self.signal(&self.root.clone(), manager, "InterfacesAdded", &(path, said));
    }

    pub fn set(&self, at: &str, interface: &str, name: &str, value: OwnedValue) {
        let said = HashMap::from([(name.to_string(), value.try_clone().unwrap())]);
        let path = ObjectPath::try_from(at).unwrap();
        let mut tree = self.tree.lock().unwrap();
        let props = tree.entry(path.into()).or_default().entry(interface.into()).or_default();
        props.insert(name.into(), value);
        drop(tree);
        self.signal(at, PROPERTIES, "PropertiesChanged", &(interface, said, Vec::<String>::new()));
    }

    pub fn remove(&self, at: &str) {
        let path = ObjectPath::try_from(at).unwrap();
        let gone = self.tree.lock().unwrap().remove(&OwnedObjectPath::from(path.clone()));
        let interfaces: Vec<String> = gone.into_iter().flat_map(|all| all.into_keys()).collect();
        let manager = "org.freedesktop.DBus.ObjectManager";
        self.signal(&self.root.clone(), manager, "InterfacesRemoved", &(path, interfaces));
    }

    pub fn read<T: TryFrom<OwnedValue>>(&self, at: &str, interface: &str, name: &str) -> Option<T> {
        let tree = self.tree.lock().unwrap();
        let path = ObjectPath::try_from(at).ok()?;
        crate::radio::get(tree.get(&OwnedObjectPath::from(path))?.get(interface)?, name)
    }
}

/// The next word from the radios that `want` likes; others pass by.
pub fn next(
    news: &mut futures::channel::mpsc::UnboundedReceiver<News>,
    want: impl Fn(&Heard) -> bool,
) -> Heard {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match news.try_recv() {
            Ok(News::Radio(heard)) if want(&heard) => return heard,
            Ok(_) => {}
            Err(_) => {
                assert!(Instant::now() < deadline, "nothing came in time");
                // cost: a test helper, until its deadline.
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
