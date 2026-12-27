//! Drop in the shell: what `jelly-dropd` tells over D-Bus, and what can be
//! done with it. The island asks and shows how far it is, the Nearby panel
//! has the devices, Files and the dialogs send to them. See docs/drop.md.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::channel::oneshot;
use gpui::{App, Context, Global, Image, ImageFormat, WeakEntity};
use jelly_core::ipc::Panel;
use serde::{Deserialize, Serialize};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::DBusProxy},
    message::Type,
};

use crate::{
    Model,
    copies::Copy,
    device::Flash,
    fileops::{Task, human_size, thumbs},
    files::pick::{self, Filter},
    link::{News, Teller},
    notices::{Closed, Icon, Notice},
    pages::{Act, Detail, Line, Pick, Tail, Typing, label, page, row},
    radio::{Job, Radios},
    theme::icons,
    update,
};

const NAME: &str = "org.jelly.Drop";
const PATH: &str = "/org/jelly/Drop";

/// The numbers of its notices, below the shell's others (`doing`).
pub const ASK: u32 = update::NOTICE - 3;
const CAME: u32 = update::NOTICE - 4;
const WENT: u32 = update::NOTICE - 5;

pub fn own(id: u32) -> bool {
    (WENT..=ASK).contains(&id)
}

/// A transfer shorter than this is over before anyone could read it.
const SOON: Duration = Duration::from_secs(1);
/// A look around is good for this long.
const FRESH: Duration = Duration::from_secs(30);
/// How long the hotspot waits for a first or a next thing to send.
const DIRECT: Duration = Duration::from_secs(10 * 60);
const DIRECT_AFTER: Duration = Duration::from_secs(2 * 60);
/// More than this at once would push out what the user put on the shelf.
const HELD: usize = 5;
/// There while the hotspot is on for Drop: a shell that starts anew still
/// turns it off.
const HOTSPOT: &str = "drop-hotspot";
/// The program's word for a device that is not there.
const AWAY: &str = "It cannot be reached";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Receive {
    #[default]
    Everyone,
    Trusted,
    Off,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub receive: Receive,
    pub name: String,
    pub folder: String,
    pub trusted: Vec<Trusted>,
    /// What a newer program knows goes back to it as it came.
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trusted {
    pub fingerprint: String,
    pub name: String,
    pub folder: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Device {
    pub fingerprint: String,
    pub name: String,
    pub model: String,
    pub kind: String,
    pub trusted: bool,
}

impl Device {
    pub fn glyph(&self) -> &'static [u8] {
        match self.kind.as_str() {
            "mobile" => icons::PHONE,
            _ => icons::LAPTOP,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Question {
    pub id: String,
    pub from: String,
    pub can_trust: bool,
    /// Named like a trusted device, which it is not.
    pub name_taken: bool,
    pub text: bool,
    pub count: usize,
    pub bytes: u64,
    pub names: Vec<String>,
    pub room: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Transfer {
    pub id: String,
    pub with: String,
    pub what: String,
    pub sending: bool,
    pub waiting: bool,
    pub bytes: u64,
    pub total: u64,
}

impl Transfer {
    /// 0 to 1; `None` while the other side has not answered.
    pub fn part(&self) -> Option<f32> {
        let part = || (self.bytes as f64 / self.total as f64).clamp(0.0, 1.0) as f32;
        (!self.waiting && self.total > 0).then(part)
    }

    /// "to iPhone", "from iPhone".
    pub fn way(&self) -> String {
        format!("{} {}", if self.sending { "to" } else { "from" }, self.with)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub id: String,
    pub to: String,
    pub with: String,
    pub what: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Recent {
    pub id: String,
    pub with: String,
    pub sending: bool,
    pub what: String,
    pub to: Option<String>,
    pub paths: Vec<PathBuf>,
    pub text: Option<String>,
    pub error: Option<String>,
}

/// What the program last said of itself.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct State {
    pub receiving: bool,
    pub problem: String,
    pub open_wifi: bool,
    pub settings: Settings,
    pub devices: Vec<Device>,
    pub question: Option<Question>,
    pub transfers: Vec<Transfer>,
    pub waiting: Vec<Waiting>,
    pub recent: Vec<Recent>,
}

impl State {
    fn trusts(&self, fingerprint: &str) -> Option<&Trusted> {
        self.settings.trusted.iter().find(|one| one.fingerprint == fingerprint)
    }

    /// Only how far something is differs.
    fn moved_only(&self, new: &State) -> bool {
        let still = |state: &State| {
            let mut state = state.clone();
            state.transfers.iter_mut().for_each(|moving| moving.bytes = 0);
            state
        };
        self != new && still(self) == still(new)
    }
}

/// What the user wants sent, before they chose to whom.
#[derive(Clone, Debug, PartialEq)]
pub enum Parcel {
    Files(Vec<PathBuf>),
    Text(String),
}

impl Parcel {
    fn words(&self) -> String {
        match self {
            Parcel::Files(paths) => match paths.as_slice() {
                [one] => one.file_name().unwrap_or(one.as_os_str()).to_string_lossy().into_owned(),
                paths => format!("{} items", paths.len()),
            },
            Parcel::Text(text) => format!("“{}”", short(text)),
        }
    }

    fn parts(self) -> (Vec<PathBuf>, String) {
        match self {
            Parcel::Files(paths) => (paths, String::new()),
            Parcel::Text(text) => (Vec::new(), text),
        }
    }
}

/// An Open dialog that takes what comes next.
struct Taker {
    filter: Option<Arc<Filter>>,
    multiple: bool,
    /// Transfers that were under way before it asked.
    not: Vec<String>,
    answer: oneshot::Sender<Vec<PathBuf>>,
}

/// What the shell knows of Drop.
#[derive(Default)]
pub struct Near {
    /// `None`: the program never ran.
    pub state: Option<State>,
    pub parcel: Option<Parcel>,
    /// Files the launcher's `send` finds, once it was typed.
    pub offers: Vec<PathBuf>,
    /// What the notices on screen are about.
    came: Option<Recent>,
    /// Counts what came, so that a slow picture never hides something newer.
    comes: u32,
    failed: Option<Recent>,
    /// Who was told no, so the next question offers not to ask again.
    refused: HashSet<String>,
    looked: Option<Instant>,
    /// Transfers since when, for those long enough to show.
    since: Vec<(String, Instant)>,
    takers: Vec<Taker>,
    /// The hotspot is on for Drop; counts its waits, so that only the newest
    /// turns it off.
    direct: bool,
    directs: u32,
}

impl Near {
    /// As the shell starts: the hotspot may still be on from before.
    pub fn start() -> Near {
        let direct = crate::state_path(HOTSPOT).is_some_and(|mark| mark.exists());
        Near { direct, ..Near::default() }
    }

    pub fn on(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.receiving)
    }

    /// Those the user trusts first.
    pub fn devices(&self) -> Vec<Device> {
        let mut devices =
            self.state.as_ref().map(|state| state.devices.clone()).unwrap_or_default();
        devices.sort_by_key(|device| (!device.trusted, device.name.to_lowercase()));
        devices
    }

    /// What the island shows: the transfer, and how many more there are.
    pub fn moving(&self) -> Option<(&Transfer, usize)> {
        let transfers = &self.state.as_ref()?.transfers;
        let old = |moving: &&Transfer| {
            self.since.iter().any(|(id, since)| *id == moving.id && since.elapsed() >= SOON)
        };
        Some((transfers.iter().find(old)?, transfers.len() - 1))
    }

    /// A question waits: its notice stays in the island until it is answered.
    pub fn asks(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.question.is_some())
    }
}

/// What the user does with Drop.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Receive(Receive),
    /// Yes, and from now on without asking if true.
    Accept(String, bool),
    /// Yes, into a folder still to be chosen.
    Where(String),
    Decline(String, bool),
    Cancel(String),
    /// What waits for a device goes to this one.
    Send(String),
    /// The same once that device is near.
    Later(String),
    SendText(String, String),
    /// Chooses files to send to it.
    Files(String),
    Trust(String, String, bool),
    /// Where a device's things go, or everyone's.
    Folder(Option<String>),
    /// Something that came: shows it in Files, or copies its words.
    Show(Vec<PathBuf>),
    Copy(String),
    Direct(bool),
}

/// The state for windows that do not know the model, without how far a
/// transfer is.
#[derive(Clone, Default)]
pub struct Known {
    pub on: bool,
    pub devices: Vec<Device>,
}
impl Global for Known {}

struct Way(WeakEntity<Model>);
impl Global for Way {}

pub fn open_way(model: WeakEntity<Model>, cx: &mut App) {
    cx.set_global(Way(model));
    cx.set_global(Known::default());
}

/// Does something with the model once it and every window are free.
fn later(cx: &mut App, does: impl FnOnce(&mut Model, &mut Context<Model>) + 'static) {
    let model = cx.try_global::<Way>().map(|way| way.0.clone());
    cx.defer(move |cx| {
        if let Some(model) = model {
            let _ = model.update(cx, does);
        }
    });
}

/// Asks to whom this goes, in the Nearby panel.
pub fn send_to(paths: Vec<PathBuf>, cx: &mut App) {
    later(cx, move |model, cx| model.open_nearby(Some(Parcel::Files(paths)), cx));
}

pub fn send(to: String, paths: Vec<PathBuf>, cx: &mut App) {
    // A question is not a file.
    if marked(&paths).is_some() {
        return;
    }
    later(cx, move |model, _| model.near_send(to, Parcel::Files(paths)));
}

pub fn open(cx: &mut App) {
    later(cx, |model, cx| model.open_nearby(None, cx));
}

/// Looks for devices, for a window that shows them.
pub fn look(cx: &mut App) {
    later(cx, |model, _| model.near_look(false));
}

/// What comes next from a device, if it is of this kind, for an Open dialog.
/// Dropped, nothing is given to it any more.
pub fn take(
    filter: Option<Arc<Filter>>,
    multiple: bool,
    cx: &mut App,
) -> oneshot::Receiver<Vec<PathBuf>> {
    let (answer, taken) = oneshot::channel();
    later(cx, move |model, _| {
        // What is on its way already was meant for something else.
        let transfers = model.near.state.iter().flat_map(|state| &state.transfers);
        let not = transfers.map(|moving| moving.id.clone()).collect();
        model.near.takers.push(Taker { filter, multiple, not, answer });
        model.near_look(false);
    });
    taken
}

/// A path that stands for the question itself while it is dragged: let go on
/// a folder in Files, what is asked about goes there. Nothing is ever at it.
fn marker(id: &str) -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let plain = !id.is_empty() && !id.contains(['/', '.']);
    plain.then(|| Path::new(&runtime).join("jelly-drop").join(id))
}

/// What a drag of this notice stands for, if it is the question's.
pub fn dragged(notice: &Notice) -> Option<PathBuf> {
    (notice.id == ASK && notice.actions.iter().any(|(key, _)| key == "accept"))
        .then(|| marker(&notice.category))?
}

/// The question these dragged paths stand for.
pub fn marked(paths: &[PathBuf]) -> Option<String> {
    let [one] = paths else { return None };
    let id = one.file_name()?.to_str()?;
    (marker(id)? == *one).then(|| id.to_string())
}

/// What is asked about goes into this folder.
pub fn accept_into(id: String, folder: PathBuf, cx: &mut App) {
    later(cx, move |model, _| model.near_answer(id, folder.to_string_lossy().into_owned(), false));
}

pub fn decline(id: String, cx: &mut App) {
    later(cx, move |model, cx| model.near_does(Go::Decline(id, false), cx));
}

/// A link that is safe to open: nothing but the web.
fn link(text: &str) -> Option<&str> {
    let text = text.trim();
    let web = text.starts_with("https://") || text.starts_with("http://");
    (web && !text.contains(|c: char| c.is_whitespace() || c.is_control())).then_some(text)
}

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(60) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// "3 files, 12 MB", "a text".
fn asked(question: &Question) -> String {
    match (question.text, question.count) {
        (true, _) => "a text".into(),
        (_, 1) => format!("1 file, {}", human_size(question.bytes)),
        (_, count) => format!("{count} files, {}", human_size(question.bytes)),
    }
}

fn does(key: &str, words: &str) -> (String, String) {
    (key.into(), words.into())
}

/// Drop's own picture: its plane on a tile, seen on dark and light glass.
fn plane() -> Icon {
    static PLANE: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let image = PLANE.get_or_init(|| {
        let glyph = String::from_utf8_lossy(icons::SEND);
        let path = glyph.split_once('>').map_or("", |(_, rest)| rest).replace("</svg>", "");
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="112" height="112" viewBox="0 0 448 448"><rect width="448" height="448" rx="98" fill="#4a8ff0"/><g transform="translate(96 96)" fill="white">{path}</g></svg>"##
        );
        Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()))
    });
    Icon::Pixels(image.clone())
}

