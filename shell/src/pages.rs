//! What the panels and the settings hold, as plain data: switches, sliders,
//! choices and rows. `controls.rs` draws them and makes them work.

use crate::{
    apps::AppEntry,
    device::Battery,
    displays::{self, Displays, Tile},
    known::{KINDS, Known},
    notices::Notice,
    radio::{Field, Job, OTHER, Question, Radios, Security},
    settings::Doc,
    system::System,
    theme::icons,
    update::Update,
};

/// What a press does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Radio(Job),
    /// Asks something in the panel, as a network's password.
    Ask(Question),
    /// Opens what there is to know about a network or a device.
    Details(Detail),
    /// Back from the details to the list.
    Back,
    /// Shows devices nearby that say no name.
    Unnamed,
    /// A command that changes something; then everything is read again.
    Change(String),
    /// A program to start; the panel closes.
    Run(String),
    Quiet,
    ClearNotices,
    Notice(u32),
    Lock,
    LogOut,
    /// Updates Jelly; the panel stays to show how it goes.
    Update,
    /// Looks for a newer Jelly without installing it.
    CheckUpdate,
    /// Restarts Jelly, to finish an update.
    Restart,
    /// Opens Settings on this page.
    Settings(usize),
    /// Flips a switch of the settings, by its label.
    Flip(&'static str),
    /// Start typing something, in a field under this row.
    Type(Typing),
    /// Chooses a wallpaper in Files.
    Wallpaper,
    /// Takes away a keyboard layout, by its place.
    Unlayout(usize),
    /// Adds a keyboard layout, by its xkb code.
    Layout(String),
    /// Makes an app the one that opens a kind of file: the kind's place
    /// in `KINDS`, and the app's desktop file.
    Default(usize, String),
    /// Sets the time zone.
    Zone(String),
    /// The time from the network, on or off.
    Ntp(bool),
    /// The bar's clock in 12 hours, or 24.
    Clock(bool),
    /// Puts what this computer is on the clipboard.
    CopyInfo,
    /// Something about the monitor chosen on the Displays page.
    Screen(Do),
}

/// What a press does to the monitors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    /// Chooses the monitor the rows are about, by place.
    Choose(usize),
    /// Opens or closes the list of sizes.
    Sizes,
    /// A size, at the fastest rate it has.
    Size(i32, i32),
    /// Turns it on or off.
    Use(bool),
    /// Refresh that follows fullscreen apps; written at once.
    Vrr(bool),
    /// The bar and the island go here; written at once.
    Primary,
    /// Tries the changes; the compositor asks whether to keep them.
    Apply,
    /// Forgets the changes.
    Undo,
    Keep,
    Revert,
}

/// What is being typed in Settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typing {
    /// Words to find a keyboard layout by.
    Layout,
    /// The command of the terminal or the launcher, by its config key.
    Command(&'static str),
    /// Words to find a time zone by.
    Zone,
}

/// What a slider moves.
#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Volume,
    Mic,
    Stream(u32),
    /// One output or input, by its PipeWire id.
    Device(u32),
    Brightness,
    /// A setting, by its label.
    Setting(&'static str),
    /// When night starts (`true`) or ends, 0 to 1 over the day.
    Night(bool),
}

/// What a choice picks.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// Power profiles, by name.
    Profile(Vec<String>),
    /// A setting with a list of values, by its label.
    Setting(&'static str),
    /// The key that switches keyboard layouts, as an xkb option.
    Switch(&'static [&'static str]),
    /// Minutes of a setting; 0 is never.
    Minutes(&'static str, &'static [f64]),
    /// The refresh rate of the chosen monitor, in thousandths of a hertz.
    Refresh(Vec<i32>),
    /// The size of things on the chosen monitor.
    Scale(Vec<f64>),
    /// How the chosen monitor is turned.
    Rotation,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tail {
    None,
    /// Signal from 0 to 4, and a lock if it wants a password.
    Bars(u8, bool),
    Check,
    Text(String),
    Switch(bool),
    /// A tail, and a button after it that opens the details.
    More(Box<Tail>, Act),
}

/// What the details of a Wi-Fi or Bluetooth panel are about.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Network(String),
    /// By address.
    Device(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A heading, with a switch on the right for the whole thing.
    Head {
        title: String,
        value: Option<String>,
        switch: Option<(bool, Act)>,
    },
    Row {
        icon: Option<&'static [u8]>,
        title: String,
        about: String,
        tail: Tail,
        act: Option<Act>,
    },
    /// A word above the next thing.
    Label(String),
    Slider {
        icon: &'static [u8],
        level: f32,
        to: Slide,
    },
    Choice {
        options: Vec<String>,
        chosen: usize,
        to: Pick,
    },
    Swatches {
        colors: Vec<[u8; 3]>,
        chosen: Option<usize>,
    },
    /// Wallpapers to choose from; `None` is Jelly's own.
    Pictures {
        pictures: Vec<Option<std::path::PathBuf>>,
        chosen: Option<usize>,
    },
    /// Something being typed.
    Field(Typing, String),
    /// A large number with a few words beside it.
    Big {
        text: String,
        about: String,
    },
    /// Something dim, like "Wi-Fi is off".
    Note(String),
    Sep,
    Buttons(Vec<(&'static [u8], &'static str, Act)>),
    /// A question, as a password: what is typed is the view's.
    Ask {
        prompt: String,
        field: Field,
    },
    /// The monitors drawn to scale where they are, to drag about.
    Arrange {
        tiles: Vec<Tile>,
        chosen: usize,
    },
}

impl Line {
    /// How many places the keys can stop on it.
    pub fn stops(&self) -> usize {
        match self {
            Line::Head { switch: Some(_), .. } => 1,
            Line::Row { act: Some(_), .. } => 1,
            Line::Slider { .. }
            | Line::Choice { .. }
            | Line::Swatches { .. }
            | Line::Pictures { .. }
            | Line::Arrange { .. } => 1,
            Line::Buttons(buttons) => buttons.len(),
            _ => 0,
        }
    }
}

fn row(title: impl Into<String>, about: impl Into<String>, tail: Tail, act: Option<Act>) -> Line {
    Line::Row { icon: None, title: title.into(), about: about.into(), tail, act }
}

fn label(text: &str) -> Line {
    Line::Label(text.into())
}

/// What went wrong with the last job.
fn status(radios: &Radios) -> Option<Line> {
    radios.trouble.clone().map(Line::Note)
}

/// A job runs: said beside the switch, which stays and shows what the job
/// is meant to do. No line comes or goes, so nothing below moves.
fn working(radios: &Radios) -> Option<String> {
    radios.job.as_ref().map(|_| "working…".into())
}

// ----- Wi-Fi and Bluetooth (feat/radios-native) -----

/// Puts the question under the row it is about, or under the heading.
fn place(lines: &mut Vec<Line>, radios: &Radios, bluetooth: bool) {
    let Some(question) = radios.question.as_ref().filter(|q| q.bluetooth() == bluetooth) else {
        return;
    };
    let about = question.about();
    let row = lines
        .iter()
        .position(|l| matches!(l, Line::Row { title, .. } if Some(title.as_str()) == about));
    let head = lines.iter().position(|l| matches!(l, Line::Head { .. }));
    let at = row.or(head).map_or(0, |at| at + 1);
    lines.insert(at, Line::Ask { prompt: question.prompt(), field: question.field() });
}

/// Signal as bars from 0 to 4.
fn bars(percent: u8) -> u8 {
    (u16::from(percent) * 4).div_ceil(100).min(4) as u8
}

fn shield(security: Security) -> &'static str {
    match security {
        Security::Open => "none",
        Security::Owe => "enhanced open",
        Security::Psk => "WPA2",
        Security::Sae => "WPA3",
        Security::Enterprise => "WPA Enterprise",
        Security::Wep => "WEP",
    }
}

