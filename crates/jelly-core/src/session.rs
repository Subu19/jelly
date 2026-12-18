//! What Jelly keeps of the open apps across a restart of itself: how to
//! start each again, and where its windows go when they open. Best effort:
//! what an app had not saved is the app's to keep, which is why each is
//! asked to close first.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ipc::{Event, Panel};

/// A file of this, in the runtime folder, lives for one log in.
pub const FILE: &str = "jelly-session.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// What to start again, in the order the apps were started.
    pub launch: Vec<Launch>,
    /// Where their windows go, in the order they opened.
    pub places: Vec<Place>,
    /// Apps that cannot be started again, by name, to tell the user.
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launch {
    /// The app its first window was of.
    pub app_id: String,
    pub command: Vec<String>,
    /// Where it ran, so a terminal opens in the same folder.
    pub cwd: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub app_id: String,
    /// The monitor's name, and the workspace there; 0 for anywhere.
    pub output: String,
    pub workspace: u8,
    /// Where it floated on screen: x, y, width, height. `None`: it tiled.
    pub float: Option<[i32; 4]>,
}

/// The command line of a process, as `/proc/PID/cmdline` has it. `None` if
/// starting it again would not bring the app back: a process without one,
/// or the one that runs every X11 app.
pub fn command(cmdline: &[u8]) -> Option<Vec<String>> {
    let words: Vec<String> = cmdline
        .split(|byte| *byte == 0)
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    let words = match words.iter().rposition(|word| !word.is_empty()) {
        Some(last) => words[..=last].to_vec(),
        None => return None,
    };
    let program = words[0].rsplit('/').next().unwrap_or_default();
    (!program.is_empty() && program != "xwayland-satellite").then_some(words)
}

/// The place for a window that just opened: the first one kept for its app,
/// as apps open their windows in the order they were started.
pub fn take(places: &mut Vec<Place>, app_id: &str) -> Option<Place> {
    let at = places.iter().position(|place| place.app_id == app_id && !app_id.is_empty())?;
    Some(places.remove(at))
}

/// Whether a command line is one of the config's `startup` commands, which
/// start anyway. A program is the same whatever folder it is named by.
pub fn started_by(command: &[String], startup: &[String]) -> bool {
    let name = |word: &str| word.rsplit('/').next().unwrap_or_default().to_string();
    let words = |line: &[String]| -> Vec<String> {
        line.iter().enumerate().map(|(at, w)| if at == 0 { name(w) } else { w.clone() }).collect()
    };
    let ours = words(command);
    startup.iter().any(|line| {
        let line: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        !line.is_empty() && words(&line) == ours
    })
}

/// The shell's own windows are opened by asking the shell, not by a command.
pub fn shell_event(app_id: &str) -> Option<Event> {
    match app_id {
        "jelly-files" => Some(Event::Files),
        "jelly-settings" => Some(Event::Open(Panel::Settings)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(app_id: &str, workspace: u8) -> Place {
        Place { app_id: app_id.into(), output: "eDP-1".into(), workspace, float: None }
    }

    #[test]
    fn the_file_reads_back_and_keeps_its_shape() {
        let saved = Saved {
            launch: vec![Launch {
                app_id: "foot".into(),
                command: vec!["foot".into()],
                cwd: Some("/home/a".into()),
            }],
            places: vec![Place { float: Some([10, 20, 640, 360]), ..place("foot", 2) }],
            missing: vec!["steam".into()],
        };
        let text = serde_json::to_string(&saved).unwrap();
        let shape = r#"{"launch":[{"app_id":"foot","command":["foot"],"cwd":"/home/a"}],"places":[{"app_id":"foot","output":"eDP-1","workspace":2,"float":[10,20,640,360]}],"missing":["steam"]}"#;
        assert_eq!(text, shape, "an older Jelly writes what a newer one reads");
        assert_eq!(serde_json::from_str::<Saved>(&text).unwrap(), saved);
        // What a Jelly without some of it wrote still reads.
        let older: Saved = serde_json::from_str(r#"{"places":[{"app_id":"foot"}]}"#).unwrap();
        assert_eq!(older.places[0].workspace, 0);
        assert!(older.launch.is_empty());
    }

    #[test]
    fn command_lines_come_from_proc() {
        let words = |list: &[&str]| Some(list.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(command(b"foot\0--server\0"), words(&["foot", "--server"]));
        assert_eq!(
            command(b"/usr/bin/firefox\0\0-P\0x\0"),
            words(&["/usr/bin/firefox", "", "-P", "x"])
        );
        assert_eq!(command(b""), None, "a kernel thread, or gone");
        assert_eq!(command(b"\0\0"), None);
        assert_eq!(command(b"/usr/bin/xwayland-satellite\0:1\0"), None, "it runs every X11 app");
    }

    #[test]
    fn windows_go_back_in_the_order_they_opened() {
        let mut places = vec![place("foot", 1), place("firefox", 2), place("foot", 3)];
        assert_eq!(take(&mut places, "foot").unwrap().workspace, 1);
        assert_eq!(take(&mut places, "foot").unwrap().workspace, 3);
        assert_eq!(take(&mut places, "foot"), None, "a third one goes where new ones go");
        assert_eq!(take(&mut places, ""), None, "nameless windows match nothing");
        assert_eq!(take(&mut places, "firefox").unwrap().workspace, 2);
        assert!(places.is_empty());
    }

    #[test]
    fn what_the_config_starts_is_not_started_twice() {
        let line = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        let startup = ["foot --server".to_string(), "/usr/bin/nm-applet".into()];
        assert!(started_by(&line("foot --server"), &startup));
        assert!(started_by(&line("/usr/bin/foot --server"), &startup));
        assert!(started_by(&line("nm-applet"), &startup));
        assert!(!started_by(&line("foot"), &startup), "another foot of the user's");
        assert!(!started_by(&line("firefox"), &startup));
        assert!(!started_by(&line("foot --server"), &[]));
    }

    #[test]
    fn the_shell_opens_its_own_windows() {
        assert_eq!(shell_event("jelly-files"), Some(Event::Files));
        assert_eq!(shell_event("jelly-settings"), Some(Event::Open(Panel::Settings)));
        assert_eq!(shell_event("foot"), None);
    }
}