fn notice(id: u32, title: String, body: String, actions: Vec<(String, String)>) -> Notice {
    let icon = Some(plane());
    Notice { id, app: "Drop".into(), title, body, actions, icon, ..Notice::default() }
}

fn ask_notice(question: &Question, refused: bool) -> Notice {
    let title = format!("{} wants to send {}", question.from, asked(question));
    let body = match (question.text, question.room) {
        _ if question.name_taken => {
            format!("You trust another device named {}. This is not that one", question.from)
        }
        (true, _) => "Its words show once you accept".into(),
        (_, true) => question.names.join(", "),
        (_, false) => "There is not enough room on the disk for it".into(),
    };
    let first = match question.room {
        true => does("accept", "Accept"),
        false => does("folder", "Choose a folder"),
    };
    let second = match (refused, question.can_trust && question.room && !question.name_taken) {
        (true, _) => Some(does("today", "Not again today")),
        (_, true) => Some(does("always", "Always accept")),
        _ => None,
    };
    let actions = [Some(first), second, Some(does("decline", "Decline"))];
    // It goes when the question does, which is after a minute. The question's
    // own name rides along, for a drag of it.
    let category = question.id.clone();
    Notice { category, ..notice(ASK, title, body, actions.into_iter().flatten().collect()) }
}