pub fn wifi(radios: &Radios) -> Vec<Line> {
    let Some(wifi) = &radios.wifi else {
        let words = if radios.loaded { "Wi-Fi is not available" } else { "looking…" };
        return vec![
            Line::Head { title: "Wi-Fi".into(), value: None, switch: None },
            Line::Note(words.into()),
        ];
    };
    let head = Line::Head {
        title: "Wi-Fi".into(),
        value: working(radios),
        switch: Some((wifi.on, Act::Radio(Job::WifiPower(!wifi.on)))),
    };
    let mut lines = vec![head];
    lines.extend(status(radios));
    if let Some(page) = &wifi.portal {
        let act = Some(Act::Run(format!("xdg-open {page}")));
        lines.push(row("Sign in to the network", "It wants a sign-in page first", Tail::None, act));
    }
    if wifi.on {
        for network in &wifi.networks {
            let ssid = network.ssid.clone();
            let busy = matches!(&radios.job, Some(Job::Join { ssid: s, .. } | Job::Leave(s)) if *s == ssid);
            let (about, act) = if network.active {
                ("connected", Some(Act::Radio(Job::Leave(ssid.clone()))))
            } else if network.security == Security::Enterprise {
                ("company login: not supported yet", None)
            } else if network.known || !network.security.needs_password() {
                let join = Job::Join { ssid: ssid.clone(), password: None, hidden: false };
                (if network.known { "saved" } else { "open" }, Some(Act::Radio(join)))
            } else {
                let ask = Question::Password { ssid: ssid.clone(), hidden: false, again: false };
                ("secured", Some(Act::Ask(ask)))
            };
            let about = match busy {
                true if network.active => "leaving…",
                true => "joining…",
                false => about,
            };
            let lock = network.security.needs_password() && !network.known;
            let tail = Tail::More(
                Box::new(Tail::Bars(bars(network.signal), lock)),
                Act::Details(Detail::Network(ssid)),
            );
            lines.push(row(&network.ssid, about, tail, act));
        }
        // Just turned on, it has not looked around yet.
        if wifi.networks.is_empty() && radios.job.is_none() {
            lines.push(Line::Note("no networks in reach".into()));
        }
        let hidden = Some(Act::Ask(Question::Hidden));
        lines.push(row(OTHER, "One that does not show its name", Tail::None, hidden));
    } else {
        lines.push(Line::Note("Wi-Fi is off".into()));
    }
    if let Some(wired) = wifi.wired {
        lines.push(row("Wired", if wired { "connected" } else { "no cable" }, Tail::None, None));
    }
    if !wifi.vpns.is_empty() {
        lines.push(label("VPN"));
        for (name, on) in &wifi.vpns {
            let act = Some(Act::Radio(Job::Vpn(name.clone(), !on)));
            lines.push(row(name, if *on { "connected" } else { "off" }, Tail::Switch(*on), act));
        }
    }
    lines.push(Line::Sep);
    let airplane = !wifi.on && radios.bluetooth.as_ref().is_none_or(|b| !b.on);
    let act = Some(Act::Radio(Job::Airplane(!airplane)));
    lines.push(row("Airplane mode", "Wi-Fi and Bluetooth off", Tail::Switch(airplane), act));
    lines.push(row("Wi-Fi settings…", "", Tail::None, Some(Act::Settings(1))));
    place(&mut lines, radios, false);
    lines
}

pub fn bluetooth(radios: &Radios) -> Vec<Line> {
    let Some(bluetooth) = &radios.bluetooth else {
        let words = if radios.loaded { "Bluetooth is not available" } else { "looking…" };
        return vec![
            Line::Head { title: "Bluetooth".into(), value: None, switch: None },
            Line::Note(words.into()),
        ];
    };
    let head = Line::Head {
        title: "Bluetooth".into(),
        value: working(radios),
        switch: Some((bluetooth.on, Act::Radio(Job::BluetoothPower(!bluetooth.on)))),
    };
    let mut lines = vec![head];
    lines.extend(status(radios));
    if !bluetooth.on {
        let words = match bluetooth.blocked {
            true => "Blocked, as in airplane mode: the switch lifts it",
            false => "Bluetooth is off",
        };
        lines.push(Line::Note(words.into()));
    } else {
        let busy = |address: &str| match &radios.job {
            Some(Job::Connect(a)) if a == address => Some("connecting…"),
            Some(Job::Disconnect(a)) if a == address => Some("disconnecting…"),
            Some(Job::Pair(a)) if a == address => Some("pairing…"),
            _ => None,
        };
        let (mine, nearby): (Vec<_>, Vec<_>) = bluetooth.devices.iter().partition(|d| d.paired);
        if !mine.is_empty() {
            lines.push(label("My devices"));
        }
        for device in mine {
            let address = device.address.clone();
            let (about, job) = match device.connected {
                true if device.audio => {
                    ("connected · sound plays here", Job::Disconnect(address.clone()))
                }
                true => ("connected", Job::Disconnect(address.clone())),
                false => ("not connected", Job::Connect(address.clone())),
            };
            let about = busy(&address).unwrap_or(about);
            let battery = device.battery.map(|b| format!("{b}%")).unwrap_or_default();
            let tail =
                Tail::More(Box::new(Tail::Text(battery)), Act::Details(Detail::Device(address)));
            lines.push(row(&device.name, about, tail, Some(Act::Radio(job))));
        }
        lines.push(label("Nearby"));
        let shown: Vec<_> = nearby.iter().filter(|d| d.named || radios.unnamed).collect();
        for device in &shown {
            let address = device.address.clone();
            let about = busy(&address).unwrap_or("pair and connect");
            let signal = device.signal.map_or(0, |dbm| (i32::from(dbm) + 98).clamp(0, 48) * 2);
            let tail = Tail::Bars(bars(signal as u8), false);
            lines.push(row(&device.name, about, tail, Some(Act::Radio(Job::Pair(address)))));
        }
        if shown.is_empty() {
            let words =
                if bluetooth.scanning { "looking for devices…" } else { "nothing nearby" };
            lines.push(Line::Note(words.into()));
        }
        let unnamed = nearby.len() - shown.len();
        if unnamed > 0 {
            let words = format!("Show {unnamed} without a name");
            lines.push(row(words, "", Tail::None, Some(Act::Unnamed)));
        }
    }
    lines.push(Line::Sep);
    lines.push(row("Bluetooth settings…", "", Tail::None, Some(Act::Settings(2))));
    place(&mut lines, radios, true);
    lines
}

