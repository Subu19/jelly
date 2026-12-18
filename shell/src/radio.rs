//! Wi-Fi through NetworkManager and Bluetooth through BlueZ, by their own
//! command line tools.

/// A Wi-Fi network in reach.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0 to 100.
    pub signal: u8,
    pub secure: bool,
    pub active: bool,
    /// Has a saved connection, so needs no password.
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub on: bool,
    pub networks: Vec<Network>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub on: bool,
    pub devices: Vec<Device>,
}

/// What there is. `None` where the service is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Radios {
    pub loaded: bool,
    pub wifi: Option<Wifi>,
    pub bluetooth: Option<Bluetooth>,
    /// The last thing that went wrong, to show.
    pub trouble: Option<String>,
    /// The job that runs, if any.
    pub job: Option<Job>,
}

/// The radios as the panels show them. While a job runs they show what it
/// is meant to do, and nothing older than the job is shown after it: a
/// switch must never flip back to the old state and forward again.
#[derive(Default)]
pub struct Watch {
    /// What the system said last.
    said: Radios,
    /// Jobs started so far. News tagged with an older count is stale.
    jobs: u64,
    running: Option<Job>,
    /// Asked for while another ran: it comes next, the last ask wins.
    next: Option<Job>,
}

impl Watch {
    /// The tag for a look around, or `None` while a job runs: what a look
    /// sees then may be half done, and the job looks again at its end.
    pub fn look(&self) -> Option<u64> {
        self.running.is_none().then_some(self.jobs)
    }

    /// A job, tagged, to start now; or none, as it waits for the running one.
    pub fn ask(&mut self, job: Job) -> Option<(Job, u64)> {
        self.said.trouble = None;
        if self.running.is_some() {
            self.next = Some(job);
            return None;
        }
        self.jobs += 1;
        self.running = Some(job.clone());
        Some((job, self.jobs))
    }

    /// What a look, or a job at its end (`done`), said. Gives the job to
    /// start next, if one waits.
    pub fn heard(&mut self, radios: Radios, tag: u64, done: bool) -> Option<(Job, u64)> {
        if tag != self.jobs || !done && self.running.is_some() {
            return None;
        }
        if !done {
            // A look does not take away what went wrong.
            let trouble = self.said.trouble.take();
            self.said = Radios { trouble, ..radios };
            return None;
        }
        let finished = self.running.take();
        self.said = radios;
        let next = self.next.take().filter(|next| Some(next) != finished.as_ref());
        next.and_then(|job| self.ask(job))
    }

    pub fn shown(&self) -> Radios {
        let mut shown = Radios { job: self.running.clone(), ..self.said.clone() };
        for job in self.running.iter().chain(&self.next) {
            match job {
                Job::WifiPower(on) => shown.wifi.iter_mut().for_each(|wifi| wifi.on = *on),
                Job::BluetoothPower(on) => shown.bluetooth.iter_mut().for_each(|b| b.on = *on),
                _ => {}
            }
        }
        shown
    }
}

/// Something to do, which takes a moment.
#[derive(Clone, PartialEq)]
pub enum Job {
    WifiPower(bool),
    Join { ssid: String, password: Option<String> },
    Leave(String),
    BluetoothPower(bool),
    Connect(String),
    Disconnect(String),
}

impl std::fmt::Debug for Job {
    // Never prints the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Job::Join { ssid, .. } => write!(f, "Join({ssid})"),
            Job::WifiPower(on) => write!(f, "WifiPower({on})"),
            Job::Leave(ssid) => write!(f, "Leave({ssid})"),
            Job::BluetoothPower(on) => write!(f, "BluetoothPower({on})"),
            Job::Connect(at) => write!(f, "Connect({at})"),
            Job::Disconnect(at) => write!(f, "Disconnect({at})"),
        }
    }
}

