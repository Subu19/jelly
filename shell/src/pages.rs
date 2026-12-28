//! What the panels and the settings hold, as plain data: switches, sliders,
//! choices and rows. `controls.rs` draws them and makes them work.

use crate::{
    apps::AppEntry,
    device::Battery,
    displays::{self, Displays, Tile},
    known::{KINDS, Known},
    mic::{self, Tier},
    notices::Notice,
    radio::{Field, Job, OTHER, Question, Radios, Security},
    settings::Doc,
    system::System,
    theme::{AMBER, HONEY, LEAF, LILAC, MINT, ROSE, SKY, SLATE, icons},
    update::Update,
};

/// What a press does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Something with Drop and the devices near.
    Near(crate::nearby::Go),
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
    /// Opens a window of every part, to look at and try.
    Parts,
    /// Lets the microphone in use go louder than 100%, or not, and keeps
    /// that for it.
    Boost(bool),
    /// Echo cancelling for the microphone in use, on or off, kept for it.
    Echo(bool),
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
    /// The font of the shell, by family; empty is Jelly's own.
    Font(String),
    /// Jelly's own glass, type, space, font and motion again.
    ResetCustomise,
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
    /// A text to send to the device whose details show.
    Text,
    /// What other devices see this computer as.
    Name,
}

/// What a slider moves.
#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Volume,
    /// The microphone in use; boosted, it goes to 200%.
    Mic(bool),
    /// An app, all its streams.
    Stream(Vec<u32>),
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
    /// Who may send to this computer.
    Receive,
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
    /// What the studio mic does to the microphone in use, kept for it.
    Studio,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tail {
    None,
    /// Signal from 0 to 4, and a lock if it wants a password.
    Bars(u8, bool),
    /// The microphone's level as it is heard now; the view listens.
    Meter,
    /// The same after the studio mic: what others hear.
    Heard,
    Check,
    Text(String),
    Switch(bool),
    /// A tail, and a button after it that opens the details.
    More(Box<Tail>, Act),
    /// How far work is, in percent: a thin bar, or a turning ring while
    /// that is not known.
    Progress(Option<u8>),
}

/// What the details of a Wi-Fi or Bluetooth panel are about.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Network(String),
    /// By address.
    Device(String),
    /// A device of Drop's, by fingerprint.
    Near(String),
    /// The hotspot for two devices without a network.
    Direct,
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
    /// An amount. Under a label it is a row with the label's words and
    /// what its ends mean; alone, an icon before it.
    Slider {
        icon: &'static [u8],
        level: f32,
        to: Slide,
        ends: [&'static str; 2],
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
    /// A text as a QR code, for a phone's camera.
    Code(String),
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
    /// The looks as small pictures of the desktop: Liquid, Solid, Minimal.
    Looks(usize),
    /// Where sound plays, as tiles.
    Outputs(Vec<Output>),
    /// The Overview's greeting, the date, and how Jelly's updates stand.
    Hello {
        date: String,
        greeting: String,
        update: String,
        /// Up to date (`Some(true)`), wants something (`Some(false)`).
        good: Option<bool>,
        act: Option<Act>,
    },
    /// A tile of the Overview.
    Glance(Glance),
}

/// A place sound can play.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    pub about: String,
    pub icon: &'static [u8],
    pub chosen: bool,
    pub act: Act,
}

/// What a tile of the Overview shows. A click opens its page; its switch
/// or slider acts at once.
#[derive(Clone, Debug, PartialEq)]
pub enum Glance {
    /// Wi-Fi or Bluetooth, by page: what it is on, and its switch.
    Radio {
        page: usize,
        title: String,
        caption: String,
        switch: Option<(bool, Act)>,
    },
    Sound {
        level: f32,
        muted: bool,
        /// Short names of the outputs, the one in use, and how to choose each.
        outputs: Vec<(String, Act)>,
        chosen: usize,
        /// The apps playing, and how loud.
        apps: Vec<(String, f32)>,
    },
    Battery {
        level: Option<f32>,
        caption: String,
        profile: String,
    },
    Quiet {
        on: bool,
        caption: String,
    },
    Display {
        level: Option<f32>,
        night: String,
    },
    Look {
        name: String,
        colors: Vec<[u8; 3]>,
        chosen: usize,
    },
}

impl Glance {
    /// The page it opens.
    pub fn page(&self) -> usize {
        page(match self {
            Glance::Radio { page: at, .. } => return *at,
            Glance::Sound { .. } => "Sound",
            Glance::Battery { .. } => "Power",
            Glance::Quiet { .. } => "Notifications",
            Glance::Display { .. } => "Displays",
            Glance::Look { .. } => "Appearance",
        })
    }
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
            | Line::Arrange { .. }
            | Line::Looks(_)
            | Line::Outputs(_)
            | Line::Glance(_) => 1,
            // The pictures, and the tile that adds one.
            Line::Pictures { .. } => 2,
            Line::Hello { act: Some(_), .. } => 1,
            Line::Buttons(buttons) => buttons.len(),
            _ => 0,
        }
    }
}

pub(crate) fn row(
    title: impl Into<String>,
    about: impl Into<String>,
    tail: Tail,
    act: Option<Act>,
) -> Line {
    Line::Row { icon: None, title: title.into(), about: about.into(), tail, act }
}

pub(crate) fn label(text: &str) -> Line {
    Line::Label(text.into())
}

/// A slider with an icon before it, as in the panels.
fn level(icon: &'static [u8], level: f32, to: Slide) -> Line {
    Line::Slider { icon, level, to, ends: ["", ""] }
}

/// "strong", for how well a network is heard.
fn strength(percent: u8) -> &'static str {
    match percent {
        67.. => "strong",
        34.. => "good",
        _ => "weak",
    }
}

/// What went wrong with the last job.
fn status(radios: &Radios) -> Option<Line> {
    radios.trouble.clone().map(Line::Note)
}

