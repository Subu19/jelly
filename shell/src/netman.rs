//! Wi-Fi, the cable and VPNs through NetworkManager on the system bus.
//!
//! Passwords are asked in our own panel and handed over in the connection's
//! settings, as `nmcli` does, rather than through a secret agent: it is far
//! less code, and the only secrets we ask for are Wi-Fi passwords. A wrong
//! one fails the activation, which says so in its reason; we then ask again.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    link::{News, Teller},
    radio::{self, Heard, Hotspot, Network, Security, Tree, WRONG_PASSWORD, Wifi, get, objects},
};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const WIFI: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";
/// The saved connection of the hotspot.
const HOTSPOT: &str = "Jelly Hotspot";
/// The second Wi-Fi interface `dist/jelly-hotspot` makes where the card can
/// be on a network and an access point at once.
const AP0: &str = "jellyap";
/// Run as root for the hotspot beside the Wi-Fi in use, and where it keeps
/// the access point while that is on.
const HELPER: &str = "/usr/local/bin/jelly-hotspot";
const HOTSPOT_RUNS: &str = "/run/jelly-hotspot/hostapd.pid";
/// NM_WIFI_DEVICE_CAP_AP: the card can be an access point.
const CAP_AP: u32 = 0x40;

const NOT_RUNNING: &str = "NetworkManager is not running";
/// How long joining may take before we give up.
const JOIN_FOR: Duration = Duration::from_secs(45);

type Props = HashMap<String, OwnedValue>;
type Settings = HashMap<String, HashMap<String, OwnedValue>>;

/// A saved connection.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    path: OwnedObjectPath,
    id: String,
    kind: String,
    ssid: Vec<u8>,
}

/// How a network keeps strangers out, from an access point's flags.
pub fn security(flags: u32, wpa: u32, rsn: u32) -> Security {
    let keys = wpa | rsn;
    match () {
        // 802.1X, or WPA3 Enterprise Suite-B.
        _ if keys & (0x200 | 0x2000) != 0 => Security::Enterprise,
        _ if keys & 0x100 != 0 => Security::Psk,
        _ if keys & 0x400 != 0 => Security::Sae,
        _ if keys & (0x800 | 0x1000) != 0 => Security::Owe,
        _ if flags & 1 != 0 => Security::Wep,
        _ => Security::Open,
    }
}

/// A network's name as shown; names that are not UTF-8 still show.
pub fn name(ssid: &[u8]) -> String {
    String::from_utf8_lossy(ssid).into_owned()
}

fn at<'t>(tree: &'t Tree, path: &str, interface: &str) -> Option<&'t Props> {
    tree.iter().find(|(p, _)| p.as_str() == path)?.1.get(interface)
}

fn devices(tree: &Tree, kind: u32) -> impl Iterator<Item = (&OwnedObjectPath, &Props)> {
    tree.iter()
        .filter_map(|(path, all)| Some((path, all.get(DEVICE)?)))
        .filter(move |(_, device)| get::<u32>(device, "DeviceType") == Some(kind))
}

fn is_ap0(device: &Props) -> bool {
    get::<String>(device, "Interface").as_deref() == Some(AP0)
}

/// The Wi-Fi device to join networks with: never the hotspot's own.
fn wifi_device(tree: &Tree) -> Option<OwnedObjectPath> {
    let mut found: Vec<_> =
        devices(tree, 2).filter(|(_, d)| !is_ap0(d)).map(|(path, _)| path.clone()).collect();
    found.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    found.into_iter().next()
}

/// The device the hotspot runs on: `ap0` if there is one, else the Wi-Fi device.
fn hotspot_device(tree: &Tree) -> Option<OwnedObjectPath> {
    let own = devices(tree, 2).find(|(_, d)| is_ap0(d)).map(|(path, _)| path.clone());
    own.or_else(|| wifi_device(tree))
}

/// The band and channel of a frequency, as NetworkManager's settings say them.
fn channel(mhz: u32) -> Option<(&'static str, u32)> {
    match mhz {
        2484 => Some(("bg", 14)),
        2412..2484 => Some(("bg", (mhz - 2407) / 5)),
        5000..5900 => Some(("a", (mhz - 5000) / 5)),
        _ => None,
    }
}

/// The channel the Wi-Fi in use is on: an access point beside it must use the same.
fn channel_in_use(tree: &Tree) -> Option<(&'static str, u32)> {
    let device = wifi_device(tree)?;
    if get::<u32>(at(tree, device.as_str(), DEVICE)?, "State") != Some(100) {
        return None;
    }
    let ap: OwnedObjectPath = get(at(tree, device.as_str(), WIRELESS)?, "ActiveAccessPoint")?;
    channel(get(at(tree, ap.as_str(), AP)?, "Frequency")?)
}

/// The hotspot as the tree shows it; `None` if no card here can be an access
/// point. The password is read apart, only while it is on.
fn hotspot_of(tree: &Tree, saved: &[Saved]) -> Option<Hotspot> {
    let path = hotspot_device(tree)?;
    let device = at(tree, path.as_str(), DEVICE)?;
    let wireless = at(tree, path.as_str(), WIRELESS)?;
    let shares_wifi = is_ap0(device);
    if !shares_wifi && get::<u32>(wireless, "WirelessCapabilities")? & CAP_AP == 0 {
        return None;
    }
    let on = get::<u32>(wireless, "Mode") == Some(3) && get::<u32>(device, "State") == Some(100);
    let mine = saved.iter().find(|s| s.kind == WIFI && s.id == HOTSPOT);
    let name = mine.filter(|_| on).map(|s| name(&s.ssid)).unwrap_or_default();
    Some(Hotspot { on, shares_wifi, name, password: String::new() })
}

/// The access points of a device: path, SSID and its props.
fn points<'t>(tree: &'t Tree, device: &str) -> Vec<(OwnedObjectPath, Vec<u8>, &'t Props)> {
    let wireless = at(tree, device, WIRELESS);
    let paths: Vec<OwnedObjectPath> =
        wireless.and_then(|w| get(w, "AccessPoints")).unwrap_or_default();
    paths
        .into_iter()
        .filter_map(|path| {
            let props = at(tree, path.as_str(), AP)?;
            let ssid: Vec<u8> = get(props, "Ssid").unwrap_or_default();
            Some((path, ssid, props))
        })
        .collect()
}

fn ap_security(props: &Props) -> Security {
    let flag = |name| get::<u32>(props, name).unwrap_or(0);
    security(flag("Flags"), flag("WpaFlags"), flag("RsnFlags"))
}

