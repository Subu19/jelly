//! Panels and settings made of switches, sliders and choices. What they hold
//! comes from `pages.rs`; this draws it with the parts in `ui.rs` and makes
//! it work with the keys, the mouse and the touchpad.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseMoveEvent, ObjectFit, Pixels, Role, ScrollHandle, SharedString, Size, Subscription,
    Window, canvas, div, point, prelude::*, px, relative,
};
use jelly_core::{
    config::is_video,
    desktop::Action,
    ipc::{Panel, Request},
    outputs::WantedMode,
};

use crate::{
    Model,
    device::{Battery, Flash},
    displays::{self, Frame, Side},
    known::{self, Known},
    link::News,
    mic::{self, Tier},
    nearby::{self, Go, Receive},
    pages::{self, Act, Detail, Do, Glance, Line, Output, Pick, Slide, Tail, Typing, World},
    radio::{Answer, Field, Job, Question, Radios, Scan},
    settings::{self, Doc},
    system::{self, System},
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, ICON, ICON_LARGE, ICON_SMALL, LABEL, PANEL_INSET,
        S1, S2, S3, S4, S5, S6, color, icon, icons, ink, nested, quiet, smoke, sp, tx, well,
    },
    ui, walls,
};

const PAD: f32 = PANEL_INSET;
/// The Settings window: a window of its own, which floats, tiles and closes
/// like any other.
pub const APP_ID: &str = "jelly-settings";
pub const SETTINGS_SIZE: (f32, f32) = (1040.0, 720.0);
/// A wallpaper to choose, 16:9.
const TILE: (f32, f32) = (136.0, 84.0);
/// The canvas the monitors are arranged on.
const ARRANGE_H: f32 = 200.0;
/// A QR code, large enough for a camera at arm's length.
const CODE: f32 = 200.0;
/// A panel's tallest.
const PANEL_MOST: f32 = 620.0;
/// Sound's: its apps and microphone show whole, Boost and the studio mic
/// too, without a scroll.
const SOUND_MOST: f32 = 920.0;

fn most(panel: Panel) -> f32 {
    if panel == Panel::Sound { SOUND_MOST } else { PANEL_MOST }
}

/// About how tall a line is drawn, for a panel's first size; once drawn,
/// the panel is as tall as what it holds.
pub fn height(line: &Line) -> f32 {
    match line {
        Line::Head { .. } => 84.0,
        Line::Row { .. } => 53.0,
        Line::Label(_) => 26.0,
        Line::Slider { .. } => 53.0,
        Line::Choice { .. } => 53.0,
        Line::Swatches { .. } => 53.0,
        Line::Big { .. } => 110.0,
        Line::Note(_) => 53.0,
        Line::Sep => 12.0,
        Line::Buttons(_) => 90.0,
        Line::Ask { .. } => 120.0,
        Line::Field(..) => 53.0,
        Line::Pictures { .. } => 140.0,
        Line::Code(_) => CODE + 24.0,
        Line::Arrange { .. } => ARRANGE_H + 8.0,
        Line::Looks(_) => 200.0,
        Line::Outputs(_) => 120.0,
        Line::Hello { .. } => 80.0,
        Line::Glance(_) => 166.0,
    }
}

/// The width of a status panel, and about its height for what it holds.
pub fn size(panel: Panel, lines: &[Line]) -> (f32, f32) {
    let width = if panel == Panel::Notices { 380.0 } else { 350.0 };
    let tall: f32 = lines.iter().map(height).sum();
    (width, (tall + 2.0 * PAD).clamp(100.0, most(panel)))
}

/// How far the rows are scrolled once the line from `top` to `bottom` must
/// show: not at all if it shows already, else just far enough.
fn follow(scrolled: f32, (top, bottom): (f32, f32), shown: f32) -> f32 {
    if top < scrolled {
        top
    } else if bottom > scrolled + shown {
        bottom - shown
    } else {
        scrolled
    }
    .max(0.0)
}