/// What there is to know about a network or a device, and what to do
/// with it.
pub fn details(radios: &Radios, detail: &Detail) -> Vec<Line> {
    let mut lines = vec![row("‹ Back", "", Tail::None, Some(Act::Back))];
    let facts = |lines: &mut Vec<Line>, facts: Vec<(&str, String)>| {
        for (what, value) in facts {
            lines.push(row(what, "", Tail::Text(value), None));
        }
    };
    match detail {
        Detail::Network(ssid) => {
            let wifi = radios.wifi.as_ref();
            let found = wifi.and_then(|w| w.networks.iter().find(|n| n.ssid == *ssid));
            let (Some(wifi), Some(network)) = (wifi, found) else {
                lines.push(Line::Note("It is out of reach now".into()));
                return lines;
            };
            lines.push(Line::Head { title: ssid.clone(), value: working(radios), switch: None });
            lines.extend(status(radios));
            match network.active {
                true => facts(&mut lines, wifi.details.clone()),
                false => facts(
                    &mut lines,
                    vec![
                        ("Signal", format!("{}%", network.signal)),
                        ("Security", shield(network.security).into()),
                    ],
                ),
            }
            lines.push(Line::Sep);
            if network.active {
                lines.push(row(
                    "Disconnect",
                    "",
                    Tail::None,
                    Some(Act::Radio(Job::Leave(ssid.clone()))),
                ));
            } else if network.known || !network.security.needs_password() {
                let join = Job::Join { ssid: ssid.clone(), password: None, hidden: false };
                lines.push(row("Join", "", Tail::None, Some(Act::Radio(join))));
            }
            if network.known {
                let forget = Some(Act::Radio(Job::Forget(ssid.clone())));
                lines.push(row("Forget this network", "Its password goes too", Tail::None, forget));
            }
        }
        Detail::Device(address) => {
            let devices = radios.bluetooth.iter().flat_map(|b| &b.devices);
            let Some(device) = devices.into_iter().find(|d| d.address == *address) else {
                lines.push(Line::Note("It is gone".into()));
                return lines;
            };
            lines.push(Line::Head {
                title: device.name.clone(),
                value: working(radios),
                switch: None,
            });
            lines.extend(status(radios));
            let state = match (device.connected, device.paired) {
                (true, _) => "connected",
                (false, true) => "paired",
                _ => "not paired",
            };
            let mut known = vec![("Status", state.to_string()), ("Address", address.clone())];
            known.extend(device.battery.map(|b| ("Battery", format!("{b}%"))));
            known.extend(device.signal.map(|dbm| ("Signal", format!("{dbm} dBm"))));
            facts(&mut lines, known);
            lines.push(Line::Sep);
            let (words, job) = match (device.connected, device.paired) {
                (true, _) => ("Disconnect", Job::Disconnect(address.clone())),
                (false, true) => ("Connect", Job::Connect(address.clone())),
                _ => ("Pair and connect", Job::Pair(address.clone())),
            };
            lines.push(row(words, "", Tail::None, Some(Act::Radio(job))));
            let rename = Question::Rename { address: address.clone(), name: device.name.clone() };
            lines.push(row("Rename…", "", Tail::None, Some(Act::Ask(rename))));
            if device.paired {
                let forget = Some(Act::Radio(Job::Remove(address.clone())));
                lines.push(row("Forget this device", "It must pair again", Tail::None, forget));
            }
        }
    }
    place(&mut lines, radios, matches!(detail, Detail::Device(_)));
    lines
}

// ----- end of Wi-Fi and Bluetooth -----

pub fn sound(system: &System) -> Vec<Line> {
    let percent = system.volume.map(|(level, muted)| match muted {
        true => "muted".to_string(),
        false => format!("{:.0}%", level * 100.0),
    });
    let mut lines = vec![Line::Head { title: "Sound".into(), value: percent, switch: None }];
    if !system.loaded {
        lines.push(Line::Note("looking…".into()));
        return lines;
    }
    if let Some((level, muted)) = system.volume {
        let icon = if muted { icons::MUTED } else { icons::SPEAKER };
        lines.push(Line::Slider { icon, level, to: Slide::Volume });
    }
    for sink in &system.sinks {
        let tail = if sink.default { Tail::Check } else { Tail::None };
        let act = Act::Change(format!("wpctl set-default {}", sink.id));
        lines.push(row(&sink.name, "", tail, Some(act)));
    }
    if system.volume.is_none() && system.sinks.is_empty() {
        lines.push(Line::Note("No sound devices found".into()));
    }
    if !system.streams.is_empty() || system.mic.is_some() {
        lines.push(Line::Sep);
    }
    for stream in &system.streams {
        lines.push(label(&stream.name));
        let icon = if stream.muted { icons::MUTED } else { icons::SPEAKER };
        lines.push(Line::Slider { icon, level: stream.level, to: Slide::Stream(stream.id) });
    }
    if let Some((level, muted)) = system.mic {
        lines.push(label(if muted { "Microphone · muted" } else { "Microphone" }));
        let icon = if muted { icons::MIC_OFF } else { icons::MIC };
        lines.push(Line::Slider { icon, level, to: Slide::Mic });
    }
    lines.push(Line::Sep);
    lines.push(row("Sound settings…", "", Tail::None, Some(Act::Settings(3))));
    lines
}

