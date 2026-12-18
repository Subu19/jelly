//! What Settings asks the system besides the panels' own: the apps that
//! open each kind of file, and the time zone. Read by `xdg-mime` and
//! `timedatectl`, always off the UI thread.

use std::{collections::HashMap, process::Command};

/// Kinds of file with a default app: the name shown, and the types it
/// covers. The first type is the one asked about.
pub const KINDS: &[(&str, &[&str])] = &[
    ("Web browser", &["x-scheme-handler/http", "x-scheme-handler/https", "text/html"]),
    ("Folders", &["inode/directory"]),
    ("Pictures", &["image/png", "image/jpeg", "image/webp", "image/gif"]),
    ("Videos", &["video/mp4", "video/x-matroska", "video/webm"]),
    ("PDF documents", &["application/pdf"]),
    ("Text", &["text/plain"]),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    /// The desktop file that opens each kind, by its first type.
    pub defaults: HashMap<String, String>,
    pub zone: String,
    /// Every time zone, read once.
    pub zones: Vec<String>,
    /// The time comes from the network; `None` when nobody says.
    pub ntp: Option<bool>,
}

/// What a program prints, or why it failed, in a few words.
pub fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it failed");
    Err(format!("{program}: {}", last.trim()))
}

/// `timedatectl show`: `Timezone=Asia/Kathmandu` and `NTP=yes`.
pub fn time(show: &str) -> (String, Option<bool>) {
    let value = |key: &str| show.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    (value("Timezone").unwrap_or_default().to_string(), value("NTP").map(|v| v == "yes"))
}

/// Reads it all again; the list of zones only if not read yet.
pub fn read(zones: bool) -> Known {
    let defaults = KINDS.iter().filter_map(|(_, types)| {
        let id = run("xdg-mime", &["query", "default", types[0]]).ok()?;
        Some((types[0].to_string(), id.trim().to_string())).filter(|(_, id)| !id.is_empty())
    });
    let (zone, ntp) = time(&run("timedatectl", &["show"]).unwrap_or_default());
    let zones = match zones {
        true => run("timedatectl", &["list-timezones"]).unwrap_or_default(),
        false => String::new(),
    };
    Known {
        defaults: defaults.collect(),
        zone,
        zones: zones.lines().map(String::from).collect(),
        ntp,
    }
}

/// Zones with the words typed, those that end in them first: "london"
/// finds Europe/London before anything else.
pub fn find_zones<'a>(zones: &'a [String], typed: &str) -> Vec<&'a String> {
    let typed = typed.to_lowercase().replace(' ', "_");
    let mut found: Vec<&String> =
        zones.iter().filter(|z| z.to_lowercase().contains(&typed)).collect();
    found.sort_by_key(|z| !z.to_lowercase().ends_with(&typed));
    found.truncate(8);
    found
}

/// The bar shows 12-hour time while this file is there.
pub fn twelve_hours() -> bool {
    crate::state_path("clock12").is_some_and(|path| path.exists())
}

pub fn set_twelve_hours(on: bool) -> Result<(), String> {
    let Some(path) = crate::state_path("clock12") else { return Err("no place to keep it".into()) };
    let done = match on {
        true => path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, "")),
        false => std::fs::remove_file(&path).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        }),
    };
    done.map_err(|e| format!("not kept: {e}"))
}

/// The bar's clock.
pub fn clock(now: chrono::DateTime<chrono::Local>, twelve: bool) -> String {
    now.format(if twelve { "%-I:%M" } else { "%H:%M" }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_time_and_finds_zones() {
        let show = "Timezone=Asia/Kathmandu\nLocalRTC=no\nCanNTP=yes\nNTP=yes\n";
        assert_eq!(time(show), ("Asia/Kathmandu".into(), Some(true)));
        assert_eq!(time(""), (String::new(), None));
        let zones: Vec<String> =
            ["America/New_York", "Europe/London", "Europe/Londonderry_x"].map(String::from).into();
        assert_eq!(find_zones(&zones, "london"), ["Europe/London", "Europe/Londonderry_x"]);
        assert_eq!(find_zones(&zones, "new york"), ["America/New_York"]);
        use chrono::TimeZone;
        let late = chrono::Local.with_ymd_and_hms(2026, 1, 2, 21, 5, 0).unwrap();
        assert_eq!((clock(late, false), clock(late, true)), ("21:05".into(), "9:05".into()));
    }
}