/// The microphone heard while the Sound page shows: `parec`, as the beat
/// listener, from the input. It is named `jelly`, so the island does not
/// count it as an app listening. Gone with the page.
/// One `parec`, started, read and ended on a thread of its own: never the
/// UI thread. `ended`: it stopped, or never started.
struct Ears {
    child: std::sync::Arc<std::sync::Mutex<Option<std::process::Child>>>,
    ended: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Ears {
    fn alive(&self) -> bool {
        !self.ended.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        self.ended.store(true, std::sync::atomic::Ordering::Relaxed);
        let child = self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut child) = child {
            std::thread::spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

/// How many of the microphone's last levels show.
const HEARD: usize = 14;

pub struct ControlView {
    model: Entity<Model>,
    panel: Panel,
    /// The page of the settings.
    page: usize,
    /// It is the Settings window, not a panel of the island.
    window: bool,
    /// In Settings, the keys are on the list of pages, not on a page.
    side: bool,
    /// In Settings, the search field was clicked: the keys type into it.
    finding: bool,
    /// In Settings, words typed to find a setting on any page.
    query: String,
    doc: Option<Result<Doc, String>>,
    path: Option<PathBuf>,
    /// What went wrong last.
    note: Option<String>,
    /// The place the keys are on.
    stop: usize,
    /// The answer being typed to the radios' question, and that question.
    typed: String,
    /// What is being typed in Settings, and the words so far.
    typing: Option<(Typing, String)>,
    /// Every keyboard layout xkb knows, once read.
    layouts: Vec<(String, String)>,
    /// Default apps and the time, as last asked.
    known: Known,
    clock12: bool,
    /// Pictures for the desktop; their small copies are the model's.
    walls: Vec<PathBuf>,
    /// Folders of pictures typed in, besides the usual ones.
    folders: Vec<PathBuf>,
    asked: Option<Question>,
    /// A password shows as typed, not as dots.
    reveal: bool,
    /// The details of a network or a device, over the list.
    detail: Option<Detail>,
    /// Bluetooth looks for devices while they show.
    scan: Option<Scan>,
    /// The slider being dragged, by line.
    dragging: Option<usize>,
    /// The keys were used last: only then the chosen control shows a ring.
    keyed: bool,
    /// The button, by line and place, that asks before it ends the session
    /// or turns the machine off: pressed once, it waits for a second press.
    armed: Option<(usize, usize)>,
    /// Levels the user set, kept over what the system says until it agrees.
    held: HashMap<usize, (f32, Instant)>,
    /// Where each line was drawn last, to scroll the keys' place into sight.
    places: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// How tall a panel's rows were drawn, to fit the panel to them.
    content: Rc<Cell<f32>>,
    /// The made-up world of pictures of the shell, in place of the real one.
    sample: Option<(Radios, System, Option<Battery>)>,
    /// Whom the Overview greets.
    name: String,
    /// The microphone, heard while the Sound page shows, and its last levels;
    /// with the studio mic on, what others hear too. Heard from which
    /// microphone, and whether cleaned.
    ears: Vec<Ears>,
    heard: VecDeque<f32>,
    heard_out: VecDeque<f32>,
    listening: Option<(String, bool)>,
    about: Vec<(String, String)>,
    size: (f32, f32),
    focus: FocusHandle,
    /// The rows of a status panel taller than the panel.
    scroll: ScrollHandle,
    /// Where the monitors' canvas is on screen.
    canvas: Rc<RefCell<Option<Bounds<Pixels>>>>,
    /// A monitor being dragged on it.
    carry: Option<Carry>,
    _seen: Subscription,
    _ticks: Subscription,
}

/// A monitor dragged on the canvas: which, where the pointer holds it from
/// its corner, the frame it is drawn in while it moves, where it was, and
/// where it is dropped so far, in logical pixels.
#[derive(Clone, Copy)]
struct Carry {
    tile: usize,
    grab: (f32, f32),
    frame: Frame,
    from: [i32; 2],
    to: [i32; 2],
}

/// Minutes after midnight, in quarters of an hour, from 0 to 1 over the day.
fn night_minutes(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 96.0).round() as u32 % 96 * 15
}

impl ControlView {
    pub fn new(
        model: Entity<Model>,
        panel: Panel,
        page: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let seen = cx.observe(&model, |view, _, cx| {
            // The system says how things are now.
            if view.dragging.is_none() {
                view.prune(cx);
            }
            view.follow_question(cx);
            // Another microphone, the studio mic on or off, or Settings
            // hidden or shown again.
            view.keep_listening(cx);
            cx.notify();
        });
        // How far a transfer is, while the panel that shows it is open.
        let ticks = cx.observe(&model.read(cx).share_clock.clone(), |view, _, cx| {
            if view.panel == Panel::Nearby {
                cx.notify();
            }
        });
        let own = panel == Panel::Settings;
        let testing = std::env::var_os("JELLY_TEST").is_some();
        let sample =
            (testing && std::env::var_os("JELLY_TEST_WORLD").is_some()).then(pages::sample);
        let name = String::new();
        let mut view = ControlView {
            model,
            panel,
            page: page % pages::PAGES.len(),
            window: own,
            side: true,
            finding: false,
            query: String::new(),
            doc: None,
            path: None,
            note: None,
            stop: 0,
            typed: String::new(),
            typing: None,
            layouts: Vec::new(),
            known: Known::default(),
            clock12: known::twelve_hours(),
            walls: Vec::new(),
            folders: walls::folders(),
            asked: None,
            reveal: false,
            detail: None,
            scan: None,
            dragging: None,
            keyed: false,
            armed: None,
            held: HashMap::new(),
            places: Rc::default(),
            content: Rc::default(),
            sample,
            name,
            ears: Vec::new(),
            heard: VecDeque::new(),
            heard_out: VecDeque::new(),
            listening: None,
            about: Vec::new(),
            size: (0.0, 0.0),
            focus,
            scroll: ScrollHandle::new(),
            canvas: Rc::default(),
            carry: None,
            _seen: seen,
            _ticks: ticks,
        };
        view.load();
        if own {
            // Who is greeted, and what the computer is: user lookups can go
            // over the network and /proc/cpuinfo is long, so not here.
            cx.spawn(async move |view, cx| {
                let found = cx.background_executor().spawn(async { (greeting(), pages::about()) });
                let (name, about) = found.await;
                let _ = view.update(cx, |view, cx| {
                    (view.name, view.about) = (name, about);
                    cx.notify();
                });
            })
            .detach();
            view.find_walls(cx);
            view.ask(cx);
            cx.spawn(async move |view, cx| {
                let read =
                    async { std::fs::read_to_string(settings::XKB_LIST).unwrap_or_default() };
                let list = cx.background_executor().spawn(read).await;
                let _ = view.update(cx, |view, cx| {
                    view.layouts = settings::xkb_layouts(&list);
                    cx.notify();
                });
            })
            .detach();
        }
        view.follow_question(cx);
        view.look_for_radios(cx);
        view
    }

    /// Lists the pictures, then makes their small copies a few at a time,
    /// all off the UI thread; each shows as it is ready.
    fn find_walls(&mut self, cx: &mut Context<Self>) {
        let folders = self.folders.clone();
        cx.spawn(async move |view, cx| {
            let found = cx.background_executor().spawn(async move { walls::list(&folders) }).await;
            let Ok(new) = view.update(cx, |view, cx| {
                // A video shows once its poster is made: without one there is
                // nothing to choose it by.
                let made = &view.model.read(cx).thumbs;
                view.walls = found
                    .iter()
                    .filter(|p| !is_video(p) || made.contains_key(*p))
                    .cloned()
                    .collect();
                cx.notify();
                // The one in use too, wherever it is.
                let now = match &view.doc {
                    Some(Ok(doc)) => doc.wallpaper().map(PathBuf::from),
                    _ => None,
                };
                let mut new: Vec<PathBuf> = found.iter().cloned().chain(now).collect();
                // Wallpapers gone from the folders take their copies along.
                view.model.update(cx, |model, cx| {
                    let gone: Vec<PathBuf> =
                        model.thumbs.keys().filter(|p| !new.contains(p)).cloned().collect();
                    for path in gone {
                        if let Some(thumb) = model.thumbs.remove(&path) {
                            thumb.remove_asset(cx);
                        }
                    }
                });
                let made = &view.model.read(cx).thumbs;
                new.retain(|p| !made.contains_key(p));
                new.dedup();
                new
            }) else {
                return;
            };
            // Four at once: big pictures take much memory to read.
            let behind = cx.background_executor().clone();
            for some in new.chunks(4) {
                let made = some.iter().cloned().map(|path| {
                    behind.spawn(async move {
                        let thumb = walls::thumb(&path);
                        (path, thumb)
                    })
                });
                let made = futures::future::join_all(made).await;
                let still = view.update(cx, |view, cx| {
                    let made: Vec<_> =
                        made.into_iter().filter_map(|(p, t)| Some((p, t?))).collect();
                    let posters = made.iter().map(|(p, _)| p).filter(|p| is_video(p));
                    let posters = posters.filter(|p| !view.walls.contains(p) && found.contains(p));
                    view.walls.extend(posters.cloned().collect::<Vec<_>>());
                    view.walls.sort();
                    view.model.update(cx, |model, _| model.thumbs.extend(made));
                    cx.notify();
                });
                if still.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Asks the system again for the default apps and the time; the list of
    /// zones only once.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let zones = self.known.zones.is_empty();
        cx.spawn(async move |view, cx| {
            let read = async move { known::read(zones) };
            let mut known = cx.background_executor().spawn(read).await;
            let _ = view.update(cx, |view, cx| {
                if known.zones.is_empty() {
                    known.zones = std::mem::take(&mut view.known.zones);
                }
                view.known = known;
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs a program that changes the system, off the UI thread, then asks
    /// again. What fails is said at the foot of Settings.
    fn run(&mut self, program: &'static str, args: Vec<String>, cx: &mut Context<Self>) {
        self.note = Some("working…".into());
        cx.notify();
        cx.spawn(async move |view, cx| {
            let done = cx.background_executor().spawn(async move {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                known::run(program, &args)
            });
            let done = done.await;
            let _ = view.update(cx, |view, cx| {
                view.note = done.err();
                view.ask(cx);
            });
        })
        .detach();
    }

    /// "Choose a picture…": Files, as a chooser of pictures and videos, starting in
    /// the folder of the wallpaper in use.
    fn choose_wallpaper(&mut self, cx: &mut Context<Self>) {
        let now = match &self.doc {
            Some(Ok(doc)) => doc.wallpaper().and_then(|p| Some(PathBuf::from(p).parent()?.into())),
            _ => None,
        };
        let start = now.or_else(|| self.folders.iter().find(|f| f.is_dir()).cloned());
        let (answer, picked) = futures::channel::oneshot::channel();
        let ask = crate::files::pick::Ask::picture(start);
        self.model.update(cx, |model, cx| model.pick(ask, answer, cx));
        cx.spawn(async move |view, cx| {
            let Ok(Some(picked)) = picked.await else { return };
            let Some(path) = picked.paths.into_iter().next() else { return };
            let _ = view.update(cx, |view, cx| view.use_picture(path, cx));
        })
        .detach();
    }

    /// A picture chosen: it is the wallpaper, and its folder joins the
    /// ones looked in, so its neighbours show to choose from too.
    fn use_picture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // A path typed in Files with Ctrl+L can be anything.
        if !walls::is_picture(&path) && !is_video(&path) {
            self.note = Some(format!("not a picture or video Jelly can show: {}", path.display()));
            return cx.notify();
        }
        if let Some(folder) = path.parent().filter(|f| !self.folders.iter().any(|k| k == f)) {
            self.folders.push(folder.to_path_buf());
        }
        self.note = None;
        self.save(|doc| doc.set_wallpaper(Some(&path)), cx);
        // Its small copy, from wherever it is.
        self.find_walls(cx);
    }

    /// A new question starts with an empty field; a new name with the old.
    fn follow_question(&mut self, cx: &mut Context<Self>) {
        let question = self.model.read(cx).radios.question.clone();
        if question != self.asked {
            self.typed = match &question {
                Some(Question::Rename { name, .. }) => name.clone(),
                _ => String::new(),
            };
            self.reveal = false;
            self.asked = question;
        }
    }

    /// Bluetooth looks for devices while its list shows; Wi-Fi looks
    /// around once when its list opens.
    fn look_for_radios(&mut self, cx: &mut Context<Self>) {
        if self.panel == Panel::Wifi || self.on_page("Wi-Fi") {
            self.model.read(cx).look();
        }
        let panel = self.panel == Panel::Nearby;
        if panel || self.on_page("Drop") {
            self.model.update(cx, |model, _| {
                model.near_wake();
                // With something to send it is wanted even when it is off.
                if panel {
                    let wanted = model.near.parcel.is_some();
                    model.near_look(wanted);
                }
            });
        }
        self.keep_listening(cx);
    }

    fn on_page(&self, name: &str) -> bool {
        self.panel == Panel::Settings && self.query.is_empty() && self.page == pages::page(name)
    }

    /// The Bluetooth scan and the microphone meters run only while their
    /// page can be seen: a panel is seen while open; Settings not when on
    /// another workspace, under a fullscreen window, locked or dark.
    fn keep_listening(&mut self, cx: &mut Context<Self>) {
        let seen = {
            let model = self.model.read(cx);
            match self.panel {
                Panel::Settings => model.seen(APP_ID),
                _ => !model.state.unseen,
            }
        };
        let bluetooth = seen && (self.panel == Panel::Bluetooth || self.on_page("Bluetooth"));
        if bluetooth != self.scan.is_some() {
            self.scan = if bluetooth { self.model.read(cx).scan() } else { None };
        }
        let sound = seen && (self.on_page("Sound") || self.panel == Panel::Sound);
        self.listen(sound && self.sample.is_none(), cx);
    }

    /// Hears the microphone in use, and what others hear while the studio
    /// mic is on; or stops.
    fn listen(&mut self, on: bool, cx: &mut Context<Self>) {
        let want = on.then(|| {
            let system = &self.model.read(cx).system;
            // By its own name: the default source goes through the filter.
            let mic = system.mic_key.clone().unwrap_or_else(|| "@DEFAULT_SOURCE@".into());
            (mic, system.tier != Tier::Off)
        });
        // Also again when one stopped: the filter was not there yet, or
        // restarted under it.
        let alive = self.ears.iter().all(Ears::alive);
        if want == self.listening && alive {
            return;
        }
        self.ears.clear();
        self.heard.clear();
        self.heard_out.clear();
        self.listening = want.clone();
        let Some((mic, cleaned)) = want else { return };
        self.ears.push(self.hear(&mic, false, cx));
        if cleaned {
            self.ears.push(self.hear(mic::NODE, true, cx));
        }
    }

    /// `parec` from one source, its levels into `heard`, or `heard_out`
    /// when it is what others hear.
    fn hear(&self, device: &str, cleaned: bool, cx: &mut Context<Self>) -> Ears {
        let ears = Ears { child: Default::default(), ended: Default::default() };
        let (keep, ended) = (ears.child.clone(), ears.ended.clone());
        let device = device.to_string();
        let (tell, mut levels) = futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            use std::io::Read;
            let spawned = std::process::Command::new("parec")
                .arg(format!("--device={device}"))
                .args(["--format=s16le", "--rate=11025"])
                .args(["--channels=1", "--latency-msec=60", "--raw", "--client-name=jelly"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();
            let mut child = match spawned {
                Ok(child) => child,
                Err(error) => {
                    log::warn!("cannot hear the microphone: {error}");
                    return ended.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            };
            let out = child.stdout.take();
            {
                let mut kept = keep.lock().unwrap_or_else(|e| e.into_inner());
                // Let go of before it started: it ends at once.
                if ended.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                *kept = Some(child);
            }
            let Some(mut out) = out else {
                return ended.store(true, std::sync::atomic::Ordering::Relaxed);
            };
            // About fifteen times a second.
            let mut bytes = vec![0u8; 1470];
            while out.read_exact(&mut bytes).is_ok() {
                let loudest =
                    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs());
                // Speech sits low: a root spreads it over the bars.
                let level = (f32::from(loudest.max().unwrap_or(0)) / 32768.0).sqrt();
                if tell.unbounded_send(level).is_err() {
                    return;
                }
            }
            // The stream ended: the filter went, or the server restarted.
            ended.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        cx.spawn(async move |view, cx| {
            use futures::StreamExt;
            while let Some(level) = levels.next().await {
                let heard = view.update(cx, |view, cx| {
                    let heard = if cleaned { &mut view.heard_out } else { &mut view.heard };
                    heard.push_back(level);
                    while heard.len() > HEARD {
                        heard.pop_front();
                    }
                    cx.notify();
                });
                if heard.is_err() {
                    return;
                }
            }
        })
        .detach();
        ears
    }

    /// `look_for_radios` once the model is free: `show` and `turn_to` run
    /// while it is busy, and reading it then would panic.
    fn radios_later(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| view.update(cx, |view, cx| view.look_for_radios(cx)))
            .detach();
    }

    /// Answers the radios' question.
    fn reply(&mut self, answer: Answer, cx: &mut Context<Self>) {
        self.typed.clear();
        self.model.update(cx, |model, cx| {
            model.answer(answer);
            cx.notify();
        });
    }

    /// Shows another panel in the same place.
    pub fn show(&mut self, panel: Panel, _: &mut Window, cx: &mut Context<Self>) {
        self.panel = panel;
        (self.stop, self.detail, self.dragging, self.keyed) = (0, None, None, false);
        self.held.clear();
        self.load();
        self.radios_later(cx);
        cx.notify();
    }

    fn load(&mut self) {
        if self.panel == Panel::Settings && self.doc.is_none() {
            self.path = settings::config_path();
            self.doc = Some(read(self.path.as_deref()));
        }
    }

    fn lines(&self, cx: &Context<Self>) -> Vec<Line> {
        let model = self.model.read(cx);
        let (radios, system, battery) = match &self.sample {
            Some((radios, system, battery)) => (radios, system, *battery),
            None => (&model.radios, &model.system, model.battery),
        };
        let radio_page = match self.panel {
            Panel::Wifi | Panel::Bluetooth => true,
            Panel::Settings => {
                [pages::page("Wi-Fi"), pages::page("Bluetooth")].contains(&self.page)
            }
            _ => false,
        };
        let drop_page = self.panel == Panel::Nearby || self.on_page("Drop");
        let near = self.detail.as_ref().filter(|_| drop_page);
        let mut lines = match self.panel {
            _ if radio_page && self.detail.is_some() => {
                pages::details(radios, self.detail.as_ref().unwrap())
            }
            Panel::Nearby | Panel::Settings if near.is_some() => match near {
                Some(Detail::Near(who)) => nearby::device(&model.near, who, &model.copies),
                _ => nearby::direct(radios),
            },
            Panel::Nearby => nearby::panel(&model.near, radios, &model.copies),
            Panel::Wifi => pages::wifi(radios),
            Panel::Bluetooth => pages::bluetooth(radios),
            Panel::Sound => pages::sound(system),
            Panel::Power => pages::power(system, battery),
            Panel::Notices => pages::notices(&model.shelf.past, model.quiet),
            Panel::Settings => {
                let world = World {
                    radios,
                    system,
                    battery,
                    about: &self.about,
                    update: &model.update,
                    walls: &self.walls,
                    layouts: &self.layouts,
                    apps: &model.apps,
                    known: &self.known,
                    quiet: model.quiet,
                    clock12: self.clock12,
                    displays: &model.displays,
                    near: &model.near,
                };
                match &self.doc {
                    Some(Ok(doc)) if !self.query.is_empty() => {
                        let all = (0..pages::PAGES.len())
                            .map(|page| (pages::PAGES[page].1, pages::settings(page, doc, &world)));
                        pages::search(all, &self.query)
                    }
                    Some(Ok(doc)) if self.page == pages::page("Overview") => {
                        pages::overview(doc, &world, model.shelf.past.len(), &self.name)
                    }
                    Some(Ok(doc)) => pages::settings(self.page, doc, &world),
                    Some(Err(error)) => vec![Line::Note(format!(
                        "The config has a mistake, so nothing here can change it: {error}"
                    ))],
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        if let Some((kind, typed)) = &self.typing {
            let under =
                |l: &Line| matches!(l, Line::Row { act: Some(Act::Type(k)), .. } if k == kind);
            let at = lines.iter().position(under).map_or(lines.len(), |at| at + 1);
            let mut field = vec![Line::Field(*kind, typed.clone())];
            if *kind == Typing::Zone && !typed.is_empty() {
                for zone in known::find_zones(&self.known.zones, typed) {
                    let act = Some(Act::Zone(zone.clone()));
                    field.push(Line::Row {
                        icon: None,
                        title: zone.clone(),
                        about: String::new(),
                        tail: Tail::None,
                        act,
                    });
                }
            }
            // The layouts that fit, to click; Enter takes the first.
            if *kind == Typing::Layout && !typed.is_empty() {
                for (code, name) in pages::find_layouts(&self.layouts, typed) {
                    let act = Some(Act::Layout(code.clone()));
                    field.push(Line::Row {
                        icon: None,
                        title: name.clone(),
                        about: code.clone(),
                        tail: Tail::None,
                        act,
                    });
                }
            }
            lines.splice(at..at, field);
        }
        for (at, (level, _)) in &self.held {
            match lines.get_mut(*at) {
                Some(Line::Slider { level: shown, .. }) => *shown = *level,
                Some(Line::Choice { chosen, .. }) => *chosen = *level as usize,
                Some(Line::Glance(Glance::Sound { level: shown, .. })) => *shown = *level,
                Some(Line::Glance(Glance::Display { level: Some(shown), .. })) => *shown = *level,
                _ => {}
            }
        }
        lines
    }

    /// Each place the keys stop: its line and its part.
    fn stops(lines: &[Line]) -> Vec<(usize, usize)> {
        lines
            .iter()
            .enumerate()
            .flat_map(|(at, line)| (0..line.stops()).map(move |part| (at, part)))
            .collect()
    }

    fn close(&self, window: &mut Window) {
        window.remove_window();
    }

    fn save(
        &mut self,
        change: impl FnOnce(&mut Doc) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        // Settings stays open: the file may have been edited by hand since,
        // and that must not be written over.
        self.doc = Some(read(self.path.as_deref()));
        let (Some(Ok(doc)), Some(path)) = (&mut self.doc, &self.path) else {
            self.note = self.doc.as_ref().and_then(|doc| doc.as_ref().err().cloned());
            return cx.notify();
        };
        self.note = change(doc).and_then(|()| doc.save(path)).err();
        cx.notify();
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Near(go) => {
                // Files' chooser and Files themselves are windows: under a panel
                // they would wait unseen.
                let away = matches!(go, Go::Files(_) | Go::Folder(_) | Go::Where(_) | Go::Show(_));
                if away && !self.window {
                    self.close(window);
                }
                // Free of this window first: some of it opens or closes panels.
                let model = self.model.downgrade();
                cx.defer(move |cx| {
                    let _ = model.update(cx, |model, cx| model.near_does(go, cx));
                });
            }
            Act::Radio(job) => {
                // What is forgotten has no details left to show.
                if matches!(job, Job::Remove(_) | Job::Forget(_)) {
                    self.detail = None;
                }
                self.model.update(cx, |model, cx| {
                    model.radio(job);
                    cx.notify();
                })
            }
            Act::Ask(question) => self.model.update(cx, |model, cx| {
                model.ask(question);
                cx.notify();
            }),
            Act::Details(detail) => {
                (self.detail, self.stop) = (Some(detail), 0);
                cx.notify();
            }
            Act::Back => {
                (self.detail, self.stop, self.typing) = (None, 0, None);
                cx.notify();
            }
            Act::Unnamed => self.model.update(cx, |model, cx| {
                model.show_unnamed();
                cx.notify();
            }),
            Act::Change(command) => self.model.update(cx, |model, _| model.change(command)),
            Act::Parts => {
                let requests = self.model.read(cx).requests.clone();
                let send = move |lenses: Vec<_>| {
                    requests.send(ui::lens_request(jelly_ui::parts::APP_ID, &lenses));
                };
                jelly_ui::parts::open(send, cx);
            }
            Act::Boost(on) => self.model.update(cx, |model, _| {
                let level = model.system.mic.map_or(1.0, |(level, _)| level);
                // Off, it comes down to 100% at most.
                let level = if on { level } else { level.min(1.0) };
                if let Some(mic) = &model.system.mic_key {
                    system::keep_mic(mic, on, level);
                }
                let percent = (level * 100.0).round();
                model.change(format!("wpctl set-volume -l 2.0 @DEFAULT_AUDIO_SOURCE@ {percent}%"));
            }),
            Act::Echo(on) => self.model.update(cx, |model, cx| {
                if let Some(mic) = &model.system.mic_key {
                    system::keep(mic, move |kept| kept.echo = on);
                }
                // Shown at once; starting the filter may take a moment.
                model.system.echo = on;
                model.refresh_for(pages::page("Sound"), cx);
                cx.notify();
            }),
            Act::Quiet => self.model.update(cx, |model, cx| {
                model.set_quiet(!model.quiet);
                let text = if model.quiet { "do not disturb" } else { "notices on" };
                let flash = Flash { icon: icons::BELL, level: None, text: text.into() };
                model.hear(News::Flash(flash), cx);
                cx.notify();
            }),
            Act::ClearNotices => self.model.update(cx, |model, cx| {
                let told = model.shelf.clear();
                model.tell_apps(told, cx);
            }),
            Act::Flip(label) => self.save(|doc| doc.flip(label), cx),
            Act::Font(font) => self.save(|doc| doc.set_font(&font), cx),
            Act::ResetCustomise => self.save(Doc::reset_customise, cx),
            Act::Notice(id) if nearby::own(id) => {
                self.model.update(cx, |model, cx| {
                    let told = model.shelf.close(id, crate::notices::Closed::Dismissed);
                    model.tell_apps(told, cx);
                });
                self.close(window);
                nearby::open(cx);
            }
            Act::Notice(id) => {
                self.model.update(cx, |model, cx| {
                    // Still open: the app hears its `default` action.
                    let told = model.shelf.click(id);
                    model.tell_apps(told, cx);
                });
                self.close(window);
            }
            Act::Run(command) => {
                self.model.update(cx, |model, _| model.requests.act(Action::Spawn(command)));
                if !self.window {
                    self.close(window);
                }
            }
            Act::Update => self.model.update(cx, |model, cx| model.start_update(cx)),
            Act::CheckUpdate => self.model.update(cx, |model, _| model.check_update(true)),
            Act::Restart => self.model.update(cx, |model, _| model.requests.act(Action::Restart)),
            Act::Lock => {
                self.model.update(cx, |model, _| model.requests.act(Action::Lock));
                if !self.window {
                    self.close(window);
                }
            }
            Act::Settings(page) if self.window => self.page_to(page, cx),
            // From a panel: the panel goes, and Settings opens at the page.
            Act::Settings(page) => {
                self.model.update(cx, |model, cx| model.open_settings(Some(page), cx));
                self.close(window);
            }
            Act::Default(at, app) => {
                let Some((_, types)) = known::KINDS.get(at) else { return };
                let args = ["default", app.as_str()].into_iter().chain(types.iter().copied());
                self.run("xdg-mime", args.map(String::from).collect(), cx);
            }
            Act::Zone(zone) => {
                self.typing = None;
                self.run("timedatectl", vec!["set-timezone".into(), zone], cx);
            }
            Act::Ntp(on) => self.run("timedatectl", vec!["set-ntp".into(), on.to_string()], cx),
            Act::Clock(twelve) => {
                self.note = known::set_twelve_hours(twelve).err();
                self.clock12 = known::twelve_hours();
                let clock = known::clock(chrono::Local::now(), self.clock12);
                self.model.update(cx, |model, cx| {
                    model.clock = clock.into();
                    cx.notify();
                });
            }
            Act::CopyInfo => {
                let mut info = format!("Jelly {}\n", env!("JELLY_VERSION"));
                for (what, value) in &self.about {
                    info += &format!("{what}: {value}\n");
                }
                self.model.update(cx, |model, cx| {
                    model.copy(crate::copies::Copy::Text(info));
                    let flash = Flash { icon: icons::COPY, level: None, text: "copied".into() };
                    model.hear(News::Flash(flash), cx);
                });
            }
            Act::Type(kind) => {
                let now = match (&self.doc, kind) {
                    (Some(Ok(doc)), Typing::Command(key)) => doc.command(key),
                    (_, Typing::Name) => {
                        let state = self.model.read(cx).near.state.as_ref();
                        state.map(|state| state.settings.name.clone()).unwrap_or_default()
                    }
                    _ => String::new(),
                };
                self.typing = Some((kind, now));
                cx.notify();
            }
            Act::Unlayout(at) => self.save(
                |doc| {
                    let mut layouts = doc.layouts();
                    (at < layouts.len()).then(|| layouts.remove(at));
                    doc.set_layouts(&layouts)
                },
                cx,
            ),
            Act::Layout(code) => {
                self.typing = None;
                self.save(
                    |doc| {
                        let mut layouts = doc.layouts();
                        // None written yet means the usual one, which stays first.
                        if layouts.is_empty() {
                            layouts.push(("us".into(), String::new()));
                        }
                        if !layouts.iter().any(|(l, v)| *l == code && v.is_empty()) {
                            layouts.push((code, String::new()));
                        }
                        doc.set_layouts(&layouts)
                    },
                    cx,
                );
            }
            Act::LogOut => {
                self.model.update(cx, |model, _| model.requests.act(Action::Quit));
                self.close(window);
            }
            Act::Screen(what) => self.screen(what, cx),
        }
    }

    /// Changes to monitors wait for Apply; vrr and the bar are written at
    /// once, as they cannot leave the screen dark.
    fn screen(&mut self, what: Do, cx: &mut Context<Self>) {
        type Write = Box<dyn FnOnce(&mut Doc) -> Result<(), String>>;
        let mut write: Option<Write> = None;
        self.model.update(cx, |model, cx| {
            let requests = model.requests.clone();
            let d = &mut model.displays;
            let at = d.chosen;
            let Some(info) = d.screens.get(at).cloned() else { return };
            match what {
                Do::Choose(i) if i < d.screens.len() => (d.chosen, d.sizes_open) = (i, false),
                Do::Choose(_) => {}
                Do::Sizes => d.sizes_open = !d.sizes_open,
                Do::Size(width, height) => {
                    let fastest =
                        displays::rates(&info.details.modes, (width, height)).first().copied();
                    let hertz = fastest.map(displays::hertz);
                    d.stage(at, |w| w.mode = Some(WantedMode::Size { width, height, hertz }));
                    d.sizes_open = false;
                }
                Do::Use(on) if on || !d.last_on(at) => d.stage(at, |w| w.enabled = Some(on)),
                Do::Use(_) => {}
                Do::Vrr(on) => {
                    d.screens[at].details.vrr = on;
                    if let Some(staged) = d.staged.get_mut(&info.name) {
                        staged.vrr = Some(on);
                    }
                    write = Some(Box::new(move |doc| displays::set_vrr(doc, &info, on)));
                }
                Do::Primary if d.on(at) => {
                    for (i, screen) in d.screens.iter_mut().enumerate() {
                        screen.details.primary = i == at;
                        if let Some(staged) = d.staged.get_mut(&screen.name) {
                            staged.primary = i == at;
                        }
                    }
                    let screens = d.screens.clone();
                    write = Some(Box::new(move |doc| displays::make_primary(doc, &screens, at)));
                }
                Do::Primary => {}
                Do::Apply if !d.staged.is_empty() && d.trying.is_none() => {
                    requests.send(Request::TryOutputs(d.tried()));
                }
                Do::Apply => {}
                Do::Undo => (d.staged, d.said) = (Default::default(), None),
                Do::Keep if d.trying.is_some() => requests.send(Request::KeepOutputs),
                Do::Revert if d.trying.is_some() => requests.send(Request::RevertOutputs),
                Do::Keep | Do::Revert => {}
            }
            cx.notify();
        });
        if let Some(write) = write {
            self.save(write, cx);
        }
    }

    /// Stages a change to the chosen monitor.
    fn stage(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut jelly_core::outputs::OutputConfig),
    ) {
        self.model.update(cx, |model, cx| {
            let at = model.displays.chosen;
            model.displays.stage(at, change);
            cx.notify();
        });
    }

    /// A monitor is grabbed on the canvas: it is chosen, and moves with the
    /// pointer if it is on.
    fn grab(
        &mut self,
        at: usize,
        tile: usize,
        pointer: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(stop) = Self::stops(&self.lines(cx)).iter().position(|s| *s == (at, 0)) {
            self.stop = stop;
        }
        self.side = false;
        self.screen(Do::Choose(tile), cx);
        let Some(bounds) = *self.canvas.borrow() else { return };
        let d = &self.model.read(cx).displays;
        if !d.on(tile) {
            return;
        }
        let tiles = d.tiles(None);
        let frame = displays::frame(&tiles, f32::from(bounds.size.width), ARRANGE_H);
        let [x, y, ..] = tiles[tile].rect;
        let corner = (frame.x + x as f32 * frame.scale, frame.y + y as f32 * frame.scale);
        let grab = (
            f32::from(pointer.x - bounds.left()) - corner.0,
            f32::from(pointer.y - bounds.top()) - corner.1,
        );
        self.carry = Some(Carry { tile, grab, frame, from: [x, y], to: [x, y] });
    }

    /// The pointer moves a carried monitor; the canvas shows where it snaps.
    fn carry_to(&mut self, pointer: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(carry), Some(bounds)) = (&mut self.carry, *self.canvas.borrow()) else { return };
        let Frame { x, y, scale } = carry.frame;
        let left = f32::from(pointer.x - bounds.left()) - carry.grab.0;
        let top = f32::from(pointer.y - bounds.top()) - carry.grab.1;
        carry.to = [((left - x) / scale).round() as i32, ((top - y) / scale).round() as i32];
        cx.notify();
    }

    /// One command per percent moved; `system::slide` runs only the newest.
    fn slide(&mut self, at: usize, to: &Slide, level: f32, cx: &mut Context<Self>) {
        let level = level.clamp(0.0, 1.0);
        let before = self.held.insert(at, (level, Instant::now())).map(|(b, _)| b);
        if before.is_some_and(|b| (b * 100.0).round() == (level * 100.0).round()) {
            return;
        }
        let percent = (level * 100.0).round() as u32;
        let command = match to {
            Slide::Volume => format!("wpctl set-volume @DEFAULT_AUDIO_SINK@ {percent}%"),
            Slide::Mic(false) => format!("wpctl set-volume @DEFAULT_AUDIO_SOURCE@ {percent}%"),
            // Boosted, the slider's end is 200%, and the level is kept for
            // this microphone, to be put back when it comes again.
            Slide::Mic(true) => {
                if let Some(mic) = self.model.read(cx).system.mic_key.clone() {
                    system::keep_mic(&mic, true, level * 2.0);
                }
                format!("wpctl set-volume -l 2.0 @DEFAULT_AUDIO_SOURCE@ {}%", percent * 2)
            }
            // One slider for all of an app's streams.
            Slide::Stream(ids) => {
                let one = |id: &u32| format!("pactl set-sink-input-volume {id} {percent}%");
                ids.iter().map(one).collect::<Vec<_>>().join("; ")
            }
            Slide::Device(id) => format!("wpctl set-volume {id} {percent}%"),
            // Never quite dark: a black screen looks broken.
            Slide::Brightness => format!("brightnessctl -q set {}%", percent.max(2)),
            // Each write makes Jelly read the whole config again: these are
            // written once let go.
            Slide::Night(_) | Slide::Setting(_) if self.dragging.is_some() => {
                return cx.notify();
            }
            Slide::Night(from) => {
                let from = *from;
                return self.save(|doc| doc.set_night_time(from, night_minutes(level)), cx);
            }
            Slide::Setting(label) => {
                let label: &'static str = label;
                return self.save(|doc| doc.set_level(label, level), cx);
            }
        };
        let key = format!("{to:?}");
        self.model.update(cx, |model, _| model.slide(key, command));
        cx.notify();
    }

    fn pick(&mut self, at: usize, to: &Pick, chosen: usize, cx: &mut Context<Self>) {
        match to.clone() {
            Pick::Profile(names) => {
                let Some(name) = names.get(chosen) else { return };
                let command = format!("powerprofilesctl set {name}");
                self.model.update(cx, |model, _| model.change(command));
                // Chosen at once, not when the system says it again.
                self.held.insert(at, (chosen as f32, Instant::now()));
                self.release_later(cx);
            }
            Pick::Setting(label) => self.save(|doc| doc.set_choice(label, chosen), cx),
            Pick::Minutes(label, list) => {
                let Some(minutes) = list.get(chosen).copied() else { return };
                self.save(|doc| doc.set_number(label, minutes), cx);
            }
            Pick::Refresh(rates) => {
                let Some(rate) = rates.get(chosen).copied() else { return };
                let d = &self.model.read(cx).displays;
                let Some(mode) = d.mode(d.chosen) else { return };
                let (width, height) = (mode.width, mode.height);
                let hertz = Some(displays::hertz(rate));
                self.stage(cx, |w| w.mode = Some(WantedMode::Size { width, height, hertz }));
            }
            Pick::Scale(list) => {
                let Some(scale) = list.get(chosen).copied() else { return };
                self.stage(cx, |w| w.scale = Some(scale));
            }
            Pick::Rotation => {
                let Some(turn) = displays::TURNS.get(chosen).copied() else { return };
                self.stage(cx, |w| w.transform = Some(turn));
            }
            Pick::Switch(list) => {
                let Some(switch) = list.get(chosen).copied() else { return };
                self.save(|doc| doc.set_switch(switch), cx);
            }
            Pick::Receive => {
                let all = [Receive::Everyone, Receive::Trusted, Receive::Off];
                let Some(receive) = all.get(chosen).copied() else { return };
                self.model.update(cx, |model, cx| model.near_does(Go::Receive(receive), cx));
            }
            Pick::Studio => self.model.update(cx, |model, cx| {
                let Some(tier) = Tier::ALL.get(chosen).copied() else { return };
                if let Some(mic) = &model.system.mic_key {
                    system::keep(mic, move |kept| kept.tier = tier);
                }
                model.system.tier = tier;
                model.refresh_for(pages::page("Sound"), cx);
                cx.notify();
            }),
        }
        cx.notify();
    }

    /// Puts a picture on the desktop; `None` is Jelly's own.
    fn wall(&mut self, picture: Option<PathBuf>, cx: &mut Context<Self>) {
        self.save(|doc| doc.set_wallpaper(picture.as_deref()), cx);
    }

    /// Enter, Space or a click on a place.
    fn press(&mut self, at: usize, part: usize, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.get(at).cloned() else { return };
        if let Some(stop) = Self::stops(&lines).iter().position(|s| *s == (at, part)) {
            self.stop = stop;
        }
        self.side = false;
        // Any other press lets an asking button go.
        let armed = self.armed.take();
        match line {
            Line::Head { switch: Some((_, act)), .. } | Line::Row { act: Some(act), .. } => {
                self.act(act, window, cx)
            }
            Line::Buttons(buttons) => {
                if let Some((_, _, act)) = buttons.get(part).cloned() {
                    if pages::asks_first(&act) && armed != Some((at, part)) {
                        self.armed = Some((at, part));
                        return cx.notify();
                    }
                    self.act(act, window, cx);
                }
            }
            Line::Choice { options, chosen, to } => {
                self.pick(at, &to, chosen.wrapping_add(1) % options.len().max(1), cx)
            }
            Line::Swatches { colors, chosen } => {
                let next = (chosen.unwrap_or(0) + 1) % colors.len().max(1);
                self.save(|doc| doc.set_choice("Accent", next), cx);
            }
            Line::Pictures { .. } if part == 1 => self.choose_wallpaper(cx),
            Line::Pictures { pictures, chosen } => {
                let next = chosen.map_or(0, |c| c + 1) % pictures.len().max(1);
                self.wall(pictures.get(next).cloned().flatten(), cx);
            }
            Line::Looks(chosen) => self.pick(at, &Pick::Setting("Look"), (chosen + 1) % 3, cx),
            Line::Outputs(outputs) => {
                let now = outputs.iter().position(|o| o.chosen).unwrap_or(0);
                if let Some(next) = outputs.get((now + 1) % outputs.len().max(1)) {
                    self.act(next.act.clone(), window, cx);
                }
            }
            Line::Hello { act: Some(act), .. } => self.act(act, window, cx),
            // A switch acts; every other tile opens its page.
            Line::Glance(Glance::Radio { switch: Some((_, act)), .. }) => self.act(act, window, cx),
            Line::Glance(Glance::Quiet { .. }) => self.act(Act::Quiet, window, cx),
            Line::Glance(glance) => self.act(Act::Settings(glance.page()), window, cx),
            Line::Slider { to: Slide::Volume, .. } => {
                let command = "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle".to_string();
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Slider { to: Slide::Device(id), .. } => {
                let command = format!("wpctl set-mute {id} toggle");
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Slider { to: Slide::Mic(_), .. } => {
                let command = "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle".to_string();
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Arrange { .. } => self.screen(Do::Primary, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Left and right.
    fn nudge(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let stops = Self::stops(&lines);
        let Some(&(at, part)) = stops.get(self.stop) else { return };
        match &lines[at] {
            // A quarter of an hour.
            Line::Slider { level, to: to @ Slide::Night(_), .. } => {
                self.slide(at, &to.clone(), level + by as f32 / 96.0, cx)
            }
            Line::Slider { level, to, .. } => {
                self.slide(at, &to.clone(), level + by as f32 * 0.05, cx)
            }
            Line::Arrange { tiles, chosen } => {
                let next = (*chosen as i32 + by).rem_euclid(tiles.len().max(1) as i32);
                self.screen(Do::Choose(next as usize), cx);
            }
            Line::Choice { options, chosen, to } => {
                let next = (*chosen as i32 + by).clamp(0, options.len() as i32 - 1) as usize;
                if next != *chosen {
                    self.pick(at, &to.clone(), next, cx);
                }
            }
            Line::Swatches { colors, chosen } => {
                let next = (chosen.unwrap_or(0) as i32 + by).rem_euclid(colors.len().max(1) as i32);
                self.save(|doc| doc.set_choice("Accent", next as usize), cx);
            }
            Line::Pictures { pictures, chosen } if part == 0 => {
                let next = (chosen.unwrap_or(0) as i32 + by).clamp(0, pictures.len() as i32 - 1);
                self.wall(pictures.get(next as usize).cloned().flatten(), cx);
            }
            Line::Looks(chosen) => {
                let next = (*chosen as i32 + by).clamp(0, 2) as usize;
                if next != *chosen {
                    self.pick(at, &Pick::Setting("Look"), next, cx);
                }
            }
            Line::Outputs(outputs) => {
                let now = outputs.iter().position(|o| o.chosen).unwrap_or(0) as i32;
                let next = (now + by).clamp(0, outputs.len() as i32 - 1) as usize;
                if let Some(output) = outputs.get(next).filter(|o| !o.chosen) {
                    self.act(output.act.clone(), window, cx);
                }
            }
            Line::Glance(Glance::Sound { level, .. }) => {
                self.slide(at, &Slide::Volume, level + by as f32 * 0.05, cx)
            }
            Line::Glance(Glance::Display { level: Some(level), .. }) => {
                self.slide(at, &Slide::Brightness, level + by as f32 * 0.05, cx)
            }
            Line::Buttons(buttons) => {
                let next = (part as i32 + by).clamp(0, buttons.len() as i32 - 1) as usize;
                self.stop = stops.iter().position(|s| *s == (at, next)).unwrap_or(self.stop);
                cx.notify();
            }
            // Right opens a row's details.
            Line::Row { tail: Tail::More(_, more), .. } if by > 0 => {
                let more = more.clone();
                self.act(more, window, cx);
            }
            _ => {}
        }
    }

    fn let_go(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(carry) = self.carry.take()
            && carry.to != carry.from
        {
            self.model.update(cx, |model, _| model.displays.place(carry.tile, carry.to));
        }
        self.write_dragged(cx);
        self.release_later(cx);
        cx.notify();
    }

    /// What waits to be let go is written now: each write makes Jelly read
    /// the whole config again, so a slider in the config writes once.
    fn write_dragged(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.dragging.take() else { return };
        match self.lines(cx).get(at) {
            Some(Line::Slider { level, to: Slide::Night(from), .. }) => {
                let (from, minutes) = (*from, night_minutes(*level));
                self.save(|doc| doc.set_night_time(from, minutes), cx);
            }
            Some(Line::Slider { level, to: Slide::Setting(label), .. }) => {
                let (level, label): (f32, &'static str) = (*level, label);
                self.save(|doc| doc.set_level(label, level), cx);
            }
            _ => {}
        }
    }

    /// If the system never reports back, what the user set is let go anyway.
    fn release_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            // cost: one wake per change the system may never confirm.
            cx.background_executor().timer(HOLD).await;
            let _ = view.update(cx, |view, cx| {
                if view.dragging.is_none() {
                    view.prune(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Forgets the levels the system now agrees with, or that waited long.
    fn prune(&mut self, cx: &mut Context<Self>) {
        let held = std::mem::take(&mut self.held);
        let lines = self.lines(cx);
        self.held = held
            .into_iter()
            .filter(|(at, (level, when))| {
                let system = match lines.get(*at) {
                    Some(Line::Slider { level, .. }) => Some(*level),
                    Some(Line::Choice { chosen, .. }) => Some(*chosen as f32),
                    Some(Line::Glance(Glance::Sound { level, .. })) => Some(*level),
                    Some(Line::Glance(Glance::Display { level, .. })) => *level,
                    _ => None,
                };
                still_held(*level, system, when.elapsed())
            })
            .collect();
    }

    fn page_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.turn_to(page, cx);
        // The radios and the sound are read again when their page opens.
        self.model.update(cx, |model, cx| model.refresh_for(self.page, cx));
        if matches!(pages::PAGES[self.page].1, "Default apps" | "Date and time") {
            self.ask(cx);
        }
    }

    /// Shows a page, and nothing found. Asks nothing of the model, which
    /// may be busy: it calls this when Settings is asked for a page.
    pub fn turn_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.page = page % pages::PAGES.len();
        (self.stop, self.detail) = (0, None);
        self.query.clear();
        self.finding = false;
        self.held.clear();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.radios_later(cx);
        cx.notify();
    }

    /// Words typed into the search of Settings; empty shows the page again.
    fn search_for(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        (self.stop, self.detail, self.side) = (0, None, self.query.is_empty() && self.side);
        self.held.clear();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        // Searching, no page listens.
        self.look_for_radios(cx);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.keyed = true;
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        if let Some((kind, mut typed)) = self.typing.clone() {
            match (key, kind) {
                ("escape", _) => (self.typing, self.note) = (None, None),
                ("enter" | "return", Typing::Layout) => {
                    let first =
                        pages::find_layouts(&self.layouts, &typed).first().map(|l| l.0.clone());
                    if let Some(code) = first.filter(|_| !typed.is_empty()) {
                        return self.act(Act::Layout(code), window, cx);
                    }
                }
                ("enter" | "return", Typing::Zone) => {
                    let first = known::find_zones(&self.known.zones, &typed).first().cloned();
                    if let Some(zone) = first.filter(|_| !typed.is_empty()) {
                        return self.act(Act::Zone(zone.clone()), window, cx);
                    }
                }
                ("enter" | "return", Typing::Command(name)) => {
                    self.save(|doc| doc.set_command(name, &typed), cx);
                    if self.note.is_none() {
                        self.typing = None;
                    }
                }
                ("enter" | "return", Typing::Name) => {
                    self.typing = None;
                    self.model.update(cx, |model, cx| {
                        model.near_rename(&typed);
                        cx.notify();
                    });
                }
                ("enter" | "return", Typing::Text) => {
                    self.typing = None;
                    if let Some(Detail::Near(to)) =
                        self.detail.clone().filter(|_| !typed.is_empty())
                    {
                        self.model.update(cx, |model, cx| {
                            model.near_does(Go::SendText(to, typed), cx);
                        });
                    }
                }
                ("v", Typing::Text | Typing::Name) if held.control => {
                    let pasted = cx.read_from_clipboard().and_then(|item| item.text());
                    self.typing = Some((kind, typed + &pasted.unwrap_or_default()));
                }
                ("backspace", _) => {
                    typed.pop();
                    self.typing = Some((kind, typed));
                }
                _ => {
                    let text = event.keystroke.key_char.as_deref().unwrap_or_default();
                    if !held.control && !text.contains(char::is_control) {
                        self.typing = Some((kind, typed + text));
                    }
                }
            }
            return cx.notify();
        }
        // A question takes the keys until it is answered, where it shows:
        // not on another page of Settings, nor in another panel.
        let shown = self.lines(cx).iter().any(|l| matches!(l, Line::Ask { .. }));
        let question = self.model.read(cx).radios.question.clone().filter(|_| shown);
        if let Some(question) = question {
            let field = question.field();
            let answer = match (key, field) {
                ("escape", _) => Some(Answer::No),
                ("enter" | "return", Field::Text { .. }) => {
                    Some(Answer::Text(std::mem::take(&mut self.typed)))
                }
                ("enter" | "return" | "y", Field::YesNo) => Some(Answer::Yes),
                ("n", Field::YesNo) => Some(Answer::No),
                ("backspace", Field::Text { .. }) => {
                    self.typed.pop();
                    None
                }
                ("tab", Field::Text { secret: true }) => {
                    self.reveal = !self.reveal;
                    None
                }
                (_, Field::Text { .. }) => {
                    let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                    if !held.control && !typed.contains(char::is_control) {
                        self.typed.push_str(typed);
                    }
                    None
                }
                _ => None,
            };
            if let Some(answer) = answer {
                self.reply(answer, cx);
            }
            return cx.notify();
        }
        // On the monitors' canvas: Tab goes through them, Shift and an
        // arrow puts the chosen one on that side of its neighbour.
        let lines = self.lines(cx);
        let here = Self::stops(&lines).get(self.stop).map(|(at, _)| &lines[*at]);
        if self.window
            && !self.side
            && self.query.is_empty()
            && let Some(Line::Arrange { tiles, chosen }) = here
        {
            let side = match key {
                "left" | "h" => Some(Side::Left),
                "right" | "l" => Some(Side::Right),
                "up" | "k" => Some(Side::Up),
                "down" | "j" => Some(Side::Down),
                _ => None,
            };
            if let Some(side) = side.filter(|_| held.shift) {
                self.model.update(cx, |model, _| {
                    let at = model.displays.chosen;
                    model.displays.shift(at, side);
                });
                return cx.notify();
            }
            if key == "tab" && !held.shift && chosen + 1 < tiles.len() {
                return self.screen(Do::Choose(chosen + 1), cx);
            }
        }
        let count = Self::stops(&lines).len().max(1);
        let settings = self.panel == Panel::Settings;
        if self.window {
            let typed = event.keystroke.key_char.as_deref().filter(|c| {
                !held.control && !held.alt && !held.platform && !c.contains(char::is_control)
            });
            match settings_key(key, typed, self.side, !self.query.is_empty() || self.finding) {
                Key::Type(text) => return self.search_for(self.query.clone() + &text, cx),
                Key::Erase => {
                    let mut query = self.query.clone();
                    query.pop();
                    return self.search_for(query, cx);
                }
                Key::Clear => {
                    self.finding = false;
                    return self.search_for(String::new(), cx);
                }
                Key::Side(side) => {
                    (self.side, self.finding) = (side, false);
                    return cx.notify();
                }
                Key::Page(by) => {
                    let page = (self.page as i32 + by).rem_euclid(pages::PAGES.len() as i32);
                    return self.page_to(page as usize, cx);
                }
                Key::Other => {}
            }
        }
        match key {
            "escape" if self.detail.is_some() => {
                (self.detail, self.stop) = (None, 0);
                return cx.notify();
            }
            "escape" => return self.close(window),
            "pagedown" if settings => return self.page_to(self.page + 1, cx),
            "pageup" if settings => return self.page_to(self.page + pages::PAGES.len() - 1, cx),
            "down" | "j" | "tab" => self.stop = (self.stop + 1) % count,
            "up" | "k" => self.stop = (self.stop + count - 1) % count,
            "left" | "h" => return self.nudge(-1, window, cx),
            "right" | "l" => return self.nudge(1, window, cx),
            "enter" | "return" | "space" => {
                let stops = Self::stops(&self.lines(cx));
                if let Some(&(at, part)) = stops.get(self.stop) {
                    self.press(at, part, window, cx);
                }
                return;
            }
            n if settings && held.alt => {
                if let Some(page) =
                    n.parse::<usize>().ok().filter(|n| (1..=pages::PAGES.len()).contains(n))
                {
                    return self.page_to(page - 1, cx);
                }
            }
            _ => return,
        }
        self.show_stop(cx);
        cx.notify();
    }

    /// Scrolls the page so the place the keys are on can be seen, by where
    /// each line was drawn last.
    fn show_stop(&self, cx: &Context<Self>) {
        let lines = self.lines(cx);
        let Some(&(at, _)) = Self::stops(&lines).get(self.stop) else { return };
        let Some(place) = self.places.borrow().get(&at).copied() else { return };
        let view = self.scroll.bounds();
        let scrolled = -f32::from(self.scroll.offset().y);
        let top = f32::from(place.top() - view.top()) + scrolled;
        let line = (top - S3, top + f32::from(place.size.height) + S3);
        let to = follow(scrolled, line, f32::from(view.size.height));
        self.scroll.set_offset(point(px(0.0), px(-to)));
    }

    /// The keys' place moves to what the pointer used.
    fn stop_at(&mut self, at: usize, part: usize, cx: &Context<Self>) {
        if let Some(stop) = Self::stops(&self.lines(cx)).iter().position(|s| *s == (at, part)) {
            self.stop = stop;
        }
        self.side = false;
    }

    /// `el`, keeping where it is drawn under its line.
    fn placed(&self, at: usize, el: impl IntoElement) -> AnyElement {
        let places = self.places.clone();
        div()
            .relative()
            .child(
                canvas(
                    move |bounds, _, _| {
                        places.borrow_mut().insert(at, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(el)
            .into_any_element()
    }

    /// The slider of line `at`: dragged or moved by the keys. Not by the
    /// wheel: scrolling the page must never change a setting.
    fn slider(
        &self,
        at: usize,
        level: f32,
        to: &Slide,
        name: SharedString,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drag = to.clone();
        let colour = matches!(to, Slide::Brightness).then(|| color(theme::HONEY));
        let mut slider = ui::slider(("slider", at), level).name(name).focused(focused).on_change(
            cx.listener(move |view, level: &f32, _, cx| {
                if view.dragging.replace(at).is_none() {
                    view.stop_at(at, 0, cx);
                }
                view.slide(at, &drag, *level, cx);
            }),
        );
        if let Some(colour) = colour {
            slider = slider.colour(colour);
        }
        // A boosted microphone's slider: a mark where 100% is, the rest is
        // louder than the microphone itself.
        let boosted = matches!(to, Slide::Mic(true)).then(|| {
            let mark = div().absolute().left(relative(0.5)).top(relative(0.5)).mt(px(7.0));
            mark.w(px(2.0)).h(px(6.0)).rounded_full().bg(quiet())
        });
        div()
            .relative()
            .flex_1()
            .min_w(px(120.0))
            .flex()
            .items_center()
            .child(slider)
            .children(boosted)
            .into_any_element()
    }

    /// One line, as a row of a card or a part of its own. `title` is the
    /// label above a control: "Title · its explanation".
    fn draw(
        &self,
        at: usize,
        line: &Line,
        title: Option<&str>,
        focus: Option<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = focus.is_some();
        let (name, explain) = match title.map(|t| t.split_once(" · ").unwrap_or((t, ""))) {
            Some((name, explain)) => (Some(name.to_string()), explain.to_string()),
            None => (None, String::new()),
        };
        let titled = |name: String| {
            let row = ui::Row::new(("line", at), name).focused(focused);
            if explain.is_empty() { row } else { row.explain(explain.clone()) }
        };
        // Where the title would be squeezed, a control goes under it, the card's width.
        let wide = match line {
            Line::Slider { .. } if self.window => 340.0,
            Line::Slider { .. } => 150.0,
            Line::Choice { options, .. } => choice_width(options),
            Line::Swatches { colors, .. } => colors.len() as f32 * 32.0,
            _ => 0.0,
        };
        let stack = stacks(page_width(window, self.window), wide);
        let beside = |row: ui::Row, control: AnyElement| match stack {
            true => div()
                .flex()
                .flex_col()
                .child(row)
                .child(
                    div()
                        .flex()
                        .px(sp(S4))
                        .pb(sp(S3))
                        .child(div().flex_1().min_w_0().flex().child(control)),
                )
                .into_any_element(),
            false => row.end(control).into_any_element(),
        };
        match line {
            Line::Head { title, value, switch } => {
                let page = pages::PAGES.iter().find(|(_, page, _)| page == title);
                let Some((glyph, _, colour)) = page else {
                    return heading(title, value.as_deref()).into_any_element();
                };
                let end = match switch {
                    Some((on, _)) => ui::switch(("head", at), *on)
                        .name(title.clone())
                        .focused(focused)
                        .on_toggle(cx.listener(move |view, _: &bool, window, cx| {
                            view.press(at, 0, window, cx)
                        }))
                        .into_any_element(),
                    None => div().into_any_element(),
                };
                let state = value.clone().unwrap_or_default();
                ui::Row::hero(glyph, color(*colour), title.clone())
                    .explain(state)
                    .end(end)
                    .into_any_element()
            }
            Line::Row { icon: glyph, title, about, tail, act } => {
                let end = self.tail(at, tail, title, cx);
                let mut row = ui::Row::new(("line", at), title.clone()).focused(focused).end(end);
                if !about.is_empty() {
                    row = row.explain(about.clone());
                }
                if let Some(glyph) = glyph {
                    row = row.icon(glyph);
                }
                if matches!(act, Some(Act::Settings(_))) {
                    row = row.opens();
                }
                if act.is_some() {
                    row = row.on_click(pressing(at, 0, cx));
                }
                row.into_any_element()
            }
            Line::Label(text) => heading(text, None).into_any_element(),
            Line::Code(text) => {
                let code = nearby::code(text).map(|code| ui::picture(code).size(px(CODE)));
                div().py(sp(S3)).flex().justify_center().children(code).into_any_element()
            }
            Line::Slider { icon: glyph, level, to, ends } => {
                let label = name.clone().unwrap_or_else(|| "Level".into());
                let slider =
                    self.slider(at, *level, to, label.into(), focused && name.is_none(), cx);
                match name {
                    Some(name) => {
                        let ends = if self.window { *ends } else { ["", ""] };
                        let end = div()
                            .flex()
                            .items_center()
                            .gap(sp(S2))
                            .map(|end| match (stack, self.window) {
                                (true, _) => end.flex_1(),
                                (false, true) => end.w(px(340.0)),
                                (false, false) => end.w(px(150.0)),
                            })
                            .when(!ends[0].is_empty(), |e| e.child(words(ends[0])))
                            .child(slider)
                            .when(!ends[1].is_empty(), |e| e.child(words(ends[1])));
                        beside(titled(name), end.into_any_element())
                    }
                    // The icon mutes what has a mute.
                    None => div()
                        .h(px(52.0))
                        .px(sp(S4))
                        .flex()
                        .items_center()
                        .gap(sp(S3))
                        .child(match to {
                            // one-off: a bare glyph as quiet as the row's other pictures.
                            Slide::Volume | Slide::Mic(_) | Slide::Device(_) => {
                                ui::Pressable::bare(("mute", at), "Mute")
                                    .on_click(pressing(at, 0, cx))
                                    .child(icon(glyph, ICON, quiet()))
                                    .into_any_element()
                            }
                            _ => div()
                                .flex_none()
                                .child(icon(glyph, ICON, quiet()))
                                .into_any_element(),
                        })
                        .child(slider)
                        .into_any_element(),
                }
            }
            Line::Choice { options, chosen, to } => {
                let (to, now) = (to.clone(), *chosen);
                let choice = ui::choice(("choice", at), options.clone(), *chosen)
                    .focused(focused && name.is_none())
                    .on_change(cx.listener(move |view, picked: &usize, _, cx| {
                        view.stop_at(at, 0, cx);
                        if *picked != now {
                            view.pick(at, &to, *picked, cx);
                        }
                    }));
                match name {
                    Some(name) => beside(titled(name), choice.into_any_element()),
                    None => div()
                        .h(px(52.0))
                        .px(sp(S4))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(choice)
                        .into_any_element(),
                }
            }
            Line::Swatches { colors, chosen } => {
                let mut dots = div().flex().items_center().gap(sp(S1));
                for (i, rgb) in colors.iter().enumerate() {
                    let here = Some(i) == *chosen;
                    dots = dots.child(swatch(("swatch", i), *rgb, here, 28.0).on_click(
                        cx.listener(move |view, _, _, cx| {
                            view.stop_at(at, 0, cx);
                            view.save(|doc| doc.set_choice("Accent", i), cx)
                        }),
                    ));
                }
                let dots = dots.flex_wrap().into_any_element();
                beside(titled(name.unwrap_or_else(|| "Accent colour".into())), dots)
            }
            Line::Big { text, about } => match text.strip_suffix('%') {
                Some(number) => ui::Card::new()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .p(sp(S5))
                            .gap(sp(S1))
                            .child(ui::BigValue::new(number.to_string(), "%"))
                            .child(
                                div().text_size(tx(LABEL)).text_color(quiet()).child(about.clone()),
                            ),
                    )
                    .into_any_element(),
                None => ui::Row::hero(icons::INFO, color(theme::SLATE), text.clone())
                    .explain(about.clone())
                    .into_any_element(),
            },
            Line::Note(text) => div()
                .min_h(px(52.0))
                .px(sp(S4))
                .py(sp(S3))
                .flex()
                .items_center()
                .text_size(tx(LABEL))
                .text_color(quiet())
                .child(text.clone())
                .into_any_element(),
            Line::Sep => div().into_any_element(),
            Line::Buttons(buttons) => self.buttons(at, buttons, focus, cx),
            Line::Pictures { pictures, chosen } => self.pictures(at, pictures, *chosen, focus, cx),
            Line::Arrange { tiles, chosen } => self.arrange(at, tiles, *chosen, focused, cx),
            Line::Field(kind, typed) => {
                let (hint, keys) = match kind {
                    Typing::Layout => ("German, fr, Japanese…", "Enter adds the first · Esc"),
                    Typing::Command("accent") => ("A colour, like #5aa9f2", "Enter keeps it · Esc"),
                    Typing::Command(_) => ("A command", "Enter keeps it · Esc"),
                    Typing::Text => ("A text or a link", "Enter sends it · Esc"),
                    Typing::Name => ("What others see", "Enter keeps it · Esc"),
                    Typing::Zone => ("A city or region", "Enter takes the first · Esc"),
                };

                div()
                    .h(px(56.0))
                    .px(sp(S4))
                    .flex()
                    .items_center()
                    .child(typed_field(at, typed, hint, keys))
                    .into_any_element()
            }
            Line::Ask { prompt, field } => self.question(prompt, *field, cx),
            Line::Looks(chosen) => self.looks(at, *chosen, focused, window, cx),
            Line::Outputs(outputs) => self.outputs(at, outputs, focused, window, cx),
            Line::Hello { date, greeting, update, good, act } => {
                let dot = match good {
                    Some(true) => theme::live(),
                    Some(false) => theme::accent(),
                    None => quiet(),
                };
                // one-off: a floating capsule of words with a leading dot.
                let pill = div()
                    .id(("hello", at))
                    .relative()
                    .h(px(theme::FIELD_HEIGHT))
                    .flex()
                    .items_center()
                    .rounded_full();
                let pill = ui::float(pill, None, ui::Material::Control, window)
                    .flex_none()
                    .px(sp(S4))
                    .gap(sp(S2))
                    .role(Role::Button)
                    .aria_label(update.clone())
                    .child(div().size(px(8.0)).rounded_full().bg(dot))
                    .child(
                        div()
                            .text_size(tx(LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink())
                            .child(update.clone()),
                    )
                    .when(act.is_some(), |pill| {
                        pill.cursor_pointer().on_click(pressing(at, 0, cx)) // one-off: see above.
                    });
                let pill = ui::Group::new(ui::Corner::Capsule).focused(focused).child(pill);
                // Narrow, the pill goes under the greeting.
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .justify_between()
                    .gap(sp(S4))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div().text_size(tx(LABEL)).text_color(quiet()).child(date.clone()),
                            )
                            .child(ui::page_title(greeting.clone())),
                    )
                    .child(pill)
                    .into_any_element()
            }
            Line::Glance(glance) => self.glance(at, glance, focused, cx),
        }
    }

    fn tail(&self, at: usize, tail: &Tail, title: &str, cx: &mut Context<Self>) -> AnyElement {
        match tail {
            Tail::None => div().into_any_element(),
            Tail::Check => icon(icons::CHECK, ICON, theme::accent()).into_any_element(),
            // Never so long that the row's title is lost: a processor's name.
            Tail::Text(text) => div()
                .flex_shrink_0()
                .max_w(relative(0.6))
                .truncate()
                .text_size(tx(LABEL))
                .text_color(quiet())
                .child(text.clone())
                .into_any_element(),
            Tail::Bars(n, lock) => bars(*n, *lock).into_any_element(),
            Tail::Progress(None) => ui::Progress::ring(None).into_any_element(),
            Tail::Progress(Some(done)) => div()
                .flex_none()
                .w(px(96.0))
                .child(ui::Progress::bar(f32::from(*done) / 100.0))
                .into_any_element(),
            Tail::Meter | Tail::Heard => {
                let heard = if *tail == Tail::Heard { &self.heard_out } else { &self.heard };
                let mut levels: Vec<f32> = match &self.sample {
                    Some(_) => vec![0.3, 0.5, 0.75, 0.9, 0.6, 0.45, 0.2],
                    None => heard.iter().copied().collect(),
                };
                // The newest on the right; quiet dots until it hears.
                while levels.len() < HEARD {
                    levels.insert(0, 0.0);
                }
                ui::Meter::level(&levels).size(ui::Size::Small).into_any_element()
            }
            Tail::Switch(on) => {
                ui::switch(("switch", at), *on).name(title.to_string()).into_any_element()
            }
            Tail::More(inner, more) => {
                let more = more.clone();
                // one-off: a quiet glyph with no tooltip, in a row that is pressed too.
                let button = ui::Pressable::bare(("more", at), "Details")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        // Not the row's own click as well.
                        cx.stop_propagation();
                        view.act(more.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .size(px(theme::SMALL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(icons::MORE, ICON_SMALL, quiet())),
                    );
                div()
                    .flex()
                    .items_center()
                    .gap(sp(S2))
                    .child(self.tail(at, inner, title, cx))
                    .child(button)
                    .into_any_element()
            }
        }
    }

    /// Ways out as round buttons with their names; a monitor's changes as
    /// words, the first the main one.
    fn buttons(
        &self,
        at: usize,
        buttons: &[(&'static [u8], &'static str, Act)],
        focus: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if buttons.iter().all(|(_, _, act)| matches!(act, Act::Screen(_))) {
            let mut row = div()
                .min_h(px(60.0))
                .px(sp(S4))
                .py(sp(S3))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(sp(S2));
            // The main one on the right.
            for (part, (_, words, _)) in buttons.iter().enumerate().rev() {
                let id = ("button", at * 8 + part);
                let button = if part == 0 {
                    ui::Button::primary(id, *words)
                } else {
                    ui::Button::new(id, *words)
                };
                row =
                    row.child(button.focused(focus == Some(part)).on_click(pressing(at, part, cx)));
            }
            return row.into_any_element();
        }
        // Too many for the width, they go on in a second row.
        let mut row =
            div().flex().flex_wrap().items_start().justify_between().gap(sp(S3)).p(sp(S4));
        for (part, (glyph, words, _)) in buttons.iter().enumerate() {
            // Asking: its name becomes the question, in the words of danger.
            let asking = self.armed == Some((at, part));
            let caption: SharedString =
                if asking { format!("{words}?").into() } else { (*words).into() };
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        ui::Button::icon(("button", at * 8 + part), glyph, *words)
                            .focused(focus == Some(part))
                            .on_click(pressing(at, part, cx)),
                    )
                    .child(
                        div()
                            .text_size(tx(CAPTION))
                            .text_color(if asking { theme::alarm() } else { quiet() })
                            .child(caption),
                    ),
            );
        }
        row.into_any_element()
    }

    /// Wallpapers as thumbnails, and a tile to add one.
    fn pictures(
        &self,
        at: usize,
        pictures: &[Option<PathBuf>],
        chosen: Option<usize>,
        focus: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut grid = div().flex().flex_wrap().gap(sp(S3)).p(sp(S4));
        let thumbs = self.model.read(cx).thumbs.clone();
        for (i, picture) in pictures.iter().enumerate() {
            let here = Some(i) == chosen;
            let thumb = picture.as_ref().and_then(|p| thumbs.get(p)).cloned();
            let name: SharedString = match picture {
                None => "Jelly's own".into(),
                Some(path) => {
                    path.file_stem().map_or(String::new(), |n| n.to_string_lossy().into()).into()
                }
            };
            let inner = div()
                .size_full()
                .rounded(px(nested(CARD_RADIUS, 4.0)))
                .overflow_hidden()
                // Ours is drawn by Jelly: its colours, roughly.
                .bg(if picture.is_none() { theme::sketch_wall() } else { well() })
                .when_some(thumb, |tile, thumb| {
                    tile.child(ui::picture(thumb).size_full().object_fit(ObjectFit::Cover))
                });
            let picture = picture.clone();
            // one-off: a wallpaper to choose.
            grid = grid.child(
                ui::Pressable::bare(("wall", i), name)
                    .corner(ui::Corner::Card)
                    .radio()
                    .chosen(here)
                    .unraised()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.stop_at(at, 0, cx);
                        view.wall(picture.clone(), cx)
                    }))
                    .child(
                        div()
                            .w(px(TILE.0))
                            .h(px(TILE.1))
                            .p(px(2.0))
                            .rounded(px(CARD_RADIUS))
                            .border_2()
                            .border_color(if here {
                                theme::accent()
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(|b| b.opacity(0.85))
                            .child(inner),
                    ),
            );
        }
        // one-off: the tile that adds a wallpaper, shaped as the others.
        grid = grid.child(
            ui::Pressable::flush(("wall-add", at), "Add picture")
                .corner(ui::Corner::Card)
                .focused(focus == Some(1))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.stop_at(at, 1, cx);
                    view.choose_wallpaper(cx)
                }))
                .child(
                    div()
                        .w(px(TILE.0))
                        .h(px(TILE.1))
                        .rounded(px(CARD_RADIUS))
                        .bg(well())
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(sp(S1))
                        .child(icon(icons::PLUS, ICON, ink()))
                        .child(div().text_size(tx(LABEL)).text_color(ink()).child("Add picture")),
                ),
        );
        let from = div().px(sp(S4)).pb(sp(S3)).text_size(tx(CAPTION)).text_color(quiet()).child(
            "Pictures and videos in ~/Pictures/Wallpapers show here; Add picture takes any other",
        );
        let card = ui::Card::new().focused(focus == Some(0)).child(grid).child(from);
        card.into_any_element()
    }

    /// The monitors to scale where they are, to drag about.
    fn arrange(
        &self,
        at: usize,
        tiles: &[displays::Tile],
        chosen: usize,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let carry = self.carry;
        let tiles = match carry {
            Some(c) => self.model.read(cx).displays.tiles(Some((c.tile, c.to))),
            None => tiles.to_vec(),
        };
        let width = self.canvas.borrow().map_or(560.0, |b| f32::from(b.size.width));
        let frame = carry.map_or_else(|| displays::frame(&tiles, width, ARRANGE_H), |c| c.frame);
        let bounds = self.canvas.clone();
        let accent = theme::accent();
        let mut area = div().relative().h(px(ARRANGE_H)).child(
            canvas(move |b, _, _| *bounds.borrow_mut() = Some(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
        for (i, tile) in tiles.iter().enumerate() {
            let [x, y, w, h] = tile.rect.map(|n| n as f32 * frame.scale);
            let here = i == chosen;
            let marks: Vec<&str> =
                [(tile.builtin, "built-in"), (tile.primary, "bar"), (!tile.on, "off")]
                    .into_iter()
                    .filter_map(|(on, word)| on.then_some(word))
                    .collect();
            let face = div()
                .w(px((w - 4.0).max(8.0)))
                .h(px((h - 4.0).max(8.0)))
                .rounded(px(nested(CARD_RADIUS, 6.0)))
                .bg(if here { theme::monitor_chosen(accent) } else { well() })
                .border_1()
                .border_color(if here { accent } else { theme::sketch_edge() })
                .when(!tile.on, |t| t.opacity(0.45))
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(div().truncate().text_size(tx(LABEL)).child(tile.label.clone()))
                .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(marks.join(" · ")));
            // one-off: a monitor to drag about, as large as it is to scale.
            let press = ui::Pressable::bare(("tile", i), tile.label.clone())
                .corner(ui::Corner::Card)
                .chosen(here)
                .unraised()
                .on_press(cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                    view.grab(at, i, event.position, cx)
                }))
                .child(face);
            area = area.child(
                div()
                    .absolute()
                    .left(px(frame.x + x + 2.0))
                    .top(px(frame.y + y + 2.0))
                    .child(press),
            );
        }
        let room = div().p(sp(S3)).child(area);
        ui::Card::new().focused(focused).child(room).into_any_element()
    }

    /// The radios' question: what it asks, the field, and its buttons.
    fn question(&self, prompt: &str, field: Field, cx: &mut Context<Self>) -> AnyElement {
        let mut entry = None;
        let mut buttons = div().flex().items_center().gap(sp(S2));
        let mut main = None;
        match field {
            Field::Text { secret } => {
                // A password shows as dots, and says so to a screen reader.
                let field = match secret && !self.reveal {
                    true => ui::Field::password("ask-field", "Type here"),
                    false => ui::Field::text("ask-field", "Type here"),
                };
                let field = field
                    .value(self.typed.clone())
                    .caret(Some(self.typed.chars().count()))
                    .focused(true);
                entry = Some(div().flex_1().min_w(px(200.0)).child(field));
                if secret {
                    let words = if self.reveal { "Hide" } else { "Show" };
                    buttons = buttons.child(ui::Button::new("ask-show", words).on_click(
                        cx.listener(|view, _, _, cx| {
                            view.reveal = !view.reveal;
                            cx.notify();
                        }),
                    ));
                }
                main = Some(ui::Button::primary("ask-ok", "OK").on_click(cx.listener(
                    |view, _, _, cx| {
                        let typed = std::mem::take(&mut view.typed);
                        view.reply(Answer::Text(typed), cx);
                        cx.notify();
                    },
                )));
            }
            Field::YesNo => {
                main = Some(ui::Button::primary("ask-ok", "Yes").on_click(cx.listener(
                    |view, _, _, cx| {
                        view.reply(Answer::Yes, cx);
                        cx.notify();
                    },
                )));
            }
            Field::Shown => {}
        }
        let cancel = if field == Field::YesNo { "No" } else { "Cancel" };
        buttons = buttons
            .child(ui::Button::new("ask-no", cancel).on_click(cx.listener(|view, _, _, cx| {
                view.reply(Answer::No, cx);
                cx.notify();
            })))
            .children(main);
        div()
            .p(sp(S4))
            .flex()
            .flex_col()
            .gap(sp(S3))
            .child(div().text_size(tx(BODY)).text_color(ink()).child(prompt.to_string()))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(sp(S2))
                    .children(entry)
                    .when(
                        field != Field::Text { secret: true }
                            && field != Field::Text { secret: false },
                        |d| d.child(div().flex_1()),
                    )
                    .child(buttons),
            )
            .into_any_element()
    }

    /// The three looks as small pictures of the desktop.
    fn looks(
        &self,
        at: usize,
        chosen: usize,
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const LOOKS: [(&str, &str); 3] = [
            ("Liquid", "Glass that bends the light"),
            ("Solid", "Calm, no see-through"),
            ("Minimal", "Just the words"),
        ];
        let now = match &self.doc {
            Some(Ok(doc)) => doc.wallpaper().map(PathBuf::from),
            _ => None,
        };
        let thumb = now.and_then(|now| self.model.read(cx).thumbs.get(&now).cloned());
        let mut looks = Vec::new();
        for (i, (name, about)) in LOOKS.into_iter().enumerate() {
            let here = i == chosen;
            let plain = || div().w(px(46.0)).h(px(11.0)).rounded_full();
            let pill = match i {
                0 => ui::sketch_pill(46.0, 11.0, theme::sketch_glass()),
                1 => plain()
                    .bg(theme::sketch_solid())
                    .border_1()
                    .border_color(theme::sketch_solid_edge()),
                _ => plain().border_1().border_color(theme::sketch_minimal_edge()),
            };
            let window = div()
                .w(relative(0.56))
                .h(px(46.0))
                .rounded(px(theme::SKETCH_INNER_RADIUS))
                .bg(theme::sketch_window())
                .when(i == 0, |w| w.opacity(0.88).border_1().border_color(theme::sketch_edge()));
            let picture = div()
                .relative()
                .h(px(96.0))
                .rounded(px(theme::SKETCH_RADIUS))
                .overflow_hidden()
                .bg(theme::sketch_wall())
                .when_some(thumb.clone(), |p, thumb| {
                    p.child(ui::picture(thumb).absolute().size_full().object_fit(ObjectFit::Cover))
                })
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .pt(sp(S2))
                        .gap(sp(S3))
                        .child(pill)
                        .child(window),
                );
            let face = div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.0))
                .child(
                    div()
                        .w_full()
                        .mb(sp(S2))
                        .p(px(3.0))
                        .rounded(px(theme::SKETCH_RADIUS + 3.0))
                        .border_2()
                        .border_color(if here {
                            theme::accent()
                        } else {
                            gpui::transparent_black()
                        })
                        .hover(|b| b.opacity(0.88))
                        .child(picture),
                )
                .child(
                    div()
                        .text_size(tx(BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child(name),
                )
                .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(about));
            // one-off: a look to choose, drawn as it would be.
            let press = ui::Pressable::flush(("look", i), name)
                .corner(ui::Corner::Card)
                .radio()
                .chosen(here)
                .unraised()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.stop_at(at, 0, cx);
                    if i != chosen {
                        view.pick(at, &Pick::Setting("Look"), i, cx);
                    }
                }))
                .child(face);
            looks.push(press.into_any_element());
        }
        // The card's insets and the gaps: three across while each is a picture's width.
        let per = columns(page_width(window, self.window) - 2.0 * S3, 120.0, S3, 3);
        let grid = grid(looks, per, sp(S3)).p(sp(S3));
        ui::Card::new().focused(focused).child(grid).into_any_element()
    }

    /// Where sound plays, as tiles; the one in use is marked.
    fn outputs(
        &self,
        at: usize,
        outputs: &[Output],
        focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = theme::accent();
        let mut tiles = Vec::new();
        for (i, output) in outputs.iter().enumerate() {
            let act = output.act.clone();
            let mark = div()
                .size(px(20.0))
                .rounded_full()
                .bg(accent)
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icons::CHECK, 13.0, theme::on_accent()));
            let card = div()
                // one-off: as tall as a picture, a mark and two lines of words.
                .h(px(108.0))
                .p(sp(S4))
                .flex()
                .flex_col()
                .justify_between()
                .rounded(px(CARD_RADIUS))
                .when(output.chosen, |t| t.border_2().border_color(accent))
                .hover(|t| t.opacity(0.9))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .child(icon(
                            output.icon,
                            ICON_LARGE,
                            if output.chosen { accent } else { ink() },
                        ))
                        .when(output.chosen, |d| d.child(mark)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(tx(BODY))
                                .text_color(ink())
                                .truncate()
                                .child(output.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(tx(CAPTION))
                                .text_color(quiet())
                                .truncate()
                                // Kept when empty, so the names line up.
                                .child(match output.about.is_empty() {
                                    true => "\u{a0}".to_string(),
                                    false => output.about.clone(),
                                }),
                        ),
                );
            // one-off: an output to choose, a card of its own.
            let tile = ui::Pressable::flush(("output", at * 16 + i), output.name.clone())
                .corner(ui::Corner::Card)
                .radio()
                .chosen(output.chosen)
                .unraised()
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.stop_at(at, 0, cx);
                    view.act(act.clone(), window, cx)
                }))
                .child(ui::Card::new().child(card));
            tiles.push(tile.into_any_element());
        }
        let per = columns(page_width(window, self.window), 150.0, S3, outputs.len());
        let grid = grid(tiles, per, sp(S3)).relative();
        ui::Group::new(ui::Corner::Card).focused(focused).child(grid).into_any_element()
    }

    /// A tile of the Overview.
    fn glance(
        &self,
        at: usize,
        glance: &Glance,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = glance.page();
        // A switch in a tile's corner acts, and does not open the page too.
        let corner = |on: bool, name: &str, act: Act, cx: &mut Context<Self>| {
            ui::switch(("glance-switch", at), on).name(name.to_string()).on_toggle(cx.listener(
                move |view, _: &bool, window, cx| {
                    cx.stop_propagation();
                    view.act(act.clone(), window, cx)
                },
            ))
        };
        let (glyph, _, colour) = pages::PAGES[page];
        let tile = ui::tile(("glance", at), glyph, color(colour)).focused(focused);
        match glance {
            Glance::Radio { title, caption, switch, .. } => {
                let tile = tile
                    .title(title.clone())
                    .caption(caption.clone())
                    .on_click(opening(at, page, cx));
                match switch {
                    Some((on, act)) => tile.corner(corner(*on, title, act.clone(), cx)),
                    None => tile,
                }
                .into_any_element()
            }
            Glance::Battery { level, caption, profile } => {
                let tile = tile
                    .caption(caption.clone())
                    .corner(profile.clone())
                    .on_click(opening(at, page, cx));
                match level {
                    Some(level) => tile.value(format!("{:.0}", level * 100.0), "%"),
                    None => tile.title("Power"),
                }
                .into_any_element()
            }
            Glance::Quiet { on, caption } => tile
                .title("Do not disturb")
                .caption(caption.clone())
                .corner(corner(*on, "Do not disturb", Act::Quiet, cx))
                .on_click(opening(at, page, cx))
                .into_any_element(),
            Glance::Sound { level, muted, outputs, chosen, apps } => {
                let acts: Vec<Act> = outputs.iter().map(|(_, act)| act.clone()).collect();
                let names: Vec<String> = outputs.iter().map(|(name, _)| name.clone()).collect();
                let now = *chosen;
                let tabs = (names.len() > 1).then(|| {
                    ui::choice(("outputs", at), names, now).on_change(cx.listener(
                        move |view, picked: &usize, window, cx| {
                            if let Some(act) = acts.get(*picked).filter(|_| *picked != now) {
                                view.act(act.clone(), window, cx);
                            }
                        },
                    ))
                });
                let dial = ui::dial(("dial", at), *level, if *muted { "Muted" } else { "Volume" })
                    .size(168.0)
                    .on_change(cx.listener(move |view, level: &f32, _, cx| {
                        if view.dragging.replace(at).is_none() {
                            view.stop_at(at, 0, cx);
                        }
                        view.slide(at, &Slide::Volume, *level, cx);
                    }));
                // Narrow, what plays goes under the dial.
                let mut playing = div().flex_1().min_w(px(150.0)).flex().flex_col().gap(sp(S3));
                for (name, loud) in apps {
                    playing = playing.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(sp(S1))
                            .child(
                                div()
                                    .text_size(tx(LABEL))
                                    .text_color(ink())
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .child(
                                div().h(px(6.0)).rounded_full().bg(well()).child(
                                    div()
                                        .h_full()
                                        .w(relative(loud.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(theme::accent()),
                                ),
                            ),
                    );
                }
                if apps.is_empty() {
                    playing = playing.child(words("Nothing is playing"));
                }
                let change = |id: &'static str,
                              glyph,
                              name: &'static str,
                              command: &'static str,
                              cx: &mut Context<Self>| {
                    ui::Button::icon(id, glyph, name).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.model.update(cx, |model, _| model.change(command.into()));
                        },
                    ))
                };
                playing = playing.child(
                    div()
                        .flex()
                        .gap(sp(S2))
                        .child(change(
                            "mute",
                            icons::MUTED,
                            "Mute",
                            "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
                            cx,
                        ))
                        .child(change(
                            "mic",
                            icons::MIC,
                            "Mute the microphone",
                            "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle",
                            cx,
                        )),
                );
                ui::Card::tile(("glance", at), "Sound")
                    .focused(focused)
                    .child(link("Sound", opening(at, page, cx)))
                    .children(tabs)
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap(sp(S5))
                            .child(dial)
                            .child(playing),
                    )
                    .into_any_element()
            }
            Glance::Display { level, night } => {
                let bottom = match level {
                    Some(level) => {
                        let slider = ui::slider(("bright", at), *level)
                            .name("Brightness")
                            .colour(color(theme::HONEY))
                            .on_change(cx.listener(move |view, level: &f32, _, cx| {
                                if view.dragging.replace(at).is_none() {
                                    view.stop_at(at, 0, cx);
                                }
                                view.slide(at, &Slide::Brightness, *level, cx);
                            }));
                        div()
                            .flex()
                            .items_center()
                            .gap(sp(S3))
                            .child(icon(icons::SUN, ICON_SMALL, quiet()))
                            .child(slider)
                            .child(icon(icons::SUN, ICON_LARGE, ink()))
                            .into_any_element()
                    }
                    None => words("Brightness is set on the display itself").into_any_element(),
                };
                ui::Card::tile(("glance", at), "Display")
                    .focused(focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(link("Display", opening(at, page, cx)))
                            .child(words(night)),
                    )
                    .child(bottom)
                    .into_any_element()
            }
            Glance::Look { name, colors, chosen } => {
                let mut dots = div().flex().gap(px(2.0));
                for (i, rgb) in colors.iter().enumerate().take(6) {
                    dots = dots.child(
                        swatch(("glance-swatch", i), *rgb, i == *chosen, 22.0).on_click(
                            cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.save(|doc| doc.set_choice("Accent", i), cx)
                            }),
                        ),
                    );
                }
                let now = match &self.doc {
                    Some(Ok(doc)) => doc.wallpaper().map(PathBuf::from),
                    _ => None,
                };
                let thumb = now.and_then(|now| self.model.read(cx).thumbs.get(&now).cloned());
                let preview = div()
                    .relative()
                    .flex_none()
                    .w(px(110.0))
                    .h(px(64.0))
                    .rounded(px(theme::SKETCH_RADIUS))
                    .overflow_hidden()
                    .bg(theme::sketch_wall())
                    .when_some(thumb, |p, thumb| {
                        p.child(
                            ui::picture(thumb).absolute().size_full().object_fit(ObjectFit::Cover),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(6.0))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(ui::sketch_pill(34.0, 9.0, theme::sketch_glass_small())),
                    );
                ui::Card::tile(("glance", at), "Appearance")
                    .focused(focused)
                    .on_click(opening(at, page, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(tx(HERO))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Appearance"),
                            )
                            .child(
                                div()
                                    .text_size(tx(LABEL))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::accent_text(theme::accent()))
                                    .child("Change"),
                            ),
                    )
                    .child(
                        div().flex().flex_wrap().items_center().gap(sp(S4)).child(preview).child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(sp(S2))
                                .child(
                                    div()
                                        .text_size(tx(BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(name.clone()),
                                )
                                .child(dots),
                        ),
                    )
                    .into_any_element()
            }
        }
    }

    /// The page's lines as sections: a label is a heading, the rows under
    /// it share one card, and pictures and tiles stand on their own.
    fn body(&self, lines: &[Line], window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let stops = Self::stops(lines);
        // On the list of pages, no control on the page is the keys'.
        let focused =
            stops.get(self.stop).copied().filter(|_| self.keyed && !(self.window && self.side));
        let focus = |at: usize| focused.filter(|(line, _)| *line == at).map(|(_, part)| part);
        let control = |line: &Line| {
            matches!(line, Line::Slider { .. } | Line::Choice { .. } | Line::Swatches { .. })
        };
        let width = page_width(window, self.window);
        let mut page = Sections::default();
        let mut tiles = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let title = match at.checked_sub(1).map(|before| &lines[before]) {
                Some(Line::Label(text)) if control(line) => Some(text.as_str()),
                _ => None,
            };
            match line {
                // Its control's words.
                Line::Label(_) if lines.get(at + 1).is_some_and(control) => {}
                // A heading straight under another: the first names the group.
                Line::Label(_) if at > 0 && matches!(lines[at - 1], Line::Label(_)) => {}
                Line::Label(text) => page.heading(text.clone()),
                Line::Sep => page.close(),
                Line::Head { title, value, switch }
                    if switch.is_none() && value.is_none()
                        || !pages::PAGES.iter().any(|(_, page, _)| page == title) =>
                {
                    page.heading(match value {
                        Some(value) => format!("{title} · {value}"),
                        None => title.clone(),
                    })
                }
                Line::Glance(glance) => {
                    let tile = self.glance(at, glance, focus(at).is_some(), cx);
                    tiles.push(self.placed(at, div().size_full().child(tile)));
                    if !matches!(lines.get(at + 1), Some(Line::Glance(_))) {
                        page.block(bento(std::mem::take(&mut tiles), width));
                    }
                }
                Line::Head { .. }
                | Line::Big { .. }
                | Line::Pictures { .. }
                | Line::Code(_)
                | Line::Arrange { .. }
                | Line::Looks(_)
                | Line::Outputs(_)
                | Line::Hello { .. } => {
                    let el = self.draw(at, line, title, focus(at), window, cx);
                    page.block(self.placed(at, el))
                }
                _ => {
                    let el = self.draw(at, line, title, focus(at), window, cx);
                    page.row(self.placed(at, el))
                }
            }
        }
        page.close();
        page.done
    }

    /// The search, atop the list of pages; a narrow window's rail has no
    /// room for it, so it heads the page there.
    fn find(&self, cx: &mut Context<Self>) -> ui::Field {
        // A click on the field, or letters typed while the list has the
        // keys, search: the caret says so.
        let searching = !self.query.is_empty() || self.finding;
        let at = (searching || self.side).then(|| self.query.chars().count());
        ui::Field::search("find", "Search")
            .value(self.query.clone())
            .caret(at)
            .focused(searching)
            .on_click(cx.listener(|view, _, _, cx| {
                view.finding = true;
                cx.notify();
            }))
    }

    /// The list of pages, under the search.
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut side = ui::Sidebar::new("pages").top(self.find(cx));
        for (i, (glyph, name, colour)) in pages::PAGES.iter().enumerate() {
            let here = i == self.page && self.query.is_empty();
            side = side.item(
                ui::SidebarItem::new(("page", i), glyph, color(*colour), *name)
                    .chosen(here)
                    .focused(here && self.side && self.keyed)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        (view.side, view.finding) = (true, false);
                        view.page_to(i, cx)
                    })),
            );
        }
        side
    }
}

