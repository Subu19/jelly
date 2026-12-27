//! What the panel lists, and how typed text finds it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use jelly_core::ipc::{Panel, WindowName};

use crate::{
    apps::{self, AppEntry},
    copies::Copy,
    sum,
    system::System,
    theme::icons,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Goes to a window. With its app, Shift+Enter starts another one instead.
    Focus(u64, Option<AppEntry>),
    Launch(AppEntry),
    Run(String),
    Copy(Copy),
    /// Starts the island's timer.
    Timer(std::time::Duration),
    Lock,
    LogOut,
    /// Opens the settings sheet.
    Settings,
    /// Opens the files sheet.
    Files,
    /// The devices near, with these to send or without.
    Nearby(Vec<PathBuf>),
    /// Runs a command that changes the system; the panel stays open.
    Change(String),
}

/// Ends the session or turns the machine off: the first Enter only asks.
pub fn asks_first(does: &Do) -> bool {
    match does {
        Do::LogOut => true,
        Do::Run(command) => crate::pages::LEAVING.contains(&command.as_str()),
        _ => false,
    }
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
    /// What the island's shelf holds.
    pub held: &'a [crate::held::Thing],
    /// Files that `send` offers, the newest first.
    pub offers: &'a [PathBuf],
    pub system: &'a System,
    /// To say how long ago something was copied.
    pub now: SystemTime,
}

const MOST: usize = 60;
/// Most windows of one app listed.
const WINDOWS: usize = 3;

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
    // The app's own picture; the glyph where it has none.
    let own = |app: &str, glyph| crate::own::icon(app).map_or(Picture::Icon(glyph), Picture::Image);
    let profiles = system.profiles.iter().map(|(name, active)| {
        let title = match name.as_str() {
            "power-saver" => "Power saver".to_string(),
            name => name[..1].to_uppercase() + &name[1..],
        };
        let about = if *active { "In use" } else { "" };
        let glyph = if *active { icons::CHARGE } else { icons::SUN };
        item(glyph, &title, about, Do::Change(format!("powerprofilesctl set {name}")))
    });
    profiles
        .chain([
            Item {
                picture: own("files", icons::FOLDER),
                ..item(icons::FOLDER, "Files", "Your folders and files", Do::Files)
            },
            Item {
                picture: own("settings", icons::SETTINGS),
                ..item(icons::SETTINGS, "Settings", "Look, Wi-Fi, sound, display", Do::Settings)
            },
            item(icons::SEND, "Nearby", "Send and receive", Do::Nearby(Vec::new())),
            item(icons::LOCK, "Lock", "", Do::Lock),
            item(icons::SLEEP, "Sleep", "Suspend", run("systemctl suspend")),
            item(icons::LEAVE, "Log out", "Quit Jelly", Do::LogOut),
            item(icons::RESTART, "Restart", "Reboot", run("systemctl reboot")),
            item(icons::POWER, "Shut down", "Power off", run("systemctl poweroff")),
        ])
        .collect()
}

/// How well a title matches, or its other words (keywords, generic name) at a quarter.
fn rank(query: &str, title: &str, more: &str) -> Option<u32> {
    let by_title = score(query, &title.to_lowercase());
    let by_more = score(query, &more.to_lowercase()).map(|score| score / 4);
    by_title.max(by_more)
}

/// Sorts by how well things match, best first. Equals stay in order.
fn best(query: &str, items: impl Iterator<Item = (Item, String, u32)>) -> Vec<Item> {
    let mut found: Vec<(u32, Item)> = items
        .filter_map(|(item, more, plus)| {
            Some((rank(query, &item.title, &more)? + plus.min(90), item))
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
                    Copy::Files(files) => {
                        let name = |p: &std::path::PathBuf| {
                            p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
                        };
                        let names: Vec<String> = files.paths.iter().map(name).collect();
                        let title = match names.as_slice() {
                            [one] => one.clone(),
                            _ => format!("{} files", names.len()),
                        };
                        let how = if files.cut { "Cut" } else { "Copied" };
                        let picture = Picture::Icon(icons::FOLDER);
                        let item = Item { picture, title, about: format!("{how} · {when}"), does };
                        (item, format!("files {}", names.join(" ")), 0)
                    }
                }
            });
            // What the shelf holds comes first, for the keyboard.
            let held = from.held.iter().filter(|thing| !thing.look.gone).map(|thing| {
                let name = thing.path.file_name().unwrap_or(thing.path.as_os_str());
                let title = name.to_string_lossy().into_owned();
                let copy =
                    crate::fileops::clip::FileCopy { paths: vec![thing.path.clone()], cut: false };
                let picture =
                    thing.look.thumb.clone().map_or(Picture::Icon(icons::TRAY), Picture::File);
                let about = "Held in the island".into();
                let words = format!("held files shelf {title}");
                (Item { picture, title, about, does: Do::Copy(Copy::Files(copy)) }, words, 0)
            });
            best(&query, held.chain(copies))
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