fn came_notice(recent: &Recent) -> Notice {
    let stays = Some(Duration::from_secs(10));
    if let Some(text) = &recent.text {
        let mut actions = vec![does("copy", "Copy")];
        actions.extend(link(text).map(|_| does("link", "Open link")));
        let title = format!("A text from {}", recent.with);
        return Notice { stays, ..notice(CAME, title, short(text), actions) };
    }
    let mut actions = Vec::new();
    if recent.paths.len() == 1 && recent.error.is_none() {
        actions.push(does("open", "Open"));
    }
    if !recent.paths.is_empty() {
        actions.extend([does("show", "Show in Files"), does("undo", "Undo")]);
    }
    let (title, body) = match &recent.error {
        Some(error) => (format!("{} did not all arrive", recent.what), error.clone()),
        None => (recent.what.clone(), format!("From {}", recent.with)),
    };
    let picture = recent.paths.iter().find(|path| crate::held::picture(path));
    let icon = picture.map(|path| Icon::File(path.clone())).or_else(|| Some(plane()));
    Notice { stays, icon, ..notice(CAME, title, body, actions) }
}

fn failed_notice(recent: &Recent, trusted: bool) -> Notice {
    let error = recent.error.clone().unwrap_or_default();
    let mut actions = vec![does("again", "Try again")];
    if trusted && error == AWAY {
        actions.push(does("later", "Send when it is near"));
    }
    let title = format!("{} did not go to {}", recent.what, recent.with);
    let body = if error == AWAY {
        format!("{error}. Is LocalSend open there, on the same Wi-Fi?")
    } else {
        error
    };
    Notice { stays: Some(Duration::from_secs(10)), ..notice(WENT, title, body, actions) }
}

/// What ended since, the oldest first. Nothing at first: that is old news.
fn ended(old: Option<&State>, new: &State) -> Vec<Recent> {
    let Some(old) = old else { return Vec::new() };
    let known = |recent: &&Recent| old.recent.iter().any(|one| one.id == recent.id);
    let mut fresh: Vec<Recent> =
        new.recent.iter().take_while(|recent| !known(recent)).cloned().collect();
    fresh.reverse();
    fresh
}

/// Of what came, what the dialog's filter lets through.
fn fits(filter: Option<&Filter>, multiple: bool, paths: &[PathBuf]) -> Vec<PathBuf> {
    let lets = |path: &&PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        filter.is_none_or(|filter| filter.lets(&name))
    };
    paths.iter().filter(lets).take(if multiple { usize::MAX } else { 1 }).cloned().collect()
}

// The panel and the page, as lines.