/// What there is, from NetworkManager's objects and the saved connections.
/// `None` without a Wi-Fi device.
// shortcut: a computer with a cable and no Wi-Fi shows "not available";
// give the cable a panel of its own if one ever turns up.
pub fn wifi(tree: &Tree, saved: &[Saved]) -> Option<Wifi> {
    let manager = at(tree, NM_PATH, NM)?;
    let device_path = wifi_device(tree)?;
    let device = at(tree, device_path.as_str(), DEVICE)?;
    let wireless = at(tree, device_path.as_str(), WIRELESS);
    let state: u32 = get(device, "State").unwrap_or(0);
    let active_ap: Option<OwnedObjectPath> = wireless.and_then(|w| get(w, "ActiveAccessPoint"));
    let mut found: Vec<(Vec<u8>, Network)> = Vec::new();
    for (path, ssid, props) in points(tree, device_path.as_str()) {
        if ssid.is_empty() {
            continue;
        }
        let network = Network {
            ssid: name(&ssid),
            signal: get(props, "Strength").unwrap_or(0),
            security: ap_security(props),
            active: active_ap.as_ref() == Some(&path) && state == 100,
            known: saved.iter().any(|s| s.kind == WIFI && s.ssid == ssid),
        };
        match found.iter_mut().find(|(same, _)| *same == ssid) {
            Some((_, same)) => {
                same.active |= network.active;
                same.signal = same.signal.max(network.signal);
            }
            None => found.push((ssid, network)),
        }
    }
    let mut networks: Vec<Network> = found.into_iter().map(|(_, network)| network).collect();
    networks.sort_by_key(|n| (!n.active, !n.known, std::cmp::Reverse(n.signal)));
    let actives: Vec<(OwnedObjectPath, u32)> = tree
        .values()
        .filter_map(|all| all.get(ACTIVE))
        .filter_map(|active| Some((get(active, "Connection")?, get(active, "State")?)))
        .collect();
    let vpns = saved
        .iter()
        .filter(|s| s.kind == "vpn" || s.kind == "wireguard")
        .map(|s| (s.id.clone(), actives.iter().any(|(path, state)| *path == s.path && *state == 2)))
        .collect();
    let connectivity: u32 = get(manager, "Connectivity").unwrap_or(0);
    let portal = (connectivity == 2).then(|| {
        get(manager, "ConnectivityCheckUri").unwrap_or_else(|| "http://neverssl.com".into())
    });
    let mut wifi = Wifi {
        on: get(manager, "WirelessEnabled").unwrap_or(false),
        networks,
        wired: devices(tree, 1).next().map(|(_, wired)| get::<u32>(wired, "State") == Some(100)),
        vpns,
        portal,
        details: Vec::new(),
        hotspot: hotspot_of(tree, saved),
    };
    if state == 100 {
        wifi.details = details(tree, device, wireless, active_ap.as_ref());
    }
    Some(wifi)
}

/// What a user looks for about the connection in use.
fn details(
    tree: &Tree,
    device: &Props,
    wireless: Option<&Props>,
    ap: Option<&OwnedObjectPath>,
) -> Vec<(&'static str, String)> {
    let mut details = Vec::new();
    let ap = ap.and_then(|ap| at(tree, ap.as_str(), AP));
    if let Some(ap) = ap {
        details.push(("Signal", format!("{}%", get::<u8>(ap, "Strength").unwrap_or(0))));
        let security = match ap_security(ap) {
            Security::Open => "none",
            Security::Owe => "enhanced open",
            Security::Psk => "WPA2",
            Security::Sae => "WPA3",
            Security::Enterprise => "WPA Enterprise",
            Security::Wep => "WEP",
        };
        details.push(("Security", security.into()));
        if let Some(mhz) = get::<u32>(ap, "Frequency") {
            let band = match mhz {
                ..3000 => "2.4 GHz",
                ..5900 => "5 GHz",
                _ => "6 GHz",
            };
            details.push(("Band", band.into()));
        }
    }
    if let Some(rate) = wireless.and_then(|w| get::<u32>(w, "Bitrate")).filter(|r| *r > 0) {
        details.push(("Speed", format!("{} Mb/s", rate / 1000)));
    }
    let ip4: Option<OwnedObjectPath> = get(device, "Ip4Config");
    if let Some(ip4) = ip4.as_ref().and_then(|path| at(tree, path.as_str(), IP4)) {
        let list =
            |name| -> Vec<HashMap<String, OwnedValue>> { get(ip4, name).unwrap_or_default() };
        let address = |entry: &HashMap<String, OwnedValue>| get::<String>(entry, "address");
        for entry in list("AddressData").iter().take(1) {
            let prefix = get::<u32>(entry, "prefix").map(|p| format!("/{p}")).unwrap_or_default();
            details.extend(address(entry).map(|a| ("IP address", a + &prefix)));
        }
        let gateway: Option<String> = get(ip4, "Gateway");
        details.extend(gateway.filter(|g| !g.is_empty()).map(|g| ("Router", g)));
        let dns: Vec<String> = list("NameserverData").iter().filter_map(address).collect();
        if !dns.is_empty() {
            details.push(("DNS", dns.join(", ")));
        }
    }
    let mac: Option<String> = get(device, "HwAddress");
    details.extend(mac.map(|mac| ("MAC address", mac)));
    details
}

fn settings(bus: &Connection, path: &OwnedObjectPath) -> Option<Settings> {
    let reply = bus.call_method(Some(NM), path.as_str(), Some(CONNECTION), "GetSettings", &());
    reply.ok()?.body().deserialize().ok()
}

fn saved(bus: &Connection) -> Vec<Saved> {
    let reply = bus.call_method(Some(NM), SETTINGS_PATH, Some(SETTINGS), "ListConnections", &());
    let paths: Vec<OwnedObjectPath> =
        reply.ok().and_then(|reply| reply.body().deserialize().ok()).unwrap_or_default();
    paths
        .into_iter()
        .filter_map(|path| {
            let settings = settings(bus, &path)?;
            let connection = settings.get("connection")?;
            Some(Saved {
                id: get(connection, "id").unwrap_or_default(),
                kind: get(connection, "type").unwrap_or_default(),
                ssid: settings.get(WIFI).and_then(|w| get(w, "ssid")).unwrap_or_default(),
                path,
            })
        })
        .collect()
}

/// What there is now; `None` without NetworkManager or Wi-Fi.
pub fn read(bus: &Connection) -> Option<Wifi> {
    let saved = saved(bus);
    reveal(bus, wifi(&objects(bus, NM, ROOT)?, &saved), &saved)
}

/// What only shows outside the tree: whether the hotspot beside the Wi-Fi
/// runs, and the password of the one that is on.
fn reveal(bus: &Connection, mut wifi: Option<Wifi>, saved: &[Saved]) -> Option<Wifi> {
    if let Some(hotspot) = wifi.as_mut().and_then(|w| w.hotspot.as_mut()) {
        if hotspot.shares_wifi {
            // The helper's, not NetworkManager's.
            let on = std::path::Path::new(HOTSPOT_RUNS).exists();
            let kept = kept_hotspot().filter(|_| on).unwrap_or_default();
            hotspot.on = on;
            (hotspot.name, hotspot.password) = kept;
        } else if hotspot.on {
            let mine = saved.iter().find(|s| s.kind == WIFI && s.id == HOTSPOT);
            hotspot.password = mine.and_then(|s| secret(bus, &s.path)).unwrap_or_default();
        }
    }
    wifi
}

/// Where the hotspot beside the Wi-Fi says it broadcasts: "bg 6".
const HOTSPOT_ON: &str = "/run/jelly-hotspot/channel";