type Click = gpui::ClickEvent;

/// A press on part `part` of line `at`, as Enter would.
fn pressing(
    at: usize,
    part: usize,
    cx: &mut Context<ControlView>,
) -> impl Fn(&Click, &mut Window, &mut gpui::App) + 'static + use<> {
    let view = cx.entity().downgrade();
    move |_, window, cx| {
        let _ = view.update(cx, |view, cx| view.press(at, part, window, cx));
    }
}

/// A tile's click: its page opens.
fn opening(
    at: usize,
    page: usize,
    cx: &mut Context<ControlView>,
) -> impl Fn(&Click, &mut Window, &mut gpui::App) + 'static + use<> {
    let view = cx.entity().downgrade();
    move |_, window, cx| {
        let _ = view.update(cx, |view, cx| {
            view.stop_at(at, 0, cx);
            view.act(Act::Settings(page), window, cx)
        });
    }
}

/// Sections being laid out: those done, and the card being filled under
/// its heading.
#[derive(Default)]
struct Sections {
    done: Vec<AnyElement>,
    rows: Vec<AnyElement>,
    heading: Option<String>,
}

impl Sections {
    /// Closes the card being filled, under its heading.
    fn close(&mut self) {
        let heading = self.heading.take();
        let list = (!self.rows.is_empty()).then(|| ui::List::new(std::mem::take(&mut self.rows)));
        let section = match (heading, list) {
            (Some(heading), Some(list)) => ui::Section::new(heading).child(list).into_any_element(),
            (Some(heading), None) => ui::Section::new(heading).into_any_element(),
            (None, Some(list)) => list.into_any_element(),
            (None, None) => return,
        };
        self.done.push(section);
    }

