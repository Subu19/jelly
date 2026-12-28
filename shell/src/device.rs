//! Clock, battery, sound and light.

use std::{process::Command, time::Duration};

use chrono::{Local, Timelike};
use jelly_core::desktop::Adjust;

use crate::link::{News, Teller};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    /// 0 to 1.
    pub level: f32,
    pub charging: bool,
}

/// Something that shows in the pill for a moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Flash {
    pub icon: &'static [u8],
    pub level: Option<f32>,
    pub text: String,
}

fn battery() -> Option<Battery> {
    let folder = std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().find(|entry| {
        let kind = std::fs::read_to_string(entry.path().join("type"));
        // Mice and headsets have one as well.
        let scope = std::fs::read_to_string(entry.path().join("scope"));
        kind.is_ok_and(|kind| kind.trim() == "Battery")
            && !scope.is_ok_and(|scope| scope.trim() == "Device")
    })?;
    let read = |name| std::fs::read_to_string(folder.path().join(name)).ok();
    let percent: f32 = read("capacity")?.trim().parse().ok()?;
    let charging = read("status").is_some_and(|status| status.trim() != "Discharging");
    Some(Battery { level: percent / 100.0, charging })
}

/// Tells the time and the battery whenever they change.
pub fn watch(tell: Teller) {
    std::thread::spawn(move || {
        let (mut clock, mut power) = (String::new(), None);
        loop {
            let now = Local::now();
            let time = crate::known::clock(now, crate::known::twelve_hours());
            if time != clock {
                clock = time;
                if tell.unbounded_send(News::Clock(clock.clone())).is_err() {
                    return;
                }
            }
            let battery = battery();
            if battery != power {
                power = battery;
                let _ = battery.map(|battery| tell.unbounded_send(News::Battery(battery)));
            }
            // cost: no event for the minute turning, nor for the battery
            // here; wakes at the next minute, or in 10 s, short enough to be
            // right soon after the laptop slept. Parks while nothing is seen.
            let rest = 60 - u64::from(now.second().min(59));
            // cost: said above: the next minute, at most 10 s.
            std::thread::sleep(Duration::from_secs(rest.min(10)));
            crate::theme::wait_seen();
        }
    });
}

/// Watches who records from a microphone, for the dot in the pill. Asks
/// again only when the sound server says a recording came or went.
pub fn watch_microphone(tell: Teller) {
    std::thread::spawn(move || {
        let ask = || {
            let json = output("pactl -f json list source-outputs").unwrap_or_default();
            let own = listening(&json);
            let apps = if own == "[]" { Vec::new() } else { crate::system::named(&own) };
            apps.into_iter().map(|app| app.name).collect::<Vec<_>>()
        };
        let heard = std::cell::RefCell::new(Vec::new());
        // The island's Mute says whether it is off already.
        let tells = |now: Vec<String>| {
            if !now.is_empty() {
                crate::system::refresh(tell.clone());
            }
            heard.replace(now.clone());
            tell.unbounded_send(News::Listening(now)).is_ok()
        };
        let fresh = || tells(ask());
        sound_events(fresh, |line| {
            // A microphone that comes, or another one in use, gets its
            // boost back (`system::mic_again`).
            if line.contains("'new' on source") || line.contains("on server") {
                crate::system::refresh(tell.clone());
            }
            if !line.contains("source-output") {
                return true;
            }
            let now = ask();
            now == *heard.borrow() || tells(now)
        });
    });
}