/// A job runs: said beside the switch, which stays and shows what the job
/// is meant to do. No line comes or goes, so nothing below moves.
fn working(radios: &Radios) -> Option<String> {
    radios.job.as_ref().map(|_| "Working…".into())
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
        let words = if radios.loaded { "Not available on this computer" } else { "Looking…" };
        return vec![Line::Head { title: "Wi-Fi".into(), value: Some(words.into()), switch: None }];
    };
    let active = wifi.networks.iter().find(|n| n.active);
    let state = match (working(radios), active) {
        (Some(working), _) => working,
        _ if !wifi.on => "Off".into(),
        (None, Some(n)) => format!("Connected to {}", n.ssid),
        (None, None) => "On, not connected".into(),
    };
    let head = Line::Head {
        title: "Wi-Fi".into(),
        value: Some(state),
        switch: Some((wifi.on, Act::Radio(Job::WifiPower(!wifi.on)))),
    };
    let mut lines = vec![head];
    lines.extend(status(radios));
    if let Some(page) = &wifi.portal {
        let act = Some(Act::Run(format!("xdg-open {page}")));
        lines.push(row("Sign in to the network", "It wants a sign-in page first", Tail::None, act));
    }
    if wifi.on {
        let network_row = |network: &crate::radio::Network| {
            let ssid = network.ssid.clone();
            let busy = matches!(&radios.job, Some(Job::Join { ssid: s, .. } | Job::Leave(s)) if *s == ssid);
            let (about, act) = if network.active {
                ("Connected", Some(Act::Radio(Job::Leave(ssid.clone()))))
            } else if network.security == Security::Enterprise {
                ("Company login: not supported yet", None)
            } else if network.known || !network.security.needs_password() {
                let join = Job::Join { ssid: ssid.clone(), password: None, hidden: false };
                (if network.known { "Saved" } else { "Open" }, Some(Act::Radio(join)))
            } else {
                let ask = Question::Password { ssid: ssid.clone(), hidden: false, again: false };
                ("Needs a password", Some(Act::Ask(ask)))
            };
            let about = match busy {
                true if network.active => "Leaving…",
                true => "Joining…",
                false => about,
            };
            let lock = network.security.needs_password() && !network.known;
            let tail = Tail::More(
                Box::new(Tail::Bars(bars(network.signal), lock)),
                Act::Details(Detail::Network(ssid)),
            );
            row(&network.ssid, about, tail, act)
        };
        if let Some(network) = active {
            lines.push(label("This network"));
            lines.push(network_row(network));
        }
        lines.push(label(if active.is_some() { "Other networks" } else { "Networks" }));
        lines.extend(wifi.networks.iter().filter(|n| !n.active).map(network_row));
        // Just turned on, it has not looked around yet.
        if wifi.networks.is_empty() && radios.job.is_none() {
            lines.push(Line::Note(
                "No networks in reach. Move closer to one, or join it by name".into(),
            ));
        }
        let hidden = Some(Act::Ask(Question::Hidden));
        lines.push(row(OTHER, "One that does not show its name", Tail::None, hidden));
    } else {
        lines.push(Line::Note("Wi-Fi is off. Turn it on to see the networks around you".into()));
    }
    if wifi.wired.is_some() || !wifi.vpns.is_empty() {
        lines.push(label("Other connections"));
    }
    if let Some(wired) = wifi.wired {
        let about = if wired { "Connected" } else { "No cable plugged in" };
        lines.push(row("Wired", about, Tail::None, None));
    }
    for (name, on) in &wifi.vpns {
        let act = Some(Act::Radio(Job::Vpn(name.clone(), !on)));
        let about = if *on { "VPN · connected" } else { "VPN · off" };
        lines.push(row(name, about, Tail::Switch(*on), act));
    }
    if let Some(hotspot) = &wifi.hotspot {
        lines.push(label("Hotspot"));
        let act = Some(Act::Radio(Job::Hotspot(!hotspot.on)));
        let about = "Share this computer's internet with devices nearby";
        lines.push(row("Hotspot", about, Tail::Switch(hotspot.on), act));
        lines.push(Line::Note(
            if hotspot.shares_wifi {
                "Shares this computer's internet, Wi-Fi or cable."
            } else {
                "Shares a cable's internet. While it is on, this computer's own Wi-Fi is off."
            }
            .into(),
        ));
        if hotspot.on {
            lines.push(row("Network name", "", Tail::Text(hotspot.name.clone()), None));
            lines.push(row("Password", "", Tail::Text(hotspot.password.clone()), None));
        }
    }
    lines.push(Line::Sep);
    let airplane = !wifi.on && radios.bluetooth.as_ref().is_none_or(|b| !b.on);
    let act = Some(Act::Radio(Job::Airplane(!airplane)));
    lines.push(row("Airplane mode", "Wi-Fi and Bluetooth off", Tail::Switch(airplane), act));
    lines.push(row("Wi-Fi settings", "", Tail::None, Some(Act::Settings(page("Wi-Fi")))));
    place(&mut lines, radios, false);
    lines
}

pub fn bluetooth(radios: &Radios) -> Vec<Line> {
    let Some(bluetooth) = &radios.bluetooth else {
        let words = if radios.loaded { "Not available on this computer" } else { "Looking…" };
        return vec![Line::Head {
            title: "Bluetooth".into(),
            value: Some(words.into()),
            switch: None,
        }];
    };
    let connected = bluetooth.devices.iter().filter(|d| d.connected).count();
    let state = match working(radios) {
        Some(working) => working,
        None if bluetooth.blocked && !bluetooth.on => "Blocked, as in airplane mode".into(),
        None if !bluetooth.on => "Off".into(),
        None if connected > 0 => format!("On · {connected} connected"),
        None => "On".into(),
    };
    let head = Line::Head {
        title: "Bluetooth".into(),
        value: Some(state),
        switch: Some((bluetooth.on, Act::Radio(Job::BluetoothPower(!bluetooth.on)))),
    };
    let mut lines = vec![head];
    lines.extend(status(radios));
    if !bluetooth.on {
        let words = match bluetooth.blocked {
            true => "Blocked, as in airplane mode: the switch lifts it",
            false => "Bluetooth is off. Turn it on to use your headphones and mice",
        };
        lines.push(Line::Note(words.into()));
    } else {
        let busy = |address: &str| match &radios.job {
            Some(Job::Connect(a)) if a == address => Some("Connecting…"),
            Some(Job::Disconnect(a)) if a == address => Some("Disconnecting…"),
            Some(Job::Pair(a)) if a == address => Some("Pairing…"),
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
                    ("Connected · sound plays here", Job::Disconnect(address.clone()))
                }
                true => ("Connected", Job::Disconnect(address.clone())),
                false => ("Not connected", Job::Connect(address.clone())),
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
            let about = busy(&address).unwrap_or("Pair and connect");
            let signal = device.signal.map_or(0, |dbm| (i32::from(dbm) + 98).clamp(0, 48) * 2);
            let tail = Tail::Bars(bars(signal as u8), false);
            lines.push(row(&device.name, about, tail, Some(Act::Radio(Job::Pair(address)))));
        }
        if shown.is_empty() {
            let words = match bluetooth.scanning {
                true => "Looking for devices… Put yours in pairing mode",
                false => "Nothing nearby. Put your device in pairing mode",
            };
            lines.push(Line::Note(words.into()));
        }
        let unnamed = nearby.len() - shown.len();
        if unnamed > 0 {
            let words = format!("Show {unnamed} without a name");
            lines.push(row(words, "", Tail::None, Some(Act::Unnamed)));
        }
    }
    lines.push(Line::Sep);
    lines.push(row("Bluetooth settings", "", Tail::None, Some(Act::Settings(page("Bluetooth")))));
    place(&mut lines, radios, true);
    lines
}