    fn heading(&mut self, text: String) {
        self.close();
        self.heading = Some(text);
    }

    fn row(&mut self, el: AnyElement) {
        self.rows.push(el);
    }

    /// A part of its own, under the heading waiting for it.
    fn block(&mut self, el: AnyElement) {
        if !self.rows.is_empty() {
            self.close();
        }
        self.done.push(match self.heading.take() {
            Some(heading) => ui::Section::new(heading).child(el).into_any_element(),
            None => el,
        });
    }
}

/// The narrowest a small Overview tile reads whole: its title, caption and switch.
const SMALL_TILE: f32 = 135.0;
/// The narrowest a wide one does: Sound's dial and what plays, Appearance's
/// picture and colours.
const WIDE_TILE: f32 = 300.0;
/// The room a row's title keeps beside its control: a few words.
const TITLE_ROOM: f32 = 160.0;

/// How many things at least `least` wide fit side by side in `width`, `gap`
/// apart: one at the least, `most` at the most.
fn columns(width: f32, least: f32, gap: f32, most: usize) -> usize {
    (((width + gap) / (least + gap)).floor() as usize).clamp(1, most.max(1))
}

/// Whether a control `wide` across goes under its row's title rather than
/// beside it, on a page `width` across: past the row's insets and gap, the
/// title keeps its room.
fn stacks(width: f32, wide: f32) -> bool {
    width - 2.0 * S4 - S3 - wide < TITLE_ROOM
}