/// The hotspot beside the Wi-Fi must be on the Wi-Fi's channel: when the
/// Wi-Fi moves to another, it starts again there. A start that fails
/// takes the hotspot down, file and all, so it is not tried again.
fn follow_channel(tree: &Tree) {
    let Some((band, channel)) = channel_in_use(tree) else { return };
    let Ok(on) = std::fs::read_to_string(HOTSPOT_ON) else { return };
    if on.trim() != format!("{band} {channel}") {
        if let Err(why) = own_hotspot(true, Some((band, channel))) {
            log::warn!("the hotspot did not follow the Wi-Fi to channel {channel}: {why}");
        }
    }
}

/// The name and password of the hotspot beside the Wi-Fi, kept from one
/// time to the next so devices that joined once join again.
fn kept_hotspot() -> Option<(String, String)> {
    let text = std::fs::read_to_string(crate::state_path("hotspot")?).ok()?;
    let (name, password) = text.trim_end().split_once('\n')?;
    Some((name.to_string(), password.to_string()))
}

/// Beside the Wi-Fi in use NetworkManager cannot run it: it starts every
/// interface as one that joins a network, and the card allows one. The
/// helper does, as root, on the channel of the Wi-Fi in use.
fn own_hotspot(on: bool, beside: Option<(&str, u32)>) -> Result<(), String> {
    use std::{
        io::Write,
        os::unix::fs::OpenOptionsExt,
        process::{Command, Stdio},
    };
    if !on {
        return crate::known::run("pkexec", &[HELPER, "stop"]).map(drop);
    }
    let (name, password) = match kept_hotspot() {
        Some(kept) => kept,
        None => (hotspot_name(), new_password()?),
    };
    let path = crate::state_path("hotspot").ok_or("no place to keep the hotspot's password")?;
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let mut options = std::fs::OpenOptions::new();
    let file = options.write(true).create(true).truncate(true).mode(0o600).open(&path);
    let mut file = file.map_err(|e| format!("the hotspot's password is not kept: {e}"))?;
    writeln!(file, "{name}\n{password}").map_err(|e| e.to_string())?;
    // With no Wi-Fi in use (a cable), any channel will do.
    let (band, channel) = beside.unwrap_or(("bg", 6));
    let mut helper = Command::new("pkexec")
        .args([HELPER, "start"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("pkexec: {e}"))?;
    if let Some(mut stdin) = helper.stdin.take() {
        let _ = write!(stdin, "{name}\n{password}\n{band}\n{channel}\n");
    }
    let out = helper.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last = said.lines().rev().find(|l| !l.trim().is_empty());
    Err(last.unwrap_or("the hotspot did not start").trim().to_string())
}

/// The password of a saved connection, if NetworkManager gives it.
fn secret(bus: &Connection, path: &OwnedObjectPath) -> Option<String> {
    let call =
        bus.call_method(Some(NM), path.as_str(), Some(CONNECTION), "GetSecrets", &(SECURITY,));
    let secrets: Settings = call.ok()?.body().deserialize().ok()?;
    get(secrets.get(SECURITY)?, "psk")
}

/// Says what there is whenever NetworkManager says something changed. The
/// saved networks, one call each to read, are read again only when one is
/// added, removed or changed, not on every signal strength that moves.
pub fn watch(bus: Connection, tell: Teller) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let say = move |now, at| tell.unbounded_send(News::Radio(Heard::Wifi(now, at))).is_ok();
    let changed = std::sync::Arc::new(AtomicBool::new(true));
    let rules = [SETTINGS, CONNECTION].map(|interface| {
        MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(NM)?
            .interface(interface)
            .map(|r| r.build())
    });
    let mut deaf = false;
    for rule in rules {
        let changed = changed.clone();
        let signals = rule.and_then(|rule| MessageIterator::for_match_rule(rule, &bus, None));
        deaf |= signals.is_err();
        match signals {
            // Parked on the bus while no saved network changes.
            Ok(signals) => drop(std::thread::spawn(move || {
                signals.into_iter().for_each(|_| changed.store(true, Ordering::Relaxed));
            })),
            // Without it they are read every time, as before.
            Err(error) => log::warn!("cannot hear saved networks change: {error}"),
        }
    }
    let mut kept: Vec<Saved> = Vec::new();
    let read = move |bus: &Connection| {
        if changed.swap(false, Ordering::Relaxed) || deaf {
            kept = saved(bus);
        }
        let Some(tree) = objects(bus, NM, ROOT) else {
            // Gone: when it comes back, its saved networks are read anew.
            changed.store(true, Ordering::Relaxed);
            return None;
        };
        follow_channel(&tree);
        reveal(bus, wifi(&tree, &kept), &kept)
    };
    radio::follow(bus, NM, read, say);
}

/// What a NetworkManager error means, in plain words.
fn plain(error: zbus::Error) -> String {
    match &error {
        zbus::Error::MethodError(name, text, _) => match name.as_str().rsplit('.').next() {
            Some("PermissionDenied" | "NotAuthorized" | "AccessDenied") => {
                "not allowed: ask whoever runs this computer".into()
            }
            Some("UnknownConnection" | "UnknownObject" | "ConnectionNotAvailable") => {
                "that network is out of reach".into()
            }
            Some("ServiceUnknown" | "NameHasNoOwner") => NOT_RUNNING.into(),
            _ => text.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "it did not work".into()),
        },
        _ => error.to_string(),
    }
}

/// Why a device failed to connect, from its state reason.
pub fn why(reason: u32) -> String {
    match reason {
        // No secrets, or the supplicant was turned away: the password.
        7 | 8 => WRONG_PASSWORD,
        9 | 10 => "Wi-Fi could not be set up",
        11 => "it did not answer",
        53 => "the network is out of reach",
        _ => return format!("it did not connect (reason {reason})"),
    }
    .into()
}

pub fn power(bus: &Connection, on: bool) -> Result<(), String> {
    radio::set(bus, NM, NM_PATH, NM, "WirelessEnabled", Value::from(on)).map_err(plain)
}

/// Asks Wi-Fi to look around; NetworkManager says when it has.
pub fn scan(bus: &Connection) -> Result<(), String> {
    // Only when it needs no password: a dialog just to look around, put away
    // unanswered, counts as a wrong password and can lock the account.
    let allowed = bus.call_method(Some(NM), NM_PATH, Some(NM), "GetPermissions", &());
    let allowed: HashMap<String, String> =
        allowed.and_then(|reply| reply.body().deserialize()).map_err(plain)?;
    if allowed.get("org.freedesktop.NetworkManager.wifi.scan").map(String::as_str) != Some("yes") {
        return Ok(());
    }
    let tree = objects(bus, NM, ROOT).ok_or(NOT_RUNNING)?;
    let device = wifi_device(&tree).ok_or("there is no Wi-Fi here")?;
    let options: HashMap<&str, Value> = HashMap::new();
    let call =
        bus.call_method(Some(NM), device.as_str(), Some(WIRELESS), "RequestScan", &(options,));
    call.map(drop).map_err(plain)
}

/// The states a device goes through, from now on: heard from the moment
/// this returns, so none is missed while the join is asked for.
fn states(bus: &Connection, device: &OwnedObjectPath) -> Result<zbus::MessageStream, String> {
    let rule = || -> zbus::Result<MatchRule<'static>> {
        Ok(MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(NM)?
            .path(device.to_string())?
            .interface(DEVICE)?
            .member("StateChanged")?
            .build())
    };
    let rule = rule().map_err(plain)?;
    zbus::block_on(zbus::MessageStream::for_match_rule(rule, bus.inner(), None)).map_err(plain)
}