/// What there is to know about a network or a device, and what to do
/// with it.
pub fn details(radios: &Radios, detail: &Detail) -> Vec<Line> {
    let back = Line::Row {
        icon: Some(icons::BACK),
        title: "Back".into(),
        about: String::new(),
        tail: Tail::None,
        act: Some(Act::Back),
    };
    let mut lines = vec![back];
    let facts = |lines: &mut Vec<Line>, facts: Vec<(&str, String)>| {
        for (what, value) in facts {
            lines.push(row(what, "", Tail::Text(value), None));
        }
    };
    match detail {
        // Drawn by `nearby`.
        Detail::Near(_) | Detail::Direct => {}
        Detail::Network(ssid) => {
            let wifi = radios.wifi.as_ref();
            let found = wifi.and_then(|w| w.networks.iter().find(|n| n.ssid == *ssid));
            let (Some(wifi), Some(network)) = (wifi, found) else {
                lines
                    .push(Line::Note("It is out of reach now. Move closer to see it again".into()));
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
                lines.push(Line::Note("It is gone. Turn it on, or bring it closer".into()));
                return lines;
            };
            lines.push(Line::Head {
                title: device.name.clone(),
                value: working(radios),
                switch: None,
            });
            lines.extend(status(radios));
            let state = match (device.connected, device.paired) {
                (true, _) => "Connected",
                (false, true) => "Paired",
                _ => "Not paired",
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
        true => "Muted".to_string(),
        false => format!("{:.0}%", level * 100.0),
    });
    let mut lines = vec![Line::Head { title: "Sound".into(), value: percent, switch: None }];
    if !system.loaded {
        lines.push(Line::Note("Looking…".into()));
        return lines;
    }
    if let Some((volume, muted)) = system.volume {
        let icon = if muted { icons::MUTED } else { icons::SPEAKER };
        lines.push(level(icon, volume, Slide::Volume));
    }
    // Pictures of where it plays, not a list of names, while three fit.
    if !system.sinks.is_empty() {
        lines.push(label("Play sound on"));
    }
    if (1..=3).contains(&system.sinks.len()) {
        lines.push(Line::Outputs(outputs(system)));
    } else {
        for sink in &system.sinks {
            let tail = if sink.default { Tail::Check } else { Tail::None };
            let act = Act::Change(format!("wpctl set-default {}", sink.id));
            lines.push(row(&sink.name, "", tail, Some(act)));
        }
    }
    if system.volume.is_none() && system.sinks.is_empty() {
        lines.push(Line::Note(NO_SPEAKERS.into()));
    }
    lines.extend(apps(system));
    lines.extend(microphone(system));
    lines.push(Line::Sep);
    lines.push(row("Sound settings", "", Tail::None, Some(Act::Settings(page("Sound")))));
    lines
}

const NO_SPEAKERS: &str = "No speakers found. Plug in headphones or turn on Bluetooth";

fn profile_name(name: &str) -> String {
    match name {
        "power-saver" => "Saver".into(),
        // "Performance" leaves no room for three in a panel.
        "performance" => "Fast".into(),
        name => capital(name),
    }
}

/// Power profiles, saver first, as people read it: less to more.
fn profiles(system: &System) -> Option<Line> {
    if system.profiles.is_empty() {
        return None;
    }
    let mut profiles = system.profiles.clone();
    profiles.sort_by_key(|(name, _)| match name.as_str() {
        "power-saver" => 0,
        "balanced" => 1,
        _ => 2,
    });
    let chosen = profiles.iter().position(|(_, on)| *on).unwrap_or(0);
    let options = profiles.iter().map(|(name, _)| profile_name(name)).collect();
    let names = profiles.into_iter().map(|(name, _)| name).collect();
    Some(Line::Choice { options, chosen, to: Pick::Profile(names) })
}

/// The battery as a big number, and what is left of it.
fn charge(system: &System, battery: Option<Battery>) -> Option<Line> {
    let battery = battery?;
    let about = system
        .battery_left
        .clone()
        .unwrap_or_else(|| if battery.charging { "Charging" } else { "On battery" }.into());
    Some(Line::Big { text: format!("{:.0}%", battery.level * 100.0), about })
}

/// Battery, how much power to use, the screen, and leaving.
pub fn power(system: &System, battery: Option<Battery>) -> Vec<Line> {
    let mut lines: Vec<Line> = charge(system, battery).into_iter().collect();
    lines.extend(profiles(system));
    if let Some(bright) = system.brightness {
        lines.push(level(icons::SUN, bright, Slide::Brightness));
    }
    lines.push(Line::Buttons(leave()));
    lines.push(row("Power settings", "", Tail::None, Some(Act::Settings(page("Power")))));
    lines
}

/// Commands that end what the user is doing: asked for twice, never once.
pub const LEAVING: [&str; 2] = ["systemctl reboot", "systemctl poweroff"];

/// Ends the session or turns the machine off: the first press only asks.
pub fn asks_first(act: &Act) -> bool {
    match act {
        Act::LogOut => true,
        Act::Run(command) => LEAVING.contains(&command.as_str()),
        _ => false,
    }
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
        value: Some(if quiet { "Do not disturb is on" } else { "Do not disturb" }.into()),
        switch: Some((quiet, Act::Quiet)),
    }];
    if past.is_empty() {
        lines.push(Line::Note("Nothing new. Notices you miss wait here".into()));
        return lines;
    }
    lines.push(label("Earlier"));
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

/// The pages of the settings: icon, name, and colour.
pub const PAGES: &[(&[u8], &str, [u8; 3])] = &[
    (icons::GRID, "Overview", SLATE),
    (icons::PICTURE, "Appearance", LILAC),
    (icons::WIFI, "Wi-Fi", SKY),
    (icons::BLUETOOTH, "Bluetooth", SKY),
    (icons::SEND, "Drop", SKY),
    (icons::SPEAKER, "Sound", ROSE),
    (icons::SCREEN, "Displays", MINT),
    (icons::KEYBOARD, "Keyboard and mouse", SLATE),
    (icons::CHARGE, "Power", LEAF),
    (icons::WINDOW, "Default apps", AMBER),
    (icons::CLOCK, "Date and time", SLATE),
    (icons::RUN, "Shortcuts", LILAC),
    (icons::BELL, "Notifications", HONEY),
    (icons::INFO, "About", SLATE),
];

/// A page by its name; Overview if there is none.
pub fn page(name: &str) -> usize {
    PAGES.iter().position(|(_, page, _)| *page == name).unwrap_or(0)
}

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
    pub near: &'a crate::nearby::Near,
}

fn switch(doc: &Doc, label: &'static str, title: &str, about: &str) -> Line {
    row(title, about, Tail::Switch(doc.on(label)), Some(Act::Flip(label)))
}

/// A setting's slider under its words, "Corners · Of windows and panels",
/// with what its ends mean. `{}` in the words is its value now.
fn slider(doc: &Doc, label: &'static str, words: &str, ends: [&'static str; 2]) -> [Line; 2] {
    [
        Line::Label(words.replace("{}", &doc.shown_by(label))),
        Line::Slider { icon: icons::SUM, level: doc.level(label), to: Slide::Setting(label), ends },
    ]
}

fn minutes(doc: &Doc, label: &'static str, words: &str, choices: &'static [f64]) -> [Line; 2] {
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
    [label_line(words), Line::Choice { options, chosen, to: Pick::Minutes(label, choices) }]
}

fn label_line(label: &str) -> Line {
    Line::Label(label.into())
}

/// Only Liquid glass bends and frosts; Solid and Minimal have none.
fn glass(doc: &Doc) -> Vec<Line> {
    if doc.choice("Look") != 0 {
        return Vec::new();
    }
    let mut lines = vec![label_line("Glass")];
    let words = "Frost · Sharp to soft behind the glass";
    lines.extend(slider(doc, "Clarity", words, ["Sharp", "Soft"]));
    lines.extend(slider(doc, "Tint", "Tint · Clear to milky", ["Clear", "Milky"]));
    let words = "Colour · What the glass leans to";
    lines.extend(choose(doc, "Glass tint", words, &["Neutral", "Accent", "Warm"]));
    let words = "Bend · How much the edge bends light";
    lines.extend(slider(doc, "Bend", words, ["Flat", "Strong"]));
    lines.extend(slider(doc, "Shine", "Edge light · The rim and its colours", ["None", "Bright"]));
    lines
}

/// The user's own type, space and font: Jelly's design tokens scaled,
/// never one screen changed alone.
fn customise(doc: &Doc) -> Vec<Line> {
    let mut lines = vec![label_line("Text and room")];
    let words = "Text size · Every word, in the same steps";
    lines.extend(choose(doc, "Text size", words, &["Smaller", "Default", "Larger"]));
    let words = "Density · The room between things";
    lines.extend(choose(doc, "Density", words, &["Compact", "Comfortable"]));
    lines.push(label_line("Font"));
    let own = doc.font();
    let fonts = std::iter::once(("Jelly's own", ""))
        .chain(crate::theme::fonts().iter().map(|font| (font.as_str(), font.as_str())));
    for (name, font) in fonts {
        let tail = if font == own { Tail::Check } else { Tail::None };
        lines.push(row(name, "", tail, Some(Act::Font(font.to_string()))));
    }
    lines.push(Line::Sep);
    let about = "Jelly's own glass, text, room, font and motion";
    lines.push(row("Reset appearance", about, Tail::None, Some(Act::ResetCustomise)));
    lines
}

