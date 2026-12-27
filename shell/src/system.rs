//! Sound through PipeWire and power profiles, by their own command line
//! tools: `wpctl` and `powerprofilesctl`.

use std::process::Command;

use jelly_core::ipc::WindowName;

use crate::{
    link::{News, Teller},
    mic::Tier,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub id: u32,
    pub name: String,
    pub default: bool,
    /// 0 to 1, and muted, as `wpctl status` says.
    pub volume: Option<(f32, bool)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub loaded: bool,
    pub sinks: Vec<Sink>,
    /// Microphones and other inputs.
    pub sources: Vec<Sink>,
    /// Why the last change failed.
    pub trouble: Option<String>,
    /// 0 to 1, and muted.
    pub volume: Option<(f32, bool)>,
    /// By name, and the one in use.
    pub profiles: Vec<(String, bool)>,
    /// 0 to 1 (2 boosted), and muted.
    pub mic: Option<(f32, bool)>,
    /// The microphone in use, by its node name: what its boost is kept by.
    pub mic_key: Option<String>,
    /// It may go up to 200%.
    pub boost: bool,
    /// What the studio mic does to it, and echo cancelling.
    pub tier: Tier,
    pub echo: bool,
    /// The studio mic's plugins are there.
    pub studio: bool,
    /// Apps playing sound now.
    pub streams: Vec<Stream>,
    /// The screen, 0 to 1.
    pub brightness: Option<f32>,
    /// "3 h 20 min left", "full in 40 min".
    pub battery_left: Option<String>,
}

/// An app playing sound: all its streams as one.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    /// Its streams, as `pactl` numbers them.
    pub ids: Vec<u32>,
    pub name: String,
    /// The app id of the window it plays for, when one was found: what its
    /// icon is found by.
    pub app_id: Option<String>,
    /// 0 to 1.
    pub level: f32,
    pub muted: bool,
}

/// What apps call a stream when they do not say whose it is: never a name.
const GENERIC: [&str; 12] = [
    "playback stream",
    "playback",
    "audio stream",
    "audiostream",
    "audio",
    "stream",
    "output",
    "sound",
    "alsa playback",
    "simple directmedia layer",
    "sdl audio",
    "openal soft",
];

fn generic(name: &str) -> bool {
    GENERIC.contains(&name.trim().to_lowercase().as_str())
}

/// "java" as "Java"; a name with capitals of its own stays as it is.
fn pretty(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if !name.chars().any(char::is_uppercase) => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => name.to_string(),
    }
}

/// A window's title as an app's name: "Minecraft* 26.3 - Multiplayer" is
/// "Minecraft 26.3", without what it is doing now.
fn title_name(title: &str) -> Option<String> {
    let name = title.split(" - ").next()?.replace('*', "");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

/// The window a process plays for: its own, by pid; or, through the X11
/// bridge whose pid every X11 window has, the one whose app id's last part
/// ("minecraft" of com.mojang.minecraft) is in the process's command line.
/// `cmdline` reads a process's command line, lowercased.
fn window_of<'a>(
    pid: u32,
    windows: &'a [WindowName],
    cmdline: &dyn Fn(u32) -> Option<String>,
) -> Option<&'a WindowName> {
    if let Some(own) = windows.iter().find(|window| window.pid == Some(pid)) {
        return Some(own);
    }
    let line = cmdline(pid)?;
    windows.iter().find(|window| {
        let last = window.app_id.rsplit('.').next().unwrap_or_default().to_lowercase();
        let x11 = window.pid.and_then(cmdline).is_some_and(|its| its.contains("xwayland"));
        x11 && last.len() >= 3 && line.contains(&last)
    })
}