/// Splits a line of `nmcli -t`, where `\:` is a colon inside a field.
fn fields(line: &str) -> Vec<String> {
    let (mut all, mut field, mut chars) = (Vec::new(), String::new(), line.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => field.extend(chars.next()),
            ':' => all.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    all.push(field);
    all
}

/// From `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY dev wifi list` and
/// `nmcli -t -f NAME,TYPE con show`. Connected first, then the strongest.
pub fn networks(list: &str, saved: &str) -> Vec<Network> {
    let saved: Vec<String> = saved
        .lines()
        .map(fields)
        .filter(|f| f.get(1).is_some_and(|kind| kind == "802-11-wireless"))
        .map(|f| f[0].clone())
        .collect();
    let mut found: Vec<Network> = Vec::new();
    for line in list.lines() {
        let [using, ssid, signal, security] = &fields(line)[..] else { continue };
        if ssid.is_empty() {
            continue;
        }
        let network = Network {
            ssid: ssid.clone(),
            signal: signal.parse().unwrap_or(0),
            secure: !security.trim().is_empty(),
            active: using == "*",
            known: saved.contains(ssid),
        };
        match found.iter_mut().find(|n| n.ssid == network.ssid) {
            Some(same) => {
                same.active |= network.active;
                same.signal = same.signal.max(network.signal);
            }
            None => found.push(network),
        }
    }
    found.sort_by_key(|n| (!n.active, std::cmp::Reverse(n.signal)));
    found
}

/// From `bluetoothctl devices Paired` and `bluetoothctl devices Connected`.
pub fn devices(paired: &str, connected: &str) -> Vec<Device> {
    let parse = |line: &str| {
        let mut words = line.strip_prefix("Device ")?.splitn(2, ' ');
        let address = words.next()?.to_string();
        Some((address, words.next().unwrap_or_default().trim().to_string()))
    };
    let on: Vec<String> = connected.lines().filter_map(parse).map(|(a, _)| a).collect();
    let mut found: Vec<Device> = paired
        .lines()
        .filter_map(parse)
        .map(|(address, name)| {
            let connected = on.contains(&address);
            let name = if name.is_empty() { address.clone() } else { name };
            Device { address, name, connected, battery: None }
        })
        .collect();
    found.sort_by_key(|d| !d.connected);
    found
}

/// From `bluetoothctl info`: `Battery Percentage: 0x55 (85)`.
pub fn battery(info: &str) -> Option<u8> {
    let line = info.lines().find_map(|line| line.trim().strip_prefix("Battery Percentage:"))?;
    let inside = line.split_once('(')?.1.split_once(')')?.0;
    inside.trim().parse().ok()
}

/// Runs a tool and gives what it printed, or what went wrong. Never longer
/// than `seconds`, as a hung service must not hang the panel.
fn run(seconds: u32, args: &[&str], input: Option<&str>) -> Result<String, String> {
    use std::{io::Write, process::Stdio};
    let mut command = std::process::Command::new("timeout");
    command.arg(seconds.to_string()).args(args).env("LC_ALL", "C");
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| format!("{}: {error}", args[0]))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    let say = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if output.status.success() {
        Ok(say(&output.stdout))
    } else {
        let error = say(&output.stderr);
        let last = error.lines().last().unwrap_or("it did not work").to_string();
        Err(last.trim_start_matches("Error: ").to_string())
    }
}

/// Asks both services what there is. With `scan`, Wi-Fi looks around
/// again first, which takes seconds; without, it says what it saw last.
/// Call it off the UI.
pub fn load(scan: bool) -> Radios {
    let wifi = run(5, &["nmcli", "radio", "wifi"], None).ok().map(|state| {
        let on = state.trim() == "enabled";
        let rescan = if scan { "yes" } else { "no" };
        let fields = "IN-USE,SSID,SIGNAL,SECURITY";
        let list = &["nmcli", "-t", "-f", fields, "dev", "wifi", "list", "--rescan", rescan];
        let list = if on { run(12, list, None).unwrap_or_default() } else { String::new() };
        let saved = run(5, &["nmcli", "-t", "-f", "NAME,TYPE", "con", "show"], None);
        Wifi { on, networks: networks(&list, &saved.unwrap_or_default()) }
    });
    let show = run(5, &["bluetoothctl", "show"], None).ok();
    let bluetooth = show.filter(|show| show.contains("Controller ")).map(|show| {
        let on = show.contains("Powered: yes");
        let ask = |which| run(5, &["bluetoothctl", "devices", which], None).unwrap_or_default();
        let mut devices = devices(&ask("Paired"), &ask("Connected"));
        for device in devices.iter_mut().filter(|d| d.connected) {
            let info = run(5, &["bluetoothctl", "info", &device.address], None);
            device.battery = info.ok().as_deref().and_then(battery);
        }
        Bluetooth { on, devices }
    });
    Radios { loaded: true, wifi, bluetooth, trouble: None, job: None }
}