fn profile_name(name: &str) -> String {
    match name {
        "power-saver" => "Saver".into(),
        name => {
            let mut chars = name.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// Battery, how much power to use, the screen, and leaving.
pub fn power(system: &System, battery: Option<Battery>) -> Vec<Line> {
    let mut lines = Vec::new();
    if let Some(battery) = battery {
        let about = system
            .battery_left
            .clone()
            .unwrap_or_else(|| if battery.charging { "charging" } else { "on battery" }.into());
        lines.push(Line::Big { text: format!("{:.0}%", battery.level * 100.0), about });
    }
    if !system.profiles.is_empty() {
        // Saver first, as people read it: less to more.
        let mut profiles = system.profiles.clone();
        profiles.sort_by_key(|(name, _)| match name.as_str() {
            "power-saver" => 0,
            "balanced" => 1,
            _ => 2,
        });
        let chosen = profiles.iter().position(|(_, on)| *on).unwrap_or(0);
        let options = profiles.iter().map(|(name, _)| profile_name(name)).collect();
        let names = profiles.into_iter().map(|(name, _)| name).collect();
        lines.push(Line::Choice { options, chosen, to: Pick::Profile(names) });
    }
    if let Some(level) = system.brightness {
        lines.push(Line::Slider { icon: icons::SUN, level, to: Slide::Brightness });
    }
    lines.push(Line::Buttons(leave()));
    lines.push(row("Power settings…", "", Tail::None, Some(Act::Settings(6))));
    lines
}

fn leave() -> Vec<(&'static [u8], &'static str, Act)> {
    vec![
        (icons::LOCK, "Lock", Act::Lock),
        (icons::SLEEP, "Sleep", Act::Run("systemctl suspend".into())),
        (icons::LEAVE, "Log out", Act::LogOut),
        (icons::RESTART, "Restart", Act::Run("systemctl reboot".into())),
        (icons::POWER, "Shut down", Act::Run("systemctl poweroff".into())),
    ]
}

pub fn notices(past: &[Notice], quiet: bool) -> Vec<Line> {
    let mut lines = vec![Line::Head {
        title: "Notifications".into(),
        value: Some("Do not disturb".into()),
        switch: Some((quiet, Act::Quiet)),
    }];
    if past.is_empty() {
        lines.push(Line::Note("Nothing new".into()));
        return lines;
    }
    for notice in past {
        let about = if notice.body.is_empty() { notice.app.clone() } else { notice.body.clone() };
        let about = match notice.progress {
            Some(done) => format!("{done}% · {about}"),
            None => about,
        };
        let title = if notice.title.is_empty() { notice.app.clone() } else { notice.title.clone() };
        lines.push(Line::Row {
            icon: Some(icons::BELL),
            title,
            about,
            tail: Tail::None,
            act: Some(Act::Notice(notice.id)),
        });
    }
    lines.push(Line::Sep);
    lines.push(row("Clear all", "", Tail::None, Some(Act::ClearNotices)));
    lines
}

/// The pages of the settings: icon, name, and the words under the name.
pub const PAGES: &[(&[u8], &str, &str)] = &[
    (icons::PICTURE, "Appearance", "Wallpaper, colour, glass and motion"),
    (icons::WIFI, "Wi-Fi", "Networks around you"),
    (icons::BLUETOOTH, "Bluetooth", "Your devices"),
    (icons::SPEAKER, "Sound", "Output, input and apps"),
    (icons::SUN, "Displays", "Arrangement, resolution and night light"),
    (icons::DECK, "Keyboard", "Layouts, typing and touchpad"),
    (icons::CHARGE, "Power", "Battery, sleep and locking"),
    (icons::WINDOW, "Default apps", "What opens links and files"),
    (icons::CLOCK, "Date & time", "Time zone and the clock"),
    (icons::RUN, "Shortcuts", "Every key Jelly knows"),
    (icons::BELL, "Notifications", "Do not disturb"),
    (icons::SETTINGS, "About", "This computer"),
];

/// What the settings read besides the config.
pub struct World<'a> {
    pub radios: &'a Radios,
    pub system: &'a System,
    pub battery: Option<Battery>,
    pub about: &'a [(String, String)],
    pub update: &'a crate::update::Update,
    /// Pictures found for the desktop.
    pub walls: &'a [std::path::PathBuf],
    /// Every keyboard layout, code and name.
    pub layouts: &'a [(String, String)],
    pub apps: &'a [AppEntry],
    pub known: &'a Known,
    /// Do not disturb.
    pub quiet: bool,
    /// The bar's clock in 12 hours.
    pub clock12: bool,
    pub displays: &'a Displays,
}

fn switch(doc: &Doc, label: &'static str, about: &str) -> Line {
    row(label, about, Tail::Switch(doc.on(label)), Some(Act::Flip(label)))
}

fn slider(doc: &Doc, label: &'static str, icon: &'static [u8], words: &str) -> [Line; 2] {
    [
        Line::Label(format!("{words} · {}", doc.shown_by(label))),
        Line::Slider { icon, level: doc.level(label), to: Slide::Setting(label) },
    ]
}

fn minutes(doc: &Doc, label: &'static str, choices: &'static [f64]) -> [Line; 2] {
    let now = doc.number(label);
    let chosen = choices.iter().position(|m| *m == now).unwrap_or_else(|| {
        // Nearest, with never as never.
        let near = |m: &f64| if *m == 0.0 { f64::MAX } else { (m - now).abs() };
        if now == 0.0 {
            choices.len() - 1
        } else {
            (0..choices.len())
                .min_by(|a, b| near(&choices[*a]).total_cmp(&near(&choices[*b])))
                .unwrap_or(0)
        }
    });
    let options = choices
        .iter()
        .map(|m| if *m == 0.0 { "Never".into() } else { format!("{m} min") })
        .collect();
    [label_line(label), Line::Choice { options, chosen, to: Pick::Minutes(label, choices) }]
}

fn label_line(label: &str) -> Line {
    Line::Label(label.into())
}

pub fn settings(page: usize, doc: &Doc, world: &World) -> Vec<Line> {
    let mut lines = Vec::new();
    match page {
        0 => {
            lines.push(label_line("Wallpaper"));
            let now = doc.wallpaper();
            let mut pictures = vec![None];
            // The one in use, even from a folder not looked in.
            pictures.extend(
                now.filter(|now| !world.walls.iter().any(|w| w == now)).map(|now| Some(now.into())),
            );
            pictures.extend(world.walls.iter().cloned().map(Some));
            let chosen = pictures.iter().position(|p| p.as_deref() == now);
            lines.push(Line::Pictures { pictures, chosen });
            if world.walls.is_empty() {
                lines.push(Line::Note("Pictures in ~/Pictures/Wallpapers show here".into()));
            }
            let about = "Any picture, in Files; its folder shows here too";
            lines.push(row("Choose a picture…", about, Tail::None, Some(Act::Wallpaper)));
            let looks = ["Liquid", "Solid", "Minimal"].map(String::from).to_vec();
            lines.push(label_line("Glass"));
            lines.push(Line::Choice {
                options: looks,
                chosen: doc.choice("Look"),
                to: Pick::Setting("Look"),
            });
            lines.push(label_line("Tone"));
            lines.push(Line::Choice {
                options: ["Dark", "Light"].map(String::from).to_vec(),
                chosen: doc.choice("Tone"),
                to: Pick::Setting("Tone"),
            });
            lines.push(label_line("Accent"));
            lines.push(Line::Swatches {
                colors: doc.colors("Accent"),
                chosen: Some(doc.choice("Accent")),
            });
            lines.extend(slider(doc, "Jelly", icons::LOCK, "Jelly — how much things wobble"));
            lines.extend(slider(doc, "Corners", icons::WINDOW, "Corners"));
            lines.extend(slider(doc, "Gap between windows", icons::DECK, "Gap between windows"));
            lines.push(Line::Sep);
            lines.push(switch(doc, "The master in the middle", "On an empty workspace"));
            lines.push(switch(doc, "Hot corner", "Top left opens the overview"));
        }
        1 => lines = own(wifi(world.radios)),
        2 => lines = own(bluetooth(world.radios)),
        3 => lines = sound_settings(world.system),
        4 => lines = displays_page(doc, world),
        5 => {
            lines.extend(slider(doc, "Key repeat", icons::RUN, "Key repeat"));
            lines.extend(slider(doc, "Repeat after", icons::RUN, "Repeat after"));
            lines.extend(keyboards(doc, world.layouts));
            lines.push(switch(doc, "Tap to click", "Touchpad"));
            lines.push(switch(doc, "Natural scrolling", "Content follows the fingers"));
            lines.push(switch(doc, "Off while typing", "The touchpad rests while keys are typed"));
            lines.push(switch(doc, "Middle click", "Both buttons together"));
            for (speed, acceleration) in
                [("Touchpad speed", "Touchpad acceleration"), ("Mouse speed", "Mouse acceleration")]
            {
                lines.extend(slider(doc, speed, icons::RUN, speed));
                lines.push(label_line(acceleration));
                let options = ["Adaptive", "Flat"].map(String::from).to_vec();
                let chosen = doc.choice(acceleration);
                lines.push(Line::Choice { options, chosen, to: Pick::Setting(acceleration) });
            }
        }
        6 => {
            lines.extend(
                own(power(world.system, world.battery))
                    .into_iter()
                    .filter(|l| !matches!(l, Line::Buttons(_))),
            );
            lines.extend(minutes(doc, "Lock after", &[5.0, 15.0, 30.0, 0.0]));
            lines.push(switch(doc, "Lock before sleep", "Ask for the password on waking"));
            lines.push(Line::Buttons(leave()));
        }
        7 => lines = default_apps(doc, world),
        8 => lines = date_and_time(world),
        9 => lines = shortcuts(doc),
        10 => {
            let about = "Only urgent notices show; the rest wait in the list";
            lines.push(row("Do not disturb", about, Tail::Switch(world.quiet), Some(Act::Quiet)));
        }
        _ => {
            lines.push(Line::Big {
                text: format!("Jelly {}", env!("JELLY_VERSION")),
                about: "A desktop that feels alive".into(),
            });
            for (what, value) in world.about {
                lines.push(row(what, "", Tail::Text(value.clone()), None));
            }
            let about = "To paste where someone helps you";
            lines.push(row("Copy system info", about, Tail::None, Some(Act::CopyInfo)));
            // Builds the newest Jelly: the shell starts anew at once, a new
            // compositor when Jelly restarts. Says how it goes here and on
            // the island, and once at a time.
            let update = world.update;
            let act = match update {
                Update::Restart => Some(Act::Restart),
                _ => (!update.running()).then_some(Act::Update),
            };
            lines.push(row("Update Jelly", update.words(), Tail::None, act));
            let check = (!update.running()).then_some(Act::CheckUpdate);
            lines.push(row("Check for updates", "Looks without installing", Tail::None, check));
            let log = crate::update::log_path().filter(|_| matches!(update, Update::Failed(_)));
            if let Some(log) = log {
                let open = Act::Run(format!("xdg-open '{}'", log.display()));
                lines.push(row("Show the log", "What the update did", Tail::None, Some(open)));
            }
        }
    }
    lines
}

/// "20:00" from minutes after midnight.
fn clock(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The monitors to arrange and set, then the light of the screen.
fn displays_page(doc: &Doc, world: &World) -> Vec<Line> {
    let d = world.displays;
    let mut lines = Vec::new();
    let holding = crate::awake::reasons();
    if !holding.is_empty() {
        lines.push(Line::Note(format!("Kept awake by {}", holding.join(", ")).into()));
    }
    if d.screens.is_empty() {
        lines.push(Line::Note("Asking Jelly about the monitors…".into()));
    }
    if let Some(info) = d.screens.get(d.chosen) {
        let at = d.chosen;
        let wanted = d.wanted(at);
        lines.push(Line::Arrange { tiles: d.tiles(None), chosen: at });
        if d.screens.len() > 1 {
            let hint = "Drag a display, or Shift+arrows; Enter puts the bar on it";
            lines.push(Line::Note(hint.into()));
        }
        let name = match displays::label(info) {
            label if label == info.name => label,
            label => format!("{label} · {}", info.name),
        };
        lines.push(Line::Head { title: name, value: None, switch: None });
        let modes = &info.details.modes;
        let now = d.mode(at);
        let size = now.map_or((0, 0), |m| (m.width, m.height));
        let shown = now.map_or("unknown".to_string(), |m| format!("{} × {}", m.width, m.height));
        let sizes = Act::Screen(Do::Sizes);
        lines.push(row("Resolution", "", Tail::Text(shown), Some(sizes)));
        if d.sizes_open {
            for (w, h, preferred) in displays::sizes(modes) {
                let tail = if (w, h) == size { Tail::Check } else { Tail::None };
                let about = if preferred { "preferred" } else { "" };
                lines.push(row(
                    format!("{w} × {h}"),
                    about,
                    tail,
                    Some(Act::Screen(Do::Size(w, h))),
                ));
            }
        }
        let rates = displays::rates(modes, size);
        if !rates.is_empty() {
            let rate = now.map_or(0, |m| m.refresh);
            let chosen = rates.iter().position(|r| *r == rate).unwrap_or(0);
            let options = rates.iter().map(|r| displays::rate_label(*r)).collect();
            lines.push(label_line("Refresh rate"));
            lines.push(Line::Choice { options, chosen, to: Pick::Refresh(rates) });
        }
        let scale = wanted.scale.unwrap_or(1.0);
        let scales = displays::scales(scale);
        let chosen = scales.iter().position(|s| (s - scale).abs() < 0.005).unwrap_or(0);
        let options = scales.iter().map(|s| format!("{}%", (s * 100.0).round())).collect();
        lines.push(label_line("Scale"));
        lines.push(Line::Choice { options, chosen, to: Pick::Scale(scales) });
        let turn = wanted.transform.unwrap_or_default();
        lines.push(label_line("Rotation"));
        lines.push(Line::Choice {
            options: ["Normal", "90°", "180°", "270°"].map(String::from).to_vec(),
            chosen: displays::TURNS.iter().position(|t| *t == turn).unwrap_or(0),
            to: Pick::Rotation,
        });
        if info.details.vrr_supported {
            let on = wanted.vrr.unwrap_or(false);
            let about = "The refresh follows fullscreen games and video";
            lines.push(row(
                "Adaptive sync",
                about,
                Tail::Switch(on),
                Some(Act::Screen(Do::Vrr(!on))),
            ));
        }
        let on = d.on(at);
        let last = d.last_on(at);
        let about = if last { "The last display on stays on" } else { "" };
        let act = (!last).then_some(Act::Screen(Do::Use(!on)));
        lines.push(row("Use this display", about, Tail::Switch(on), act));
        let primary = info.details.primary;
        let act = (!primary && on).then_some(Act::Screen(Do::Primary));
        let about = "The bar and the island, when only one display has them";
        lines.push(row("Show the bar here", about, Tail::Switch(primary), act));
        // Always there, so nothing below moves as changes come and go.
        let waiting: Vec<String> = d
            .staged
            .keys()
            .filter_map(|name| d.screens.iter().find(|s| s.name == *name).map(displays::label))
            .collect();
        let (note, buttons) = match () {
            _ if d.trying.is_some() => (
                "Keep these settings? (Enter in the prompt)".to_string(),
                [(icons::CHECK, "Keep", Do::Keep), (icons::UNDO, "Revert", Do::Revert)],
            ),
            _ => {
                let note = match (&d.said, waiting.is_empty()) {
                    (_, false) => format!("Waiting to be tried: {}", waiting.join(", ")),
                    (Some(said), true) => said.clone(),
                    (None, true) => "Size, rate, scale, rotation and place are tried first".into(),
                };
                (note, [(icons::CHECK, "Apply", Do::Apply), (icons::UNDO, "Undo", Do::Undo)])
            }
        };
        lines.push(Line::Note(note));
        lines.push(Line::Buttons(
            buttons
                .into_iter()
                .map(|(icon, words, what)| (icon, words, Act::Screen(what)))
                .collect(),
        ));
        lines.push(Line::Sep);
    }
    if let Some(level) = world.system.brightness {
        lines.push(label_line("Brightness"));
        lines.push(Line::Slider { icon: icons::SUN, level, to: Slide::Brightness });
    }
    let (from, to) = (doc.night_time(true), doc.night_time(false));
    let about = format!("Warmer colours from {} to {}", clock(from), clock(to));
    lines.push(switch(doc, "Night light", &about));
    for (from, words, minutes) in [(true, "Night light from", from), (false, "Night light to", to)]
    {
        lines.push(Line::Label(format!("{words} · {}", clock(minutes))));
        let level = minutes as f32 / (24.0 * 60.0);
        lines.push(Line::Slider { icon: icons::CLOCK, level, to: Slide::Night(from) });
    }
    lines.extend(slider(doc, "Warmth", icons::SUN, "Warmth"));
    lines.extend(minutes(doc, "Screen off after", &[5.0, 10.0, 30.0, 0.0]));
    lines.push(label_line("When the lid closes"));
    lines.push(Line::Choice {
        options: ["Suspend", "Lock", "Turn the screen off", "Nothing"].map(String::from).to_vec(),
        chosen: doc.choice("When the lid closes"),
        to: Pick::Setting("When the lid closes"),
    });
    lines
}

/// Ways to switch layouts, as xkb options, and as people say them.
const SWITCHES: &[&str] = &["grp:alt_shift_toggle", "grp:ctrl_space_toggle", "grp:caps_toggle"];

/// The keyboard layouts in use, a way to add one, and the key between them.
fn keyboards(doc: &Doc, known: &[(String, String)]) -> Vec<Line> {
    let mut lines = vec![label_line("Layouts")];
    let layouts = doc.layouts();
    let name = |code: &str| known.iter().find(|(c, _)| c == code).map(|(_, n)| n.clone());
    for (at, (layout, variant)) in layouts.iter().enumerate() {
        let title = name(layout).unwrap_or_else(|| layout.clone());
        let code =
            if variant.is_empty() { layout.clone() } else { format!("{layout} · {variant}") };
        // The last one stays: without any, xkb picks one itself.
        let gone = (layouts.len() > 1).then_some(Act::Unlayout(at));
        let tail = if gone.is_some() { Tail::Text("Remove".into()) } else { Tail::None };
        lines.push(row(title, code, tail, gone));
    }
    if layouts.is_empty() {
        lines.push(Line::Note("The usual one, English (US)".into()));
    }
    lines.push(row("Add a layout…", "", Tail::None, Some(Act::Type(Typing::Layout))));
    if layouts.len() > 1 {
        let chosen = doc.switch().and_then(|s| SWITCHES.iter().position(|w| *w == s));
        let options = ["Alt+Shift", "Ctrl+Space", "Caps Lock"].map(String::from).to_vec();
        lines.push(label_line("Switch layouts with"));
        // None chosen yet: none is marked, and the first press sets one.
        let to = Pick::Switch(SWITCHES);
        lines.push(Line::Choice { options, chosen: chosen.unwrap_or(usize::MAX), to });
    }
    lines
}

/// Layouts whose name or code has the words typed, the best first.
pub fn find_layouts<'a>(known: &'a [(String, String)], typed: &str) -> Vec<&'a (String, String)> {
    let typed = typed.to_lowercase();
    let mut found: Vec<_> = known
        .iter()
        .filter(|(code, name)| code.starts_with(&typed) || name.to_lowercase().contains(&typed))
        .collect();
    found.sort_by_key(|(code, name)| (*code != typed, !name.to_lowercase().starts_with(&typed)));
    found.truncate(8);
    found
}

/// Every output and input with its own volume, a test for each kind, and
/// the apps playing.
fn sound_settings(system: &System) -> Vec<Line> {
    let mut lines = Vec::new();
    if !system.loaded {
        return vec![Line::Note("looking…".into())];
    }
    lines.extend(system.trouble.clone().map(Line::Note));
    let kinds = [
        ("Output", &system.sinks, icons::SPEAKER, TEST_SOUND),
        ("Input", &system.sources, icons::MIC, TEST_MIC),
    ];
    for (kind, devices, icon, test) in kinds {
        lines.push(label_line(kind));
        for device in devices {
            let about = if device.default { "in use" } else { "" };
            let tail = if device.default { Tail::Check } else { Tail::None };
            let act = Act::Change(format!("wpctl set-default {}", device.id));
            lines.push(row(&device.name, about, tail, Some(act)));
            if let Some((level, muted)) = device.volume {
                let icon = if muted { icons::MUTED } else { icon };
                lines.push(Line::Slider { icon, level, to: Slide::Device(device.id) });
            }
        }
        if devices.is_empty() {
            lines.push(Line::Note(format!("No {} found", kind.to_lowercase())));
            continue;
        }
        let (title, about) = match kind {
            "Output" => ("Play a test sound", "On the output in use"),
            _ => ("Test the microphone", "Records three seconds and plays them back"),
        };
        lines.push(row(title, about, Tail::None, Some(Act::Change(test.into()))));
    }
    if !system.streams.is_empty() {
        lines.push(label_line("Apps"));
    }
    for stream in &system.streams {
        lines.push(label_line(&stream.name));
        let icon = if stream.muted { icons::MUTED } else { icons::SPEAKER };
        lines.push(Line::Slider { icon, level: stream.level, to: Slide::Stream(stream.id) });
    }
    lines
}

const TEST_SOUND: &str = "pw-play /usr/share/sounds/freedesktop/stereo/audio-test-signal.oga \
    || pw-play /usr/share/sounds/freedesktop/stereo/bell.oga";
const TEST_MIC: &str = "f=${XDG_RUNTIME_DIR:-/tmp}/jelly-mic.wav; \
    timeout 3 pw-record \"$f\"; pw-play \"$f\"; rm -f \"$f\"";

/// The desktop file of Jelly's Files.
const FILES_ID: &str = "jelly-files.desktop";

/// The app for each kind of file, among those that say they open it.
fn default_apps(doc: &Doc, world: &World) -> Vec<Line> {
    let mut lines = Vec::new();
    for (at, (kind, types)) in KINDS.iter().enumerate() {
        lines.push(label_line(kind));
        let now = world.known.defaults.get(types[0]);
        let opens = |app: &&AppEntry| app.mimes.iter().any(|m| m == types[0]);
        let mut any = false;
        // Jelly's own Files hides from launchers (`NoDisplay`), so the apps
        // read leave it out; folders still offer it.
        if types[0] == "inode/directory" {
            any = true;
            let here = now.is_some_and(|id| id == FILES_ID);
            let tail = if here { Tail::Check } else { Tail::None };
            lines.push(row("Files", "Jelly's own", tail, Some(Act::Default(at, FILES_ID.into()))));
        }
        for app in world.apps.iter().filter(|app| app.id != FILES_ID).filter(opens) {
            any = true;
            let here = now.is_some_and(|id| *id == app.id);
            let tail = if here { Tail::Check } else { Tail::None };
            lines.push(row(&app.name, "", tail, Some(Act::Default(at, app.id.clone()))));
        }
        if !any {
            lines.push(Line::Note("No app says it opens these".into()));
        }
    }
    lines.push(label_line("Terminal and launcher"));
    for (key, name) in [("terminal", "Terminal"), ("launcher", "Launcher")] {
        let act = Act::Type(Typing::Command(key));
        lines.push(row(name, doc.command(key), Tail::Text("Change".into()), Some(act)));
    }
    lines
}

fn date_and_time(world: &World) -> Vec<Line> {
    let known = world.known;
    let zone = if known.zone.is_empty() { "not known".to_string() } else { known.zone.clone() };
    let mut lines = vec![label_line("Time zone")];
    lines.push(row(zone, "", Tail::Text("Change".into()), Some(Act::Type(Typing::Zone))));
    if let Some(ntp) = known.ntp {
        let about = "From the network; asks for your password";
        lines.push(row(
            "Set the time automatically",
            about,
            Tail::Switch(ntp),
            Some(Act::Ntp(!ntp)),
        ));
    }
    let twelve = world.clock12;
    let about = if twelve { "9:05" } else { "21:05" };
    lines.push(row("24-hour clock", about, Tail::Switch(!twelve), Some(Act::Clock(!twelve))));
    lines
}

/// Every key, searchable, and the file to change them in.
fn shortcuts(doc: &Doc) -> Vec<Line> {
    let open = "xdg-open \"${JELLY_CONFIG:-$HOME/.config/jelly/config.toml}\"";
    let about = "Keys are changed in [keys]; Jelly reads it at once";
    let mut lines =
        vec![row("Open the config file", about, Tail::None, Some(Act::Run(open.into())))];
    lines.push(Line::Sep);
    for (keys, action) in doc.bindings() {
        lines.push(row(capital(&action), "", Tail::Text(keys), None));
    }
    lines
}

/// A panel's lines inside Settings: without the way to Settings.
fn own(mut lines: Vec<Line>) -> Vec<Line> {
    lines.retain(|l| !matches!(l, Line::Row { act: Some(Act::Settings(_)), .. }));
    if lines.last() == Some(&Line::Sep) {
        lines.pop();
    }
    lines
}

/// Letters and digits only, small: "wifi" finds "Wi-Fi".
fn plain(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What the words typed find on every page, each page's name over what it
/// found there. A label finds the control under it.
pub fn search<'a>(pages: impl Iterator<Item = (&'a str, Vec<Line>)>, query: &str) -> Vec<Line> {
    let query = plain(query);
    let hit = |text: &str| plain(text).contains(&query);
    let mut found = Vec::new();
    for (name, lines) in pages {
        let mut here = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            match &lines[at] {
                Line::Label(text) if hit(text) => {
                    here.push(lines[at].clone());
                    if let Some(next) = lines.get(at + 1).filter(|l| l.stops() > 0) {
                        here.push(next.clone());
                        at += 1;
                    }
                }
                Line::Row { title, about, .. } if hit(title) || hit(about) => {
                    here.push(lines[at].clone())
                }
                Line::Head { title, .. } if hit(title) => here.push(lines[at].clone()),
                _ => {}
            }
            at += 1;
        }
        if here.is_empty() {
            continue;
        }
        // The page's own heading says its name already.
        if !matches!(here.first(), Some(Line::Head { title, .. }) if title == name) {
            found.push(Line::Head { title: name.into(), value: None, switch: None });
        }
        found.extend(here);
    }
    if found.is_empty() {
        found.push(Line::Note("Nothing found".into()));
    }
    found
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// This computer, read once.
pub fn about() -> Vec<(String, String)> {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let os = read("/etc/os-release");
    let os = os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).unwrap_or("Linux");
    let cpu = read("/proc/cpuinfo");
    let cpu = cpu
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .map(|l| l.trim_start_matches([' ', '\t', ':']));
    let memory = read("/proc/meminfo");
    let memory = memory
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|kb| kb.trim().trim_end_matches(" kB").parse::<f64>().ok())
        .map(|kb| format!("{:.0} GB", kb / 1024.0 / 1024.0));
    [
        Some(("System".to_string(), os.trim_matches('"').to_string())),
        Some(("Kernel".into(), read("/proc/sys/kernel/osrelease").trim().to_string())),
        cpu.map(|cpu| ("Processor".into(), cpu.to_string())),
        memory.map(|memory| ("Memory".into(), memory)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::{Network, Wifi};

    fn net(ssid: &str, signal: u8, secure: bool, active: bool, known: bool) -> Network {
        let security = if secure { Security::Psk } else { Security::Open };
        Network { ssid: ssid.into(), signal, security, active, known }
    }

    fn wifi_of(networks: Vec<Network>) -> Radios {
        let wifi = Wifi { on: true, networks, ..Wifi::default() };
        Radios { loaded: true, wifi: Some(wifi), ..Default::default() }
    }

    fn bars_of(tail: &Tail) -> &Tail {
        match tail {
            Tail::More(inner, _) => inner,
            tail => tail,
        }
    }

    #[test]
    fn wifi_has_a_switch_and_bars() {
        let radios = wifi_of(vec![
            net("Home", 90, true, true, true),
            net("Cafe", 40, false, false, false),
            net("Lab", 10, true, false, false),
        ]);
        let lines = wifi(&radios);
        assert_eq!(
            lines[0],
            Line::Head {
                title: "Wi-Fi".into(),
                value: None,
                switch: Some((true, Act::Radio(Job::WifiPower(false))))
            }
        );
        let Line::Row { tail, about, act, .. } = &lines[1] else { panic!() };
        assert_eq!((bars_of(tail), about.as_str()), (&Tail::Bars(4, false), "connected"));
        assert_eq!(act, &Some(Act::Radio(Job::Leave("Home".into()))));
        let Line::Row { tail, act, .. } = &lines[3] else { panic!() };
        assert_eq!(bars_of(tail), &Tail::Bars(1, true), "a lock when it wants a password");
        let ask = Question::Password { ssid: "Lab".into(), hidden: false, again: false };
        assert_eq!(act, &Some(Act::Ask(ask.clone())));

        let asking = Radios { question: Some(ask), ..radios.clone() };
        let Line::Ask { field, .. } = &wifi(&asking)[4] else { panic!("asked under its row") };
        assert_eq!(field, &Field::Text { secret: true });

        let off = Radios {
            loaded: true,
            wifi: Some(Wifi { on: false, ..Wifi::default() }),
            ..Default::default()
        };
        assert_eq!(wifi(&off)[1], Line::Note("Wi-Fi is off".into()));

        let failed = Radios { trouble: Some("wrong password".into()), ..off.clone() };
        assert_eq!(wifi(&failed)[1], Line::Note("wrong password".into()));
        let busy = Radios { job: Some(Job::WifiPower(true)), ..failed };
        let Line::Head { value, .. } = &wifi(&busy)[0] else { panic!() };
        assert_eq!(value.as_deref(), Some("working…"));
    }

    #[test]
    fn a_running_job_keeps_every_line_where_it_was() {
        use crate::radio::{Bluetooth, Device};
        let radios =
            wifi_of(vec![net("Home", 90, true, false, true), net("Lab", 10, true, false, false)]);
        let join = Job::Join { ssid: "Home".into(), password: None, hidden: false };
        let busy = Radios { job: Some(join), ..radios.clone() };
        let (idle, working) = (wifi(&radios), wifi(&busy));
        let heights =
            |lines: &[Line]| lines.iter().map(crate::controls::height).collect::<Vec<_>>();
        assert_eq!(heights(&idle), heights(&working), "no line comes, goes or moves");
        let Line::Row { about, .. } = &working[1] else { panic!() };
        assert_eq!(about, "joining…", "the row says what it does");
        let Line::Head { switch, .. } = &working[0] else { panic!() };
        assert!(switch.is_some(), "the switch stays while it works");

        let device = Device {
            name: "Buds".into(),
            address: "AA".into(),
            paired: true,
            named: true,
            ..Device::default()
        };
        let radios = Radios {
            loaded: true,
            bluetooth: Some(Bluetooth { on: true, devices: vec![device], ..Bluetooth::default() }),
            ..Default::default()
        };
        let busy = Radios { job: Some(Job::Connect("AA".into())), ..radios.clone() };
        assert_eq!(heights(&bluetooth(&radios)), heights(&bluetooth(&busy)));
    }

    #[test]
    fn bluetooth_lists_mine_then_nearby_and_hides_the_nameless() {
        use crate::radio::{Bluetooth, Device};
        let device = |address: &str, paired: bool, named: bool| Device {
            name: address.into(),
            address: address.into(),
            paired,
            named,
            ..Device::default()
        };
        let devices = vec![
            device("Buds", true, true),
            device("Phone", false, true),
            device("AA-BB", false, false),
        ];
        let radios = Radios {
            loaded: true,
            bluetooth: Some(Bluetooth {
                on: true,
                scanning: true,
                devices,
                ..Bluetooth::default()
            }),
            ..Default::default()
        };
        let lines = bluetooth(&radios);
        let titles: Vec<&str> = lines
            .iter()
            .filter_map(|l| match l {
                Line::Row { title, .. } | Line::Label(title) => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            titles,
            [
                "My devices",
                "Buds",
                "Nearby",
                "Phone",
                "Show 1 without a name",
                "Bluetooth settings…"
            ]
        );
        let all = bluetooth(&Radios { unnamed: true, ..radios.clone() });
        assert!(all.iter().any(|l| matches!(l, Line::Row { title, .. } if title == "AA-BB")));
        let details = details(&radios, &Detail::Device("Buds".into()));
        assert!(
            details
                .iter()
                .any(|l| matches!(l, Line::Row { act: Some(Act::Radio(Job::Remove(_))), .. }))
        );
    }

    #[test]
    fn sound_has_sliders_for_all_and_each_app() {
        use crate::system::{Sink, Stream};
        let system = System {
            loaded: true,
            sinks: vec![Sink { id: 67, name: "Speakers".into(), default: true, volume: None }],
            volume: Some((0.45, false)),
            mic: Some((0.3, true)),
            streams: vec![Stream { id: 9, name: "Firefox".into(), level: 0.8, muted: false }],
            ..Default::default()
        };
        let lines = sound(&system);
        let sliders: Vec<&Slide> = lines
            .iter()
            .filter_map(|l| if let Line::Slider { to, .. } = l { Some(to) } else { None })
            .collect();
        assert_eq!(sliders, [&Slide::Volume, &Slide::Stream(9), &Slide::Mic]);
        assert!(lines.contains(&Line::Label("Microphone · muted".into())));
        let Line::Head { value, .. } = &lines[0] else { panic!() };
        assert_eq!(value.as_deref(), Some("45%"));
    }

    #[test]
    fn power_lists_saver_to_performance() {
        let system = System {
            profiles: vec![
                ("performance".into(), false),
                ("balanced".into(), true),
                ("power-saver".into(), false),
            ],
            battery_left: Some("3 h left".into()),
            ..Default::default()
        };
        let lines = power(&system, Some(Battery { level: 0.87, charging: false }));
        assert_eq!(lines[0], Line::Big { text: "87%".into(), about: "3 h left".into() });
        let Line::Choice { options, chosen, to } = &lines[1] else { panic!() };
        assert_eq!(options, &["Saver", "Balanced", "Performance"]);
        assert_eq!(*chosen, 1);
        assert_eq!(
            to,
            &Pick::Profile(vec!["power-saver".into(), "balanced".into(), "performance".into()])
        );
        let out = lines.iter().find(|line| matches!(line, Line::Buttons(_))).unwrap();
        assert_eq!(out.stops(), 5, "five ways out");
        let more = lines.last().unwrap();
        assert!(matches!(more, Line::Row { act: Some(Act::Settings(6)), .. }), "and the settings");
    }

    #[test]
    fn about_offers_an_update() {
        let doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            update: &Update::Idle,
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            displays: &Displays::default(),
        };
        let about = PAGES.iter().position(|(_, name, _)| *name == "About").unwrap();
        let lines = settings(about, &doc, &world);
        let update = |l: &Line| matches!(l, Line::Row { act: Some(Act::Update), .. });
        assert!(lines.iter().any(update), "an update row on About");
        // A second press while it runs starts nothing.
        let running = Update::Building(Some((3, 9)));
        let lines = settings(about, &doc, &World { update: &running, ..world });
        let row =
            lines.iter().find(|l| matches!(l, Line::Row { title, .. } if title == "Update Jelly"));
        assert!(
            matches!(row, Some(Line::Row { act: None, about, .. }) if about.contains("3 of 9"))
        );
        // Installed, with a new compositor: the row restarts Jelly.
        let lines =
            settings(about, &doc, &World { update: &Update::Restart, battery: None, ..world });
        assert!(lines.iter().any(|l| matches!(l, Line::Row { act: Some(Act::Restart), .. })));
    }

    #[test]
    fn the_wallpaper_in_use_is_marked_even_from_elsewhere() {
        let mut doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let walls = ["/w/a.jpg".into(), "/w/b.png".into()];
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            walls: &walls,
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            update: &Update::Idle,
            displays: &Displays::default(),
        };
        let pictures = |doc: &Doc| {
            let lines = settings(0, doc, &world);
            let found = lines.into_iter().find_map(|l| match l {
                Line::Pictures { pictures, chosen } => Some((pictures, chosen)),
                _ => None,
            });
            found.unwrap()
        };
        let (all, chosen) = pictures(&doc);
        assert_eq!((all.len(), chosen), (3, Some(0)), "Jelly's own first, and in use");
        doc.set_wallpaper(Some(std::path::Path::new("/w/b.png"))).unwrap();
        assert_eq!(pictures(&doc).1, Some(2));
        doc.set_wallpaper(Some(std::path::Path::new("/else/c.jpg"))).unwrap();
        let (all, chosen) = pictures(&doc);
        assert_eq!((all.len(), chosen), (4, Some(1)));
    }

    #[test]
    fn layouts_are_listed_found_and_switched() {
        let known = [("us".into(), "English (US)".into()), ("de".into(), "German".into())];
        let one = Doc::parse("[keyboard]\nlayout = 'de'\n").unwrap();
        let lines = keyboards(&one, &known);
        let Line::Row { title, act, .. } = &lines[1] else { panic!() };
        assert_eq!((title.as_str(), act), ("German", &None), "the last stays");
        assert!(!lines.iter().any(|l| matches!(l, Line::Choice { .. })), "one: nothing to switch");
        let two = Doc::parse("[keyboard]\nlayout = 'us,de'\n").unwrap();
        let lines = keyboards(&two, &known);
        assert!(matches!(&lines[2], Line::Row { act: Some(Act::Unlayout(1)), .. }));
        assert!(matches!(lines.last(), Some(Line::Choice { chosen: usize::MAX, .. })));
        let codes =
            |typed| find_layouts(&known, typed).iter().map(|l| l.0.clone()).collect::<Vec<_>>();
        assert_eq!(codes("ger"), ["de"]);
        assert_eq!(codes("us"), ["us"]);
        assert_eq!(codes("e"), ["us", "de"]);
    }

    #[test]
    fn search_finds_settings_on_every_page() {
        let doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            update: &Update::Idle,
            displays: &Displays::default(),
        };
        let all = || (0..PAGES.len()).map(|page| (PAGES[page].1, settings(page, &doc, &world)));
        let found = search(all(), "tap");
        assert_eq!(found[0], Line::Head { title: "Keyboard".into(), value: None, switch: None });
        assert!(
            matches!(&found[1], Line::Row { title, tail: Tail::Switch(_), .. } if title == "Tap to click")
        );
        assert_eq!(found.len(), 2, "{found:?}");
        // A label brings its control, and "wifi" finds "Wi-Fi".
        let found = search(all(), "accent");
        assert!(matches!(found[2], Line::Swatches { .. }), "{found:?}");
        assert!(matches!(&search(all(), "wifi")[0], Line::Head { title, .. } if title == "Wi-Fi"));
        assert_eq!(search(all(), "zebra"), [Line::Note("Nothing found".into())]);
    }

    #[test]
    fn folders_can_open_in_jelly_files() {
        let doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let mut known = Known::default();
        known.defaults.insert("inode/directory".into(), FILES_ID.into());
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            update: &Update::Idle,
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &known,
            quiet: false,
            clock12: false,
            displays: &Displays::default(),
        };
        let lines = default_apps(&doc, &world);
        let files = lines.iter().find(
            |l| matches!(l, Line::Row { act: Some(Act::Default(_, id)), .. } if id == FILES_ID),
        );
        assert!(matches!(files, Some(Line::Row { tail: Tail::Check, .. })), "{lines:?}");
    }

    #[test]
    fn settings_has_no_way_to_itself() {
        let doc = Doc::parse("").unwrap();
        let radios = Radios {
            loaded: true,
            wifi: Some(Wifi { on: true, ..Default::default() }),
            ..Default::default()
        };
        let system = System { loaded: true, ..Default::default() };
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            update: &Update::Idle,
            displays: &Displays::default(),
        };
        for page in 0..PAGES.len() {
            let lines = settings(page, &doc, &world);
            let link = |l: &Line| matches!(l, Line::Row { act: Some(Act::Settings(_)), .. });
            assert!(!lines.iter().any(link), "{}", PAGES[page].1);
        }
        assert!(
            wifi(&radios)
                .iter()
                .any(|l| matches!(l, Line::Row { act: Some(Act::Settings(1)), .. }))
        );
    }

    #[test]
    fn one_display_has_no_hint_and_cannot_be_turned_off() {
        use jelly_core::ipc::{MonitorDetails, OutputInfo};
        let doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let mut displays = Displays::default();
        let mode = jelly_core::outputs::ModeInfo {
            width: 1920,
            height: 1080,
            refresh: 59_940,
            preferred: true,
        };
        displays.heard(vec![OutputInfo {
            name: "eDP-1".into(),
            focused: true,
            workspace: 1,
            rect: [0, 0, 1920, 1080],
            on: true,
            refresh: 59_940,
            covered: false,
            full_glass: false,
            details: MonitorDetails {
                modes: vec![mode],
                mode: Some(mode),
                scale: 1.0,
                enabled: true,
                builtin: true,
                primary: true,
                ..MonitorDetails::default()
            },
        }]);
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &[],
            update: &Update::Idle,
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            displays: &displays,
        };
        let lines = displays_page(&doc, &world);
        assert!(matches!(&lines[0], Line::Arrange { tiles, .. } if tiles.len() == 1));
        assert!(!matches!(&lines[1], Line::Note(_)), "no hint to arrange one: {:?}", lines[1]);
        let used = lines.iter().find_map(|l| match l {
            Line::Row { title, act, about, .. } if title == "Use this display" => {
                Some((act, about))
            }
            _ => None,
        });
        assert_eq!(used, Some((&None, &"The last display on stays on".to_string())));
        let rates = lines.iter().find_map(|l| match l {
            Line::Choice { options, to: Pick::Refresh(_), .. } => Some(options.clone()),
            _ => None,
        });
        assert_eq!(rates, Some(vec!["59.94 Hz".to_string()]));
        // Search finds the rows of this page.
        let all = || (0..PAGES.len()).map(|page| (PAGES[page].1, settings(page, &doc, &world)));
        for words in ["refresh", "rotation", "lid", "warmth", "resolution", "night light from"] {
            let found = search(all(), words);
            assert!(
                matches!(&found[0], Line::Head { title, .. } if title == "Displays"),
                "{words}: {found:?}"
            );
        }
    }

    #[test]
    fn every_settings_page_has_something_to_change() {
        let doc = Doc::parse("").unwrap();
        let (radios, system) = (Radios::default(), System::default());
        let about = about();
        let world = World {
            radios: &radios,
            system: &system,
            battery: None,
            about: &about,
            update: &Update::Idle,
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            displays: &Displays::default(),
        };
        for (page, (_, name, _)) in PAGES.iter().enumerate() {
            let lines = settings(page, &doc, &world);
            let stops: usize = lines.iter().map(Line::stops).sum();
            let reading = matches!(*name, "About" | "Wi-Fi" | "Bluetooth" | "Sound");
            assert!(reading || stops > 0, "{name} has nothing to change");
            assert!(!lines.is_empty(), "{name} is empty");
        }
    }
}