/// What Caps Lock does, as people say it.
const CAPS_CHOICES: &[&str] = &["Caps Lock", "Ctrl & Esc", "Ctrl", "Esc"];

/// A choice of a setting under its words.
fn choose(doc: &Doc, label: &'static str, words: &str, options: &[&str]) -> [Line; 2] {
    let options = options.iter().map(|o| o.to_string()).collect();
    [
        label_line(words),
        Line::Choice { options, chosen: doc.choice(label), to: Pick::Setting(label) },
    ]
}

pub fn settings(page: usize, doc: &Doc, world: &World) -> Vec<Line> {
    let mut lines = Vec::new();
    match PAGES[page % PAGES.len()].1 {
        "Overview" => lines = overview(doc, world, 0, ""),
        "Appearance" => {
            lines.push(label_line("Theme"));
            lines.push(label_line("Look"));
            lines.push(Line::Looks(doc.choice("Look")));
            lines.extend(choose(
                doc,
                "Tone",
                "Tone · Dark or light glass and words",
                &["Dark", "Light"],
            ));
            lines.push(label_line("Accent colour · Buttons, switches and the chosen row"));
            lines.push(Line::Swatches {
                colors: doc.colors("Accent"),
                // A colour of the user's own is none of these.
                chosen: doc.accent_is_own().then(|| doc.choice("Accent")),
            });
            let (hex, act) = (doc.command("accent"), Some(Act::Type(Typing::Command("accent"))));
            lines.push(row("Own colour…", "Any colour, like #5aa9f2", Tail::Text(hex), act));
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
            if now.is_some_and(jelly_core::config::is_video) {
                let words = "Live wallpaper · Plays when it comes into sight, or over and over";
                lines.extend(choose(doc, "Live wallpaper", words, &["Play once", "Loop"]));
            }
            lines.extend(glass(doc));
            lines.push(label_line("Cards"));
            lines.extend(slider(doc, "Cards", "Cards · Solid to clear", ["Solid", "Clear"]));
            lines.push(label_line("Motion"));
            lines.extend(slider(
                doc,
                "Jelly",
                "Jelly · How much things wobble",
                ["Calm", "Wobbly"],
            ));
            lines.extend(slider(
                doc,
                "Motion",
                "Speed · How quick things move",
                ["Calm", "Snappy"],
            ));
            let about = "Things fade where they would grow, slide or wobble";
            lines.push(switch(doc, "Reduce motion", "Reduce motion", about));
            lines.push(label_line("Windows"));
            lines.extend(slider(
                doc,
                "Corners",
                "Corners · Of windows and panels",
                ["Square", "Round"],
            ));
            let gap = "Space between windows · {}";
            lines.extend(slider(doc, "Gap between windows", gap, ["None", "Wide"]));
            lines.push(label_line("Desktop"));
            let about = "On an empty workspace the island rests in the centre";
            lines.push(switch(doc, "The master in the middle", "Island in the middle", about));
            let about = "Pointing at the top left corner opens the overview";
            lines.push(switch(doc, "Hot corner", "Hot corner", about));
            let words = "Pointer · Jelly's drop of glass, in every shape, or the system's theme";
            lines.extend(choose(doc, "Pointer", words, &["Jelly", "System"]));
            lines.push(label_line("Parts"));
            lines.push(Line::Note(
                "A window of every control, in every state, to look at and try".into(),
            ));
            lines.push(Line::Buttons(vec![(icons::CHECK, "Open the parts", Act::Parts)]));
            lines.extend(customise(doc));
        }
        "Wi-Fi" => lines = own(wifi(world.radios)),
        "Bluetooth" => lines = own(bluetooth(world.radios)),
        "Drop" => lines = crate::nearby::settings(world.near),
        "Sound" => lines = sound_settings(world.system),
        "Displays" => lines = displays_page(doc, world),
        "Keyboard and mouse" => {
            lines.push(label_line("Typing"));
            lines.extend(slider(doc, "Key repeat", "Key repeat · {}", ["Slow", "Fast"]));
            lines.extend(slider(doc, "Repeat after", "Repeat after · {}", ["Soon", "Late"]));
            let (words, options) = ("Caps Lock · Esc when tapped, Ctrl when held", CAPS_CHOICES);
            lines.extend(choose(doc, "Caps Lock", words, options));
            lines.extend(keyboards(doc, world.layouts));
            lines.push(label_line("Touchpad"));
            lines.push(switch(doc, "Tap to click", "Tap to click", "A light tap is a click"));
            let about = "Content follows the fingers";
            lines.push(switch(doc, "Natural scrolling", "Natural scrolling", about));
            let (typing, about) =
                ("Ignore the touchpad while typing", "Stops your palm from clicking");
            lines.push(switch(doc, typing, typing, about));
            lines.push(switch(doc, "Middle click", "Middle click", "Both buttons together"));
            let words = "Scroll speed · How far two fingers scroll";
            lines.extend(slider(doc, "Scroll speed", words, ["Slow", "Fast"]));
            for (speed, acceleration, heading) in [
                ("Touchpad speed", "Touchpad acceleration", None),
                ("Mouse speed", "Mouse acceleration", Some("Mouse")),
            ] {
                lines.extend(heading.map(label_line));
                lines.extend(slider(
                    doc,
                    speed,
                    &format!("{speed} · How far the pointer goes"),
                    ["Slow", "Fast"],
                ));
                let words = format!("{acceleration} · Adaptive speeds up with quick moves");
                lines.extend(choose(doc, acceleration, &words, &["Adaptive", "Flat"]));
            }
        }
        "Power" => {
            lines.extend(charge(world.system, world.battery));
            if let Some(choice) = profiles(world.system) {
                lines.push(label_line("Power mode · How much power to use"));
                lines.push(choice);
            }
            lines.push(label_line("Locking"));
            lines.extend(minutes(
                doc,
                "Lock after",
                "Lock after · Without a key or a move",
                &[5.0, 15.0, 30.0, 0.0],
            ));
            let about = "Ask for the password on waking";
            lines.push(switch(doc, "Lock before sleep", "Lock before sleep", about));
            lines.push(label_line("Leave"));
            lines.push(Line::Buttons(leave()));
        }
        "Default apps" => lines = default_apps(doc, world),
        "Date and time" => lines = date_and_time(world),
        "Shortcuts" => lines = shortcuts(doc),
        "Notifications" => {
            let about = "Only urgent notices show; the rest wait in the list";
            lines.push(row("Do not disturb", about, Tail::Switch(world.quiet), Some(Act::Quiet)));
        }
        _ => {
            lines.push(Line::Big {
                text: format!("Jelly {}", env!("JELLY_VERSION")),
                about: "A desktop that feels alive".into(),
            });
            lines.push(label_line("This computer"));
            for (what, value) in world.about {
                lines.push(row(what, "", Tail::Text(value.clone()), None));
            }
            let about = "To paste where someone helps you";
            lines.push(row("Copy system info", about, Tail::None, Some(Act::CopyInfo)));
            // Builds the newest Jelly: the shell starts anew at once, a new
            // compositor when Jelly restarts. Says how it goes here and on
            // the island, and once at a time.
            lines.push(label_line("Updates"));
            let update = world.update;
            let act = match update {
                Update::Restart => Some(Act::Restart),
                _ => (!update.running()).then_some(Act::Update),
            };
            // One row: the updater looks first and installs only what is new.
            let button = match (update, act.is_some()) {
                (Update::Restart, _) => "Restart",
                (_, true) => "Update",
                _ => "",
            };
            // While it runs, the same progress as on the island and the bar.
            let tail = match update.running() {
                true => Tail::Progress(update.percent()),
                false => Tail::Text(button.into()),
            };
            lines.push(row("Update Jelly", update.words(), tail, act));
            let log = crate::update::log_path().filter(|_| matches!(update, Update::Failed(_)));
            if let Some(log) = log {
                let open = Act::Run(format!("xdg-open '{}'", log.display()));
                lines.push(row("Show the log", "What the update did", Tail::None, Some(open)));
            }
        }
    }
    lines
}