/// Waits until the device is connected, or says why it is not. The stream,
/// and its match on the bus, go when it returns.
fn wait(mut states: zbus::MessageStream) -> Result<(), String> {
    use futures::{StreamExt, future::Either};
    let deadline = Instant::now() + JOIN_FOR;
    zbus::block_on(async {
        loop {
            // cost: woken by NetworkManager; the timer is only the deadline.
            let late = async_io::Timer::at(deadline);
            let message = match futures::future::select(states.next(), late).await {
                Either::Left((Some(Ok(message)), _)) => message,
                Either::Left(_) => return Err("NetworkManager went away".into()),
                Either::Right(_) => return Err("it did not answer in time".into()),
            };
            match message.body().deserialize::<(u32, u32, u32)>() {
                Ok((100, ..)) => return Ok(()),
                Ok((120, _, reason)) => return Err(why(reason)),
                _ => {}
            }
        }
    })
}

fn owned<'a>(value: impl Into<Value<'a>>) -> OwnedValue {
    OwnedValue::try_from(value.into()).expect("no file descriptors in settings")
}

fn key_management(security: Security) -> Option<&'static str> {
    match security {
        Security::Psk => Some("wpa-psk"),
        Security::Sae => Some("sae"),
        Security::Owe => Some("owe"),
        _ => None,
    }
}

/// The settings of a network not joined before.
fn new_settings(
    ssid: &str,
    bytes: &[u8],
    security: Security,
    password: Option<&str>,
    hidden: bool,
) -> Settings {
    let mut settings = Settings::new();
    let connection = [("id", owned(ssid)), ("type", owned(WIFI))];
    settings.insert("connection".into(), connection.map(|(k, v)| (k.to_string(), v)).into());
    let wireless = [
        ("ssid", owned(bytes.to_vec())),
        ("mode", owned("infrastructure")),
        ("hidden", owned(hidden)),
    ];
    settings.insert(WIFI.into(), wireless.map(|(k, v)| (k.to_string(), v)).into());
    if let Some(keys) = key_management(security) {
        let mut secure = HashMap::from([("key-mgmt".to_string(), owned(keys))]);
        if let Some(password) = password.filter(|_| security.needs_password()) {
            secure.insert("psk".into(), owned(password));
        }
        settings.insert("802-11-wireless-security".into(), secure);
    }
    settings
}

fn delete(bus: &Connection, path: &OwnedObjectPath) -> Result<(), String> {
    let call = bus.call_method(Some(NM), path.as_str(), Some(CONNECTION), "Delete", &());
    call.map(drop).map_err(plain)
}

/// Joins a network: a saved one as it is, or with a new password; one not
/// seen before by its name and password. A join that fails leaves nothing
/// saved behind, so a wrong password is not remembered.
pub fn join(
    bus: &Connection,
    ssid: &str,
    password: Option<&str>,
    hidden: bool,
) -> Result<(), String> {
    let tree = objects(bus, NM, ROOT).ok_or(NOT_RUNNING)?;
    let device = wifi_device(&tree).ok_or("there is no Wi-Fi here")?;
    // The network as it is on the air: its bytes, its access point.
    // shortcut: found by the name as shown, so two networks whose names are
    // not UTF-8 and show the same are one.
    let point = points(&tree, device.as_str())
        .into_iter()
        .filter(|(_, bytes, _)| !hidden && name(bytes) == ssid)
        .max_by_key(|(_, _, props)| get::<u8>(props, "Strength").unwrap_or(0));
    let typed = password.is_some_and(|p| !p.is_empty());
    let (ap, bytes, security) = match point {
        Some((path, bytes, props)) => (path, bytes, ap_security(props)),
        None if typed => (root(), ssid.as_bytes().to_vec(), Security::Psk),
        None => (root(), ssid.as_bytes().to_vec(), Security::Open),
    };
    match security {
        Security::Enterprise => return Err("it needs a company login: not supported yet".into()),
        Security::Wep => return Err("it uses old WEP security: not supported".into()),
        _ => {}
    }
    let saved = saved(bus);
    let known = saved.iter().find(|s| s.kind == WIFI && s.ssid == bytes);
    let states = states(bus, &device)?;
    let manager = Some(NM);
    match known {
        Some(known) => {
            if let Some(password) = password {
                remember(bus, &known.path, security, password)?;
            }
            let body = (&known.path, &device, &ap);
            bus.call_method(Some(NM), NM_PATH, manager, "ActivateConnection", &body)
                .map_err(plain)?;
            wait(states)
        }
        None if security.needs_password() && !typed => Err(WRONG_PASSWORD.into()),
        None => {
            let settings = new_settings(ssid, &bytes, security, password, hidden);
            let body = (settings, &device, &ap);
            let reply = bus
                .call_method(Some(NM), NM_PATH, manager, "AddAndActivateConnection", &body)
                .map_err(plain)?;
            let (created, _): (OwnedObjectPath, OwnedObjectPath) =
                reply.body().deserialize().map_err(|e| e.to_string())?;
            let joined = wait(states);
            if joined.is_err() {
                let _ = delete(bus, &created);
            }
            joined
        }
    }
}

fn root() -> OwnedObjectPath {
    ObjectPath::from_static_str_unchecked("/").into()
}

/// Puts a new password in a saved connection.
fn remember(
    bus: &Connection,
    path: &OwnedObjectPath,
    security: Security,
    password: &str,
) -> Result<(), String> {
    let mut settings = settings(bus, path).ok_or("that network is out of reach")?;
    let secure = settings.entry("802-11-wireless-security".into()).or_default();
    if !secure.contains_key("key-mgmt") {
        secure.insert("key-mgmt".into(), owned(key_management(security).unwrap_or("wpa-psk")));
    }
    secure.insert("psk".into(), owned(password));
    let call = bus.call_method(Some(NM), path.as_str(), Some(CONNECTION), "Update", &(settings,));
    call.map(drop).map_err(plain)
}

fn active_of(tree: &Tree, device: &OwnedObjectPath) -> Option<OwnedObjectPath> {
    get(at(tree, device.as_str(), DEVICE)?, "ActiveConnection")
        .filter(|path: &OwnedObjectPath| path.as_str() != "/")
}

fn deactivate(bus: &Connection, active: &OwnedObjectPath) -> Result<(), String> {
    let call = bus.call_method(Some(NM), NM_PATH, Some(NM), "DeactivateConnection", &(active,));
    call.map(drop).map_err(plain)
}

/// Leaves the Wi-Fi network in use.
pub fn leave(bus: &Connection, _ssid: &str) -> Result<(), String> {
    let tree = objects(bus, NM, ROOT).ok_or(NOT_RUNNING)?;
    let device = wifi_device(&tree).ok_or("there is no Wi-Fi here")?;
    match active_of(&tree, &device) {
        Some(active) => deactivate(bus, &active),
        None => Ok(()),
    }
}