/// `pactl -f json list sink-inputs`: the apps playing, each once, by the
/// app's own name; else the window it plays for (`clients` is `pactl -f
/// json list clients`, read only then, for whose process it is); else its
/// program's; else what it calls the stream, unless that says nothing.
pub fn streams(
    json: &str,
    clients: &dyn Fn() -> String,
    windows: &[WindowName],
    cmdline: &dyn Fn(u32) -> Option<String>,
) -> Vec<Stream> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str(json) else { return Vec::new() };
    let pids = std::cell::OnceCell::new();
    let pid_of = |client: &serde_json::Value| -> Option<u32> {
        let client = client.as_u64().or_else(|| client.as_str()?.parse().ok())?;
        pids.get_or_init(|| client_pids(&clients())).get(&client).copied()
    };
    let read = |v: &serde_json::Value| -> Option<Stream> {
        let props = &v["properties"];
        let says = |key: &str| props[key].as_str().filter(|said| !said.is_empty());
        // Loopbacks and virtual cables are not apps, nor is Jelly hearing
        // itself, nor a stream on pause.
        let ours = [says("application.name"), says("application.process.binary")]
            .into_iter()
            .flatten()
            // Not apps of Jelly's own, such as Reel, which play like any app.
            .any(|name| matches!(name, "jelly" | "jelly-shell"));
        if props["node.virtual"] == "true" || ours || v["corked"] == true {
            return None;
        }
        let program = says("application.process.binary").or(says("node.name"));
        // An app named only by its program ("java") says less than its window;
        // "Firefox" for program "firefox" is a real name.
        let own = says("application.name")
            .filter(|name| !generic(name) && program.is_none_or(|program| *name != program));
        let window = match own {
            Some(_) => None,
            None => {
                let pid = says("application.process.id").and_then(|pid| pid.parse().ok());
                pid.or_else(|| pid_of(&v["client"]))
                    .and_then(|pid| window_of(pid, windows, cmdline))
            }
        };
        let name = own
            .map(str::to_string)
            .or_else(|| window.and_then(|window| title_name(&window.title)))
            .or_else(|| says("application.name").or(program).filter(|n| !generic(n)).map(pretty))
            .or_else(|| says("media.name").filter(|n| !generic(n)).map(str::to_string))
            .unwrap_or_else(|| "Unnamed app".to_string());
        let channels = v["volume"].as_object()?;
        let percent: Vec<f32> = channels
            .values()
            .filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').parse().ok())
            .collect();
        let level = percent.iter().copied().fold(0.0, f32::max) / 100.0;
        let muted = v["mute"].as_bool().unwrap_or(false);
        let ids = vec![v["index"].as_u64()? as u32];
        let app_id = window.map(|window| window.app_id.clone());
        Some(Stream { ids, name, app_id, level, muted })
    };
    let mut apps: Vec<Stream> = Vec::new();
    for stream in all.iter().filter_map(read) {
        match apps.iter_mut().find(|app| app.name == stream.name) {
            Some(app) => {
                app.ids.extend(stream.ids);
                app.level = app.level.max(stream.level);
                app.muted &= stream.muted;
            }
            None => apps.push(stream),
        }
    }
    apps
}

/// `pactl -f json list clients`: each sound client's process, by the
/// client's number, as the server saw it connect.
fn client_pids(json: &str) -> std::collections::HashMap<u64, u32> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str(json) else {
        return Default::default();
    };
    let read = |client: &serde_json::Value| {
        let props = &client["properties"];
        let pid = ["pipewire.sec.pid", "application.process.id"]
            .iter()
            .find_map(|key| props[key].as_str()?.parse().ok())?;
        Some((client["index"].as_u64()?, pid))
    };
    all.iter().filter_map(read).collect()
}

/// The windows on screen, as the compositor last said: whose sound is
/// whose. Kept by the UI thread, read by the threads that ask the server.
static WINDOWS: std::sync::Mutex<Vec<WindowName>> = std::sync::Mutex::new(Vec::new());

pub fn set_windows(windows: &[WindowName]) {
    if let Ok(mut kept) = WINDOWS.lock()
        && *kept != windows
    {
        *kept = windows.to_vec();
    }
}

/// The apps playing now. Blocks: off the UI thread only.
pub fn playing() -> Vec<Stream> {
    let json = output("pactl", &["-f", "json", "list", "sink-inputs"]);
    json.map(|json| named(&json)).unwrap_or_default()
}

/// Whose these streams are. Blocks: off the UI thread only.
pub fn named(json: &str) -> Vec<Stream> {
    let clients = || output("pactl", &["-f", "json", "list", "clients"]).unwrap_or_default();
    let cmdline = |pid: u32| {
        let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(String::from_utf8_lossy(&line).replace('\0', " ").to_lowercase())
    };
    let windows = WINDOWS.lock().map(|windows| windows.clone()).unwrap_or_default();
    streams(json, &clients, &windows, &cmdline)
}

/// The app that plays loudest by its own volume, unmuted.
// shortcut: by volume, not by what is heard; the mix cannot tell apps apart.
pub fn loudest(streams: &[Stream]) -> Option<&Stream> {
    let playing = streams.iter().filter(|stream| !stream.muted && stream.level > 0.0);
    playing.max_by(|a, b| a.level.total_cmp(&b.level))
}

/// What is kept of one microphone: boosted or not and its level then, how
/// much the studio mic does to it, and echo cancelling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mic {
    pub boost: bool,
    pub level: f32,
    pub tier: Tier,
    pub echo: bool,
}

/// A microphone never seen: as it is, cleaned to a clear voice.
impl Default for Mic {
    fn default() -> Self {
        Mic { boost: false, level: 1.0, tier: Tier::default(), echo: false }
    }
}