/// About how wide a choice of `options` draws: side by side, or past three
/// a pop-up button.
fn choice_width(options: &[String]) -> f32 {
    match options.len() {
        0..=3 => options.iter().map(|o| o.chars().count() as f32 * 7.5 + 32.0).sum::<f32>() + 8.0,
        _ => 150.0,
    }
}

/// How wide the Settings page is inside its margins, in `window`; a panel is
/// laid out as it always was.
fn page_width(window: &Window, own: bool) -> f32 {
    match own {
        // The window's inset, the sidebar and its gap, the page's margins.
        true => {
            f32::from(window.viewport_size().width)
                - 20.0
                - ui::sidebar_width(window)
                - S2
                - 2.0 * S6
        }
        false => f32::INFINITY,
    }
}

/// Things in rows of `per`, each an even share of the width, so edges line
/// up row to row; a short last row keeps the same shares.
fn grid(items: Vec<AnyElement>, per: usize, gap: Pixels) -> gpui::Div {
    let mut items = items.into_iter().peekable();
    let mut rows = div().flex().flex_col().gap(gap);
    while items.peek().is_some() {
        let mut row = div().flex().gap(gap);
        for _ in 0..per.max(1) {
            let cell = div().flex_basis(px(0.0)).flex_grow(1.0).min_w_0().flex().flex_col();
            row = row.child(cell.children(items.next()));
        }
        rows = rows.child(row);
    }
    rows
}