/// `send report`: the files of the usual folders that fit, the newest first.
fn sends(query: &str, offers: &[PathBuf]) -> Vec<Item> {
    let items = offers.iter().map(|path| {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
        let item = Item {
            picture: Picture::Icon(icons::SEND),
            title: name,
            about: format!("Send · from {}", folder.to_string_lossy()),
            does: Do::Nearby(vec![path.clone()]),
        };
        (item, String::new(), 0)
    });
    best(query, items)
}

fn launcher(typed: &str, query: &str, from: &Sources) -> Vec<Item> {
    let run = |command: &str| Item {
        picture: Picture::Icon(icons::RUN),
        title: command.into(),
        about: "Run a command".into(),
        does: Do::Run(command.into()),
    };
    if let Some(command) = typed.strip_prefix('>') {
        let command = command.trim();
        return if command.is_empty() { Vec::new() } else { vec![run(command)] };
    }
    if let Some(file) = query.strip_prefix("send ") {
        return sends(file.trim(), from.offers);
    }
    // Match quality first; then an open window before starting the app; then use.
    let mut found: Vec<((u32, bool, u32), Item)> = Vec::new();
    let picture =
        |app: &AppEntry| app.icon.clone().map_or(Picture::Icon(icons::WINDOW), Picture::File);
    for app in from.apps {
        if let Some(base) = rank(query, &app.name, &app.keywords) {
            let item = Item {
                picture: picture(app),
                title: app.name.clone(),
                about: app.about.clone(),
                does: Do::Launch(app.clone()),
            };
            found.push(((base, false, (from.used)(&app.id)), item));
        }
    }
    // Without any text only apps make sense, the ones in use first.
    let some = !query.is_empty();
    let mut shown: Vec<&str> = Vec::new();
    for window in from.windows.iter().filter(|_| some) {
        let owner = from
            .apps
            .iter()
            .filter_map(|app| Some((apps::owns(app, &window.app_id)?, app)))
            .min_by_key(|(how, _)| *how)
            .map(|(_, app)| app);
        let name = if window.title.is_empty() { &window.app_id } else { &window.title };
        let item = match owner {
            Some(app) => {
                // A few windows of one app are enough; the rest are a search away.
                if shown.iter().filter(|id| **id == app.id).count() >= WINDOWS {
                    continue;
                }
                shown.push(&app.id);
                Item {
                    picture: picture(app),
                    title: app.name.clone(),
                    about: format!("Open · {}", line(name)),
                    does: Do::Focus(window.id, Some(app.clone())),
                }
            }
            None => Item {
                picture: crate::own::of_window(&window.app_id)
                    .map_or(Picture::Icon(icons::WINDOW), Picture::Image),
                title: line(name),
                about: "Open".into(),
                does: Do::Focus(window.id, None),
            },
        };
        let by_app = owner.and_then(|app| rank(query, &app.name, &app.keywords));
        let by_window = rank(query, name, &window.app_id);
        if let Some(base) = by_app.max(by_window) {
            found.push(((base, true, 0), item));
        }
    }
    if some {
        for item in power(from.system) {
            if let Some(base) = rank(query, &item.title, &item.about) {
                found.push(((base, false, 0), item));
            }
        }
    }
    found.sort_by_key(|(key, _)| std::cmp::Reverse(*key));
    let mut items: Vec<Item> = found.into_iter().take(MOST).map(|(_, item)| item).collect();
    if let Some(result) = sum::solve(typed) {
        let item = Item {
            picture: Picture::Icon(icons::SUM),
            title: result.clone(),
            about: "Copy the answer".into(),
            does: Do::Copy(Copy::Text(result)),
        };
        items.insert(0, item);
    }
    if let Some(time) = jelly_core::timer::typed(typed) {
        let item = Item {
            picture: Picture::Icon(icons::TIMER),
            title: format!("Timer for {}", jelly_core::timer::said(time)),
            about: "Start".into(),
            does: Do::Timer(time),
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

    #[test]
    fn send_finds_a_file_and_asks_to_whom() {
        let offers = ["/h/Downloads/report.pdf", "/h/Downloads/photo.jpg"].map(PathBuf::from);
        let found = sends("rep", &offers);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].does, Do::Nearby(vec![offers[0].clone()]));
        assert_eq!(sends("", &offers).len(), 2);
    }

    #[test]
    fn leaving_asks_first_and_the_rest_does_not() {
        let system = System::default();
        let asks: Vec<_> = power(&system).into_iter().filter(|i| asks_first(&i.does)).collect();
        let titles: Vec<_> = asks.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Log out", "Restart", "Shut down"]);
    }

    fn app(name: &str, keywords: &str) -> AppEntry {
        AppEntry {
            id: name.to_lowercase(),
            name: name.into(),
            about: String::new(),
            keywords: keywords.into(),
            command: name.to_lowercase(),
            class: String::new(),
            terminal: false,
            icon: None,
            mimes: Vec::new(),
        }
    }

    fn titles(panel: Panel, typed: &str) -> Vec<String> {
        let apps = [
            app("Firefox", "web browser internet"),
            app("Files", "folder manager"),
            app("Visual Studio Code", "editor"),
            app("Profiler", ""),
        ];
        let windows = [WindowName {
            id: 7,
            app_id: "kitty".into(),
            title: "notes".into(),
            pid: None,
            shown: None,
            room: None,
        }];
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
            held: &[],
            offers: &[],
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
    fn files_and_settings_show_their_own_pictures() {
        let rows = power(&System::default());
        for title in ["Files", "Settings"] {
            let row = rows.iter().find(|row| row.title == title).unwrap();
            assert!(matches!(row.picture, Picture::Image(_)), "{title}");
        }
        let lock = rows.iter().find(|row| row.title == "Lock").unwrap();
        assert!(matches!(lock.picture, Picture::Icon(_)), "what is no app keeps its glyph");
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

    /// What the launcher lists for `typed`, with these windows open: title and second line.
    fn rows(typed: &str, open: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut zen = app("Zen Browser", "web browser internet");
        zen.id = "zen.desktop".into();
        let mut term = app("Terminal", "shell console");
        term.id = "kitty.desktop".into();
        term.command = "kitty".into();
        let apps = [zen, term, app("Webcam", "camera")];
        let windows: Vec<WindowName> = open
            .iter()
            .enumerate()
            .map(|(id, (app_id, title))| WindowName {
                id: id as u64,
                app_id: (*app_id).into(),
                title: (*title).into(),
                pid: None,
                shown: None,
                room: None,
            })
            .collect();
        let from = Sources {
            apps: &apps,
            used: &|_| 0,
            windows: &windows,
            copies: &[],
            held: &[],
            offers: &[],
            system: &System::default(),
            now: SystemTime::UNIX_EPOCH,
        };
        let found = items(Panel::Launcher, typed, &from);
        found.into_iter().map(|item| (item.title, item.about)).collect()
    }

    #[test]
    fn an_open_app_comes_before_starting_it() {
        let top = |typed, open: &[(&str, &str)]| rows(typed, open)[0].clone();
        let open = [("zen", "GitHub")];
        assert_eq!(top("browser", &open), ("Zen Browser".into(), "Open · GitHub".into()));
        assert_eq!(rows("browser", &open)[1].0, "Zen Browser", "then the app itself");
        assert_eq!(rows("browser", &open)[1].1, "");
        assert_eq!(rows("browser", &[]).len(), 1, "nothing open: the launch row alone");
        assert_eq!(top("zen", &[("zen-browser", "x")]).1, "Open · x", "exact name");
        assert_eq!(top("zen", &[]).1, "");
    }

    #[test]
    fn match_quality_beats_being_open() {
        // A prefix of Webcam outranks a keyword match on the open browser.
        let found = rows("web", &[("zen", "GitHub")]);
        assert_eq!(found[0].0, "Webcam");
        assert_eq!(found[1].1, "Open · GitHub");
    }

    #[test]
    fn several_windows_get_a_row_each_up_to_a_few() {
        let two = rows("term", &[("kitty", "one"), ("kitty", "two")]);
        assert_eq!(
            two[..3],
            [
                ("Terminal".into(), "Open · one".into()),
                ("Terminal".into(), "Open · two".into()),
                ("Terminal".into(), "".into()),
            ]
        );
        let many: Vec<_> = (0..6).map(|_| ("kitty", "t")).collect();
        assert_eq!(rows("term", &many).len(), WINDOWS + 1);
    }

    #[test]
    fn windows_of_no_app_are_still_found() {
        assert_eq!(rows("odd", &[("odd-tool", "scratch")])[0], ("scratch".into(), "Open".into()));
    }

    #[test]
    fn jelly_windows_show_their_own_picture() {
        let apps: [AppEntry; 0] = [];
        let window = |app_id: &str| WindowName {
            id: 1,
            app_id: app_id.into(),
            title: "x".into(),
            pid: None,
            shown: None,
            room: None,
        };
        let windows = [window("jelly-files"), window("files")];
        let from = Sources {
            apps: &apps,
            used: &|_| 0,
            windows: &windows,
            copies: &[],
            held: &[],
            offers: &[],
            system: &System::default(),
            now: SystemTime::UNIX_EPOCH,
        };
        let items = launcher("x", "x", &from);
        assert_eq!(items.len(), 2);
        let ours = items.iter().filter(|item| matches!(item.picture, Picture::Image(_)));
        assert_eq!(ours.count(), 1, "only the exact id is ours");
    }

    #[test]
    fn shift_enter_starts_a_new_one() {
        let apps = [app("Zen", "")];
        let windows = [WindowName {
            id: 3,
            app_id: "zen".into(),
            title: "x".into(),
            pid: None,
            shown: None,
            room: None,
        }];
        let from = Sources {
            apps: &apps,
            used: &|_| 0,
            windows: &windows,
            copies: &[],
            held: &[],
            offers: &[],
            system: &System::default(),
            now: SystemTime::UNIX_EPOCH,
        };
        let does = items(Panel::Launcher, "zen", &from)[0].does.clone();
        assert_eq!(does, Do::Focus(3, Some(apps[0].clone())), "carries its app for Shift+Enter");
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