/// Each microphone, by its node name, in Jelly's state.
pub type Mics = std::collections::BTreeMap<String, Mic>;

fn mics_path() -> Option<std::path::PathBuf> {
    crate::state_path("mics.json")
}

/// `{"usb-mic": [true, 1.6, "studio", false]}`; what is missing is as for a
/// new microphone, so a file from before the studio mic keeps its boosts.
pub fn parse_mics(text: &str) -> Mics {
    let Ok(serde_json::Value::Object(all)) = serde_json::from_str(text) else {
        return Mics::new();
    };
    let read = |kept: &serde_json::Value| {
        let new = Mic::default();
        Mic {
            boost: kept[0].as_bool().unwrap_or(new.boost),
            level: kept[1].as_f64().map_or(new.level, |level| level as f32),
            tier: kept[2].as_str().and_then(Tier::from_key).unwrap_or(new.tier),
            echo: kept[3].as_bool().unwrap_or(new.echo),
        }
    };
    all.iter().map(|(name, kept)| (name.clone(), read(kept))).collect()
}

pub fn read_mics() -> Mics {
    let text = mics_path().and_then(|path| std::fs::read_to_string(path).ok());
    text.map(|text| parse_mics(&text)).unwrap_or_default()
}

fn write_mics(mics: &Mics) -> String {
    let all: serde_json::Map<String, serde_json::Value> = mics
        .iter()
        .map(|(name, m)| {
            (name.clone(), serde_json::json!([m.boost, m.level, m.tier.key(), m.echo]))
        })
        .collect();
    serde_json::Value::Object(all).to_string()
}

/// Changes what is kept of `mic`, the rest as it was.
/// Off the UI thread, on one worker of its own, so changes land in the
/// order they were made and none is lost between a read and a write.
pub fn keep(mic: &str, change: impl FnOnce(&mut Mic) + Send + 'static) {
    type Change = Box<dyn FnOnce(&mut Mics) + Send>;
    static WORKER: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<Change>>> =
        std::sync::OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (give, take) = std::sync::mpsc::channel::<Change>();
        // Parked on the channel while nothing changes.
        std::thread::spawn(move || {
            for change in take {
                let mut mics = read_mics();
                change(&mut mics);
                let Some(path) = mics_path() else { continue };
                if let Err(error) = crate::write_whole(&path, write_mics(&mics).as_bytes()) {
                    log::warn!("could not remember the microphone: {error}");
                }
            }
        });
        std::sync::Mutex::new(give)
    });
    let mic = mic.to_string();
    let change: Change = Box::new(move |mics| change(mics.entry(mic).or_default()));
    let _ = worker.lock().unwrap_or_else(|e| e.into_inner()).send(change);
}

/// Keeps `mic` boosted or not, at `level`.
pub fn keep_mic(mic: &str, boost: bool, level: f32) {
    keep(mic, move |kept| (kept.boost, kept.level) = (boost, level));
}

/// The level to put a boosted microphone back to, if it is not there: it
/// came back, or became the one in use, and PipeWire put it at 100%.
pub fn mic_again(mics: &Mics, mic: &str, now: f32) -> Option<f32> {
    let kept = mics.get(mic)?;
    // Half a slider step: 2.0 read back as 1.99 is already there.
    (kept.boost && (kept.level - now).abs() > 0.015).then_some(kept.level)
}

/// Hours and minutes from what is left and how fast it goes.
pub fn time_left(now: f64, full: f64, rate: f64, charging: bool) -> Option<String> {
    if rate <= 0.0 || now <= 0.0 {
        return None;
    }
    let hours = if charging { (full - now).max(0.0) } else { now } / rate;
    if hours > 48.0 {
        return None;
    }
    let minutes = (hours * 60.0).round() as u32;
    let span = match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    };
    Some(if charging { format!("full in {span}") } else { format!("{span} left") })
}

fn battery_left() -> Option<String> {
    let folder = std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().find(|entry| {
        std::fs::read_to_string(entry.path().join("type")).is_ok_and(|t| t.trim() == "Battery")
    })?;
    let read = |name: &str| -> Option<f64> {
        std::fs::read_to_string(folder.path().join(name)).ok()?.trim().parse().ok()
    };
    let status = std::fs::read_to_string(folder.path().join("status")).unwrap_or_default();
    let charging = status.trim() == "Charging";
    if status.trim() == "Full" {
        return Some("full".into());
    }
    let (now, full, rate) = match read("energy_now") {
        Some(now) => (now, read("energy_full")?, read("power_now")?),
        None => (read("charge_now")?, read("charge_full")?, read("current_now")?),
    };
    time_left(now, full, rate, charging)
}

