//! Sound through PipeWire and power profiles, by their own command line
//! tools: `wpctl` and `powerprofilesctl`.

use std::process::Command;

use crate::link::{News, Teller};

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
    /// 0 to 1, and muted.
    pub mic: Option<(f32, bool)>,
    /// Apps playing sound now.
    pub streams: Vec<Stream>,
    /// The screen, 0 to 1.
    pub brightness: Option<f32>,
    /// "3 h 20 min left", "full in 40 min".
    pub battery_left: Option<String>,
}

/// An app playing sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub id: u32,
    pub name: String,
    /// 0 to 1.
    pub level: f32,
    pub muted: bool,
}

/// `pactl -f json list sink-inputs`.
pub fn streams(json: &str) -> Vec<Stream> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str(json) else { return Vec::new() };
    let read = |v: &serde_json::Value| -> Option<Stream> {
        let props = &v["properties"];
        // Loopbacks and virtual cables are not apps.
        if props["node.virtual"] == "true" {
            return None;
        }
        let name = ["application.name", "media.name", "node.name"]
            .iter()
            .find_map(|key| props[key].as_str().filter(|name| !name.is_empty()))?;
        let channels = v["volume"].as_object()?;
        let percent: Vec<f32> = channels
            .values()
            .filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').parse().ok())
            .collect();
        let level = percent.iter().copied().fold(0.0, f32::max) / 100.0;
        let muted = v["mute"].as_bool().unwrap_or(false);
        Some(Stream { id: v["index"].as_u64()? as u32, name: name.to_string(), level, muted })
    };
    all.iter().filter_map(read).collect()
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
        let system = System {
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
            streams: output("pactl", &["-f", "json", "list", "sink-inputs"])
                .map(|t| streams(&t))
                .unwrap_or_default(),
            brightness: output("brightnessctl", &["-m"])
                .and_then(|t| crate::device::brightness(&t)),
            battery_left: battery_left(),
        };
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
        assert_eq!(found, [Stream { id: 1321, name: "Firefox".into(), level: 0.55, muted: true }]);
        assert!(streams("not json").is_empty());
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