/// The Overview's tiles as a bento: Wi-Fi, Bluetooth, the battery and Do
/// not disturb in pairs beside Sound, then Display and Appearance. Where
/// that does not fit, the small ones go in rows of what fits, and the wide
/// ones under them, side by side while there is room.
fn bento(tiles: Vec<AnyElement>, width: f32) -> AnyElement {
    let gap = sp(S4);
    let Ok([wifi, bluetooth, sound, battery, quiet, display, look]) =
        <[AnyElement; 7]>::try_from(tiles)
    else {
        return div().into_any_element();
    };
    // Four small tiles across and Sound beside them; else what fits.
    let wide = columns(width, SMALL_TILE, S4, 4) == 4 && columns(width, WIDE_TILE, S4, 2) == 2;
    let per = if wide { 2 } else { columns(width, SMALL_TILE, S4, 2) };
    let small = grid(vec![wifi, bluetooth, battery, quiet], per, gap);
    let upper = match wide {
        // Even shares of the width, whatever their insides ask for.
        true => {
            let half = || div().flex_basis(px(0.0)).flex_grow(1.0).min_w_0().flex().flex_col();
            div().flex().gap(gap).child(half().child(small)).child(half().child(sound))
        }
        false => div().flex().flex_col().gap(gap).child(small).child(sound),
    };
    let lower = grid(vec![display, look], columns(width, WIDE_TILE, S4, 2), gap);
    div().flex().flex_col().gap(gap).child(upper).child(lower).into_any_element()
}

