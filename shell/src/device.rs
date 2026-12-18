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
            let time = now.format("%H:%M").to_string();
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
            // Short enough to be right soon after the laptop slept.
            let rest = 60 - u64::from(now.second().min(59));
            std::thread::sleep(Duration::from_secs(rest.min(10)));
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