fn copied(copies: &[(Copy, std::time::SystemTime)]) -> Option<&str> {
    match copies.first() {
        Some((Copy::Text(text), _)) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

fn with_icon(line: Line, glyph: &'static [u8]) -> Line {
    match line {
        Line::Row { title, about, tail, act, .. } => {
            Line::Row { icon: Some(glyph), title, about, tail, act }
        }
        line => line,
    }
}

fn go(go: Go) -> Option<Act> {
    Some(Act::Near(go))
}

fn head(near: &Near) -> (Line, Option<Line>) {
    let Some(state) = &near.state else {
        let value = Some("It does not run".into());
        let head = Line::Head { title: "Drop".into(), value, switch: None };
        let why = "jelly-dropd was not found. Update Jelly to get it";
        return (head, Some(Line::Note(why.into())));
    };
    let on = state.settings.receive != Receive::Off;
    let value = match () {
        _ if !on => "Off: nobody can send to this computer".into(),
        _ if !state.receiving => "Not on the network".into(),
        _ => format!("Others see it as {}", state.settings.name),
    };
    let turn = if on { Receive::Off } else { Receive::Everyone };
    let switch = Some((on, Act::Near(Go::Receive(turn))));
    let note = match () {
        _ if !state.problem.is_empty() => Some(state.problem.clone()),
        _ if on && state.open_wifi && state.settings.receive == Receive::Everyone => {
            Some("This Wi-Fi has no password: only devices you trust can send here".into())
        }
        _ => None,
    };
    (Line::Head { title: "Drop".into(), value: Some(value), switch }, note.map(Line::Note))
}

/// The Nearby panel.
pub fn panel(near: &Near, radios: &Radios, copies: &[(Copy, std::time::SystemTime)]) -> Vec<Line> {
    let (head, note) = head(near);
    let mut lines = vec![head];
    lines.extend(note);
    let Some(state) = &near.state else { return lines };
    if let Some(question) = &state.question {
        lines.push(label(&format!("{} wants to send {}", question.from, asked(question))));
        let id = || question.id.clone();
        let mut buttons = match question.room {
            true => vec![(icons::CHECK, "Accept", Act::Near(Go::Accept(id(), false)))],
            false => vec![(icons::FOLDER, "Elsewhere", Act::Near(Go::Where(id())))],
        };
        if question.can_trust && question.room && !question.name_taken {
            buttons.push((icons::LOCK, "Always", Act::Near(Go::Accept(id(), true))));
        }
        buttons.push((icons::CLOSE, "Decline", Act::Near(Go::Decline(id(), false))));
        lines.push(Line::Buttons(buttons));
        if !question.room {
            lines.push(Line::Note("There is not enough room for it on the disk".into()));
        }
    }
    if !state.transfers.is_empty() || !state.waiting.is_empty() {
        lines.push(label("Under way"));
    }
    for moving in &state.transfers {
        let percent = moving.part().map(|part| (part * 100.0) as u8);
        let about = match moving.waiting {
            true => format!("Waiting for {} · click to cancel", moving.with),
            false => format!("{} · click to cancel", capital(&moving.way())),
        };
        let act = go(Go::Cancel(moving.id.clone()));
        lines.push(row(moving.what.clone(), about, Tail::Progress(percent), act));
    }
    for later in &state.waiting {
        let about = format!("When {} is near · click to forget", later.with);
        lines.push(row(later.what.clone(), about, Tail::None, go(Go::Cancel(later.id.clone()))));
    }
    let devices = near.devices();
    match &near.parcel {
        Some(parcel) => {
            lines.push(label(&format!("Send {} to", parcel.words())));
            for device in &devices {
                let act = go(Go::Send(device.fingerprint.clone()));
                let line = row(device.name.clone(), device.model.clone(), Tail::None, act);
                lines.push(with_icon(line, device.glyph()));
            }
            let here = |one: &&Trusted| devices.iter().any(|d| d.fingerprint == one.fingerprint);
            for one in state.settings.trusted.iter().filter(|one| !here(one)) {
                let act = go(Go::Later(one.fingerprint.clone()));
                let line = row(one.name.clone(), "Not here: send when it is near", Tail::None, act);
                lines.push(with_icon(line, icons::CLOCK));
            }
        }
        None => {
            if let Some(text) = copied(copies).filter(|_| !devices.is_empty()) {
                lines.push(label(&format!("Copied · “{}”", short(text))));
                for device in devices.iter().take(3) {
                    let act = go(Go::SendText(device.fingerprint.clone(), text.into()));
                    let line = row(format!("Send to {}", device.name), "", Tail::None, act);
                    lines.push(with_icon(line, icons::COPY));
                }
            }
            lines.push(label("Nearby"));
            for device in &devices {
                let about = if device.trusted { "Trusted" } else { &device.model };
                let act = Some(Act::Details(Detail::Near(device.fingerprint.clone())));
                let line = row(device.name.clone(), about, Tail::None, act);
                lines.push(with_icon(line, device.glyph()));
            }
        }
    }
    if devices.is_empty() {
        let words = "Open LocalSend on the other device, on the same Wi-Fi";
        lines.push(Line::Note(words.into()));
    }
    if near.parcel.is_none() && !state.recent.is_empty() {
        lines.push(label("Recent"));
        for recent in state.recent.iter().take(5) {
            let way = if recent.sending { "To" } else { "From" };
            let about = match &recent.error {
                Some(error) => format!("{way} {} · {error}", recent.with),
                None => format!("{way} {}", recent.with),
            };
            let (title, act) = match &recent.text {
                Some(text) if !recent.sending => (short(text), go(Go::Copy(text.clone()))),
                _ => (recent.what.clone(), go(Go::Show(recent.paths.clone()))),
            };
            let act = act
                .filter(|_| !recent.sending && (recent.text.is_some() || !recent.paths.is_empty()));
            let tail = match recent.text.is_some() && !recent.sending {
                true => Tail::Text("Copy".into()),
                false => Tail::None,
            };
            lines.push(row(title, about, tail, act));
        }
    }
    lines.push(Line::Sep);
    if radios.wifi.as_ref().is_some_and(|wifi| wifi.hotspot.is_some()) {
        let about = "No Wi-Fi around? Make one for the two";
        let act = Some(Act::Details(Detail::Direct));
        lines.push(row("Connect directly", about, Tail::None, act));
    }
    lines.push(row("Drop settings", "", Tail::None, Some(Act::Settings(page("Drop")))));
    lines
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn back() -> Line {
    let act = Some(Act::Back);
    with_icon(row("Back", "", Tail::None, act), icons::BACK)
}

/// One device: what to send it, and how far it is trusted.
pub fn device(
    near: &Near,
    fingerprint: &str,
    copies: &[(Copy, std::time::SystemTime)],
) -> Vec<Line> {
    let mut lines = vec![back()];
    let Some(state) = &near.state else { return lines };
    let here = state.devices.iter().find(|device| device.fingerprint == fingerprint);
    let trusted = state.trusts(fingerprint);
    let Some(name) = here.map(|d| &d.name).or(trusted.map(|t| &t.name)) else {
        lines.push(Line::Note("It is not near any more".into()));
        return lines;
    };
    let value = here.map_or("Not near now", |device| device.model.as_str());
    let value = Some(value.to_string()).filter(|value| !value.is_empty());
    lines.push(Line::Head { title: name.clone(), value, switch: None });
    let to = || fingerprint.to_string();
    if here.is_some() {
        lines.push(row("Send files…", "", Tail::None, go(Go::Files(to()))));
        lines.push(row("Send a text or a link…", "", Tail::None, Some(Act::Type(Typing::Text))));
        if let Some(text) = copied(copies) {
            let act = go(Go::SendText(to(), text.into()));
            lines.push(row("Send what you copied", short(text), Tail::None, act));
        }
    }
    let about = "What it sends comes in without asking";
    let act = go(Go::Trust(to(), name.clone(), trusted.is_none()));
    lines.push(row("Trust this device", about, Tail::Switch(trusted.is_some()), act));
    if let Some(trusted) = trusted {
        let folder = folder_words(&trusted.folder, "Where everything goes");
        lines.push(row("Save to", folder, Tail::Text("Change".into()), go(Go::Folder(Some(to())))));
    }
    lines
}

fn folder_words(folder: &str, usual: &str) -> String {
    match folder {
        "" => usual.into(),
        folder => match std::env::var("HOME")
            .ok()
            .and_then(|home| folder.strip_prefix(home.as_str()).map(|rest| format!("~{rest}")))
        {
            Some(short) => short,
            None => folder.into(),
        },
    }
}

/// The hotspot for two devices without a network.
pub fn direct(radios: &Radios) -> Vec<Line> {
    let mut lines = vec![back()];
    let hotspot = radios.wifi.as_ref().and_then(|wifi| wifi.hotspot.as_ref());
    let Some(hotspot) = hotspot else {
        lines.push(Line::Note("This computer's Wi-Fi cannot make a network".into()));
        return lines;
    };
    let value = Some(if hotspot.on { "On" } else { "Off" }.to_string());
    lines.push(Line::Head { title: "Connect directly".into(), value, switch: None });
    let about = match hotspot.shares_wifi {
        true => "Turns off by itself when you are done",
        false => "Takes this computer off its Wi-Fi until you are done",
    };
    let act = go(Go::Direct(!hotspot.on));
    lines.push(row("Make a network", about, Tail::Switch(hotspot.on), act));
    if let Some(trouble) = &radios.trouble {
        lines.push(Line::Note(trouble.clone()));
    }
    if !hotspot.on {
        return lines;
    }
    if hotspot.password.is_empty() {
        lines.push(Line::Note("Starting…".into()));
        return lines;
    }
    lines.push(Line::Code(wifi_code(&hotspot.name, &hotspot.password)));
    lines.push(Line::Note("Point the phone's camera at it, then open LocalSend there".into()));
    lines.push(row("Network name", "", Tail::Text(hotspot.name.clone()), None));
    lines.push(row("Password", "", Tail::Text(hotspot.password.clone()), None));
    lines
}

/// What a phone's camera joins a Wi-Fi by.
fn wifi_code(name: &str, password: &str) -> String {
    let safe = |text: &str| -> String {
        let special = |c: char| matches!(c, '\\' | ';' | ',' | ':' | '"');
        text.chars().flat_map(|c| special(c).then_some('\\').into_iter().chain([c])).collect()
    };
    format!("WIFI:T:WPA;S:{};P:{};;", safe(name), safe(password))
}

/// The text as a QR code, black on white with the white edge it needs. Made
/// once: the same picture is drawn in every frame.
pub fn code(text: &str) -> Option<Arc<Image>> {
    static LAST: Mutex<Option<(String, Arc<Image>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, image)) = last.as_ref().filter(|(known, _)| known == text) {
        return Some(image.clone());
    }
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).ok()?;
    let mut path = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            path += &format!("M{},{}h1v1h-1z", x + 4, y + 4);
        }
    }
    let side = code.size() + 8;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{0}" viewBox="0 0 {side} {side}" shape-rendering="crispEdges"><rect width="{side}" height="{side}" fill="#fff"/><path d="{path}" fill="#000"/></svg>"##,
        side * 10
    );
    let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
    *last = Some((text.into(), image.clone()));
    Some(image)
}

