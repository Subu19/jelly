//! What the panels and the settings hold, as plain data: switches, sliders,
//! choices and rows. `controls.rs` draws them and makes them work.

use jelly_core::desktop::Action;

use crate::{
    device::Battery,
    notices::Notice,
    radio::{Field, Job, OTHER, Question, Radios, Security},
    settings::Doc,
    system::System,
    theme::icons,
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
    /// Opens the settings sheet on this page.
    Settings(usize),
    /// Flips a switch of the settings, by its label.
    Flip(&'static str),
}

/// What a slider moves.
#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Volume,
    Mic,
    Stream(u32),
    Brightness,
    /// A setting, by its label.
    Setting(&'static str),
}

/// What a choice picks.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// Power profiles, by name.
    Profile(Vec<String>),
    /// A setting with a list of values, by its label.
    Setting(&'static str),
    /// Minutes of a setting; 0 is never.
    Minutes(&'static str, &'static [f64]),
    /// The size of things on this monitor.
    Scale(String),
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
}

impl Line {
    /// How many places the keys can stop on it.
    pub fn stops(&self) -> usize {
        match self {
            Line::Head { switch: Some(_), .. } => 1,
            Line::Row { act: Some(_), .. } => 1,
            Line::Slider { .. } | Line::Choice { .. } | Line::Swatches { .. } => 1,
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
    (icons::PICTURE, "Look", "How glass and motion feel"),
    (icons::WIFI, "Wi-Fi", "Networks around you"),
    (icons::BLUETOOTH, "Bluetooth", "Your devices"),
    (icons::SPEAKER, "Sound", "Output, input and apps"),
    (icons::SUN, "Display", "Brightness, size and night light"),
    (icons::DECK, "Keyboard", "Typing, touchpad and shortcuts"),
    (icons::CHARGE, "Power", "Battery, sleep and locking"),
    (icons::SETTINGS, "About", "This computer"),
];

/// What the settings read besides the config.
pub struct World<'a> {
    pub radios: &'a Radios,
    pub system: &'a System,
    pub battery: Option<Battery>,
    /// The monitor in use.
    pub monitor: Option<&'a str>,
    pub about: &'a [(String, String)],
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

pub const SCALES: &[f64] = &[1.0, 1.25, 1.5, 2.0];

pub fn settings(page: usize, doc: &Doc, world: &World) -> Vec<Line> {
    let mut lines = Vec::new();
    match page {
        0 => {
            let looks = ["Liquid", "Solid", "Minimal"].map(String::from).to_vec();
            lines.push(label_line("Glass"));
            lines.push(Line::Choice {
                options: looks,
                chosen: doc.choice("Look"),
                to: Pick::Setting("Look"),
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
        1 => lines = wifi(world.radios),
        2 => lines = bluetooth(world.radios),
        3 => lines = sound(world.system),
        4 => {
            if let Some(level) = world.system.brightness {
                lines.push(label_line("Brightness"));
                lines.push(Line::Slider { icon: icons::SUN, level, to: Slide::Brightness });
            }
            if let Some(monitor) = world.monitor {
                let now = doc.scale(monitor);
                let chosen = SCALES.iter().position(|s| (s - now).abs() < 0.01).unwrap_or(0);
                let options = SCALES.iter().map(|s| format!("{:.0}%", s * 100.0)).collect();
                lines.push(Line::Label(format!("Size on {monitor}")));
                lines.push(Line::Choice { options, chosen, to: Pick::Scale(monitor.to_string()) });
            }
            lines.push(Line::Sep);
            lines.push(switch(doc, "Night light", "Warmer colours from 20:00 to 7:00"));
            lines.extend(minutes(doc, "Screen off after", &[5.0, 10.0, 30.0, 0.0]));
        }
        5 => {
            lines.extend(slider(doc, "Key repeat", icons::RUN, "Key repeat"));
            lines.extend(slider(doc, "Repeat after", icons::RUN, "Repeat after"));
            lines.push(switch(doc, "Tap to click", "Touchpad"));
            lines.push(switch(doc, "Natural scrolling", "Content follows the fingers"));
            lines.push(label_line("Keys"));
            let actions = [
                Action::Terminal,
                Action::Launcher,
                Action::Close,
                Action::Overview,
                Action::Fullscreen,
                Action::Float,
                Action::Screenshot,
                Action::Lock,
                Action::Settings,
                Action::Keys,
            ];
            for (keys, word) in doc.hints(&actions) {
                lines.push(row(capital(word), "", Tail::Text(keys), None));
            }
        }
        6 => {
            lines.extend(
                power(world.system, world.battery)
                    .into_iter()
                    .filter(|l| !matches!(l, Line::Buttons(_))),
            );
            lines.extend(minutes(doc, "Lock after", &[5.0, 15.0, 30.0, 0.0]));
            lines.push(switch(doc, "Lock before sleep", "Ask for the password on waking"));
            lines.push(Line::Buttons(leave()));
        }
        _ => {
            lines.push(Line::Big {
                text: "Jelly 0.1".into(),
                about: "A desktop that feels alive".into(),
            });
            for (what, value) in world.about {
                lines.push(row(what, "", Tail::Text(value.clone()), None));
            }
            // Builds the newest Jelly and starts it again, windows and all
            // closing; it says how it goes in notices.
            let update = Some(Act::Run("jelly-update".into()));
            lines.push(row(
                "Update Jelly",
                "Get the newest version and restart",
                Tail::None,
                update,
            ));
        }
    }
    lines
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
            sinks: vec![Sink { id: 67, name: "Speakers".into(), default: true }],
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
        let world =
            World { radios: &radios, system: &system, battery: None, monitor: None, about: &[] };
        let about = PAGES.iter().position(|(_, name, _)| *name == "About").unwrap();
        let lines = settings(about, &doc, &world);
        let update =
            |l: &Line| matches!(l, Line::Row { act: Some(Act::Run(c)), .. } if c == "jelly-update");
        assert!(lines.iter().any(update), "an update row on About");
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
            monitor: Some("eDP-1"),
            about: &about,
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
