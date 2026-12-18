//! What the panel lists, and how typed text finds it.

use std::path::PathBuf;

use jelly_core::ipc::{Panel, WindowName};

use crate::{
    apps::AppEntry,
    notices::Notice,
    radio::{Job, Radios},
    sum,
    theme::icons,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Focus(u64),
    Launch(AppEntry),
    Run(String),
    Copy(String),
    Lock,
    LogOut,
    Notice(u32),
    /// Wi-Fi or Bluetooth; the panel stays open.
    Radio(Job),
    /// Ask for the password of this network.
    Password(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Icon(&'static [u8]),
    File(PathBuf),
    Text(String),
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
    pub copies: &'a [String],
    pub notices: &'a [Notice],
    pub radios: &'a Radios,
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

fn power() -> Vec<Item> {
    let item = |icon, title: &str, about: &str, does| Item {
        picture: Picture::Icon(icon),
        title: title.into(),
        about: about.into(),
        does,
    };
    let run = |command: &str| Do::Run(command.into());
    vec![
        item(icons::LOCK, "Lock", "", Do::Lock),
        item(icons::SLEEP, "Sleep", "suspend", run("systemctl suspend")),
        item(icons::LEAVE, "Log out", "quit Jelly", Do::LogOut),
        item(icons::RESTART, "Restart", "reboot", run("systemctl reboot")),
        item(icons::POWER, "Shut down", "power off", run("systemctl poweroff")),
    ]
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
        Panel::Power => best(
            &query,
            power().into_iter().map(|item| {
                let about = item.about.clone();
                (item, about, 0)
            }),
        ),
        Panel::Clipboard => {
            let copies = from.copies.iter().map(|text| {
                let count = text.lines().count();
                let about = if count > 1 { format!("{count} lines") } else { String::new() };
                let picture = Picture::Icon(icons::COPY);
                let item = Item { picture, title: line(text), about, does: Do::Copy(text.clone()) };
                (item, text.clone(), 0)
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
                    does: Do::Copy(emoji.as_str().into()),
                };
                (item, codes.join(" "), 0)
            });
            best(&query, all)
        }
        Panel::Notices => {
            let notices = from.notices.iter().map(|notice| {
                let title = if notice.body.is_empty() {
                    notice.title.clone()
                } else {
                    format!("{}: {}", notice.title, notice.body)
                };
                let item = Item {
                    picture: Picture::Icon(icons::BELL),
                    title,
                    about: notice.app.clone(),
                    does: Do::Notice(notice.id),
                };
                (item, notice.app.clone(), 0)
            });
            best(&query, notices)
        }
        Panel::Wifi => {
            best(&query, wifi(from.radios).into_iter().map(|item| (item, String::new(), 0)))
        }
        Panel::Bluetooth => {
            best(&query, bluetooth(from.radios).into_iter().map(|item| (item, String::new(), 0)))
        }
    }
}

fn item(icon: &'static [u8], title: &str, about: String, does: Do) -> Item {
    Item { picture: Picture::Icon(icon), title: title.into(), about, does }
}

fn switch(on: bool) -> String {
    if on { "on, Enter turns it off" } else { "off, Enter turns it on" }.into()
}

fn wifi(radios: &Radios) -> Vec<Item> {
    let Some(wifi) = &radios.wifi else { return Vec::new() };
    let mut items =
        vec![item(icons::WIFI, "Wi-Fi", switch(wifi.on), Do::Radio(Job::WifiPower(!wifi.on)))];
    for network in wifi.networks.iter().filter(|_| wifi.on) {
        let ssid = network.ssid.clone();
        let (state, does) = if network.active {
            ("connected", Do::Radio(Job::Leave(ssid)))
        } else if network.known || !network.secure {
            (
                if network.known { "saved" } else { "open" },
                Do::Radio(Job::Join { ssid, password: None }),
            )
        } else {
            ("password", Do::Password(ssid))
        };
        items.push(item(icons::WIFI, &network.ssid, format!("{state}  {}%", network.signal), does));
    }
    let more = Do::Run("$JELLY_TERMINAL -e nmtui".into());
    items.push(item(icons::SETTINGS, "More Wi-Fi settings", "nmtui".into(), more));
    items
}

fn bluetooth(radios: &Radios) -> Vec<Item> {
    let Some(bluetooth) = &radios.bluetooth else { return Vec::new() };
    let power = Do::Radio(Job::BluetoothPower(!bluetooth.on));
    let mut items = vec![item(icons::BLUETOOTH, "Bluetooth", switch(bluetooth.on), power)];
    for device in bluetooth.devices.iter().filter(|_| bluetooth.on) {
        let address = device.address.clone();
        let (state, does) = if device.connected {
            ("connected", Do::Radio(Job::Disconnect(address)))
        } else {
            ("paired", Do::Radio(Job::Connect(address)))
        };
        let battery = device.battery.map(|b| format!("  {b}%")).unwrap_or_default();
        items.push(item(icons::BLUETOOTH, &device.name, format!("{state}{battery}"), does));
    }
    let pair = Do::Run("$JELLY_TERMINAL -e bluetui".into());
    items.push(item(icons::SETTINGS, "Pair a new device", "bluetui".into(), pair));
    items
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
    let power = power().into_iter().filter(|_| some).map(|item| {
        let about = item.about.clone();
        (item, about, 0)
    });
    let mut items = best(query, windows.chain(from.apps.iter().map(app)).chain(power));
    if let Some(result) = sum::solve(typed) {
        let item = Item {
            picture: Picture::Icon(icons::SUM),
            title: result.clone(),
            about: "copy".into(),
            does: Do::Copy(result),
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
        let copies = ["one\ntwo".to_string(), "three".into()];
        let used = |id: &str| if id == "files" { 5 } else { 0 };
        let from = Sources {
            apps: &apps,
            used: &used,
            windows: &windows,
            copies: &copies,
            notices: &[],
            radios: &Radios::default(),
        };
        items(panel, typed, &from).into_iter().map(|item| item.title).collect()
    }

    #[test]
    fn the_best_match_comes_first() {
        assert_eq!(titles(Panel::Launcher, "")[0], "Files", "used most");
        assert_eq!(titles(Panel::Launcher, "fi"), ["Files", "Firefox", "Profiler"]);
        assert_eq!(titles(Panel::Launcher, "vsc")[0], "Visual Studio Code");
        assert_eq!(titles(Panel::Launcher, "Browser"), ["Firefox"]);
        assert_eq!(titles(Panel::Launcher, "fx"), ["Firefox"]);
        assert_eq!(titles(Panel::Launcher, "notes"), ["notes"], "open windows too");
        assert_eq!(titles(Panel::Launcher, "shut"), ["Shut down"]);
    }

    #[test]
    fn wifi_rows_say_what_enter_does() {
        use crate::radio::{Network, Wifi};
        let net = |ssid: &str, active, known, secure| Network {
            ssid: ssid.into(),
            signal: 50,
            secure,
            active,
            known,
        };
        let networks = vec![
            net("Home", true, true, true),
            net("Cafe", false, false, false),
            net("Lab", false, false, true),
        ];
        let radios =
            Radios { loaded: true, wifi: Some(Wifi { on: true, networks }), ..Radios::default() };
        let from = Sources {
            apps: &[],
            used: &|_| 0,
            windows: &[],
            copies: &[],
            notices: &[],
            radios: &radios,
        };
        let does: Vec<Do> =
            items(Panel::Wifi, "", &from).into_iter().map(|item| item.does).collect();
        assert_eq!(does[0], Do::Radio(Job::WifiPower(false)));
        assert_eq!(does[1], Do::Radio(Job::Leave("Home".into())));
        assert_eq!(does[2], Do::Radio(Job::Join { ssid: "Cafe".into(), password: None }));
        assert_eq!(does[3], Do::Password("Lab".into()));
        assert_eq!(does.len(), 5, "and more settings");
        let off = Radios { wifi: Some(Wifi { on: false, ..Wifi::default() }), ..radios.clone() };
        let from = Sources { radios: &off, ..from };
        assert_eq!(items(Panel::Wifi, "", &from).len(), 2, "off: the switch and settings");
    }

    #[test]
    fn other_things_to_type() {
        assert_eq!(titles(Panel::Launcher, "6*7")[0], "42");
        assert_eq!(titles(Panel::Launcher, "> ls -l"), ["ls -l"]);
        assert_eq!(titles(Panel::Launcher, "qqqq"), ["qqqq"], "offers to run it");
        assert_eq!(titles(Panel::Launcher, ">"), [""; 0]);
        assert!(titles(Panel::Launcher, ":rocket").contains(&"rocket".into()));
        assert_eq!(titles(Panel::Clipboard, "two"), ["one two"]);
        assert_eq!(titles(Panel::Power, "").len(), 5);
    }
}