/// Settings, Drop.
pub fn settings(near: &Near) -> Vec<Line> {
    let (head, note) = head(near);
    let mut lines = vec![head];
    lines.extend(note);
    let Some(state) = &near.state else { return lines };
    let settings = &state.settings;
    lines.push(label("Receive from · Everyone else is always asked about"));
    lines.push(Line::Choice {
        options: ["Everyone, and ask", "Only devices I trust", "Off"].map(String::from).into(),
        chosen: settings.receive as usize,
        to: Pick::Receive,
    });
    let act = Some(Act::Type(Typing::Name));
    let about = "What other devices see";
    lines.push(row("This computer's name", about, Tail::Text(settings.name.clone()), act));
    let folder = folder_words(&settings.folder, "Downloads");
    lines.push(row("Save to", "", Tail::Text(folder), go(Go::Folder(None))));
    lines.push(label("Trusted devices"));
    for one in &settings.trusted {
        let act = Some(Act::Details(Detail::Near(one.fingerprint.clone())));
        let about = folder_words(&one.folder, "");
        lines.push(row(one.name.clone(), about, Tail::Text("Change".into()), act));
    }
    if settings.trusted.is_empty() {
        let words = "None. Choose “Always accept” when a device of yours sends something";
        lines.push(Line::Note(words.into()));
    }
    lines.push(Line::Note(
        "Works with LocalSend, a free app for phones and other computers. \
         Nothing leaves the local network"
            .into(),
    ));
    lines
}

// The program, over D-Bus.

/// Hears the program for as long as the shell runs.
pub fn watch(tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = listen(&tell) {
            log::warn!("Drop is not heard: {error}");
        }
    });
}