/// Forgets every saved connection to this network.
pub fn forget(bus: &Connection, ssid: &str) -> Result<(), String> {
    let saved = saved(bus);
    let mine = saved.iter().filter(|s| s.kind == WIFI && name(&s.ssid) == ssid);
    mine.map(|s| delete(bus, &s.path)).collect()
}

pub fn vpn(bus: &Connection, id: &str, on: bool) -> Result<(), String> {
    let saved = saved(bus);
    let vpn = saved.iter().find(|s| s.id == id).ok_or("that VPN is gone")?;
    if on {
        let body = (&vpn.path, root(), root());
        let call = bus.call_method(Some(NM), NM_PATH, Some(NM), "ActivateConnection", &body);
        return call.map(drop).map_err(plain);
    }
    let tree = objects(bus, NM, ROOT).ok_or(NOT_RUNNING)?;
    let active = tree.iter().find(|(_, all)| {
        let to = all.get(ACTIVE).and_then(|a| get::<OwnedObjectPath>(a, "Connection"));
        to.as_ref() == Some(&vpn.path)
    });
    match active {
        Some((active, _)) => deactivate(bus, active),
        None => Ok(()),
    }
}

/// A new password: ten lowercase letters and digits, easy to read out.
fn new_password() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 10];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    read.map_err(|e| format!("no random numbers for a password: {e}"))?;
    let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789";
    Ok(bytes.iter().map(|b| alphabet[*b as usize % alphabet.len()] as char).collect())
}

/// This computer's name, which the hotspot is called; at most 32 bytes.
fn hotspot_name() -> String {
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    // What the helper takes: letters that print, nothing else.
    let host: String = host.trim().chars().filter(char::is_ascii_graphic).take(32).collect();
    if host.is_empty() { "Jelly".into() } else { host }
}

/// The settings of the hotspot: an access point with a password that shares
/// what this computer has. On a channel when it must keep to that of the
/// Wi-Fi in use.
fn hotspot_settings(ssid: &str, password: &str, on: Option<(&str, u32)>) -> Settings {
    let section = |pairs: Vec<(&str, OwnedValue)>| -> HashMap<String, OwnedValue> {
        pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
    };
    let mut wireless = vec![("ssid", owned(ssid.as_bytes().to_vec())), ("mode", owned("ap"))];
    if let Some((band, number)) = on {
        wireless.push(("band", owned(band)));
        wireless.push(("channel", owned(number)));
    }
    Settings::from([
        (
            "connection".to_string(),
            section(vec![
                ("id", owned(HOTSPOT)),
                ("type", owned(WIFI)),
                ("autoconnect", owned(false)),
            ]),
        ),
        (WIFI.to_string(), section(wireless)),
        (
            SECURITY.to_string(),
            section(vec![("key-mgmt", owned("wpa-psk")), ("psk", owned(password))]),
        ),
        ("ipv4".to_string(), section(vec![("method", owned("shared"))])),
        ("ipv6".to_string(), section(vec![("method", owned("ignore"))])),
    ])
}

/// Turns the hotspot on or off. On, it is made anew each time, keeping its
/// password, so its channel is always that of the Wi-Fi in use.
pub fn hotspot(bus: &Connection, on: bool) -> Result<(), String> {
    let tree = objects(bus, NM, ROOT).ok_or(NOT_RUNNING)?;
    let device = hotspot_device(&tree).ok_or("there is no Wi-Fi here")?;
    if is_ap0_at(&tree, &device) {
        return own_hotspot(on, channel_in_use(&tree));
    }
    if !on {
        return match active_of(&tree, &device) {
            Some(active) => deactivate(bus, &active),
            None => Ok(()),
        };
    }
    // On the only Wi-Fi interface it would cut the network it is to share.
    let cable = devices(&tree, 1).any(|(_, wired)| get::<u32>(wired, "State") == Some(100));
    if !is_ap0_at(&tree, &device) && !cable {
        return Err("It cannot share the Wi-Fi this computer is on yet. Restart the \
                    computer once; if this stays, the Wi-Fi card cannot do both."
            .into());
    }
    let saved = saved(bus);
    let old = saved.iter().find(|s| s.kind == WIFI && s.id == HOTSPOT);
    let kept = old.and_then(|s| secret(bus, &s.path));
    let password = match kept {
        Some(password) if !password.is_empty() => password,
        _ => new_password()?,
    };
    for old in saved.iter().filter(|s| s.kind == WIFI && s.id == HOTSPOT) {
        delete(bus, &old.path)?;
    }
    // Beside the Wi-Fi in use, on its channel.
    let beside = if is_ap0_at(&tree, &device) { channel_in_use(&tree) } else { None };
    let settings = hotspot_settings(&hotspot_name(), &password, beside);
    let states = states(bus, &device)?;
    let body = (settings, &device, root());
    let reply = bus
        .call_method(Some(NM), NM_PATH, Some(NM), "AddAndActivateConnection", &body)
        .map_err(plain)?;
    let (created, _): (OwnedObjectPath, OwnedObjectPath) =
        reply.body().deserialize().map_err(|e| e.to_string())?;
    let result = wait(states);
    if result.is_err() {
        let _ = delete(bus, &created);
    }
    result
}

