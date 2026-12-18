//! Sound through PipeWire and power profiles, by their own command line
//! tools: `wpctl` and `powerprofilesctl`.

use std::process::Command;

use crate::link::{News, Teller};

#[derive(Clone, Debug, PartialEq)]
pub struct Sink {
    pub id: u32,
    pub name: String,
    pub default: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub loaded: bool,
    pub sinks: Vec<Sink>,
    /// 0 to 1, and muted.
    pub volume: Option<(f32, bool)>,
    pub mic_muted: Option<bool>,
    /// By name, and the one in use.
    pub profiles: Vec<(String, bool)>,
}

/// The outputs in `wpctl status`.
pub fn sinks(status: &str) -> Vec<Sink> {
    let audio = status.split("\nVideo").next().unwrap_or_default();
    let mut lines = audio.lines().skip_while(|line| !line.contains("Sinks:")).skip(1);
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
        found.push(Sink { id, name, default });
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
    std::thread::spawn(move || {
        let status = output("wpctl", &["status"]).unwrap_or_default();
        let system = System {
            loaded: true,
            sinks: sinks(&status),
            volume: output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
                .and_then(|t| volume(&t)),
            mic_muted: output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
                .and_then(|t| volume(&t))
                .map(|(_, muted)| muted),
            profiles: output("powerprofilesctl", &["list"])
                .map(|t| profiles(&t))
                .unwrap_or_default(),
        };
        let _ = tell.unbounded_send(News::System(system));
    });
}

/// Runs a command that changes something, then reads it all again.
pub fn change(command: String, tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = Command::new("sh").arg("-c").arg(&command).status() {
            log::warn!("could not run {command}: {error}");
        }
        refresh(tell);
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
            Sink { id: 67, name: "Built-in Audio Analog Stereo".into(), default: true }
        );
        assert!(sinks("").is_empty());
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
}