fn listen(tell: &Teller) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let messages = MessageIterator::from(&bus);
    let dbus = DBusProxy::new(&bus)?;
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    dbus.add_match_rule(signal().sender(NAME)?.path(PATH)?.member("Changed")?.build())?;
    let comes_and_goes =
        signal().sender("org.freedesktop.DBus")?.member("NameOwnerChanged")?.arg(0, NAME)?.build();
    dbus.add_match_rule(comes_and_goes)?;
    // Not started just to be asked.
    if dbus.name_has_owner(NAME.try_into()?)? {
        tell_state(&bus, tell);
    }
    for message in messages {
        let message = message?;
        let header = message.header();
        match header.member().map(|member| member.as_str()) {
            Some("Changed") if header.path().is_some_and(|path| path.as_str() == PATH) => {
                if let Some(state) = message.body().deserialize::<String>().ok().and_then(read) {
                    let _ = tell.unbounded_send(News::Near(Some(state)));
                }
            }
            Some("NameOwnerChanged") => {
                let Ok((name, _, new)) = message.body().deserialize::<(String, String, String)>()
                else {
                    continue;
                };
                if name != NAME {
                } else if new.is_empty() {
                    let _ = tell.unbounded_send(News::Near(None));
                } else {
                    tell_state(&bus, tell);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn read(text: String) -> Option<State> {
    serde_json::from_str(&text).inspect_err(|error| log::warn!("Drop said: {error}")).ok()
}

/// Asked at a call, the program starts if it does not run (D-Bus activation).
fn tell_state(bus: &Connection, tell: &Teller) {
    let answer = bus.call_method(Some(NAME), PATH, Some(NAME), "State", &());
    match answer.and_then(|answer| answer.body().deserialize::<String>()) {
        Ok(text) => {
            if let Some(state) = read(text) {
                let _ = tell.unbounded_send(News::Near(Some(state)));
            }
        }
        Err(error) => log::info!("Drop is not there: {error}"),
    }
}

/// Why it said no, in its own words.
fn why(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, Some(words), _) if !name.contains("ServiceUnknown") => words,
        zbus::Error::MethodError(..) => "Drop does not run on this computer".into(),
        error => error.to_string(),
    }
}

impl Model {
    /// Calls the program from a thread of its own; it says why where it cannot.
    fn near_call<A>(&self, method: &'static str, args: A)
    where
        A: serde::Serialize + zbus::zvariant::DynamicType + Send + 'static,
    {
        let (Some(bus), tell) = (self.bus.clone(), self.tell.clone()) else { return };
        std::thread::spawn(move || {
            if let Err(error) = bus.call_method(Some(NAME), PATH, Some(NAME), method, &args) {
                let notice = notice(WENT, "Drop could not do that".into(), why(error), Vec::new());
                let stays = Some(Duration::from_secs(6));
                let _ = tell.unbounded_send(News::Notice(Notice { stays, ..notice }));
            }
        });
    }

    fn near_set(&mut self, change: impl FnOnce(&mut Settings)) {
        let Some(state) = &mut self.near.state else { return };
        change(&mut state.settings);
        match serde_json::to_string(&state.settings) {
            Ok(settings) => self.near_call("Set", (settings,)),
            Err(error) => log::warn!("Drop's settings: {error}"),
        }
    }

    pub fn near_rename(&mut self, name: &str) {
        let name: String = name.trim().chars().take(60).collect();
        self.near_set(|settings| {
            settings.name = if name.is_empty() { "Jelly".into() } else { name }
        });
    }

    /// The program's state, for a page that shows it: it may have ended
    /// because it is off.
    pub fn near_wake(&self) {
        let (Some(bus), tell) = (self.bus.clone(), self.tell.clone()) else { return };
        std::thread::spawn(move || tell_state(&bus, &tell));
    }

    /// Looks for devices. When it is off only if they are `wanted`: that
    /// opens the port for a while.
    pub fn near_look(&mut self, wanted: bool) {
        let fresh = self.near.looked.is_some_and(|at| at.elapsed() < FRESH);
        if !(self.near.on() || wanted) || (fresh && !wanted) {
            return;
        }
        self.near.looked = Some(Instant::now());
        let Some(bus) = self.bus.clone() else { return };
        // Nobody asked for it by name, so nobody is told where it cannot.
        std::thread::spawn(move || {
            if let Err(error) = bus.call_method(Some(NAME), PATH, Some(NAME), "Look", &()) {
                log::info!("Drop does not look: {error}");
            }
        });
    }

    fn near_answer(&mut self, id: String, folder: String, trust: bool) {
        self.near_call("Accept", (id, folder, trust));
    }

    fn near_send(&mut self, to: String, parcel: Parcel) {
        let (paths, text) = parcel.parts();
        self.near_call("Send", (to, strings(paths), text));
    }

    /// The panel, with something to send or without. Asked for again without
    /// while it is open, it closes.
    pub fn open_nearby(&mut self, parcel: Option<Parcel>, cx: &mut Context<Self>) {
        let open = self.panel_shows(Panel::Nearby, cx);
        if open && parcel.is_none() && self.near.parcel.is_none() {
            return self.close_panel(cx);
        }
        self.near.parcel = parcel;
        self.open_panel(Panel::Nearby, cx);
        cx.notify();
    }

    pub fn near_does(&mut self, what: Go, cx: &mut Context<Self>) {
        match what {
            Go::Receive(receive) => self.near_set(|settings| settings.receive = receive),
            Go::Accept(id, trust) => self.near_answer(id, String::new(), trust),
            Go::Where(id) => self.near_pick(folder_ask(), cx, move |model, paths, _| {
                if let Some(folder) = paths.into_iter().next() {
                    model.near_answer(id, folder.to_string_lossy().into_owned(), false);
                }
            }),
            Go::Decline(id, today) => {
                let from = self.near.state.as_ref().and_then(|state| state.question.as_ref());
                if let Some(from) = from.map(|question| question.from.clone()) {
                    self.near.refused.insert(from);
                }
                self.near_call("Decline", (id, today));
            }
            Go::Cancel(id) => self.near_call("Cancel", (id,)),
            Go::Send(to) => {
                if let Some(parcel) = self.near.parcel.take() {
                    self.near_send(to, parcel);
                }
            }
            Go::Later(to) => {
                if let Some(parcel) = self.near.parcel.take() {
                    let (paths, text) = parcel.parts();
                    self.near_call("SendLater", (to, strings(paths), text));
                }
            }
            Go::SendText(to, text) => self.near_send(to, Parcel::Text(text)),
            Go::Files(to) => {
                let ask = pick::Ask {
                    app: "jelly-drop-send".into(),
                    title: "Choose what to send".into(),
                    accept: Some("Send".into()),
                    multiple: true,
                    ..pick::Ask::default()
                };
                self.near_pick(ask, cx, move |model, paths, _| {
                    model.near_send(to, Parcel::Files(paths));
                });
            }
            Go::Trust(fingerprint, name, on) => self.near_set(|settings| {
                settings.trusted.retain(|one| one.fingerprint != fingerprint);
                if on {
                    let folder = String::new();
                    settings.trusted.push(Trusted { fingerprint, name, folder });
                }
            }),
            Go::Folder(whose) => self.near_pick(folder_ask(), cx, move |model, paths, _| {
                let Some(folder) = paths.into_iter().next() else { return };
                let folder = folder.to_string_lossy().into_owned();
                model.near_set(|settings| match whose {
                    None => settings.folder = folder,
                    Some(who) => {
                        let one = settings.trusted.iter_mut().find(|one| one.fingerprint == who);
                        if let Some(one) = one {
                            one.folder = folder;
                        }
                    }
                });
            }),
            Go::Show(paths) => self.hear(News::ShowFiles { paths, items: true }, cx),
            Go::Copy(text) => {
                self.copy(Copy::Text(text));
                let flash = Flash { icon: icons::COPY, level: None, text: "copied".into() };
                self.hear(News::Flash(flash), cx);
            }
            Go::Direct(on) => self.near_direct(on, cx),
        }
        cx.notify();
    }

    /// Files' own chooser, then what to do with what was chosen.
    fn near_pick(
        &mut self,
        ask: pick::Ask,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Model, Vec<PathBuf>, &mut Context<Self>) + 'static,
    ) {
        let (answer, picked) = oneshot::channel();
        self.pick(ask, answer, cx);
        cx.spawn(async move |model, cx| {
            let Ok(Some(picked)) = picked.await else { return };
            let _ = model.update(cx, |model, cx| then(model, picked.paths, cx));
        })
        .detach();
    }

    /// What a button of one of its notices does. False: not one of its own.
    pub(crate) fn near_notice(&mut self, id: u32, action: &str, cx: &mut Context<Self>) -> bool {
        match id {
            ASK => {
                let question = self.near.state.as_ref().and_then(|state| state.question.clone());
                let Some(Question { id, .. }) = question else { return true };
                match action {
                    "accept" => self.near_does(Go::Accept(id, false), cx),
                    "always" => self.near_does(Go::Accept(id, true), cx),
                    "decline" => self.near_does(Go::Decline(id, false), cx),
                    "today" => self.near_does(Go::Decline(id, true), cx),
                    "folder" => self.near_does(Go::Where(id), cx),
                    _ => {}
                }
            }
            CAME => {
                let Some(came) = self.near.came.clone() else { return true };
                match action {
                    "open" => {
                        if let Some(path) = came.paths.into_iter().next() {
                            std::thread::spawn(move || open_file(&path));
                        }
                    }
                    "show" => self.near_does(Go::Show(came.paths), cx),
                    "undo" => {
                        self.held.0.retain(|thing| !came.paths.contains(&thing.path));
                        self.held_changed(cx);
                        self.engine.start(Task::Trash(came.paths));
                    }
                    "copy" => self.near_does(Go::Copy(came.text.unwrap_or_default()), cx),
                    "link" => {
                        // Not through a shell: the words are a stranger's.
                        if let Some(link) = came.text.as_deref().and_then(link) {
                            open_link(link.to_string());
                        }
                    }
                    _ => {}
                }
            }
            WENT => {
                let Some(failed) = self.near.failed.clone() else { return true };
                let Some(to) = failed.to else { return true };
                let (paths, text) = (strings(failed.paths), failed.text.unwrap_or_default());
                match action {
                    "again" => self.near_call("Send", (to, paths, text)),
                    "later" => self.near_call("SendLater", (to, paths, text)),
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    /// What the program says now; `None` when it has ended.
    pub(crate) fn hear_near(&mut self, new: Option<State>, cx: &mut Context<Self>) {
        let old = self.near.state.take();
        // Ended, as when it is off: how it is set still shows.
        let ended_well = |old: &State| State { settings: old.settings.clone(), ..State::default() };
        let Some(new) = new.or_else(|| old.as_ref().map(ended_well)) else { return };
        if old.as_ref() == Some(&new) {
            self.near.state = old;
            return;
        }
        if old.as_ref().is_some_and(|old| old.moved_only(&new)) {
            self.near.state = Some(new);
            // Only the ring moves, and only where it is seen.
            if self.island_seen() {
                self.share_clock.update(cx, |_, cx| cx.notify());
            }
            return;
        }
        let asked = |state: &State| state.question.as_ref().map(|question| question.id.clone());
        let (before, now) = (old.as_ref().and_then(asked), asked(&new));
        if before != now {
            if before.is_some() {
                let told = self.shelf.close(ASK, Closed::Asked);
                self.tell_apps(told, cx);
            }
            if let Some(question) = &new.question {
                let refused = self.near.refused.contains(&question.from);
                self.add_notice(ask_notice(question, refused), cx);
            }
        }
        self.near.since.retain(|(id, _)| new.transfers.iter().any(|moving| moving.id == *id));
        for moving in &new.transfers {
            if self.near.since.iter().any(|(id, _)| *id == moving.id) {
                continue;
            }
            self.near.since.push((moving.id.clone(), Instant::now()));
            cx.spawn(async move |model, cx| {
                // cost: one wake for each transfer, as it becomes worth showing.
                cx.background_executor().timer(SOON).await;
                let _ = model.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let done = old.as_ref().is_some_and(|old| !old.transfers.is_empty());
        if done && new.transfers.is_empty() && self.near.direct {
            self.end_direct(DIRECT_AFTER, cx);
        }
        let ended = ended(old.as_ref(), &new);
        self.near.state = Some(new);
        for recent in ended {
            self.near_ended(recent, cx);
        }
        let known = Known { on: self.near.on(), devices: self.near.devices() };
        let same = cx
            .try_global::<Known>()
            .is_some_and(|old| old.on == known.on && old.devices == known.devices);
        if !same {
            cx.set_global(known);
        }
        cx.notify();
    }

    fn near_ended(&mut self, recent: Recent, cx: &mut Context<Self>) {
        // The user stopped it: they know.
        if recent.error.as_deref() == Some("Cancelled") {
            return;
        }
        match (recent.sending, &recent.error) {
            (true, None) => {
                let text = format!("sent to {}", recent.with).into();
                self.hear(News::Flash(Flash { icon: icons::SEND, level: None, text }), cx);
            }
            (true, Some(_)) => {
                let state = self.near.state.as_ref();
                let to = recent.to.as_deref().unwrap_or_default();
                let trusted = state.is_some_and(|state| state.trusts(to).is_some());
                let notice = failed_notice(&recent, trusted);
                self.near.failed = Some(recent);
                self.add_notice(notice, cx);
            }
            (false, None) if !self.near.takers.is_empty() => {
                // A dialog takes files, not folders.
                let paths = recent.paths.clone();
                let files = cx.background_executor().spawn(async move {
                    paths.into_iter().filter(|path| path.is_file()).collect::<Vec<_>>()
                });
                cx.spawn(async move |model, cx| {
                    let files = files.await;
                    let _ = model.update(cx, |model, cx| {
                        let given = model.give_taker(&recent.id, &files);
                        if let Some(rest) = without(recent, &given) {
                            model.near_came(rest, cx);
                        }
                    });
                })
                .detach();
            }
            (false, _) => self.near_came(recent, cx),
        }
    }

    /// Says what came, and puts it on the shelf.
    fn near_came(&mut self, recent: Recent, cx: &mut Context<Self>) {
        if recent.error.is_none() && (1..=HELD).contains(&recent.paths.len()) {
            self.hold(&recent.paths, cx);
        }
        let notice = came_notice(&recent);
        self.near.comes += 1;
        let count = self.near.comes;
        // A small picture of it, made off this thread: a phone's
        // photo is far too large to be drawn as it is.
        let Some(Icon::File(path)) = notice.icon.clone() else {
            self.near.came = Some(recent);
            return self.add_notice(notice, cx);
        };
        let small = cx.background_executor().spawn(async move { small(&path) });
        cx.spawn(async move |model, cx| {
            let icon = small.await.map(Icon::File).or_else(|| Some(plane()));
            let _ = model.update(cx, |model, cx| {
                // Its buttons go by `came`: both change at once, and
                // never back to something older.
                if model.near.comes == count {
                    model.near.came = Some(recent);
                    model.add_notice(Notice { icon, ..notice }, cx);
                }
            });
        })
        .detach();
    }

    /// Gives what came to the newest dialog that waits for it and takes it.
    fn give_taker(&mut self, id: &String, paths: &[PathBuf]) -> Vec<PathBuf> {
        self.near.takers.retain(|taker| !taker.answer.is_canceled());
        let found = (self.near.takers.iter().enumerate().rev())
            .filter(|(_, taker)| !taker.not.contains(id))
            .map(|(at, taker)| (at, fits(taker.filter.as_deref(), taker.multiple, paths)))
            .find(|(_, paths)| !paths.is_empty());
        let Some((at, paths)) = found else { return Vec::new() };
        let answer = self.near.takers.remove(at).answer;
        answer.send(paths.clone()).map_or_else(|_| Vec::new(), |()| paths)
    }

    fn near_direct(&mut self, on: bool, cx: &mut Context<Self>) {
        // One that the user has on already is theirs, and stays.
        if on && hotspot_on(&self.radios) {
            return;
        }
        self.near_marks(on);
        self.radio(Job::Hotspot(on));
        if on {
            self.end_direct(DIRECT, cx);
        }
    }

    fn near_marks(&mut self, direct: bool) {
        self.near.direct = direct;
        let Some(mark) = crate::state_path(HOTSPOT) else { return };
        std::thread::spawn(move || {
            let done = match direct {
                true => crate::write_whole(&mark, b""),
                false => std::fs::remove_file(&mark),
            };
            if let Err(error) = done
                && direct
            {
                log::warn!("the hotspot stays on if the shell ends: {error}");
            }
        });
    }

    /// Turns Drop's own hotspot off after this long, unless something is
    /// under way or asked meanwhile.
    fn end_direct(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.near.directs += 1;
        let count = self.near.directs;
        cx.spawn(async move |model, cx| {
            // cost: one wake, minutes after the hotspot was last needed.
            cx.background_executor().timer(after).await;
            let _ = model.update(cx, |model, cx| {
                let state = model.near.state.as_ref();
                let busy = state.is_some_and(|s| !s.transfers.is_empty() || s.question.is_some());
                if model.near.direct && model.near.directs == count {
                    match busy {
                        true => model.end_direct(DIRECT_AFTER, cx),
                        false => model.near_direct(false, cx),
                    }
                }
            });
        })
        .detach();
    }

    /// The hotspot went on or off: Drop listens on the networks there are now.
    pub(crate) fn near_networks(&mut self, before: &Radios, cx: &mut Context<Self>) {
        let known = self.radios.wifi.as_ref().is_some_and(|wifi| wifi.hotspot.is_some());
        if self.near.direct && known {
            match (hotspot_on(before), hotspot_on(&self.radios)) {
                // Off by someone else: the next one is not Drop's.
                (true, false) => self.near_marks(false),
                // Left on by the shell before this one, or already off.
                (false, true) if self.near.directs == 0 => self.end_direct(DIRECT_AFTER, cx),
                (false, false) if self.near.directs == 0 => self.near_marks(false),
                _ => {}
            }
        }
        let on = |radios: &Radios| {
            let hotspot = radios.wifi.as_ref().and_then(|wifi| wifi.hotspot.as_ref());
            hotspot.is_some_and(|hotspot| hotspot.on && !hotspot.password.is_empty())
        };
        if self.near.on() && on(before) != on(&self.radios) {
            self.near_call("Renew", ());
        }
    }

    /// The launcher's `send`: what lies in the usual folders, the newest
    /// first, read once each time it is typed.
    pub fn near_offers(&mut self, cx: &mut Context<Self>) {
        let read = cx.background_executor().spawn(async { offers() });
        cx.spawn(async move |model, cx| {
            let offers = read.await;
            let _ = model.update(cx, |model, cx| {
                model.near.offers = offers;
                cx.notify();
            });
        })
        .detach();
    }
}

fn hotspot_on(radios: &Radios) -> bool {
    let hotspot = radios.wifi.as_ref().and_then(|wifi| wifi.hotspot.as_ref());
    hotspot.is_some_and(|hotspot| hotspot.on)
}

/// What is left of what came once a dialog has taken its part.
fn without(mut recent: Recent, given: &[PathBuf]) -> Option<Recent> {
    if given.is_empty() {
        return Some(recent);
    }
    recent.paths.retain(|path| !given.contains(path));
    recent.what = match recent.paths.as_slice() {
        [] => return None,
        [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        more => format!("{} more files", more.len()),
    };
    Some(recent)
}

fn folder_ask() -> pick::Ask {
    pick::Ask {
        app: "jelly-drop-folder".into(),
        title: "Choose where it goes".into(),
        folders: true,
        ..pick::Ask::default()
    }
}

fn strings(paths: Vec<PathBuf>) -> Vec<String> {
    paths.into_iter().map(|path| path.to_string_lossy().into_owned()).collect()
}

fn small(path: &Path) -> Option<PathBuf> {
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache"));
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(home)?;
    thumbs::get(&cache, path, false)
}

fn open_file(path: &Path) {
    use crate::fileops::open::{default_app, launch};
    let mime = crate::files::icons::mime(&path.to_string_lossy(), path.is_dir());
    let app = default_app(mime).ok_or_else(|| "no app opens it".to_string());
    if let Err(error) = app.and_then(|app| launch(&app, &[path.into()])) {
        log::warn!("could not open what came: {error}");
    }
}

fn open_link(link: String) {
    std::thread::spawn(move || {
        let started = std::process::Command::new("xdg-open").arg(link).status();
        if let Err(error) = started {
            log::warn!("could not open the link: {error}");
        }
    });
}

fn offers() -> Vec<PathBuf> {
    let dirs = crate::files::places::Dirs::from_env();
    let mut found = Vec::new();
    for folder in crate::files::places::favourites(&dirs.config, &dirs.home)
        .into_iter()
        .map(|place| place.path)
    {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten().take(5000) {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            let Some(about) = entry.metadata().ok().filter(|about| about.is_file() && !hidden)
            else {
                continue;
            };
            found.push((about.modified().ok(), entry.path()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.dedup_by(|a, b| a.1 == b.1);
    found.into_iter().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(text: &str) -> State {
        read(text.into()).unwrap()
    }

    #[test]
    fn a_newer_program_loses_no_setting_of_its_own() {
        let now = state(r#"{"settings":{"receive":"trusted","name":"Jelly","later":7},"new":1}"#);
        assert_eq!(now.settings.receive, Receive::Trusted);
        let back = serde_json::to_string(&now.settings).unwrap();
        assert!(back.contains(r#""later":7"#), "{back}");
    }

    #[test]
    fn only_what_ended_since_is_news() {
        let old = state(r#"{"recent":[{"id":"b"},{"id":"a"}]}"#);
        let new = state(r#"{"recent":[{"id":"d"},{"id":"c"},{"id":"b"}]}"#);
        let ids = |list: Vec<Recent>| list.into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!(ids(ended(Some(&old), &new)), ["c", "d"]);
        assert!(ended(None, &new).is_empty(), "at the start it is all old");
    }

    #[test]
    fn a_moving_ring_is_told_from_real_news() {
        let at = |bytes: u64, what: &str| {
            state(&format!(
                r#"{{"transfers":[{{"id":"a","what":"{what}","bytes":{bytes},"total":9}}]}}"#
            ))
        };
        assert!(at(1, "x").moved_only(&at(2, "x")));
        assert!(!at(1, "x").moved_only(&at(2, "y")));
        assert!(!at(1, "x").moved_only(&at(1, "x")));
        assert_eq!(at(9, "x").transfers[0].part(), Some(1.0));
    }

    #[test]
    fn a_dialog_gets_only_what_it_takes() {
        let paths: Vec<PathBuf> = ["/a/x.pdf", "/a/1.jpg", "/a/2.JPG"].map(PathBuf::from).into();
        let photos = Filter::globs("Pictures", &["*.jpg"]);
        assert_eq!(fits(Some(&photos), true, &paths), paths[1..]);
        assert_eq!(fits(Some(&photos), false, &paths), paths[1..2]);
        assert_eq!(fits(None, false, &paths), paths[..1]);
        assert!(fits(Some(&photos), true, &paths[..1]).is_empty());
    }

    #[test]
    fn what_a_dialog_left_is_still_told() {
        let came = |paths: &[&str]| Recent {
            what: "3 files".into(),
            paths: paths.iter().map(PathBuf::from).collect(),
            ..Recent::default()
        };
        let given = [PathBuf::from("/a/1.jpg")];
        assert!(without(came(&["/a/1.jpg"]), &given).is_none());
        let rest = without(came(&["/a/1.jpg", "/a/2.jpg"]), &given).unwrap();
        assert_eq!((rest.what.as_str(), rest.paths.len()), ("2.jpg", 1));
        assert_eq!(without(came(&["/a/1.jpg"]), &[]).unwrap().what, "3 files");
    }

    #[test]
    fn only_a_plain_web_address_is_a_link() {
        assert_eq!(link(" https://example.org/a?b "), Some("https://example.org/a?b"));
        assert_eq!(link("see https://example.org"), None);
        assert_eq!(link("https://example.org and more"), None);
        assert_eq!(link("file:///etc/passwd"), None);
        assert_eq!(link("--help"), None);
    }

    #[test]
    fn the_question_offers_what_fits_it() {
        let keys = |question: &Question, refused| -> Vec<String> {
            ask_notice(question, refused).actions.into_iter().map(|(key, _)| key).collect()
        };
        let question = Question { can_trust: true, room: true, count: 2, ..Question::default() };
        assert_eq!(keys(&question, false), ["accept", "always", "decline"]);
        assert_eq!(keys(&question, true), ["accept", "today", "decline"]);
        let nameless = Question { can_trust: false, ..question.clone() };
        assert_eq!(keys(&nameless, false), ["accept", "decline"]);
        let full = Question { room: false, ..question };
        assert_eq!(keys(&full, false), ["folder", "decline"]);
    }

    #[test]
    fn a_wifi_code_escapes_what_would_end_it() {
        assert_eq!(wifi_code("Jelly", r#"a;b\c"#), r#"WIFI:T:WPA;S:Jelly;P:a\;b\\c;;"#);
        assert!(code("WIFI:T:WPA;S:Jelly;P:12345678;;").is_some());
    }

    #[test]
    fn the_panel_says_whom_it_can_go_to() {
        let json = r#"{"receiving":true,"devices":[{"fingerprint":"1","name":"Phone","kind":"mobile"}],
            "settings":{"name":"Jelly","trusted":[{"fingerprint":"2","name":"Tablet"}]}}"#;
        let mut near = Near { state: Some(state(json)), ..Near::default() };
        let acts = |near: &Near| -> Vec<Act> {
            let lines = panel(near, &Radios::default(), &[]);
            let act = |line| if let Line::Row { act, .. } = line { act } else { None };
            lines.into_iter().filter_map(act).collect()
        };
        assert!(acts(&near).contains(&Act::Details(Detail::Near("1".into()))));
        near.parcel = Some(Parcel::Files(vec!["/a/b.pdf".into()]));
        let now = acts(&near);
        assert!(now.contains(&Act::Near(Go::Send("1".into()))));
        assert!(now.contains(&Act::Near(Go::Later("2".into()))), "trusted, and away");
    }
}