/// The outputs in `wpctl status`.
pub fn sinks(status: &str) -> Vec<Sink> {
    devices(status, "Sinks:")
}

/// The inputs in `wpctl status`. A Bluetooth headset playing music has its
/// microphone only as a stand-in under "Filters", which switches the
/// headset over when chosen: it is listed by the headset's name, in place
/// of the headset's own source when that is there too. `about(id)` gives a
/// stand-in's name and volume (`wpctl inspect`, `get-volume`).
pub fn sources(
    status: &str,
    about: &dyn Fn(u32) -> (Option<String>, Option<(f32, bool)>),
) -> Vec<Sink> {
    let mut found = devices(status, "Sources:");
    let audio = status.split("\nVideo").next().unwrap_or_default();
    let filters = audio.lines().skip_while(|line| !line.contains("Filters:")).skip(1);
    for line in filters.take_while(|line| !line.contains("└─") && !line.contains("├─")) {
        let Some(line) =
            line.strip_suffix("[Audio/Source]").or(line.trim_end().strip_suffix("[Audio/Source]"))
        else {
            continue;
        };
        let line = line.replace('│', " ");
        let line = line.trim();
        let (default, line) = match line.strip_prefix('*') {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let Some((id, node)) = line.split_once(". ") else { continue };
        let Ok(id) = id.trim().parse() else { continue };
        if node.trim() == crate::mic::NODE {
            continue;
        }
        let (name, volume) = about(id);
        let name = name.unwrap_or_else(|| node.trim().to_string());
        found.retain(|own| own.name != name);
        found.push(Sink { id, name, default, volume });
    }
    found
}

fn devices(status: &str, heading: &str) -> Vec<Sink> {
    let audio = status.split("\nVideo").next().unwrap_or_default();
    let mut lines = audio.lines().skip_while(|line| !line.contains(heading)).skip(1);
    let mut found = Vec::new();
    for line in lines.by_ref() {
        if line.contains("├─") || line.contains("└─") {
            break;
        }
        let line = line.replace('│', " ");
        let line = line.trim();
        let (default, line) = match line.strip_prefix('*') {
            Some(rest) => (true, rest.trim()),
            None => (false, line),
        };
        let Some((id, rest)) = line.split_once(". ") else { continue };
        let Ok(id) = id.trim().parse() else { continue };
        let name = rest.split(" [").next().unwrap_or(rest).trim().to_string();
        // `[vol: 0.26 MUTED]`
        let volume = rest.split_once("[vol:").and_then(|(_, v)| {
            let v = v.trim_end_matches(']');
            Some((v.split_whitespace().next()?.parse().ok()?, v.contains("MUTED")))
        });
        found.push(Sink { id, name, default, volume });
    }
    found
}

/// `wpctl get-volume`: "Volume: 0.45 [MUTED]".
pub fn volume(text: &str) -> Option<(f32, bool)> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let level = rest.split_whitespace().next()?.parse().ok()?;
    Some((level, rest.contains("MUTED")))
}

/// `powerprofilesctl list`: names end in a colon, the one in use has a star.
pub fn profiles(list: &str) -> Vec<(String, bool)> {
    let named = list.lines().filter_map(|line| {
        let name = line.strip_suffix(':')?;
        let (active, name) = match name.strip_prefix("* ") {
            Some(name) => (true, name),
            None => (false, name.trim_start()),
        };
        // It goes into a command: only plain names.
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        (!name.is_empty() && name.chars().all(plain)).then(|| (name.to_string(), active))
    });
    named.collect()
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    // A hung sound server must not leave the panel loading for ever, nor
    // pile up waiting helpers: each gets a few seconds.
    let out = Command::new("timeout").args(["-k", "1", "4", program]).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads it all again, away from the screen, then tells the shell.
/// One read at a time, in order: a burst of sound events while one runs
/// makes one more read after it, not one each.
pub fn refresh(tell: Teller) {
    // (a read runs, another is wanted after it)
    static READING: std::sync::Mutex<(bool, bool)> = std::sync::Mutex::new((false, false));
    let reading = || READING.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut now = reading();
        if now.0 {
            now.1 = true;
            return;
        }
        now.0 = true;
    }
    std::thread::spawn(move || {
        loop {
            read(tell.clone(), None);
            let mut now = reading();
            if !std::mem::take(&mut now.1) {
                now.0 = false;
                return;
            }
        }
    });
}