/// Does it. Takes seconds: call it off the UI.
pub fn work(job: &Job) -> Result<(), String> {
    let on_off = |on: bool| if on { "on" } else { "off" };
    match job {
        Job::WifiPower(on) => run(10, &["nmcli", "radio", "wifi", on_off(*on)], None),
        // The password goes in on stdin, so other programs cannot see it.
        Job::Join { ssid, password: Some(password) } => run(
            45,
            &["nmcli", "--ask", "dev", "wifi", "connect", ssid],
            Some(&format!("{password}\n")),
        ),
        Job::Join { ssid, password: None } => run(45, &["nmcli", "con", "up", "id", ssid], None)
            .or_else(|_| run(45, &["nmcli", "dev", "wifi", "connect", ssid], None)),
        Job::Leave(ssid) => run(15, &["nmcli", "con", "down", "id", ssid], None),
        Job::BluetoothPower(true) => {
            // A soft block from rfkill (as after airplane mode) stops
            // bluetoothctl, so lift it first; the adapter then needs a moment.
            let _ = run(5, &["rfkill", "unblock", "bluetooth"], None);
            let mut tried = run(10, &["bluetoothctl", "power", "on"], None);
            for _ in 0..4 {
                if tried.is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(600));
                tried = run(10, &["bluetoothctl", "power", "on"], None);
            }
            tried
        }
        Job::BluetoothPower(false) => run(10, &["bluetoothctl", "power", "off"], None),
        Job::Connect(address) => run(20, &["bluetoothctl", "connect", address], None),
        Job::Disconnect(address) => run(10, &["bluetoothctl", "disconnect", address], None),
    }
    .map(drop)
}

/// Loads them in the background and tells the model, with the tag from
/// [`Watch::look`].
pub fn refresh(tell: crate::link::Teller, tag: u64) {
    std::thread::spawn(move || {
        // What is known shows at once; a fresh look around follows.
        let radios = load(false);
        let _ = tell.unbounded_send(crate::link::News::Radio { radios, tag, done: false });
        let radios = load(true);
        tell.unbounded_send(crate::link::News::Radio { radios, tag, done: false })
    });
}

