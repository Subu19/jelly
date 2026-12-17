//! What the rest of the system knows about this session: services started by
//! D-Bus or systemd need to find the display.

use std::process::{Command, Stdio};

use crate::state::Jelly;

/// What services get to know.
const NAMES: [&str; 4] = ["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE"];
/// Part of `graphical-session.target`, which many services wait for.
const TARGET: &str = "jelly-session.target";
/// They ask for the password when a program needs more rights.
const AGENTS: [&str; 4] = [
    "/usr/lib/polkit-kde-authentication-agent-1",
    "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
    "/usr/lib/hyprpolkitagent/hyprpolkitagent",
    "/usr/lib/mate-polkit/polkit-mate-authentication-agent-1",
];

/// Tells the services, and starts what belongs to every session.
pub fn publish(jelly: &Jelly) {
    let known = NAMES.iter().filter(|name| **name != "DISPLAY" || jelly.x11_display.is_some());
    let names = known.copied().collect::<Vec<_>>().join(" ");
    jelly.spawn(&format!(
        "dbus-update-activation-environment --systemd {names}; \
         systemctl --user start {TARGET} 2>/dev/null"
    ));
    if let Some(agent) = AGENTS.iter().find(|path| std::path::Path::new(path).is_file()) {
        jelly.spawn(agent);
    }
}

/// What the services knew before, perhaps from another session that still
/// runs.
pub struct Before(Vec<(&'static str, Option<String>)>);

impl Before {
    pub fn remember() -> Before {
        let asked = Command::new("systemctl").args(["--user", "show-environment"]).output();
        let text = asked.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
        Before::read(&text.unwrap_or_default())
    }

    fn read(text: &str) -> Before {
        let value = |name: &str| {
            let mut lines = text.lines().filter_map(|line| line.split_once('='));
            lines.find(|(known, _)| *known == name).map(|(_, value)| value.to_string())
        };
        Before(NAMES.map(|name| (name, value(name))).to_vec())
    }

    /// Runs whether the session ended well or not.
    pub fn restore(self) {
        let run = |program: &str, args: Vec<String>| {
            let mut command = Command::new(program);
            let _ = command.args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
        };
        run("systemctl", ["--user", "stop", TARGET].map(String::from).to_vec());
        let (known, gone): (Vec<_>, Vec<_>) =
            self.0.into_iter().partition(|(_, value)| value.is_some());
        if !known.is_empty() {
            let pairs = known.into_iter().map(|(n, v)| format!("{n}={}", v.unwrap_or_default()));
            let args = std::iter::once("--systemd".to_string()).chain(pairs).collect();
            run("dbus-update-activation-environment", args);
        }
        if !gone.is_empty() {
            let names = gone.into_iter().map(|(name, _)| name.to_string());
            let args = ["--user", "unset-environment"].map(String::from);
            run("systemctl", args.into_iter().chain(names).collect());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_is_remembered() {
        let Before(list) = Before::read("HOME=/home/x\nDISPLAY=:0\nOTHER=a=b\n");
        assert_eq!(list[0], ("WAYLAND_DISPLAY", None));
        assert_eq!(list[1], ("DISPLAY", Some(":0".into())));
    }
}
