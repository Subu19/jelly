//! What the panel lists, and how typed text finds it.

use std::{path::PathBuf, sync::Arc, time::SystemTime};

use jelly_core::ipc::{Panel, WindowName};

use crate::{apps::AppEntry, copies::Copy, sum, system::System, theme::icons};

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Focus(u64),
    Launch(AppEntry),
    Run(String),
    Copy(Copy),
    Lock,
    LogOut,
    /// Opens the settings sheet.
    Settings,
    /// Opens the files sheet.
    Files,
    /// Runs a command that changes the system; the panel stays open.
    Change(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Icon(&'static [u8]),
    File(PathBuf),
    Text(String),
    /// A copied picture, shown small.
    Image(Arc<gpui::Image>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub picture: Picture,
    pub title: String,
    pub about: String,
    pub does: Do,
}

/// Everything there is to find.
pub struct Sources<'a> {
    pub apps: &'a [AppEntry],
    /// How often an app was started.
    pub used: &'a dyn Fn(&str) -> u32,
    pub windows: &'a [WindowName],
    pub copies: &'a [(Copy, SystemTime)],
    pub system: &'a System,
    /// To say how long ago something was copied.
    pub now: SystemTime,
}

const MOST: usize = 60;

/// How well `text` matches, or `None`. Both are in lower case.
fn score(query: &str, text: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    if text.starts_with(query) {
        return Some(400);
    }
    let words = || text.split(|c: char| !c.is_alphanumeric());
    if words().any(|word| word.starts_with(query)) {
        return Some(300);
    }
    let initials: String = words().filter_map(|word| word.chars().next()).collect();
    if query.len() > 1 && initials.starts_with(query) {
        return Some(250);
    }
    if text.contains(query) {
        return Some(200);
    }
    // All letters in order: `fx` finds `firefox`.
    let mut letters = text.chars();
    let spread = query.chars().all(|c| letters.any(|l| l == c));
    (spread && query.chars().count() > 1).then_some(100)
}

fn power(system: &System) -> Vec<Item> {
    let item = |icon, title: &str, about: &str, does| Item {
        picture: Picture::Icon(icon),
        title: title.into(),
        about: about.into(),
        does,
    };
    let run = |command: &str| Do::Run(command.into());
    let profiles = system.profiles.iter().map(|(name, active)| {
        let title = match name.as_str() {
            "power-saver" => "Power saver".to_string(),
            name => name[..1].to_uppercase() + &name[1..],
        };
        let about = if *active { "in use" } else { "" };
        let glyph = if *active { icons::CHARGE } else { icons::SUN };
        item(glyph, &title, about, Do::Change(format!("powerprofilesctl set {name}")))
    });
    profiles
        .chain([
            item(icons::FOLDER, "Files", "your folders and files", Do::Files),
            item(icons::SETTINGS, "Settings", "look, Wi-Fi, sound, display", Do::Settings),
            item(icons::LOCK, "Lock", "", Do::Lock),
            item(icons::SLEEP, "Sleep", "suspend", run("systemctl suspend")),
            item(icons::LEAVE, "Log out", "quit Jelly", Do::LogOut),
            item(icons::RESTART, "Restart", "reboot", run("systemctl reboot")),
            item(icons::POWER, "Shut down", "power off", run("systemctl poweroff")),
        ])
        .collect()
}

/// Sorts by how well things match, best first. Equals stay in order.
fn best(query: &str, items: impl Iterator<Item = (Item, String, u32)>) -> Vec<Item> {
    let mut found: Vec<(u32, Item)> = items
        .filter_map(|(item, more, plus)| {
            let by_title = score(query, &item.title.to_lowercase());
            let by_more = score(query, &more.to_lowercase()).map(|score| score / 4);
            Some((by_title.max(by_more)? + plus.min(90), item))
        })
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().take(MOST).map(|(_, item)| item).collect()
}

/// One line of it, for the list.
/// How long ago, the way a person says it.
pub fn ago(now: SystemTime, at: SystemTime) -> String {
    let seconds = now.duration_since(at).map_or(0, |d| d.as_secs());
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

fn line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(40).collect();
    words.join(" ").chars().take(160).collect()
}

pub fn items(panel: Panel, typed: &str, from: &Sources) -> Vec<Item> {
    let typed = typed.trim();
    let (panel, typed) = match (panel, typed.strip_prefix(':')) {
        (Panel::Launcher, Some(rest)) => (Panel::Emoji, rest.trim()),
        _ => (panel, typed),
    };
    let query = typed.to_lowercase();
    match panel {
        Panel::Launcher => launcher(typed, &query, from),
        Panel::Clipboard => {
            let copies = from.copies.iter().map(|(copy, at)| {
                let when = ago(from.now, *at);
                let does = Do::Copy(copy.clone());
                match copy {
                    Copy::Text(text) => {
                        let count = text.lines().count();
                        let about =
                            if count > 1 { format!("{count} lines · {when}") } else { when };
                        let picture = Picture::Icon(icons::COPY);
                        (Item { picture, title: line(text), about, does }, text.clone(), 0)
                    }
                    Copy::Image { picture, .. } => {
                        let about = match copy.size() {
                            Some((w, h)) => format!("{w}×{h} · {when}"),
                            None => when,
                        };
                        let picture = Picture::Image(picture.clone());
                        let item = Item { picture, title: "Picture".into(), about, does };
                        (item, "picture image screenshot".into(), 0)
                    }
                }
            });
            best(&query, copies)
        }
        Panel::Emoji => {
            let all = emojis::iter().map(|emoji| {
                let codes: Vec<&str> = emoji.shortcodes().collect();
                let item = Item {
                    picture: Picture::Text(emoji.as_str().into()),
                    title: emoji.name().into(),
                    about: String::new(),
                    does: Do::Copy(Copy::Text(emoji.as_str().into())),
                };
                (item, codes.join(" "), 0)
            });
            best(&query, all)
        }
        // Switches and sliders: see pages.rs.
        _ => Vec::new(),
    }
}

fn launcher(typed: &str, query: &str, from: &Sources) -> Vec<Item> {
    let run = |command: &str| Item {
        picture: Picture::Icon(icons::RUN),
        title: command.into(),
        about: "run".into(),
        does: Do::Run(command.into()),
    };
    if let Some(command) = typed.strip_prefix('>') {
        let command = command.trim();
        return if command.is_empty() { Vec::new() } else { vec![run(command)] };
    }
    let app = |app: &AppEntry| {
        let item = Item {
            picture: app.icon.clone().map_or(Picture::Icon(icons::WINDOW), Picture::File),
            title: app.name.clone(),
            about: app.about.clone(),
            does: Do::Launch(app.clone()),
        };
        (item, app.keywords.clone(), (from.used)(&app.id).min(80))
    };
    let window = |window: &WindowName| {
        let name = if window.title.is_empty() { &window.app_id } else { &window.title };
        let item = Item {
            picture: Picture::Icon(icons::WINDOW),
            title: line(name),
            about: "open now".into(),
            does: Do::Focus(window.id),
        };
        (item, window.app_id.clone(), 85)
    };
    // Without any text only apps make sense, the ones in use first.
    let some = !query.is_empty();
    let windows = from.windows.iter().filter(|_| some).map(window);
    let power = power(from.system).into_iter().filter(|_| some).map(|item| {
        let about = item.about.clone();
        (item, about, 0)
    });
    let mut items = best(query, windows.chain(from.apps.iter().map(app)).chain(power));
    if let Some(result) = sum::solve(typed) {
        let item = Item {
            picture: Picture::Icon(icons::SUM),
            title: result.clone(),
            about: "copy".into(),
            does: Do::Copy(Copy::Text(result)),
        };
        items.insert(0, item);
    }
    if some && items.is_empty() {
        items.push(run(typed));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, keywords: &str) -> AppEntry {
        AppEntry {
            id: name.to_lowercase(),
            name: name.into(),
            about: String::new(),
            keywords: keywords.into(),
            command: name.to_lowercase(),
            terminal: false,
            icon: None,
        }
    }

    fn titles(panel: Panel, typed: &str) -> Vec<String> {
        let apps = [
            app("Firefox", "web browser internet"),
            app("Files", "folder manager"),
            app("Visual Studio Code", "editor"),
            app("Profiler", ""),
        ];
        let windows = [WindowName { id: 7, app_id: "kitty".into(), title: "notes".into() }];
        let now = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(10_000);
        let ago = |s| now - std::time::Duration::from_secs(s);
        let png =
            std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, PNG.to_vec()));
        let copies = [
            (Copy::Text("one\ntwo".into()), ago(30)),
            (Copy::Text("three".into()), ago(600)),
            (Copy::Image { picture: png, kind: "image/png".into() }, ago(7200)),
        ];
        let used = |id: &str| if id == "files" { 5 } else { 0 };
        let from = Sources {
            apps: &apps,
            used: &used,
            windows: &windows,
            copies: &copies,
            system: &System::default(),
            now,
        };
        items(panel, typed, &from).into_iter().map(|item| item.title).collect()
    }

    /// A PNG header of 1920 by 1080, enough to read its size.
    const PNG: [u8; 24] = [
        0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 7, 128,
        0, 0, 4, 56,
    ];

    #[test]
    fn copied_pictures_are_listed_and_found_with_their_size_and_age() {
        assert_eq!(titles(Panel::Clipboard, ""), ["one two", "three", "Picture"]);
        assert_eq!(titles(Panel::Clipboard, "picture"), ["Picture"]);
        assert_eq!(titles(Panel::Clipboard, "screenshot"), ["Picture"]);
    }

    #[test]
    fn ages_read_like_a_person_says_them() {
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100_000);
        let ago = |s| ago(at, at - std::time::Duration::from_secs(s));
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(150), "2 min ago");
        assert_eq!(ago(7300), "2 h ago");
        assert_eq!(ago(90_000), "yesterday");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }

    #[test]
    fn the_best_match_comes_first() {
        assert_eq!(titles(Panel::Launcher, "")[0], "Files", "used most");
        assert_eq!(
            titles(Panel::Launcher, "fi"),
            ["Files", "Firefox", "Files", "Profiler", "Settings"]
        );
        assert_eq!(titles(Panel::Launcher, "vsc")[0], "Visual Studio Code");
        assert_eq!(
            titles(Panel::Launcher, "settings")[0],
            "Settings",
            "the sheet, for the mouse too"
        );
        assert_eq!(titles(Panel::Launcher, "Browser"), ["Firefox"]);
        assert_eq!(titles(Panel::Launcher, "fx"), ["Firefox"]);
        assert_eq!(titles(Panel::Launcher, "notes"), ["notes"], "open windows too");
        assert_eq!(titles(Panel::Launcher, "shut"), ["Shut down"]);
    }

    #[test]
    fn other_things_to_type() {
        assert_eq!(titles(Panel::Launcher, "6*7")[0], "42");
        assert_eq!(titles(Panel::Launcher, "> ls -l"), ["ls -l"]);
        assert_eq!(titles(Panel::Launcher, "qqqq"), ["qqqq"], "offers to run it");
        assert_eq!(titles(Panel::Launcher, ">"), [""; 0]);
        assert!(titles(Panel::Launcher, ":rocket").contains(&"rocket".into()));
        assert_eq!(titles(Panel::Clipboard, "two"), ["one two"]);
        assert!(
            titles(Panel::Launcher, "shut").contains(&"Shut down".into()),
            "the launcher still leaves"
        );
    }
}