/// Does the job in the background, then loads them again.
pub fn start(job: Job, tag: u64, tell: crate::link::Teller) {
    std::thread::spawn(move || {
        let trouble = work(&job).err();
        if let Some(trouble) = &trouble {
            log::warn!("{job:?}: {trouble}");
        }
        let radios = Radios { trouble, ..load(false) };
        let _ = tell.unbounded_send(crate::link::News::Radio { radios, tag, done: true });
        // Wi-Fi just turned on has seen nothing yet: it looks around.
        if job == Job::WifiPower(true) {
            let radios = load(true);
            let _ = tell.unbounded_send(crate::link::News::Radio { radios, tag, done: false });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colons_inside_names_stay() {
        assert_eq!(fields(r"*:cafe\:free:70:WPA2"), ["*", "cafe:free", "70", "WPA2"]);
        assert_eq!(fields(r" :back\\slash:5:"), [" ", r"back\slash", "5", ""]);
    }

    #[test]
    fn networks_come_once_and_in_order() {
        let list = "*:Home:69:WPA2\n :Cafe:47:\n :Home:30:WPA2\n ::25:WPA2\n :Far:80:WPA1 WPA2\n";
        let saved = "Home:802-11-wireless\nWired:802-3-ethernet\nFar:802-11-wireless\n";
        let found = networks(list, saved);
        let names: Vec<&str> = found.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Far", "Cafe"], "hidden ones and doubles go");
        assert!(found[0].active && found[0].known && found[0].secure);
        assert_eq!(found[0].signal, 69, "the strongest of the same name");
        assert!(found[1].known && !found[1].active);
        assert!(!found[2].secure && !found[2].known);
    }

    #[test]
    fn devices_say_whether_they_are_connected() {
        let paired = "Device 00:89:23:55:0F:6B Tamago WHG01\nDevice AA:BB:CC:DD:EE:FF Keys\n";
        let connected = "Device AA:BB:CC:DD:EE:FF Keys\n";
        let found = devices(paired, connected);
        assert_eq!(found[0].name, "Keys", "connected first");
        assert!(found[0].connected);
        assert_eq!(found[1].name, "Tamago WHG01");
        assert_eq!(found[1].address, "00:89:23:55:0F:6B");
        assert!(!found[1].connected);
    }

    #[test]
    fn battery_is_read_when_known() {
        assert_eq!(battery("\tName: Keys\n\tBattery Percentage: 0x55 (85)\n"), Some(85));
        assert_eq!(battery("\tName: Keys\n"), None);
    }

    fn bluetooth(on: bool) -> Radios {
        let bluetooth = Some(Bluetooth { on, devices: Vec::new() });
        Radios { loaded: true, bluetooth, ..Radios::default() }
    }

    fn on(watch: &Watch) -> bool {
        watch.shown().bluetooth.unwrap().on
    }

    #[test]
    fn a_switch_shows_what_was_asked_until_the_job_says_how_it_went() {
        let mut watch = Watch::default();
        watch.heard(bluetooth(false), watch.look().unwrap(), false);
        let slow_look = watch.look().unwrap();
        let (job, tag) = watch.ask(Job::BluetoothPower(true)).unwrap();
        assert_eq!(job, Job::BluetoothPower(true));
        assert!(on(&watch), "on at the click");
        assert_eq!(watch.look(), None, "no look while it works");
        watch.heard(bluetooth(false), slow_look, false);
        assert!(on(&watch), "a look begun before the job is not shown");
        watch.heard(bluetooth(true), tag, true);
        assert!(on(&watch) && watch.shown().job.is_none());
        watch.heard(bluetooth(false), slow_look, false);
        assert!(on(&watch), "nor after it");
    }

    #[test]
    fn a_failed_job_turns_the_switch_back_once_and_says_why() {
        let mut watch = Watch::default();
        watch.heard(bluetooth(false), 0, false);
        let (_, tag) = watch.ask(Job::BluetoothPower(true)).unwrap();
        assert!(on(&watch));
        let failed = Radios { trouble: Some("blocked".into()), ..bluetooth(false) };
        watch.heard(failed, tag, true);
        assert!(!on(&watch));
        assert_eq!(watch.shown().trouble.as_deref(), Some("blocked"));
        watch.heard(bluetooth(false), watch.look().unwrap(), false);
        assert_eq!(watch.shown().trouble.as_deref(), Some("blocked"), "a look keeps it");
    }

    #[test]
    fn clicks_while_a_job_runs_wait_and_the_last_one_wins() {
        let mut watch = Watch::default();
        watch.heard(bluetooth(false), 0, false);
        let (_, tag) = watch.ask(Job::BluetoothPower(true)).unwrap();
        assert!(watch.ask(Job::BluetoothPower(false)).is_none(), "it waits");
        assert!(!on(&watch), "but shows at once");
        assert!(watch.ask(Job::BluetoothPower(true)).is_none());
        assert!(on(&watch));
        // The last ask is what already happened: nothing more to do.
        assert_eq!(watch.heard(bluetooth(true), tag, true), None);
        assert!(on(&watch));
        let (_, tag) = watch.ask(Job::BluetoothPower(false)).unwrap();
        assert!(watch.ask(Job::BluetoothPower(true)).is_none(), "still waiting on the first");
        let next = watch.heard(bluetooth(false), tag, true).unwrap();
        assert_eq!(next, (Job::BluetoothPower(true), tag + 1), "the last ask runs next");
        assert!(on(&watch), "and shows meanwhile, never off in between");
    }

    #[test]
    fn passwords_are_not_printed() {
        let job = Job::Join { ssid: "Home".into(), password: Some("secret".into()) };
        assert!(!format!("{job:?}").contains("secret"));
    }
}