/// A heading that is not a page's: a monitor's name, a network's.
fn heading(title: &str, value: Option<&str>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(sp(S1))
        .child(
            div()
                .text_size(tx(HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink())
                .child(title.to_string()),
        )
        .children(value.map(|value| words(value)))
}

/// Quiet words beside something.
fn words(text: &str) -> gpui::Div {
    div().flex_none().text_size(tx(CAPTION)).text_color(quiet()).child(text.to_string())
}

/// A tile's name that opens its page: "Sound ›".
// one-off: a link at a tile's title size, in ink.
fn link(
    name: &'static str,
    open: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(name)
        .flex()
        .items_center()
        .gap(px(2.0))
        .cursor_pointer()
        .role(Role::Link)
        .aria_label(name)
        .hover(|s| s.opacity(0.75))
        .child(
            div()
                .text_size(tx(HERO))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink())
                .child(name),
        )
        .child(icon(icons::MORE, ICON_SMALL, quiet()))
        .on_click(open)
}

/// A colour to choose: a dot, ringed in its own colour when chosen.
// one-off: a colour to choose.
fn swatch(id: impl Into<gpui::ElementId>, rgb: [u8; 3], chosen: bool, size: f32) -> ui::Pressable {
    let name = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    let dot = div()
        .size(px(size))
        .p(px(3.0))
        .rounded_full()
        .border_2()
        .border_color(if chosen { color(rgb) } else { gpui::transparent_black() })
        .hover(|s| s.opacity(0.8))
        .child(div().size_full().rounded_full().bg(color(rgb)));
    ui::Pressable::bare(id, name).radio().chosen(chosen).unraised().child(dot)
}