fn read(tell: Teller, trouble: Option<String>) {
    {
        let status = output("wpctl", &["status"]);
        let trouble = match status {
            None => trouble.or(Some("The sound service is not answering".into())),
            Some(_) => trouble,
        };
        let status = status.unwrap_or_default();
        let mut system = System {
            loaded: true,
            sinks: sinks(&status),
            sources: sources(&status, &|id| {
                let id = id.to_string();
                let name = output("wpctl", &["inspect", &id]).and_then(|t| {
                    let line = t.lines().find(|l| l.contains("node.description = "))?;
                    Some(line.split_once(" = ")?.1.trim().trim_matches('"').to_string())
                });
                (name, output("wpctl", &["get-volume", &id]).and_then(|t| volume(&t)))
            }),
            trouble,
            volume: output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                .and_then(|t| volume(&t)),
            profiles: output("powerprofilesctl", &["list"])
                .map(|t| profiles(&t))
                .unwrap_or_default(),
            mic: output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
                .and_then(|t| volume(&t)),
            // Jelly's own filter is never the microphone kept.
            mic_key: output("pactl", &["get-default-source"])
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty() && t != crate::mic::NODE),
            streams: playing(),
            brightness: output("brightnessctl", &["-m"])
                .and_then(|t| crate::device::brightness(&t)),
            battery_left: battery_left(),
            boost: false,
            tier: Tier::Off,
            echo: false,
            studio: crate::mic::ready(),
        };
        // Jelly's own filter is not a microphone to choose.
        system.sources.retain(|source| source.name != crate::mic::DESCRIPTION);
        if let Some(key) = &system.mic_key {
            let mics = read_mics();
            let kept = mics.get(key).copied().unwrap_or_default();
            (system.boost, system.tier, system.echo) = (kept.boost, kept.tier, kept.echo);
            // Off without the plugins, whatever was kept.
            if system.studio {
                crate::mic::follow(kept.tier, kept.echo);
            } else {
                system.tier = Tier::Off;
            }
            let now = system.mic.map_or(1.0, |(level, _)| level);
            if let Some(level) = mic_again(&mics, key, now) {
                let percent = format!("{:.0}%", level * 100.0);
                let args = ["set-volume", "-l", "2.0", "@DEFAULT_AUDIO_SOURCE@", &percent];
                if output("wpctl", &args).is_some() {
                    system.mic = system.mic.map(|(_, muted)| (level, muted));
                }
            }
        }
        let _ = tell.unbounded_send(News::System(system));
    }
}

/// Changes that wait for the one thread that runs them, in the order they
/// were asked for. A slider's newer level takes the place of its older one.
struct Queue {
    waiting: Vec<(Option<String>, String)>,
    running: bool,
}

static QUEUE: std::sync::Mutex<Queue> =
    std::sync::Mutex::new(Queue { waiting: Vec::new(), running: false });

impl Queue {
    /// Whether a thread has to be started to run it.
    fn put(&mut self, key: Option<String>, command: String) -> bool {
        let old = self.waiting.iter_mut().find(|(k, _)| key.is_some() && *k == key);
        match old {
            Some(old) => old.1 = command,
            None => self.waiting.push((key, command)),
        }
        !std::mem::replace(&mut self.running, true)
    }

    /// What to run now. Nothing: the thread ends.
    fn take(&mut self) -> Vec<String> {
        let now: Vec<_> = self.waiting.drain(..).map(|(_, command)| command).collect();
        self.running = !now.is_empty();
        now
    }
}

/// Runs a command that changes something, then reads it all again.
pub fn change(command: String, tell: Teller) {
    queue(None, command, tell);
}

/// A level that follows a drag: only the newest for `key` is run. One
/// process per step, all at once, ended in any order and read the system
/// again each time, so a let go slider jumped back to an older level.
pub fn slide(key: String, command: String, tell: Teller) {
    queue(Some(key), command, tell);
}