/// Everything at a glance: a greeting, then a tile for each thing that
/// changes often. `notices` is how many wait; `name` whom to greet.
pub fn overview(doc: &Doc, world: &World, notices: usize, name: &str) -> Vec<Line> {
    let now = chrono::Local::now();
    let hour = chrono::Timelike::hour(&now);
    let greeting = match hour {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    };
    let greeting = if name.is_empty() { greeting.into() } else { format!("{greeting}, {name}") };
    let update = world.update;
    let (words, good, act) = match update {
        Update::Idle => ("Check for updates".into(), None, Some(Act::CheckUpdate)),
        Update::Current => (update.words(), Some(true), Some(Act::CheckUpdate)),
        Update::Ready(_) => (update.words(), Some(false), Some(Act::Update)),
        Update::Restart => (update.words(), Some(false), Some(Act::Restart)),
        Update::Failed(_) => {
            ("Jelly did not update".into(), Some(false), Some(Act::Settings(page("About"))))
        }
        _ => (update.words(), None, None),
    };
    let mut lines = vec![Line::Hello {
        date: now.format("%A %-d %B").to_string(),
        greeting,
        update: words,
        good,
        act,
    }];
    let radios = world.radios;
    let wifi = match &radios.wifi {
        None => ("Wi-Fi".to_string(), "Not available".to_string(), None),
        Some(w) => {
            let switch = Some((w.on, Act::Radio(Job::WifiPower(!w.on))));
            match w.networks.iter().find(|n| n.active) {
                _ if !w.on => ("Wi-Fi".into(), "Off".into(), switch),
                Some(n) => (n.ssid.clone(), format!("Wi-Fi · {}", strength(n.signal)), switch),
                None => ("Wi-Fi".into(), "Not connected".into(), switch),
            }
        }
    };
    lines.push(Line::Glance(Glance::Radio {
        page: page("Wi-Fi"),
        title: wifi.0,
        caption: wifi.1,
        switch: wifi.2,
    }));
    let bluetooth = match &radios.bluetooth {
        None => ("Bluetooth".to_string(), "Not available".to_string(), None),
        Some(b) => {
            let switch = Some((b.on, Act::Radio(Job::BluetoothPower(!b.on))));
            let on: Vec<_> = b.devices.iter().filter(|d| d.connected).collect();
            match on.first() {
                _ if !b.on => ("Bluetooth".into(), "Off".into(), switch),
                Some(d) if on.len() > 1 => {
                    (d.name.clone(), format!("And {} more", on.len() - 1), switch)
                }
                Some(d) => (d.name.clone(), "Bluetooth · connected".into(), switch),
                None => ("Bluetooth".into(), "Nothing connected".into(), switch),
            }
        }
    };
    lines.push(Line::Glance(Glance::Radio {
        page: page("Bluetooth"),
        title: bluetooth.0,
        caption: bluetooth.1,
        switch: bluetooth.2,
    }));
    let system = world.system;
    let (volume, muted) = system.volume.unwrap_or((0.0, false));
    let outputs: Vec<(String, Act)> = system
        .sinks
        .iter()
        .take(3)
        .map(|s| (short(&s.name), Act::Change(format!("wpctl set-default {}", s.id))))
        .collect();
    let chosen = system.sinks.iter().position(|s| s.default).unwrap_or(0);
    let apps = system.streams.iter().take(3).map(|s| (s.name.clone(), s.level)).collect();
    lines.push(Line::Glance(Glance::Sound { level: volume, muted, outputs, chosen, apps }));
    let profile = system.profiles.iter().find(|(_, on)| *on).map(|(n, _)| profile_name(n));
    let caption = match (world.battery, &system.battery_left) {
        (Some(_), Some(left)) => left.clone(),
        (Some(b), None) if b.charging => "Charging".into(),
        (Some(_), None) => "On battery".into(),
        (None, _) => "Plugged in".into(),
    };
    lines.push(Line::Glance(Glance::Battery {
        level: world.battery.map(|b| b.level),
        caption,
        profile: profile.unwrap_or_default(),
    }));
    let caption = match notices {
        0 => "Nothing new".into(),
        1 => "1 notice waits".into(),
        n => format!("{n} notices wait"),
    };
    lines.push(Line::Glance(Glance::Quiet { on: world.quiet, caption }));
    let night = match doc.on("Night light") {
        true => format!("Night light from {}", clock(doc.night_time(true))),
        false => "Night light off".into(),
    };
    lines.push(Line::Glance(Glance::Display { level: system.brightness, night }));
    let looks = ["Liquid", "Solid", "Minimal"];
    let tones = ["Dark", "Light"];
    let name = format!(
        "{} · {}",
        looks.get(doc.choice("Look")).unwrap_or(&"Liquid"),
        tones.get(doc.choice("Tone")).unwrap_or(&"Dark")
    );
    lines.push(Line::Glance(Glance::Look {
        name,
        colors: doc.colors("Accent"),
        chosen: doc.choice("Accent"),
    }));
    lines
}