fn is_ap0_at(tree: &Tree, device: &OwnedObjectPath) -> bool {
    at(tree, device.as_str(), DEVICE).is_some_and(is_ap0)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{
        fakebus::{Bus, Fake, next, v},
        radio::{Job, Radio},
    };

    const WIRED_DEV: &str = "/org/freedesktop/NetworkManager/Devices/1";
    const WIFI_DEV: &str = "/org/freedesktop/NetworkManager/Devices/3";
    const IP: &str = "/org/freedesktop/NetworkManager/IP4Config/1";
    const RIGHT: &str = "right horse battery";

    fn ap(n: u32) -> String {
        format!("/org/freedesktop/NetworkManager/AccessPoint/{n}")
    }

    fn put_ap(fake: &Fake, n: u32, ssid: &[u8], strength: u8, rsn: u32) {
        let props = vec![
            ("Ssid", v(ssid.to_vec())),
            ("Strength", v(strength)),
            ("Flags", v(if rsn == 0 { 0u32 } else { 1u32 })),
            ("WpaFlags", v(0u32)),
            ("RsnFlags", v(rsn)),
            ("Frequency", v(5180u32)),
        ];
        fake.put(&ap(n), AP, props);
    }

    fn path(text: &str) -> OwnedObjectPath {
        ObjectPath::try_from(text.to_string()).unwrap().into()
    }

    type Store = Arc<Mutex<HashMap<String, Settings>>>;

    fn copy(settings: &Settings) -> Settings {
        settings
            .iter()
            .map(|(k, s)| {
                (k.clone(), s.iter().map(|(n, v)| (n.clone(), v.try_clone().unwrap())).collect())
            })
            .collect()
    }

    /// Connects a saved connection, if its password is right: answers the
    /// call at once and says how it went a moment later, as NM does.
    fn activate(
        fake: &Fake,
        store: &Store,
        call: &zbus::message::Message,
        conn: &str,
        ap_path: &str,
        reply_both: bool,
    ) {
        let settings = copy(&store.lock().unwrap()[conn]);
        let kind: String = get(&settings["connection"], "type").unwrap();
        let n = fake.notes.lock().unwrap().len() + 10;
        let active = format!("/org/freedesktop/NetworkManager/ActiveConnection/{n}");
        if reply_both {
            fake.ok(call, &(path(conn), path(&active)));
        } else {
            fake.ok(call, &(path(&active),));
        }
        fake.notes.lock().unwrap().insert(active.clone(), conn.into());
        let props = |state: u32| {
            vec![("Connection", v(ObjectPath::try_from(conn).unwrap())), ("State", v(state))]
        };
        if kind != WIFI {
            fake.put(&active, ACTIVE, props(2));
            return;
        }
        let psk: Option<String> =
            settings.get("802-11-wireless-security").and_then(|s| get(s, "psk"));
        let right = psk.is_none_or(|psk| psk == RIGHT);
        std::thread::sleep(Duration::from_millis(50));
        if right {
            fake.put(&active, ACTIVE, props(2));
            fake.set(
                WIFI_DEV,
                DEVICE,
                "ActiveConnection",
                v(ObjectPath::try_from(active.as_str()).unwrap()),
            );
            let ap_path = if ap_path == "/" { ap(1) } else { ap_path.to_string() };
            fake.set(
                WIFI_DEV,
                WIRELESS,
                "ActiveAccessPoint",
                v(ObjectPath::try_from(ap_path).unwrap()),
            );
            fake.set(WIFI_DEV, DEVICE, "State", v(100u32));
            fake.signal(WIFI_DEV, DEVICE, "StateChanged", &(100u32, 70u32, 0u32));
        } else {
            fake.signal(WIFI_DEV, DEVICE, "StateChanged", &(120u32, 60u32, 7u32));
            fake.set(WIFI_DEV, DEVICE, "State", v(30u32));
        }
    }

    /// A NetworkManager with Wi-Fi on, a cable plugged in, a saved home
    /// network, a cafe that is open, and a few odd ones.
    fn network_manager(bus: &Bus) -> (Arc<Fake>, Store) {
        let store: Store = Arc::default();
        let saved = store.clone();
        let fake = Fake::serve(bus, NM, ROOT, move |fake, call| {
            let header = call.header();
            let member = header.member().map(|m| m.to_string()).unwrap_or_default();
            let at_path = header.path().map(|p| p.to_string()).unwrap_or_default();
            match member.as_str() {
                "ListConnections" => {
                    let paths: Vec<OwnedObjectPath> =
                        saved.lock().unwrap().keys().map(|p| path(p)).collect();
                    fake.ok(call, &paths);
                }
                "GetSettings" => {
                    let settings = copy(&saved.lock().unwrap()[&at_path]);
                    fake.ok(call, &settings);
                }
                "Update" => {
                    let (settings,): (Settings,) = call.body().deserialize().unwrap();
                    saved.lock().unwrap().insert(at_path.clone(), settings);
                    fake.signal(&at_path, CONNECTION, "Updated", &());
                    fake.ok(call, &());
                }
                "Delete" => {
                    saved.lock().unwrap().remove(&at_path);
                    fake.remove(&at_path);
                    let gone = ObjectPath::try_from(at_path.as_str()).unwrap();
                    fake.signal(SETTINGS_PATH, SETTINGS, "ConnectionRemoved", &(gone,));
                    fake.ok(call, &());
                }
                "AddAndActivateConnection" => {
                    let (settings, _, ap_path): (Settings, OwnedObjectPath, OwnedObjectPath) =
                        call.body().deserialize().unwrap();
                    let n = saved.lock().unwrap().len() + 100;
                    let conn = format!("{SETTINGS_PATH}/{n}");
                    saved.lock().unwrap().insert(conn.clone(), settings);
                    fake.put(&conn, CONNECTION, vec![("Unsaved", v(false))]);
                    let added = ObjectPath::try_from(conn.as_str()).unwrap();
                    fake.signal(SETTINGS_PATH, SETTINGS, "NewConnection", &(added,));
                    activate(fake, &saved, call, &conn, ap_path.as_str(), true);
                }
                "ActivateConnection" => {
                    let (conn, _, ap_path): (OwnedObjectPath, OwnedObjectPath, OwnedObjectPath) =
                        call.body().deserialize().unwrap();
                    activate(fake, &saved, call, conn.as_str(), ap_path.as_str(), false);
                }
                "DeactivateConnection" => {
                    let (active,): (OwnedObjectPath,) = call.body().deserialize().unwrap();
                    fake.remove(active.as_str());
                    fake.set(
                        WIFI_DEV,
                        DEVICE,
                        "ActiveConnection",
                        v(ObjectPath::try_from("/").unwrap()),
                    );
                    fake.set(
                        WIFI_DEV,
                        WIRELESS,
                        "ActiveAccessPoint",
                        v(ObjectPath::try_from("/").unwrap()),
                    );
                    fake.set(WIFI_DEV, DEVICE, "State", v(30u32));
                    fake.ok(call, &());
                }
                "GetPermissions" => {
                    let scan = if fake.read::<bool>(NM_PATH, NM, "ScanNeedsAuth") == Some(true) {
                        "auth"
                    } else {
                        "yes"
                    };
                    let allowed =
                        HashMap::from([("org.freedesktop.NetworkManager.wifi.scan", scan)]);
                    fake.ok(call, &allowed);
                }
                "RequestScan" => {
                    put_ap(fake, 9, b"Late", 30, 0);
                    let mut points: Vec<OwnedObjectPath> =
                        fake.read(WIFI_DEV, WIRELESS, "AccessPoints").unwrap();
                    points.push(path(&ap(9)));
                    fake.set(
                        WIFI_DEV,
                        WIRELESS,
                        "AccessPoints",
                        v(points
                            .iter()
                            .map(|p| ObjectPath::try_from(p.as_str()).unwrap())
                            .collect::<Vec<_>>()),
                    );
                    fake.ok(call, &());
                }
                _ => return false,
            }
            true
        });
        let manager = vec![
            ("WirelessEnabled", v(true)),
            ("Connectivity", v(4u32)),
            ("ConnectivityCheckUri", v("http://check.example/nm")),
        ];
        fake.put(NM_PATH, NM, manager);
        fake.put(WIRED_DEV, DEVICE, vec![("DeviceType", v(1u32)), ("State", v(100u32))]);
        put_ap(&fake, 1, b"Home", 80, 0x14c);
        put_ap(&fake, 2, b"Cafe", 40, 0);
        put_ap(&fake, 3, &[0x43, 0xff, 0x66], 20, 0x14c);
        put_ap(&fake, 4, b"Corp", 60, 0x228);
        let points: Vec<ObjectPath> =
            (1..=4).map(|n| ObjectPath::try_from(ap(n)).unwrap()).collect();
        let device = vec![
            ("DeviceType", v(2u32)),
            ("State", v(30u32)),
            ("HwAddress", v("08:8F:C3:10:E0:A5")),
            ("Ip4Config", v(ObjectPath::try_from(IP).unwrap())),
            ("ActiveConnection", v(ObjectPath::try_from("/").unwrap())),
        ];
        fake.put(WIFI_DEV, DEVICE, device);
        let wireless = vec![
            ("AccessPoints", v(points)),
            ("ActiveAccessPoint", v(ObjectPath::try_from("/").unwrap())),
            ("Bitrate", v(150000u32)),
        ];
        fake.put(WIFI_DEV, WIRELESS, wireless);
        let address = HashMap::from([
            ("address", Value::from("192.168.1.5")),
            ("prefix", Value::from(24u32)),
        ]);
        let dns = HashMap::from([("address", Value::from("1.1.1.1"))]);
        let ip = vec![
            ("AddressData", v(vec![address])),
            ("Gateway", v("192.168.1.1")),
            ("NameserverData", v(vec![dns])),
        ];
        fake.put(IP, IP4, ip);
        let home = new_settings("Home", b"Home", Security::Psk, Some(RIGHT), false);
        let conn = format!("{SETTINGS_PATH}/1");
        store.lock().unwrap().insert(conn.clone(), home);
        fake.put(&conn, CONNECTION, vec![("Unsaved", v(false))]);
        let mut vpn = Settings::new();
        vpn.insert(
            "connection".into(),
            HashMap::from([
                ("id".to_string(), owned("Work")),
                ("type".to_string(), owned("wireguard")),
            ]),
        );
        store.lock().unwrap().insert(format!("{SETTINGS_PATH}/2"), vpn);
        (fake, store)
    }

    type News = futures::channel::mpsc::UnboundedReceiver<crate::link::News>;

    fn start() -> (Bus, Arc<Fake>, Store, Radio, News) {
        let bus = Bus::new();
        let (fake, store) = network_manager(&bus);
        let (tell, mut news) = futures::channel::mpsc::unbounded();
        let radio = Radio::on(bus.connect(), tell, false);
        networks(&mut news, |w| !w.networks.is_empty());
        (bus, fake, store, radio, news)
    }

    fn networks(news: &mut News, want: impl Fn(&Wifi) -> bool) -> Wifi {
        let Heard::Wifi(Some(wifi), _) =
            next(news, |h| matches!(h, Heard::Wifi(Some(w), _) if want(w)))
        else {
            unreachable!()
        };
        wifi
    }

    fn done(news: &mut News) -> Option<String> {
        let Heard::Done { trouble, .. } = next(news, |h| matches!(h, Heard::Done { .. })) else {
            unreachable!()
        };
        trouble
    }

    fn network<'w>(wifi: &'w Wifi, ssid: &str) -> Option<&'w Network> {
        wifi.networks.iter().find(|n| n.ssid == ssid)
    }

    fn join(ssid: &str, password: Option<&str>, hidden: bool) -> Job {
        Job::Join { ssid: ssid.into(), password: password.map(String::from), hidden }
    }

    #[test]
    fn the_list_has_strength_security_the_cable_and_vpns() {
        let (bus, _fake, _store, _radio, _news) = start();
        let wifi = read(&bus.connect()).unwrap();
        let names: Vec<&str> = wifi.networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Corp", "Cafe", "C\u{fffd}f"], "known, then strongest");
        let home = network(&wifi, "Home").unwrap();
        assert!(home.known && home.security == Security::Psk && home.signal == 80);
        assert_eq!(network(&wifi, "Corp").unwrap().security, Security::Enterprise);
        assert_eq!(network(&wifi, "Cafe").unwrap().security, Security::Open);
        assert_eq!(wifi.wired, Some(true));
        assert_eq!(wifi.vpns, [("Work".to_string(), false)]);
        assert!(wifi.on && wifi.portal.is_none());
    }

    #[test]
    fn join_open_and_leave_and_see_details() {
        let (_bus, _fake, _store, radio, mut news) = start();
        radio.start(join("Cafe", None, false));
        assert_eq!(done(&mut news), None);
        let wifi = networks(&mut news, |w| network(w, "Cafe").is_some_and(|n| n.active && n.known));
        let details: HashMap<_, _> = wifi.details.iter().cloned().collect();
        assert_eq!(details["IP address"], "192.168.1.5/24");
        assert_eq!(details["Router"], "192.168.1.1");
        assert_eq!(details["DNS"], "1.1.1.1");
        assert_eq!(details["Speed"], "150 Mb/s");
        assert_eq!(details["Band"], "5 GHz");
        assert_eq!(details["MAC address"], "08:8F:C3:10:E0:A5");
        radio.start(Job::Leave("Cafe".into()));
        assert_eq!(done(&mut news), None);
        networks(&mut news, |w| w.networks.iter().all(|n| !n.active));
    }

    #[test]
    fn a_wrong_password_leaves_nothing_saved_and_a_right_one_joins() {
        let (_bus, _fake, store, radio, mut news) = start();
        let secret = [0x43u8, 0xff, 0x66];
        radio.start(join(&name(&secret), Some("wrong"), false));
        assert_eq!(done(&mut news).as_deref(), Some(WRONG_PASSWORD));
        assert_eq!(store.lock().unwrap().len(), 2, "the wrong one is not kept");
        radio.start(join(&name(&secret), Some(RIGHT), false));
        assert_eq!(done(&mut news), None);
        let saved = store.lock().unwrap();
        let ssids: Vec<Vec<u8>> =
            saved.values().filter_map(|s| s.get(WIFI).and_then(|w| get(w, "ssid"))).collect();
        assert!(ssids.contains(&secret.to_vec()), "its own bytes, not the name shown");
    }

    #[test]
    fn a_saved_network_with_a_stale_password_asks_and_keeps_its_profile() {
        let (_bus, _fake, store, radio, mut news) = start();
        let conn = format!("{SETTINGS_PATH}/1");
        store
            .lock()
            .unwrap()
            .insert(conn.clone(), new_settings("Home", b"Home", Security::Psk, Some("old"), false));
        radio.start(join("Home", None, false));
        assert_eq!(done(&mut news).as_deref(), Some(WRONG_PASSWORD));
        radio.start(join("Home", Some(RIGHT), false));
        assert_eq!(done(&mut news), None);
        assert!(store.lock().unwrap().contains_key(&conn), "the same profile, new password");
    }

    #[test]
    fn enterprise_says_not_yet_and_hidden_networks_join_by_name() {
        let (_bus, _fake, store, radio, mut news) = start();
        radio.start(join("Corp", Some("x"), false));
        assert_eq!(done(&mut news).as_deref(), Some("it needs a company login: not supported yet"));
        radio.start(join("Secret", Some(RIGHT), true));
        assert_eq!(done(&mut news), None);
        let saved = store.lock().unwrap();
        let hidden = saved.values().find(|s| {
            s.get(WIFI).and_then(|w| get::<Vec<u8>>(w, "ssid")) == Some(b"Secret".to_vec())
        });
        assert_eq!(hidden.and_then(|s| get::<bool>(&s[WIFI], "hidden")), Some(true));
    }

    #[test]
    fn forget_airplane_vpn_and_live_changes() {
        let (_bus, fake, store, radio, mut news) = start();
        radio.start(Job::Forget("Home".into()));
        assert_eq!(done(&mut news), None);
        assert_eq!(store.lock().unwrap().len(), 1);
        networks(&mut news, |w| network(w, "Home").is_some_and(|n| !n.known));
        radio.start(Job::Airplane(true));
        assert_eq!(done(&mut news), None);
        assert_eq!(fake.read::<bool>(NM_PATH, NM, "WirelessEnabled"), Some(false));
        radio.start(Job::WifiPower(true));
        assert_eq!(done(&mut news), None);
        radio.start(Job::Vpn("Work".into(), true));
        assert_eq!(done(&mut news), None);
        networks(&mut news, |w| w.vpns == [("Work".to_string(), true)]);
        // NetworkManager changes something by itself: the panel hears.
        fake.set(NM_PATH, NM, "Connectivity", v(2u32));
        let wifi = networks(&mut news, |w| w.portal.is_some());
        assert_eq!(wifi.portal.as_deref(), Some("http://check.example/nm"));
        fake.set(WIRED_DEV, DEVICE, "State", v(20u32));
        networks(&mut news, |w| w.wired == Some(false));
        radio.look();
        networks(&mut news, |w| network(w, "Late").is_some());
    }

    /// A scan that would ask for a password is not made.
    #[test]
    fn no_scan_that_needs_a_password() {
        let (bus, fake, _store, _radio, _news) = start();
        let late = || {
            let points: Vec<OwnedObjectPath> =
                fake.read(WIFI_DEV, WIRELESS, "AccessPoints").unwrap();
            points.iter().any(|p| p.as_str() == ap(9))
        };
        fake.set(NM_PATH, NM, "ScanNeedsAuth", v(true));
        assert_eq!(scan(&bus.connect()), Ok(()));
        assert!(!late(), "it scanned");
        fake.set(NM_PATH, NM, "ScanNeedsAuth", v(false));
        assert_eq!(scan(&bus.connect()), Ok(()));
        assert!(late(), "it did not scan");
    }

    /// Wi-Fi devices as NetworkManager lists them: path, interface, mode, state, capabilities.
    fn cards(cards: &[(&str, &str, u32, u32, u32)]) -> Tree {
        let mut tree = Tree::new();
        for (at, interface, mode, state, caps) in cards {
            let device = HashMap::from([
                ("DeviceType".to_string(), owned(2u32)),
                ("Interface".to_string(), owned(*interface)),
                ("State".to_string(), owned(*state)),
            ]);
            let wireless = HashMap::from([
                ("Mode".to_string(), owned(*mode)),
                ("WirelessCapabilities".to_string(), owned(*caps)),
            ]);
            let all =
                HashMap::from([(DEVICE.to_string(), device), (WIRELESS.to_string(), wireless)]);
            tree.insert(path(at), all);
        }
        tree
    }

    const WLAN: &str = "/org/freedesktop/NetworkManager/Devices/3";
    const VIRTUAL: &str = "/org/freedesktop/NetworkManager/Devices/2";

    #[test]
    fn the_hotspot_is_on_when_a_card_is_an_access_point_and_connected() {
        let none = |tree: &Tree| hotspot_of(tree, &[]);
        let off = none(&cards(&[(WLAN, "wlan0", 2, 100, CAP_AP)])).unwrap();
        assert!(!off.on && !off.shares_wifi);
        let on = none(&cards(&[(WLAN, "wlan0", 3, 100, CAP_AP)])).unwrap();
        assert!(on.on);
        let starting = none(&cards(&[(WLAN, "wlan0", 3, 40, CAP_AP)])).unwrap();
        assert!(!starting.on, "not until it is connected");
        assert!(none(&cards(&[(WLAN, "wlan0", 2, 100, 0x1)])).is_none(), "a card that cannot");
        assert!(none(&Tree::new()).is_none(), "no Wi-Fi device");
    }

    #[test]
    fn ap0_is_the_hotspot_and_never_the_wifi() {
        let tree = cards(&[(VIRTUAL, AP0, 3, 100, 0), (WLAN, "wlan0", 2, 100, CAP_AP)]);
        assert_eq!(wifi_device(&tree), Some(path(WLAN)));
        assert_eq!(hotspot_device(&tree), Some(path(VIRTUAL)));
        let hotspot = hotspot_of(&tree, &[]).unwrap();
        assert!(hotspot.on && hotspot.shares_wifi);
        let alone = cards(&[(WLAN, "wlan0", 2, 100, CAP_AP)]);
        assert_eq!(hotspot_device(&alone), Some(path(WLAN)));
    }

    #[test]
    fn a_hotspot_beside_the_wifi_keeps_to_its_channel() {
        assert_eq!(channel(2412), Some(("bg", 1)));
        assert_eq!(channel(2484), Some(("bg", 14)));
        assert_eq!(channel(5180), Some(("a", 36)));
        assert_eq!(channel(5955), None, "6 GHz is left to the card");
    }

    #[test]
    fn a_new_hotspot_is_an_access_point_that_shares() {
        let settings = hotspot_settings("laptop", "abc123abc1", Some(("a", 36)));
        let text = |section: &str, key: &str| get::<String>(&settings[section], key);
        assert_eq!(text("connection", "id").as_deref(), Some(HOTSPOT));
        assert_eq!(get::<bool>(&settings["connection"], "autoconnect"), Some(false));
        assert_eq!(text(WIFI, "mode").as_deref(), Some("ap"));
        assert_eq!(get::<Vec<u8>>(&settings[WIFI], "ssid"), Some(b"laptop".to_vec()));
        assert_eq!(text(WIFI, "band").as_deref(), Some("a"));
        assert_eq!(get::<u32>(&settings[WIFI], "channel"), Some(36));
        assert_eq!(text(SECURITY, "key-mgmt").as_deref(), Some("wpa-psk"));
        assert_eq!(text(SECURITY, "psk").as_deref(), Some("abc123abc1"));
        assert_eq!(text("ipv4", "method").as_deref(), Some("shared"));
        assert_eq!(text("ipv6", "method").as_deref(), Some("ignore"));
        assert!(!hotspot_settings("laptop", "x", None)[WIFI].contains_key("channel"));
    }

    #[test]
    fn passwords_are_ten_readable_characters() {
        let password = new_password().unwrap();
        assert!(password.len() == 10 && password.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(password, password.to_lowercase());
    }

    #[test]
    fn security_from_flags() {
        // As read from a real access point: WPA2 with a password.
        assert_eq!(security(3, 332, 332), Security::Psk);
        assert_eq!(security(0, 0, 0), Security::Open);
        assert_eq!(security(1, 0, 0), Security::Wep);
        assert_eq!(security(1, 0, 0x400), Security::Sae);
        assert_eq!(security(1, 0, 0x500), Security::Psk, "WPA2 and WPA3 together");
        assert_eq!(security(1, 0, 0x200), Security::Enterprise);
        assert_eq!(security(0, 0, 0x800), Security::Owe);
    }

    #[test]
    fn names_that_are_not_utf8_still_show() {
        assert_eq!(name(b"Home"), "Home");
        assert_eq!(name(&[0x43, 0xff, 0x66]), "C\u{fffd}f");
    }

    #[test]
    fn reasons_in_plain_words() {
        assert_eq!(why(7), WRONG_PASSWORD);
        assert_eq!(why(53), "the network is out of reach");
        assert_eq!(why(99), "it did not connect (reason 99)");
    }
}
