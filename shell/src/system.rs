//! Sound through PipeWire and power profiles, by their own command line
//! tools: `wpctl` and `powerprofilesctl`.

use std::process::Command;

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
    /// 0 to 1.
    pub level: f32,
    pub muted: bool,
}

/// `pactl -f json list sink-inputs`: the apps playing, by name, each once.
pub fn streams(json: &str) -> Vec<Stream> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str(json) else { return Vec::new() };
    let read = |v: &serde_json::Value| -> Option<Stream> {
        let props = &v["properties"];
        let says = |key: &str| props[key].as_str().filter(|said| !said.is_empty());
        // Loopbacks and virtual cables are not apps, nor is Jelly hearing
        // itself, nor a stream on pause.
        let ours = [says("application.name"), says("application.process.binary")]
            .into_iter()
            .flatten()
            .any(|name| name.starts_with("jelly"));
        if props["node.virtual"] == "true" || ours || v["corked"] == true {
            return None;
        }
        // "Playback Stream" is what many apps call every stream: the app's
        // own name first.
        let name = ["application.name", "application.process.binary", "media.name", "node.name"]
            .iter()
            .find_map(|key| says(key))?;
        let channels = v["volume"].as_object()?;
        let percent: Vec<f32> = channels
            .values()
            .filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').parse().ok())
            .collect();
        let level = percent.iter().copied().fold(0.0, f32::max) / 100.0;
        let muted = v["mute"].as_bool().unwrap_or(false);
        let ids = vec![v["index"].as_u64()? as u32];
        Some(Stream { ids, name: name.to_string(), level, muted })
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

/// The app that plays loudest by its own volume, unmuted, by its name.
// shortcut: by volume, not by what is heard; the mix cannot tell apps apart.
pub fn loudest(streams: &[Stream]) -> Option<String> {
    let playing = streams.iter().filter(|stream| !stream.muted && stream.level > 0.0);
    playing.max_by(|a, b| a.level.total_cmp(&b.level)).map(|stream| stream.name.clone())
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
pub fn keep(mic: &str, change: impl FnOnce(&mut Mic)) {
    let mut mics = read_mics();
    change(mics.entry(mic.to_string()).or_default());
    let Some(path) = mics_path() else { return };
    let _ = path.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(path, write_mics(&mics));
}

/// Keeps `mic` boosted or not, at `level`.
pub fn keep_mic(mic: &str, boost: bool, level: f32) {
    keep(mic, |kept| (kept.boost, kept.level) = (boost, level));
}

/// The level to put a boosted microphone back to, if it is not there: it
/// came back, or became the one in use, and PipeWire put it at 100%.
pub fn mic_again(mics: &Mics, mic: &str, now: f32) -> Option<f32> {
    let kept = mics.get(mic)?;
    (kept.boost && (kept.level - now).abs() > 0.01).then_some(kept.level)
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

/// The inputs in `wpctl status`.
pub fn sources(status: &str) -> Vec<Sink> {
    devices(status, "Sources:")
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
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Reads it all again, away from the screen, then tells the shell.
pub fn refresh(tell: Teller) {
    std::thread::spawn(move || read(tell, None));
}

fn read(tell: Teller, trouble: Option<String>) {
    {
        let status = output("wpctl", &["status"]).unwrap_or_default();
        let mut system = System {
            loaded: true,
            sinks: sinks(&status),
            sources: sources(&status),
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
            streams: output("pactl", &["-f", "json", "list", "sink-inputs"])
                .map(|t| streams(&t))
                .unwrap_or_default(),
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

/// Runs a command that changes something, then reads it all again.
pub fn change(command: String, tell: Teller) {
    std::thread::spawn(move || {
        // What failed is said where the change was asked for.
        let trouble = match crate::known::run("sh", &["-c", &command]) {
            Ok(_) => None,
            Err(error) => {
                log::warn!("could not run {command}: {error}");
                Some(error.trim_start_matches("sh: ").to_string())
            }
        };
        read(tell, trouble);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let inputs = sources(&STATUS.replace("0.26]", "0.26 MUTED]"));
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
        let found = streams(json);
        let firefox = Stream { ids: vec![1321], name: "Firefox".into(), level: 0.55, muted: true };
        assert_eq!(found, [firefox]);
        assert!(streams("not json").is_empty());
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
        let names: Vec<_> = streams(&json).into_iter().map(|s| (s.name, s.ids)).collect();
        let want = [("discord".to_string(), vec![1, 2]), ("Playback Stream".to_string(), vec![5])];
        assert_eq!(names, want, "one row per app, none of ours or paused");
    }

    #[test]
    fn a_boosted_mic_is_put_back_only_when_it_is_not_there() {
        let mut mics = Mics::new();
        let kept = |boost, level| Mic { boost, level, ..Mic::default() };
        mics.insert("usb-mic".into(), kept(true, 1.6));
        mics.insert("plain".into(), kept(false, 0.5));
        assert_eq!(mic_again(&mics, "usb-mic", 1.0), Some(1.6), "back at 100%: put back");
        assert_eq!(mic_again(&mics, "usb-mic", 1.6), None, "already there: not fought");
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