/// What is typed, in a field that has the keys, with what they do at its end.
fn typed_field(at: usize, typed: &str, hint: &str, keys: &str) -> ui::Field {
    ui::Field::text(("typed", at), hint.to_string())
        .value(typed.to_string())
        .caret(Some(typed.chars().count()))
        .focused(true)
        .end(words(keys))
}

/// Whom Settings greets: the first word of the full name, else the login.
// shortcut: a name with its family name first is greeted by that.
fn greeting() -> String {
    // SAFETY: getuid only reads the process's user.
    match crate::polkit::user_of(unsafe { libc::getuid() }) {
        Some((_, full)) if !full.is_empty() => full.split(' ').next().unwrap_or("").into(),
        Some((login, _)) => pages::capital(&login),
        None => String::new(),
    }
}

/// The config as it is on disk. Only a file that is not there counts as
/// empty: one that cannot be read would be written over by the first change.
pub fn read(path: Option<&std::path::Path>) -> Result<Doc, String> {
    let text = match path.map(std::fs::read_to_string) {
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("it cannot be read: {error}"))
        }
        Some(Ok(text)) => Ok(text),
        _ => Ok(String::new()),
    };
    text.and_then(|text| Doc::parse(&text))
}

/// What a key does in Settings before the usual keys.
#[derive(Debug, PartialEq)]
enum Key {
    /// Letters find a setting on any page.
    Type(String),
    Erase,
    Clear,
    /// The keys go to the list of pages, or to the page.
    Side(bool),
    /// The page before or after, on the list of pages.
    Page(i32),
    Other,
}

/// Typing anywhere finds a setting; Tab goes between the list of pages and
/// the page, Esc back to the list. Until a search begins, h j k l and space
/// move and press as in every panel.
fn settings_key(key: &str, typed: Option<&str>, side: bool, searching: bool) -> Key {
    let listing = side && !searching;
    match key {
        "escape" if searching => Key::Clear,
        "escape" => Key::Side(true),
        "backspace" if searching => Key::Erase,
        "tab" => Key::Side(!side),
        "up" | "pageup" if listing => Key::Page(-1),
        "down" | "pagedown" if listing => Key::Page(1),
        "right" | "enter" | "return" | "space" if listing => Key::Side(false),
        // Nothing on the page moves while the keys are on the list.
        "left" if listing => Key::Side(true),
        _ => match typed {
            Some(text) if searching || !matches!(text, "h" | "j" | "k" | "l" | " ") => {
                Key::Type(text.into())
            }
            _ if listing && matches!(key, "k") => Key::Page(-1),
            _ if listing && matches!(key, "j") => Key::Page(1),
            _ if listing && matches!(key, "l") => Key::Side(false),
            _ if listing && matches!(key, "h") => Key::Side(true),
            _ => Key::Other,
        },
    }
}

/// Signal as four bars, with a lock in front when it wants a password.
fn bars(n: u8, lock: bool) -> impl IntoElement {
    let mut row = div().flex().items_end().gap(px(2.0)).h(px(12.0));
    for (i, h) in [4.0, 7.0, 10.0, 12.0].into_iter().enumerate() {
        row = row.child(
            div().w(px(3.0)).h(px(h)).rounded(px(theme::TICK_RADIUS)).bg(if (i as u8) < n {
                ink()
            } else {
                theme::unlit()
            }),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(sp(S2))
        .when(lock, |d| d.child(icon(crate::theme::icons::LOCK, ICON_SMALL, quiet())))
        .child(row)
}

impl Render for ControlView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.lines(cx);
        let stops = Self::stops(&lines).len();
        if self.stop >= stops {
            self.stop = stops.saturating_sub(1);
        }
        // A window is sized by the user and the tiles; a panel by what it
        // holds, as drawn last (or about, before it is drawn).
        if !self.window {
            let (width, about) = size(self.panel, &lines);
            let drawn = self.content.get();
            let tall = if drawn > 0.0 {
                (drawn + 2.0 * PAD).clamp(100.0, most(self.panel))
            } else {
                about
            };
            if (width, tall) != self.size {
                self.size = (width, tall);
                window.resize(Size::new(px(width), px(tall)));
            }
        }
        let body = self.body(&lines, window, cx);
        let root = div()
            .font_family(theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if std::mem::take(&mut view.keyed) {
                    cx.notify();
                }
                if view.carry.is_some() {
                    return match event.pressed_button {
                        Some(MouseButton::Left) => view.carry_to(event.position, cx),
                        _ => view.carry = None,
                    };
                }
                // Let go where no mouse-up was heard: written all the same.
                if event.pressed_button != Some(MouseButton::Left) && view.dragging.is_some() {
                    view.write_dragged(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::let_go))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go))
            .size_full()
            .text_size(tx(BODY))
            .text_color(ink());
        if self.panel != Panel::Settings {
            // The inner column keeps every part its height; the outer one
            // scrolls once the panel is at its tallest.
            let content = self.content.clone();
            let measure = canvas(
                move |bounds, window, _| {
                    let tall = f32::from(bounds.size.height);
                    if (content.get() - tall).abs() > 0.5 {
                        content.set(tall);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full();
            let rows = div()
                .id("rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(sp(S3))
                        .child(measure)
                        .children(body),
                );
            let lenses = self.lenses(cx);
            return root.relative().flex().flex_col().p(px(PAD)).child(rows).child(lenses);
        }
        let name = pages::PAGES[self.page].1;
        let title = match () {
            _ if !self.query.is_empty() => Some("Search"),
            // Its greeting is its title.
            _ if name == "Overview" => None,
            _ => Some(name),
        };
        // What went wrong last, or what runs, under the title.
        let note = self.note.clone().map(|note| {
            div().px(sp(S1)).text_size(tx(LABEL)).text_color(theme::alarm()).child(note)
        });
        let find = ui::narrow(window).then(|| self.find(cx));
        let page = div()
            .id("page")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(S6))
                    .px(sp(S6))
                    .pt(sp(S5))
                    .pb(px(S6 + S4))
                    .children(find)
                    .children(title.map(ui::page_title))
                    .children(note)
                    .children(body),
            );
        root.relative()
            .flex()
            .gap(sp(S2))
            .p(px(10.0))
            // Smoke over the glass, as in Files, so words read on any wallpaper.
            .bg(smoke())
            .child(self.sidebar(cx))
            .child(page)
            .child(self.lenses(cx))
    }
}

impl ControlView {
    /// Where its controls' live lenses go: on a panel, the island's knobs.
    fn lenses(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (requests, window) = (self.model.read(cx).requests.clone(), self.window);
        ui::lenses(move |lenses| {
            requests.send(match window {
                true => ui::lens_request(APP_ID, &lenses),
                // 6: a live lens, placed exactly where drawn.
                false => Request::Knobs(
                    lenses
                        .iter()
                        .map(|&[x, y, w, h, s, ..]| [x, y, w, h, jelly_core::ipc::live_kind(s)])
                        .collect(),
                ),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_tiles_go_in_as_many_columns_as_fit() {
        // A full screen: four small tiles beside Sound.
        assert_eq!(columns(1288.0, SMALL_TILE, S4, 4), 4);
        assert_eq!(columns(1288.0, WIDE_TILE, S4, 2), 2);
        // Half a laptop's screen: the small ones in pairs, Display and
        // Appearance one under the other.
        assert_eq!(columns(488.0, SMALL_TILE, S4, 4), 3);
        assert_eq!(columns(488.0, SMALL_TILE, S4, 2), 2);
        assert_eq!(columns(488.0, WIDE_TILE, S4, 2), 1);
        // A third of one, with the rail: one under the other, each whole.
        assert_eq!(columns(275.0, SMALL_TILE, S4, 2), 1);
        // Never none, however narrow; never more than asked.
        assert_eq!(columns(40.0, SMALL_TILE, S4, 2), 1);
        assert_eq!(columns(f32::INFINITY, 150.0, S3, 3), 3);
        assert_eq!(columns(600.0, 150.0, S3, 0), 1);
    }

    #[test]
    fn a_control_goes_under_its_title_only_where_the_title_would_be_squeezed() {
        let options = |o: &[&str]| o.iter().map(|o| o.to_string()).collect::<Vec<_>>();
        // A slider: beside on a full screen, under on half of one.
        assert!(!stacks(1288.0, 340.0));
        assert!(stacks(476.0, 340.0));
        // A short choice stays beside even there; a long one goes under
        // in a third of a screen.
        assert!(!stacks(476.0, choice_width(&options(&["60 Hz"]))));
        assert!(stacks(275.0, choice_width(&options(&["Off", "Clear voice", "Studio"]))));
        // Past three it is a pop-up button, as wide however many.
        assert_eq!(choice_width(&options(&["a"; 4])), choice_width(&options(&["a"; 9])));
        // A panel is laid out as it always was.
        assert!(!stacks(f32::INFINITY, 340.0));
    }

    #[test]
    fn in_settings_typing_searches_and_tab_goes_between_pages_and_page() {
        use Key::*;
        let key = |k: &str, side, searching| settings_key(k, Some(k), side, searching);
        assert_eq!(key("j", true, false), Page(1), "j and k go through the pages");
        assert_eq!(settings_key("up", None, true, false), Page(-1));
        assert_eq!(key("j", false, false), Other, "on a page j moves as in the panels");
        assert_eq!(key("w", false, false), Type("w".into()), "other letters search");
        assert_eq!(key("j", false, true), Type("j".into()), "and once searching, all do");
        assert_eq!(settings_key("tab", None, true, false), Side(false));
        assert_eq!(settings_key("tab", None, false, false), Side(true));
        assert_eq!(settings_key("escape", None, false, true), Clear);
        assert_eq!(settings_key("escape", None, false, false), Side(true), "never closes it");
        assert_eq!(settings_key("backspace", None, false, true), Erase);
        assert_eq!(settings_key("enter", None, true, false), Side(false));
        assert_eq!(settings_key("left", None, true, false), Side(true), "changes nothing");
        assert_eq!(key("h", true, false), Side(true));
        assert_eq!(settings_key("left", None, false, false), Other, "on a page it nudges");
    }

    #[test]
    fn a_tall_panel_stops_at_its_cap_and_the_keys_scroll_it() {
        let rows: Vec<Line> = (0..30)
            .map(|n| Line::Row {
                icon: None,
                title: n.to_string(),
                about: String::new(),
                tail: Tail::None,
                act: None,
            })
            .collect();
        assert_eq!(size(Panel::Wifi, &rows).1, PANEL_MOST);
        assert_eq!(size(Panel::Wifi, &rows[..3]).1, 3.0 * 53.0 + 2.0 * PAD);
        let shown = 596.0;
        assert_eq!(follow(0.0, (80.0, 120.0), shown), 0.0, "in sight: still");
        assert_eq!(
            follow(0.0, (800.0, 840.0), shown),
            840.0 - shown,
            "below: its bottom at the edge"
        );
        assert_eq!(follow(500.0, (80.0, 120.0), shown), 80.0, "above: its top at the edge");
    }
}

/// How long a level the user let go of waits for the system to agree.
const HOLD: Duration = Duration::from_millis(1500);

/// A slider shows what the user set, not an older level the system still
/// reports, until the system agrees or it has waited long enough.
fn still_held(level: f32, system: Option<f32>, age: Duration) -> bool {
    age < HOLD && system.is_none_or(|system| (system - level).abs() > 0.015)
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn a_let_go_slider_waits_for_the_system_to_agree() {
        let young = Duration::from_millis(200);
        assert!(still_held(0.85, Some(0.40), young), "an old level must not pull it back");
        assert!(!still_held(0.85, Some(0.852), young), "the system agrees: let it go");
        assert!(!still_held(0.85, Some(0.40), HOLD), "it never waits forever");
        assert!(still_held(0.85, None, young));
    }
}