/// An output's name, short enough for a tab: "Built-in Audio Analog
/// Stereo" is "Built-in".
fn short(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    match words.as_slice() {
        [] => "Output".into(),
        [one] => one.to_string(),
        [first, second, ..] if first.len() + second.len() < 9 => format!("{first} {second}"),
        [first, ..] => first.to_string(),
    }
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
        let shown =
            now.map_or("unknown".to_string(), |m| displays::size_label(m.width, m.height, modes));
        let sizes = Act::Screen(Do::Sizes);
        lines.push(row("Resolution", "", Tail::Text(shown), Some(sizes)));
        if d.sizes_open {
            for (w, h, preferred) in displays::sizes(modes) {
                let tail = if (w, h) == size { Tail::Check } else { Tail::None };
                let about = if preferred { "Recommended" } else { "" };
                lines.push(row(
                    displays::size_label(w, h, modes),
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
    lines.push(label_line("Light"));
    if let Some(bright) = world.system.brightness {
        lines.push(label_line("Brightness"));
        lines.push(Line::Slider {
            icon: icons::SUN,
            level: bright,
            to: Slide::Brightness,
            ends: ["Dim", "Bright"],
        });
    }
    let (from, to) = (doc.night_time(true), doc.night_time(false));
    let about = format!("Warmer colours from {} to {}", clock(from), clock(to));
    lines.push(switch(doc, "Night light", "Night light", &about));
    for (from, words, minutes) in [(true, "Night light from", from), (false, "Night light to", to)]
    {
        lines.push(Line::Label(format!("{words} · {}", clock(minutes))));
        let level = minutes as f32 / (24.0 * 60.0);
        lines.push(Line::Slider {
            icon: icons::CLOCK,
            level,
            to: Slide::Night(from),
            ends: ["0:00", "24:00"],
        });
    }
    lines.extend(slider(doc, "Warmth", "Warmth · {}", ["Warm", "Cool"]));
    lines.push(label_line("When idle"));
    let words = "Screen off after · Without a key or a move";
    lines.extend(minutes(doc, "Screen off after", words, &[5.0, 10.0, 30.0, 0.0]));
    let options = ["Suspend", "Lock", "Screen off", "Nothing"];
    lines.extend(choose(doc, "When the lid closes", "When the lid closes", &options));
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

/// The places sound can play, as tiles: the panel's and the page's.
fn outputs(system: &System) -> Vec<Output> {
    system
        .sinks
        .iter()
        .map(|sink| {
            let name = sink.name.to_lowercase();
            let icon = match () {
                _ if ["hdmi", "displayport", "monitor"].iter().any(|w| name.contains(w)) => {
                    icons::SCREEN
                }
                _ if ["headphone", "headset", "buds", "airpods"]
                    .iter()
                    .any(|w| name.contains(w)) =>
                {
                    icons::BLUETOOTH
                }
                _ => icons::SPEAKER,
            };
            Output {
                name: short(&sink.name),
                about: match () {
                    _ if sink.default => "In use".into(),
                    _ if short(&sink.name) != sink.name => sink.name.clone(),
                    _ => String::new(),
                },
                icon,
                chosen: sink.default,
                act: Act::Change(format!("wpctl set-default {}", sink.id)),
            }
        })
        .collect()
}

/// Where sound plays, as tiles, its volume, the microphone with its live
/// level, and the apps playing.
fn sound_settings(system: &System) -> Vec<Line> {
    let mut lines = Vec::new();
    if !system.loaded {
        return vec![Line::Note("Looking…".into())];
    }
    lines.extend(system.trouble.clone().map(Line::Note));
    lines.push(label_line("Play sound on"));
    let outputs = outputs(system);
    if outputs.is_empty() {
        lines.push(Line::Note(NO_SPEAKERS.into()));
    } else {
        lines.push(Line::Outputs(outputs));
    }
    if let Some(sink) = system.sinks.iter().find(|s| s.default) {
        let (volume, muted) = sink.volume.or(system.volume).unwrap_or((0.0, false));
        let words = if muted {
            "Volume · muted".into()
        } else {
            format!("Volume · {:.0}%", volume * 100.0)
        };
        lines.push(Line::Label(words));
        lines.push(Line::Slider {
            icon: icons::SPEAKER,
            level: volume,
            to: Slide::Device(sink.id),
            ends: ["Quiet", "Loud"],
        });
        let act = Some(Act::Change(TEST_SOUND.into()));
        lines.push(row("Play a test sound", "On the output in use", Tail::None, act));
    }
    lines.push(label_line("Listen with"));
    for source in &system.sources {
        let act = Act::Change(format!("wpctl set-default {}", source.id));
        let (about, tail) = match source.default {
            true => ("In use: the bars move as it hears you", Tail::Meter),
            false => ("", Tail::None),
        };
        lines.push(row(&source.name, about, tail, Some(act)));
    }
    match system.sources.iter().find(|s| s.default) {
        None if system.sources.is_empty() => {
            let words = "No microphone found. Plug one in, or connect a headset";
            lines.push(Line::Note(words.into()));
        }
        None => {}
        Some(source) => {
            let (volume, muted) = source.volume.unwrap_or((0.0, false));
            let words = match muted {
                true => "Input volume · muted".into(),
                false => format!("Input volume · {}%", mic_percent(volume, system.boost)),
            };
            lines.push(Line::Label(words));
            let icon = if muted { icons::MIC_OFF } else { icons::MIC };
            // Boosted, the slider holds 0 to 200%.
            let boost = system.boost;
            lines.push(Line::Slider {
                icon,
                level: (if boost { volume / 2.0 } else { volume }).min(1.0),
                to: Slide::Mic(boost),
                ends: ["Quiet", if boost { "200%" } else { "Loud" }],
            });
            lines.push(self::boost(system));
            lines.extend(studio(system, label_line("Voice")));
            let about = match system.tier {
                Tier::Off => "Records five seconds and plays them back",
                _ => "Records five seconds, then plays them as they were and as others hear them",
            };
            let mic = system.mic_key.as_deref().unwrap_or("@DEFAULT_SOURCE@");
            let test = mic::test_command(mic, system.tier != Tier::Off);
            lines.push(row("Test the microphone", about, Tail::None, Some(Act::Change(test))));
        }
    }
    lines.extend(apps(system));
    lines
}

/// The apps playing, each once by its own name, under "Apps"; nothing
/// while none plays.
fn apps(system: &System) -> Vec<Line> {
    let mut lines = Vec::new();
    if !system.streams.is_empty() {
        lines.push(label("Apps"));
    }
    for stream in &system.streams {
        lines.push(label(&stream.name));
        let icon = if stream.muted { icons::MUTED } else { icons::SPEAKER };
        lines.push(level(icon, stream.level, Slide::Stream(stream.ids.clone())));
    }
    lines
}

/// The microphone's level as its slider sets it: boosted, a step is 2%,
/// so a 1.99 read back is the 200% it was set to.
fn mic_percent(volume: f32, boost: bool) -> u32 {
    match boost {
        true => (volume * 50.0).round() as u32 * 2,
        false => (volume * 100.0).round() as u32,
    }
}

/// The microphone in use, apart from the apps: its name and live level,
/// its volume (the icon mutes it) and its boost.
fn microphone(system: &System) -> Vec<Line> {
    let Some((volume, muted)) = system.mic else { return Vec::new() };
    let name = system.sources.iter().find(|s| s.default).map_or("Microphone", |s| &s.name);
    let state = match (muted, system.boost) {
        (true, _) => "Muted".to_string(),
        (false, true) => format!("{}% · boosted", mic_percent(volume, true)),
        (false, false) => format!("{}%", mic_percent(volume, false)),
    };
    let icon = if muted { icons::MIC_OFF } else { icons::MIC };
    // Boosted, the slider holds 0 to 200%.
    let shown = (if system.boost { volume / 2.0 } else { volume }).min(1.0);
    vec![
        label("Microphone"),
        row(name, &state, Tail::Meter, None),
        level(icon, shown, Slide::Mic(system.boost)),
        boost(system),
    ]
    .into_iter()
    .chain(studio(system, label("Voice")))
    .collect()
}

/// The studio mic for the microphone in use: Off, Clear voice or Studio,
/// what others hear while it is on, and echo cancelling. Without its
/// plugins, what to install.
fn studio(system: &System, heading: Line) -> Vec<Line> {
    if !system.studio {
        return vec![Line::Note(format!("Install {} for a clearer voice", mic::PACKAGES))];
    }
    let mut lines = vec![
        heading,
        Line::Choice {
            options: Tier::ALL.iter().map(|tier| tier.label().to_string()).collect(),
            chosen: Tier::ALL.iter().position(|tier| *tier == system.tier).unwrap_or(0),
            to: Pick::Studio,
        },
    ];
    if system.tier != Tier::Off {
        lines.push(row("What others hear", "Your voice, cleaned", Tail::Heard, None));
    }
    let act = Some(Act::Echo(!system.echo));
    lines.push(row(
        "Echo cancel",
        "Using speakers, not headphones",
        Tail::Switch(system.echo),
        act,
    ));
    lines
}

/// "Boost": the microphone in use may go up to 200%.
fn boost(system: &System) -> Line {
    let act = Some(Act::Boost(!system.boost));
    row("Boost", "Louder mic · up to 200%", Tail::Switch(system.boost), act)
}

const TEST_SOUND: &str = "pw-play /usr/share/sounds/freedesktop/stereo/audio-test-signal.oga \
    || pw-play /usr/share/sounds/freedesktop/stereo/bell.oga";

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
    lines.push(label_line("Clock"));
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
    // From the start of a word: "lid" finds the lid, not "slide"; spaces
    // still do not matter, so "night light" finds "Night light".
    let hit = |text: &str| {
        let mut before = ' ';
        text.char_indices().any(|(at, c)| {
            let start = c.is_alphanumeric() && !before.is_alphanumeric();
            before = c;
            start && plain(&text[at..]).starts_with(&query)
        })
    };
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

pub fn capital(word: &str) -> String {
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
        storage("/").map(|[free, all]| ("Storage".into(), room(free, all))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The bytes free to the user and in all on the disk that holds `path`.
fn storage(path: &str) -> Option<[u64; 2]> {
    let path = std::ffi::CString::new(path).ok()?;
    // SAFETY: statvfs only writes the struct it is given.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block = stat.f_frsize as u64;
    Some([stat.f_bavail as u64 * block, stat.f_blocks as u64 * block])
}

/// "120 GB free of 512 GB".
fn room(free: u64, all: u64) -> String {
    let gb = |bytes: u64| bytes as f64 / 1e9;
    let size = |bytes: u64| match gb(bytes) {
        n if n >= 1000.0 => format!("{:.1} TB", n / 1000.0),
        n if n >= 10.0 => format!("{n:.0} GB"),
        n => format!("{n:.1} GB"),
    };
    format!("{} free of {}", size(free), size(all))
}

/// A made-up world for pictures of the shell (`JELLY_TEST_WORLD`): a
/// test session has no radios, sound or battery of its own.
pub fn sample() -> (Radios, System, Option<Battery>) {
    use crate::{
        radio::{Bluetooth, Device, Network, Wifi},
        system::{Sink, Stream},
    };
    let net = |ssid: &str, signal, security, active, known| Network {
        ssid: ssid.into(),
        signal,
        security,
        active,
        known,
    };
    let wifi = Wifi {
        on: true,
        networks: vec![
            net("Home 5G", 92, Security::Sae, true, true),
            net("Office", 70, Security::Psk, false, true),
            net("Cafe Bloom", 55, Security::Open, false, false),
            net("Neighbour-2G", 30, Security::Psk, false, false),
        ],
        details: vec![("Security", "WPA3".into()), ("Address", "192.168.18.115".into())],
        ..Wifi::default()
    };
    let device = |name: &str, paired, connected, battery| Device {
        address: name.into(),
        name: name.into(),
        paired,
        connected,
        named: true,
        audio: connected,
        battery,
        signal: Some(-60),
    };
    let bluetooth = Bluetooth {
        on: true,
        devices: vec![
            device("AirPods Pro", true, true, Some(80)),
            device("MX Keys", true, false, None),
            device("Pixel 8", false, false, None),
        ],
        ..Bluetooth::default()
    };
    let radios =
        Radios { loaded: true, wifi: Some(wifi), bluetooth: Some(bluetooth), ..Radios::default() };
    let sink = |id, name: &str, default, volume| Sink { id, name: name.into(), default, volume };
    let system = System {
        loaded: true,
        sinks: vec![
            sink(41, "Speakers", false, Some((0.4, false))),
            sink(42, "AirPods Pro", true, Some((0.62, false))),
            sink(43, "HDMI Monitor", false, Some((1.0, false))),
        ],
        sources: vec![sink(51, "Built-in microphone", true, Some((0.74, false)))],
        volume: Some((0.62, false)),
        // Boosted: up to 200%.
        mic: Some((1.4, false)),
        mic_key: Some("alsa_input.usb-mic".into()),
        boost: true,
        tier: Tier::Studio,
        studio: true,
        streams: vec![
            Stream { ids: vec![7], name: "Firefox".into(), app_id: None, level: 1.0, muted: false },
            Stream {
                ids: vec![8, 9],
                name: "Spotify".into(),
                app_id: None,
                level: 0.7,
                muted: false,
            },
        ],
        profiles: vec![
            ("power-saver".into(), false),
            ("balanced".into(), true),
            ("performance".into(), false),
        ],
        brightness: Some(0.8),
        battery_left: Some("3 h 10 min left".into()),
        ..System::default()
    };
    (radios, system, Some(Battery { level: 0.84, charging: false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_reads_as_room_left_and_in_all() {
        assert_eq!(room(120_400_000_000, 512_000_000_000), "120 GB free of 512 GB");
        assert_eq!(room(3_300_000_000, 2_000_000_000_000), "3.3 GB free of 2.0 TB");
        let [free, all] = storage("/").expect("the root has a disk");
        assert!(free <= all && all > 0);
    }
    use crate::radio::{Network, Wifi};

    #[test]
    fn leaving_asks_first_and_the_rest_does_not() {
        let asks: Vec<_> = leave().into_iter().filter(|(_, _, act)| asks_first(act)).collect();
        let words: Vec<_> = asks.iter().map(|(_, words, _)| *words).collect();
        assert_eq!(words, ["Log out", "Restart", "Shut down"]);
    }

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
                value: Some("Connected to Home".into()),
                switch: Some((true, Act::Radio(Job::WifiPower(false))))
            }
        );
        assert_eq!(lines[1], Line::Label("This network".into()));
        let Line::Row { tail, about, act, .. } = &lines[2] else { panic!() };
        assert_eq!((bars_of(tail), about.as_str()), (&Tail::Bars(4, false), "Connected"));
        assert_eq!(act, &Some(Act::Radio(Job::Leave("Home".into()))));
        assert_eq!(lines[3], Line::Label("Other networks".into()));
        let Line::Row { tail, act, .. } = &lines[5] else { panic!() };
        assert_eq!(bars_of(tail), &Tail::Bars(1, true), "a lock when it wants a password");
        let ask = Question::Password { ssid: "Lab".into(), hidden: false, again: false };
        assert_eq!(act, &Some(Act::Ask(ask.clone())));

        let asking = Radios { question: Some(ask), ..radios.clone() };
        let Line::Ask { field, .. } = &wifi(&asking)[6] else { panic!("asked under its row") };
        assert_eq!(field, &Field::Text { secret: true });

        let off = Radios {
            loaded: true,
            wifi: Some(Wifi { on: false, ..Wifi::default() }),
            ..Default::default()
        };
        assert!(matches!(&wifi(&off)[1], Line::Note(words) if words.starts_with("Wi-Fi is off")));

        let failed = Radios { trouble: Some("wrong password".into()), ..off.clone() };
        assert_eq!(wifi(&failed)[1], Line::Note("wrong password".into()));
        let busy = Radios { job: Some(Job::WifiPower(true)), ..failed };
        let Line::Head { value, .. } = &wifi(&busy)[0] else { panic!() };
        assert_eq!(value.as_deref(), Some("Working…"));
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
        let Line::Row { about, .. } = &working[2] else { panic!() };
        assert_eq!(about, "Joining…", "the row says what it does");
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
                "Bluetooth settings"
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
            streams: vec![Stream {
                ids: vec![9],
                name: "Firefox".into(),
                app_id: None,
                level: 0.8,
                muted: false,
            }],
            ..Default::default()
        };
        let lines = sound(&system);
        let sliders: Vec<&Slide> = lines
            .iter()
            .filter_map(|l| if let Line::Slider { to, .. } = l { Some(to) } else { None })
            .collect();
        assert_eq!(sliders, [&Slide::Volume, &Slide::Stream(vec![9]), &Slide::Mic(false)]);
        assert!(lines.contains(&Line::Label("Apps".into())));
        assert!(lines.iter().any(|l| matches!(l, Line::Row { tail: Tail::Switch(false), .. })));
        let tiles =
            lines.iter().find_map(|l| if let Line::Outputs(o) = l { Some(o) } else { None });
        assert!(tiles.is_some_and(|o| o.len() == 1 && o[0].chosen), "outputs as tiles: {lines:?}");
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
        assert_eq!(options, &["Saver", "Balanced", "Fast"]);
        assert_eq!(*chosen, 1);
        assert_eq!(
            to,
            &Pick::Profile(vec!["power-saver".into(), "balanced".into(), "performance".into()])
        );
        let out = lines.iter().find(|line| matches!(line, Line::Buttons(_))).unwrap();
        assert_eq!(out.stops(), 5, "five ways out");
        let more = lines.last().unwrap();
        let power = page("Power");
        assert!(matches!(more, Line::Row { act: Some(Act::Settings(p)), .. } if *p == power));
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
            near: &crate::nearby::Near::default(),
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
            matches!(row, Some(Line::Row { act: None, about, tail: Tail::Progress(Some(33)), .. })
                if about.contains("33%"))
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
            near: &crate::nearby::Near::default(),
        };
        let pictures = |doc: &Doc| {
            let lines = settings(page("Appearance"), doc, &world);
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
        let plays = |doc: &Doc| {
            let lines = settings(page("Appearance"), doc, &world);
            lines
                .iter()
                .any(|l| matches!(l, Line::Choice { to: Pick::Setting("Live wallpaper"), .. }))
        };
        assert!(!plays(&doc), "a picture does not play");
        doc.set_wallpaper(Some(std::path::Path::new("/w/waves.mp4"))).unwrap();
        assert!(plays(&doc), "a video says how it plays");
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
            near: &crate::nearby::Near::default(),
        };
        let all = || (0..PAGES.len()).map(|page| (PAGES[page].1, settings(page, &doc, &world)));
        let found = search(all(), "tap to");
        let keyboard = Line::Head { title: "Keyboard and mouse".into(), value: None, switch: None };
        assert_eq!(found[0], keyboard);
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
            near: &crate::nearby::Near::default(),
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
            near: &crate::nearby::Near::default(),
        };
        for page in 0..PAGES.len() {
            let lines = settings(page, &doc, &world);
            let link = |l: &Line| matches!(l, Line::Row { act: Some(Act::Settings(_)), .. });
            assert!(!lines.iter().any(link), "{}", PAGES[page].1);
        }
        assert!(
            wifi(&radios)
                .iter()
                .any(|l| matches!(l, Line::Row { act: Some(Act::Settings(2)), .. }))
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
            scaled: false,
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
            near: &crate::nearby::Near::default(),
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
        let mut near = crate::nearby::Near::default();
        near.state = Some(crate::nearby::State::default());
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
            near: &near,
        };
        for (page, (_, name, _)) in PAGES.iter().enumerate() {
            let lines = settings(page, &doc, &world);
            let stops: usize = lines.iter().map(Line::stops).sum();
            let reading = matches!(*name, "About" | "Wi-Fi" | "Bluetooth" | "Sound");
            assert!(reading || stops > 0, "{name} has nothing to change");
            assert!(!lines.is_empty(), "{name} is empty");
        }
    }

    #[test]
    fn the_overview_has_a_tile_for_each_and_each_opens_its_page() {
        let doc = Doc::parse("").unwrap();
        let (radios, system, battery) = sample();
        let world = World {
            radios: &radios,
            system: &system,
            battery,
            about: &[],
            update: &Update::Current,
            walls: &[],
            layouts: &[],
            apps: &[],
            known: &Known::default(),
            quiet: false,
            clock12: false,
            displays: &Displays::default(),
            near: &crate::nearby::Near::default(),
        };
        let lines = overview(&doc, &world, 3, "Subu");
        let Line::Hello { greeting, update, good, .. } = &lines[0] else { panic!() };
        assert!(greeting.ends_with(", Subu"), "{greeting}");
        assert_eq!((update.as_str(), *good), ("Jelly is up to date", Some(true)));
        let pages: Vec<&str> = lines[1..]
            .iter()
            .map(|l| match l {
                Line::Glance(glance) => PAGES[glance.page()].1,
                l => panic!("{l:?}"),
            })
            .collect();
        assert_eq!(
            pages,
            ["Wi-Fi", "Bluetooth", "Sound", "Power", "Notifications", "Displays", "Appearance"]
        );
        let Line::Glance(Glance::Radio { title, caption, switch, .. }) = &lines[1] else {
            panic!()
        };
        assert_eq!((title.as_str(), caption.as_str()), ("Home 5G", "Wi-Fi · strong"));
        assert_eq!(switch, &Some((true, Act::Radio(Job::WifiPower(false)))));
        let Line::Glance(Glance::Sound { outputs, chosen, .. }) = &lines[3] else { panic!() };
        assert_eq!((outputs.len(), *chosen), (3, 1), "the one in use is chosen");
        assert!(
            matches!(&lines[5], Line::Glance(Glance::Quiet { caption, .. }) if caption == "3 notices wait")
        );
        let stops: usize = lines.iter().map(Line::stops).sum();
        assert_eq!(stops, 8, "the update and every tile");
        assert_eq!(short("Built-in Audio Analog Stereo"), "Built-in");
        assert_eq!(short("HDMI Monitor"), "HDMI");
        assert_eq!(short("USB Mic"), "USB Mic");
    }

    #[test]
    fn the_studio_mic_shows_in_the_panel_and_the_page() {
        let (_, system, _) = sample();
        for lines in [sound(&system), sound_settings(&system)] {
            let choice = lines.iter().find_map(|l| match l {
                Line::Choice { options, chosen, to: Pick::Studio } => Some((options, *chosen)),
                _ => None,
            });
            assert_eq!(
                choice,
                Some((&vec!["Off".into(), "Clear voice".into(), "Studio".into()], 2))
            );
            assert!(lines.iter().any(|l| matches!(l, Line::Row { tail: Tail::Heard, .. })));
            assert!(
                lines.iter().any(|l| matches!(l, Line::Row { act: Some(Act::Echo(true)), .. }))
            );
        }
        let off = System { tier: Tier::Off, ..system.clone() };
        let lines = sound_settings(&off);
        assert!(
            !lines.iter().any(|l| matches!(l, Line::Row { tail: Tail::Heard, .. })),
            "nothing to hear"
        );
        let missing = System { studio: false, ..system };
        let lines = sound(&missing);
        assert!(!lines.iter().any(|l| matches!(l, Line::Choice { to: Pick::Studio, .. })));
        assert!(
            lines.iter().any(|l| matches!(l, Line::Note(n) if n.contains("deepfilternet-ladspa")))
        );
    }

    #[test]
    fn a_boosted_mic_says_the_step_it_was_set_to() {
        assert_eq!(mic_percent(1.99, true), 200, "200% read back as 1.99");
        assert_eq!(mic_percent(1.6, true), 160);
        assert_eq!(mic_percent(0.995, false), 100);
        assert_eq!(mic_percent(0.42, false), 42);
    }

    #[test]
    fn sound_shows_outputs_as_tiles_and_says_what_to_do_without_any() {
        let (_, system, _) = sample();
        let lines = sound_settings(&system);
        let Some(Line::Outputs(outputs)) = lines.iter().find(|l| matches!(l, Line::Outputs(_)))
        else {
            panic!("{lines:?}")
        };
        assert_eq!(outputs.iter().filter(|o| o.chosen).count(), 1);
        assert!(lines.iter().any(|l| matches!(l, Line::Row { tail: Tail::Meter, .. })));
        let none = System { loaded: true, ..System::default() };
        let lines = sound_settings(&none);
        assert!(lines.contains(&Line::Note(NO_SPEAKERS.into())), "{lines:?}");
    }
}