/// Watches who looks through a camera, for the dot in the pill. The kernel
/// says when one is opened or closed; only then is it asked who has it.
pub fn watch_camera(tell: Teller) {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    std::thread::spawn(move || {
        // SAFETY: a plain syscall; what it returns is ours alone.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        // SAFETY: just opened, and owned by nothing else.
        let mut events = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        let fd = events.as_raw_fd();
        let watch = |path: &std::path::Path, what: u32| {
            use std::os::unix::ffi::OsStrExt;
            let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return };
            // SAFETY: a descriptor of our own and a C string. One that is
            // watched already, or that is gone, is no matter.
            unsafe { libc::inotify_add_watch(fd, path.as_ptr(), what) };
        };
        // Cameras come and go, and may be opened once udev says by whom.
        let comes = libc::IN_CREATE | libc::IN_ATTRIB;
        watch(std::path::Path::new("/dev"), comes);
        let (mut known, mut heard) = (Vec::new(), [0u8; 4096]);
        loop {
            for camera in std::fs::read_dir("/dev").into_iter().flatten().flatten() {
                if camera.file_name().to_string_lossy().starts_with("video") {
                    watch(&camera.path(), libc::IN_OPEN | libc::IN_CLOSE);
                }
            }
            let now = filming(std::path::Path::new("/proc"));
            if now != known {
                known = now.clone();
                if tell.unbounded_send(News::Filming(now)).is_err() {
                    return;
                }
            }
            if !std::io::Read::read(&mut events, &mut heard).is_ok_and(|read| read > 0) {
                return;
            }
            // cost: one wake after a camera was opened or closed: a look at
            // what cameras there are opens each for an instant.
            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

/// The programs that hold a camera open, by name.
fn filming(proc: &std::path::Path) -> Vec<String> {
    let holds = |process: &std::path::Path| {
        // Of other users' it is not told, nor asked.
        let files = std::fs::read_dir(process.join("fd")).into_iter().flatten().flatten();
        files.filter_map(|file| std::fs::read_link(file.path()).ok()).any(|file| {
            let name = file.to_string_lossy();
            name.strip_prefix("/dev/video")
                .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
        })
    };
    let all = std::fs::read_dir(proc).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut names: Vec<String> = all
        .filter(|process| holds(process))
        .filter_map(|process| {
            let program = std::fs::read_link(process.join("exe")).ok()?;
            Some(program.file_name()?.to_string_lossy().trim_end_matches(" (deleted)").to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Follows the sound server's events, line by line, for as long as `heard`
/// says to go on. When the server goes away (PipeWire restarts) it waits
/// and listens again, first calling `fresh` for what is true now, as it
/// does at the start; either returning false ends it.
pub fn sound_events(mut fresh: impl FnMut() -> bool, mut heard: impl FnMut(&str) -> bool) {
    use std::io::BufRead;
    let mut wait = Duration::from_secs(1);
    while fresh() {
        let started = std::time::Instant::now();
        let events =
            Command::new("pactl").arg("subscribe").stdout(std::process::Stdio::piped()).spawn();
        // No pactl at all: nothing will ever answer.
        if events.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return;
        }
        if let Ok(mut events) = events {
            let lines = events.stdout.take().map(std::io::BufReader::new);
            for line in lines.into_iter().flat_map(|lines| lines.lines()) {
                let Ok(line) = line else { break };
                if !heard(&line) {
                    let _ = events.kill();
                    let _ = events.wait();
                    return;
                }
            }
            let _ = events.kill();
            let _ = events.wait();
        }
        // A subscription that lasted was a server that restarted: try soon.
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(1);
        }
        // No event says the sound server is back.
        // cost: one try after 1 s, doubling to a minute, only while there is none.
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(60));
    }
}

/// The streams of `pactl` that record from a microphone: not our own beat
/// listener, nor anything that only listens to what plays.
fn listening(json: &str) -> String {
    let all = serde_json::from_str(json).unwrap_or_default();
    let serde_json::Value::Array(mut all) = all else { return "[]".into() };
    all.retain(|stream| {
        let props = &stream["properties"];
        props["application.name"] != "jelly" && props["stream.capture.sink"] != "true"
    });
    serde_json::Value::Array(all).to_string()
}

fn output(command: &str) -> Option<String> {
    let output = Command::new("sh").args(["-c", command]).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Reads `Volume: 0.45 [MUTED]`.
fn volume(text: &str) -> Option<(f32, bool)> {
    let level = text.split_whitespace().nth(1)?.parse().ok()?;
    Some((level, text.contains("MUTED")))
}

/// Reads `intel_backlight,backlight,1200,25%,4800`.
pub fn brightness(text: &str) -> Option<f32> {
    let percent: f32 = text.lines().next()?.split(',').nth(3)?.strip_suffix('%')?.parse().ok()?;
    Some(percent / 100.0)
}

/// Does it and reports how it is now. Blocks, so not for the main thread.
pub fn adjust(what: Adjust) -> Option<Flash> {
    use crate::theme::icons::{MIC, MIC_OFF, MUTED, SPEAKER, SUN};
    let done = output(what.command());
    let percent = |level: f32| format!("{:.0}", level * 100.0);
    Some(match what {
        Adjust::Louder | Adjust::Quieter | Adjust::Mute => {
            let (level, muted) = volume(&output("wpctl get-volume @DEFAULT_AUDIO_SINK@")?)?;
            let text = if muted { "muted".into() } else { percent(level) };
            let icon = if muted { MUTED } else { SPEAKER };
            Flash { icon, level: Some(if muted { 0.0 } else { level }), text }
        }
        Adjust::MicMute => {
            let (_, muted) = volume(&output("wpctl get-volume @DEFAULT_AUDIO_SOURCE@")?)?;
            let (icon, text) = if muted { (MIC_OFF, "off") } else { (MIC, "on") };
            Flash { icon, level: None, text: format!("microphone {text}") }
        }
        Adjust::Brighter | Adjust::Darker => {
            let level = brightness(&done.and_then(|_| output("brightnessctl -m"))?)?;
            Flash { icon: SUN, level: Some(level), text: percent(level) }
        }
        _ => return None,
    })
}

/// What to show when the charger goes in.
pub fn plugged(before: Option<Battery>, now: Battery) -> Option<Flash> {
    let was = before?;
    (now.charging && !was.charging).then(|| Flash {
        icon: crate::theme::icons::CHARGE,
        level: Some(now.level),
        text: format!("charging {:.0}%", now.level * 100.0),
    })
}

/// A network joined or a device connected since last time.
pub fn joined(before: &crate::radio::Radios, now: &crate::radio::Radios) -> Option<Flash> {
    use crate::theme::icons;
    if !before.loaded {
        return None;
    }
    let network = |r: &crate::radio::Radios| {
        r.wifi.as_ref()?.networks.iter().find(|n| n.active).map(|n| n.ssid.clone())
    };
    let wifi = network(now).filter(|ssid| network(before).as_ref() != Some(ssid));
    let wifi = wifi.map(|text| Flash { icon: icons::WIFI, level: None, text });
    let had = |name: &str| {
        let devices = before.bluetooth.iter().flat_map(|b| &b.devices);
        devices.into_iter().any(|d| d.connected && d.name == name)
    };
    let devices = now.bluetooth.iter().flat_map(|b| &b.devices);
    let device = devices.into_iter().find(|d| d.connected && !had(&d.name));
    let device = device.map(|d| Flash {
        icon: if d.audio { icons::HEADPHONES } else { icons::BLUETOOTH },
        level: None,
        text: match d.battery {
            Some(charge) => format!("{} · {charge}%", d.name),
            None => d.name.clone(),
        },
    });
    wifi.or(device)
}

/// The power profile changed since last time.
pub fn switched(before: &crate::system::System, now: &crate::system::System) -> Option<Flash> {
    let active =
        |s: &crate::system::System| s.profiles.iter().find(|(_, on)| *on).map(|(n, _)| n.clone());
    let name = active(now).filter(|name| before.loaded && active(before).as_ref() != Some(name))?;
    Some(Flash { icon: crate::theme::icons::CHARGE, level: None, text: name.replace('-', " ") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::{Bluetooth, Device, Network, Radios, Wifi};
    use crate::system::System;

    #[test]
    fn the_charger_going_in_flashes_once() {
        let off = Battery { level: 0.5, charging: false };
        let on = Battery { level: 0.5, charging: true };
        assert!(plugged(Some(off), on).is_some_and(|f| f.text == "charging 50%"));
        assert!(plugged(Some(on), on).is_none(), "only when it changes");
        assert!(plugged(Some(on), off).is_none());
        assert!(plugged(None, on).is_none(), "not when the shell starts");
    }

    #[test]
    fn tools_are_understood() {
        assert_eq!(volume("Volume: 0.45\n"), Some((0.45, false)));
        assert_eq!(volume("Volume: 1.00 [MUTED]\n"), Some((1.0, true)));
        assert_eq!(volume("error"), None);
        assert_eq!(brightness("intel_backlight,backlight,1200,25%,4800\n"), Some(0.25));
        assert_eq!(brightness(""), None);
    }

    fn radios(ssid: &str, device: Option<&str>) -> Radios {
        let network = Network { ssid: ssid.into(), active: true, ..Network::default() };
        let device =
            device.map(|name| Device { name: name.into(), connected: true, ..Device::default() });
        Radios {
            loaded: true,
            wifi: Some(Wifi { on: true, networks: vec![network], ..Wifi::default() }),
            bluetooth: Some(Bluetooth {
                on: true,
                devices: device.into_iter().collect(),
                ..Bluetooth::default()
            }),
            ..Radios::default()
        }
    }

    #[test]
    fn joining_a_network_or_a_device_flashes_its_name() {
        let home = radios("home", None);
        let cafe = radios("cafe", None);
        assert_eq!(joined(&home, &cafe).map(|f| f.text), Some("cafe".into()));
        let buds = radios("home", Some("Buds"));
        assert_eq!(joined(&home, &buds).map(|f| f.text), Some("Buds".into()));
        assert_eq!(joined(&home, &home), None);
        // What was there when it first looked is no news.
        assert_eq!(joined(&Radios::default(), &cafe), None);
    }

    #[test]
    fn who_holds_a_camera_open_is_named() {
        use std::os::unix::fs::symlink;
        let proc = std::env::temp_dir().join(format!("jelly-proc-{}", std::process::id()));
        for (pid, program, file) in [
            ("1", "/usr/bin/zoom", "/dev/video0"),
            ("2", "/usr/bin/mpv", "/home/a/dev/video.mp4"),
            ("3", "/usr/bin/zoom (deleted)", "/dev/video2"),
        ] {
            std::fs::create_dir_all(proc.join(pid).join("fd")).unwrap();
            symlink(program, proc.join(pid).join("exe")).unwrap();
            symlink(file, proc.join(pid).join("fd/3")).unwrap();
        }
        assert_eq!(filming(&proc), ["zoom"]);
        std::fs::remove_dir_all(&proc).unwrap();
    }

    #[test]
    fn a_new_power_profile_flashes() {
        let on = |name: &str| System {
            loaded: true,
            profiles: ["power-saver", "balanced"].map(|p| (p.to_string(), p == name)).to_vec(),
            ..System::default()
        };
        let text = switched(&on("balanced"), &on("power-saver")).map(|f| f.text);
        assert_eq!(text, Some("power saver".into()));
        assert_eq!(switched(&on("balanced"), &on("balanced")), None);
        assert_eq!(switched(&System::default(), &on("balanced")), None);
    }

    #[test]
    fn only_another_app_recording_counts_as_listening() {
        let ours = r#"{"properties":{"application.name":"jelly","stream.capture.sink":"true"}}"#;
        let call = r#"{"properties":{"application.name":"Firefox"}}"#;
        let cava = r#"{"properties":{"application.name":"cava","stream.capture.sink":"true"}}"#;
        assert_eq!(listening(&format!("[{ours}]")), "[]");
        assert_eq!(listening(&format!("[{cava}]")), "[]");
        assert_ne!(listening(&format!("[{ours},{call}]")), "[]");
        assert_eq!([listening("[]"), listening("garbage")], ["[]", "[]"]);
    }
}