fn queue(key: Option<String>, command: String, tell: Teller) {
    let lock = || QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if !lock().put(key, command) {
        return;
    }
    std::thread::spawn(move || {
        let mut trouble = None;
        loop {
            let now = lock().take();
            if now.is_empty() {
                break;
            }
            for command in now {
                // What failed is said where the change was asked for.
                if let Err(error) = crate::known::run("sh", &["-c", &command]) {
                    log::warn!("could not run {command}: {error}");
                    trouble = Some(error.trim_start_matches("sh: ").to_string());
                }
            }
        }
        // Once, when all of it is done: never a level from mid-drag.
        read(tell, trouble);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_runs_only_its_newest_level_and_in_order() {
        let mut queue = Queue { waiting: Vec::new(), running: false };
        let volume = || Some("Volume".to_string());
        assert!(queue.put(volume(), "volume 10".into()), "the first starts the thread");
        assert!(!queue.put(None, "mute toggle".into()));
        assert!(!queue.put(volume(), "volume 60".into()));
        // Two toggles are two changes: never one.
        assert!(!queue.put(None, "mute toggle".into()));
        assert_eq!(queue.take(), ["volume 60", "mute toggle", "mute toggle"]);
        assert!(queue.take().is_empty());
        assert!(queue.put(volume(), "volume 70".into()), "an ended thread is started again");
    }

    const STATUS: &str = "PipeWire 'pipewire-0'
 └─ Clients:
        34. xdg-desktop-portal                  [1.6.11]

Audio
 ├─ Devices:
 │      54. Built-in Audio                      [alsa]
 │
 ├─ Sinks:
 │      60. HDMI Output                         [vol: 1.00]
 │  *   67. Built-in Audio Analog Stereo        [vol: 1.00]
 │
 ├─ Sources:
 │  *   68. Built-in Audio Analog Stereo        [vol: 0.26]
 │
 └─ Streams:

Video
 ├─ Sinks:
 │      99. Not sound                           [vol: 1.00]
";

    #[test]
    fn a_headset_playing_music_still_offers_its_microphone() {
        let status = STATUS.replace(
            " └─ Streams:",
            " ├─ Filters:
 │    - filter-chain-31078-8
 │      46. jelly-mic                                                    [Audio/Source]
 │     137. jelly-mic-in                                                 [Stream/Input/Audio]
 │    - loopback-1461-18
 │      95. bluez_capture_internal.00:89                                 [Stream/Input/Audio/Internal]
 │     158. bluez_input.00:89                                            [Audio/Source]
 │
 └─ Streams:",
        );
        let about = |id| match id {
            158 => (Some("Tamago".to_string()), Some((1.0, false))),
            _ => (None, None),
        };
        let found = sources(&status, &about);
        let names: Vec<_> = found.iter().map(|s| (s.id, s.name.as_str())).collect();
        assert_eq!(names, [(68, "Built-in Audio Analog Stereo"), (158, "Tamago")]);
        // Switched to the headset: its own source shows too, but once.
        let status = status
            .replace("  *   68.", "      68.")
            .replace(
                "[vol: 0.26]\n",
                "[vol: 0.26]\n │     159. Tamago                              [vol: 1.00]\n",
            )
            .replace("     158. bluez", "  *  158. bluez");
        let found = sources(&status, &about);
        let names: Vec<_> = found.iter().map(|s| (s.id, s.name.as_str(), s.default)).collect();
        assert_eq!(names, [(68, "Built-in Audio Analog Stereo", false), (158, "Tamago", true)]);
    }

    #[test]
    fn finds_the_outputs_and_the_one_in_use() {
        let found = sinks(STATUS);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            (found[0].id, found[0].name.as_str(), found[0].default),
            (60, "HDMI Output", false)
        );
        assert_eq!(
            found[1],
            Sink {
                id: 67,
                name: "Built-in Audio Analog Stereo".into(),
                default: true,
                volume: Some((1.0, false))
            }
        );
        assert!(sinks("").is_empty());
        let inputs = sources(&STATUS.replace("0.26]", "0.26 MUTED]"), &|_| (None, None));
        assert_eq!((inputs.len(), inputs[0].id, inputs[0].volume), (1, 68, Some((0.26, true))));
    }

    #[test]
    fn reads_the_volume() {
        assert_eq!(volume("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(volume("Volume: 1.00 [MUTED]"), Some((1.0, true)));
        assert_eq!(volume("nonsense"), None);
    }

    #[test]
    fn reads_the_power_profiles() {
        let list = "* performance:\n    CpuDriver:\tintel_pstate\n    Degraded:   no\n\n  balanced:\n    CpuDriver:\tintel_pstate\n\n  power-saver:\n    CpuDriver:\tintel_pstate\n";
        assert_eq!(
            profiles(list),
            [
                ("performance".into(), true),
                ("balanced".into(), false),
                ("power-saver".into(), false)
            ]
        );
        let bad = ":\n* :\n  evil;rm -rf ~:\n  $(x):\n";
        assert!(profiles(bad).is_empty(), "only plain names");
    }

    #[test]
    fn reads_the_apps_playing() {
        let json = r#"[{"index":37,"mute":false,"volume":{"front-left":{"value_percent":"100%"}},
            "properties":{"node.virtual":"true","media.name":"Virtual Source output"}},
          {"index":1321,"mute":true,"volume":{"front-left":{"value_percent":"40%"},"front-right":{"value_percent":"55%"}},
            "properties":{"application.name":"Firefox","media.name":"Video"}}]"#;
        let found = streams(json, &String::new, &[], &|_| None);
        let firefox = Stream {
            ids: vec![1321],
            name: "Firefox".into(),
            app_id: None,
            level: 0.55,
            muted: true,
        };
        assert_eq!(found, [firefox]);
        assert!(streams("not json", &String::new, &[], &|_| None).is_empty());
    }

    #[test]
    fn apps_are_named_and_counted_once() {
        let stream = |index: u32, props: &str, extra: &str| {
            let volume = r#"{"front-left":{"value_percent":"50%"}}"#;
            format!(
                r#"{{"index":{index},"mute":false,"volume":{volume},"properties":{{{props}}}{extra}}}"#
            )
        };
        let json = format!(
            "[{},{},{},{},{}]",
            stream(
                1,
                r#""application.process.binary":"discord","media.name":"Playback Stream""#,
                ""
            ),
            stream(
                2,
                r#""application.process.binary":"discord","media.name":"Playback Stream""#,
                ""
            ),
            stream(3, r#""application.name":"jelly-shell","media.name":"Playback Stream""#, ""),
            stream(4, r#""application.name":"Spotify","media.name":"Song""#, r#","corked":true"#),
            stream(5, r#""media.name":"Playback Stream""#, ""),
        );
        let found = streams(&json, &String::new, &[], &|_| None);
        let names: Vec<_> = found.into_iter().map(|s| (s.name, s.ids)).collect();
        let want = [("Discord".to_string(), vec![1, 2]), ("Unnamed app".to_string(), vec![5])];
        assert_eq!(names, want, "one row per app, none of ours or paused, never a stream's name");
    }

    /// Minecraft as PipeWire saw it: two OpenAL streams that say only
    /// "Playback Stream" and "java", from a process found by its client.
    fn java(index: u32, client: u32) -> String {
        format!(
            r#"{{"index":{index},"client":"{client}","mute":false,"volume":{{"front-left":{{"value_percent":"100%"}}}},
            "properties":{{"node.name":"java","media.name":"Playback Stream","media.role":"game","client.id":"84"}}}}"#
        )
    }
    const CLIENTS: &str = r#"[{"index":172,"properties":{"pipewire.sec.pid":"2229","application.process.binary":"java"}},
        {"index":254,"properties":{"application.process.id":"2229"}},
        {"index":9,"properties":{}}]"#;

    fn window(id: u64, app_id: &str, title: &str, pid: u32) -> WindowName {
        WindowName {
            id,
            app_id: app_id.into(),
            title: title.into(),
            pid: Some(pid),
            shown: None,
            room: None,
        }
    }

    #[test]
    fn a_game_is_named_by_its_window() {
        let json = format!("[{},{}]", java(173, 172), java(255, 254));
        // Through the X11 bridge: the window has the bridge's pid.
        let minecraft = window(4, "com.mojang.minecraft", "Minecraft* 26.3 - Multiplayer", 1362);
        let windows = [window(1, "kitty", "~", 900), minecraft];
        let cmdline = |pid: u32| match pid {
            2229 => {
                Some("/usr/bin/java -cp x net.minecraft.client.main.main --version 26.3".into())
            }
            1362 => Some("xwayland-satellite :0 -listenfd 56".into()),
            900 => Some("kitty".into()),
            _ => None,
        };
        let found = streams(&json, &|| CLIENTS.to_string(), &windows, &cmdline);
        let named: Vec<_> = found.iter().map(|s| (s.name.as_str(), s.app_id.as_deref())).collect();
        assert_eq!(named, [("Minecraft 26.3", Some("com.mojang.minecraft"))]);
        assert_eq!(found[0].ids, [173, 255], "both its streams, one row");

        // No window to be found: its program's name, never "Playback Stream".
        let found = streams(&json, &|| CLIENTS.to_string(), &[], &cmdline);
        assert_eq!((found[0].name.as_str(), found[0].app_id.as_deref()), ("Java", None));
        let lost = streams(&json, &String::new, &windows, &|_| None);
        assert_eq!(lost[0].name, "Java", "no clients answered");
    }

    #[test]
    fn a_wayland_window_is_found_by_its_pid() {
        let json = format!("[{}]", java(173, 172));
        // Its own window, though another X11 window's app id is in its line.
        let windows = [
            window(1, "org.other.java", "Other", 1362),
            window(2, "net.game", "Game - Level 2", 2229),
        ];
        let cmdline = |pid: u32| (pid == 1362).then(|| "xwayland-satellite".to_string());
        let found = streams(&json, &|| CLIENTS.to_string(), &windows, &cmdline);
        assert_eq!(
            (found[0].name.as_str(), found[0].app_id.as_deref()),
            ("Game", Some("net.game"))
        );
        // A window that is not through the bridge is never guessed at.
        let windows = [window(1, "com.mojang.minecraft", "Minecraft", 77)];
        let cmdline = |_| Some("java net.minecraft".to_string());
        let found = streams(&json, &|| CLIENTS.to_string(), &windows, &cmdline);
        assert_eq!(found[0].name, "Java");
    }

    #[test]
    fn an_apps_own_name_comes_first_and_says_something() {
        let stream = |props: &str| {
            let json = format!(
                r#"[{{"index":1,"client":"172","mute":false,"volume":{{"front-left":{{"value_percent":"50%"}}}},"properties":{{{props}}}}}]"#
            );
            let windows = [window(2, "org.app", "The App - page", 2229)];
            streams(&json, &|| CLIENTS.to_string(), &windows, &|_| None)[0].name.clone()
        };
        assert_eq!(stream(r#""application.name":"Firefox","node.name":"firefox""#), "Firefox");
        assert_eq!(stream(r#""application.name":"java","node.name":"java""#), "The App");
        assert_eq!(stream(r#""application.name":"Playback Stream""#), "The App");
        assert_eq!(stream(r#""media.name":"Lo-fi radio""#), "The App", "the window first");
        let alone = |props: &str| {
            let json = format!(
                r#"[{{"index":1,"mute":false,"volume":{{"front-left":{{"value_percent":"50%"}}}},"properties":{{{props}}}}}]"#
            );
            streams(&json, &String::new, &[], &|_| None)[0].name.clone()
        };
        assert_eq!(alone(r#""media.name":"Lo-fi radio""#), "Lo-fi radio");
        for said in [
            "Playback Stream",
            "audio stream",
            "ALSA Playback",
            "Simple DirectMedia Layer",
            "AudioStream",
            "playback",
        ] {
            assert_eq!(alone(&format!(r#""media.name":"{said}""#)), "Unnamed app", "{said}");
        }
        assert_eq!(alone(r#""node.name":"mpv","media.name":"Playback Stream""#), "Mpv");
        assert_eq!(alone(r#""application.process.binary":"VLC""#), "VLC", "its own capitals");
    }

    #[test]
    fn a_boosted_mic_is_put_back_only_when_it_is_not_there() {
        let mut mics = Mics::new();
        let kept = |boost, level| Mic { boost, level, ..Mic::default() };
        mics.insert("usb-mic".into(), kept(true, 1.6));
        mics.insert("plain".into(), kept(false, 0.5));
        assert_eq!(mic_again(&mics, "usb-mic", 1.0), Some(1.6), "back at 100%: put back");
        assert_eq!(mic_again(&mics, "usb-mic", 1.6), None, "already there: not fought");
        mics.insert("full".into(), kept(true, 2.0));
        assert_eq!(mic_again(&mics, "full", 1.99), None, "2.0 read back as 1.99");
        assert_eq!(mic_again(&mics, "plain", 1.0), None, "not boosted: left alone");
        assert_eq!(mic_again(&mics, "new", 1.0), None);
        assert_eq!(parse_mics(&write_mics(&mics)), mics, "kept as it was");
    }

    #[test]
    fn each_mic_keeps_its_studio_tier_and_old_files_keep_their_boost() {
        // As Jelly wrote it before the studio mic.
        let old = parse_mics(r#"{"usb-mic":[true,1.6],"plain":[false,0.5]}"#);
        assert_eq!(old["usb-mic"], Mic { boost: true, level: 1.6, ..Mic::default() });
        assert_eq!(old["plain"].tier, Tier::Clear, "a mic not seen yet starts on Clear voice");
        let mut mics = old.clone();
        mics.insert("headset".into(), Mic { tier: Tier::Studio, echo: true, ..Mic::default() });
        mics.get_mut("plain").unwrap().tier = Tier::Off;
        let again = parse_mics(&write_mics(&mics));
        assert_eq!(again, mics, "round trip");
        assert_eq!(again["headset"].tier, Tier::Studio);
        assert!(again["headset"].echo);
        assert_eq!(again["plain"].tier, Tier::Off);
        assert_eq!(again["usb-mic"].level, 1.6, "the boost stays");
        assert!(parse_mics("broken").is_empty());
    }

    #[test]
    fn says_how_long_the_battery_lasts() {
        assert_eq!(
            time_left(3_000_000.0, 5_000_000.0, 900_000.0, false).as_deref(),
            Some("3 h 20 min left")
        );
        assert_eq!(
            time_left(4_000_000.0, 5_000_000.0, 1_500_000.0, true).as_deref(),
            Some("full in 40 min")
        );
        assert_eq!(time_left(3_000_000.0, 5_000_000.0, 0.0, false), None, "not draining");
        assert_eq!(time_left(3_000_000.0, 5_000_000.0, 1.0, false), None, "nonsense rate");
    }
}
