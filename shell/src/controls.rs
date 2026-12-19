//! Panels and settings made of switches, sliders and choices. What they hold
//! comes from `pages.rs`; this draws it and makes it work with the keys,
//! the mouse and the touchpad.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    MouseMoveEvent, ObjectFit, Pixels, ScrollEvent, ScrollHandle, SharedString, Size, Subscription,
    Window, canvas, div, img, point, prelude::*, px,
};
use jelly_core::{
    desktop::Action,
    ipc::{Panel, Request},
    outputs::WantedMode,
    spring::{Spring, Tuning},
};

use crate::{
    Model,
    device::Flash,
    displays::{self, Frame, Side},
    known::{self, Known},
    link::News,
    pages::{self, Act, Detail, Do, Line, Pick, Slide, Tail, Typing, World},
    radio::{Answer, Field, Job, Question, Scan},
    settings::{self, Doc},
    theme::{
        BODY, CAPTION, CARD_RADIUS, DISPLAY, HEADLINE, ICON, ICON_LARGE, ICON_SMALL, LABEL,
        LIST_INSET, PANE_RADIUS, PANEL_INSET, PANEL_ROW_RADIUS, ROW_RADIUS, S1, S2, S3, TITLE,
        WINDOW_INSET, chosen, color, focus_ring, icon, icons, ink, lit, nested, pane, pressed,
        quiet, rule, smoke, well,
    },
    walls,
};

const PAD: f32 = PANEL_INSET;
/// The Settings window: a window of its own, which floats, tiles and closes
/// like any other.
pub const APP_ID: &str = "jelly-settings";
pub const SETTINGS_SIZE: (f32, f32) = (880.0, 620.0);
const NAV: f32 = 196.0;
/// A wallpaper to choose, 16:9.
const TILE: (f32, f32) = (152.0, 90.0);
const NAV_STEP: f32 = 40.0;
/// The canvas the monitors are arranged on.
const ARRANGE_H: f32 = 200.0;

/// Kinds of glass knob, as the compositor reads them.
const THUMB: f32 = 0.0;
const LIFTED: f32 = 1.0;
const CLEAR: f32 = 2.0;
const PRESSED: f32 = 3.0;
/// Under the pointer: a clear drop, or a thumb, swollen a little.
const HOVERED: f32 = 4.0;
const HOVERED_THUMB: f32 = 5.0;

/// Where the knobs are. On the island the compositor makes them glass and
/// moves them on its springs; a normal window has no glass knobs, so there
/// they are drawn here, on springs of their own: across, and in width.
#[derive(Clone)]
enum Knobs {
    Glass(Rc<RefCell<Vec<[f32; 5]>>>),
    Drawn(Rc<RefCell<HashMap<(usize, usize), Moving>>>),
}

/// A drawn knob on its way, from the left of what it sits in.
struct Moving {
    left: Spring,
    width: Spring,
    when: Instant,
}

impl Moving {
    /// One step towards where it goes; `true` while it is still on its way.
    fn glide(&mut self, left: f32, width: f32, now: Instant) -> bool {
        // A long pause, as when the window was hidden, is one frame.
        let dt = now.duration_since(self.when).as_secs_f32().min(0.05);
        self.when = now;
        let tuning = Tuning::SMOOTH;
        self.left.step(left, tuning, dt) | self.width.step(width, tuning, dt)
    }
}

/// Puts a knob where `at` says, from the bounds of what it sits in. `key`
/// names it, so a drawn one can move from where it was.
fn spot(
    knobs: &Knobs,
    key: (usize, usize),
    at: impl Fn(Bounds<Pixels>) -> [f32; 5] + 'static,
) -> impl IntoElement {
    let knobs = knobs.clone();
    canvas(
        move |bounds, window, _| {
            let [x, y, w, h, kind] = at(bounds);
            let knobs = match &knobs {
                Knobs::Drawn(moving) => {
                    let left = f32::from(bounds.left());
                    let mut moving = moving.borrow_mut();
                    let now = Instant::now();
                    let knob = moving.entry(key).or_insert_with(|| Moving {
                        left: Spring::new(x - left),
                        width: Spring::new(w),
                        when: now,
                    });
                    if knob.glide(x - left, w, now) {
                        window.request_animation_frame();
                    }
                    return Some(([left + knob.left.value, y, knob.width.value, h], kind));
                }
                Knobs::Glass(knobs) => knobs,
            };
            if let Some([x, y, w, h]) = clip([x, y, w, h], seen(window)) {
                knobs.borrow_mut().push([x, y, w, h, kind]);
            }
            None
        },
        |_, drawn, window, _| {
            if let Some((rect, kind)) = drawn {
                window.paint_quad(drawn_knob(rect, kind));
            }
        },
    )
    .absolute()
    .size_full()
}

/// A knob without the compositor's glass: frosted white for thumbs, a clear
/// lighter capsule for what is chosen, as near the glass as flat paint gets.
fn drawn_knob([x, y, w, h]: [f32; 4], kind: f32) -> gpui::PaintQuad {
    // A lifted thumb grows a little, as the glass one does.
    let grow = if kind == LIFTED { 2.0 } else { 0.0 };
    let bounds = Bounds::new(
        point(px(x - grow), px(y - grow)),
        Size::new(px(w + 2.0 * grow), px(h + 2.0 * grow)),
    );
    let (fill, rim) = match kind {
        k if k == THUMB => (gpui::white().opacity(0.86), gpui::black().opacity(0.14)),
        k if k == HOVERED_THUMB || k == LIFTED => {
            (gpui::white().opacity(0.97), gpui::black().opacity(0.14))
        }
        k if k == PRESSED => (gpui::white().opacity(0.3), gpui::white().opacity(0.5)),
        k if k == HOVERED => (gpui::white().opacity(0.2), gpui::white().opacity(0.4)),
        _ => (gpui::white().opacity(0.16), gpui::white().opacity(0.3)),
    };
    gpui::fill(bounds, fill)
        .corner_radii(px((h + 2.0 * grow) / 2.0))
        .border_widths(px(1.0))
        .border_color(rim)
}

/// What of the window is not scrolled away, around what is drawn now.
pub fn seen(window: &Window) -> [f32; 4] {
    let (x, y, w, h) = edges(window.content_mask().bounds);
    [x, y, w, h]
}

/// A knob only where it can be seen: gone once its middle is scrolled out
/// of sight, and cut to the edge before that.
pub fn clip([x, y, w, h]: [f32; 4], [sx, sy, sw, sh]: [f32; 4]) -> Option<[f32; 4]> {
    let (mx, my) = (x + w / 2.0, y + h / 2.0);
    if mx < sx || mx > sx + sw || my < sy || my > sy + sh {
        return None;
    }
    let (left, top) = (x.max(sx), y.max(sy));
    let (right, bottom) = ((x + w).min(sx + sw), (y + h).min(sy + sh));
    Some([left, top, right - left, bottom - top])
}

fn edges(b: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    (f32::from(b.left()), f32::from(b.top()), f32::from(b.size.width), f32::from(b.size.height))
}

pub fn height(line: &Line) -> f32 {
    match line {
        Line::Head { .. } => 38.0,
        Line::Row { about, .. } if !about.is_empty() => 50.0,
        Line::Row { .. } => 40.0,
        Line::Label(_) => 26.0,
        Line::Slider { .. } => 38.0,
        Line::Choice { .. } => 44.0,
        Line::Swatches { .. } => 40.0,
        Line::Big { .. } => 64.0,
        Line::Note(_) => 38.0,
        Line::Sep => 17.0,
        Line::Buttons(_) => 76.0,
        Line::Ask { .. } => 84.0,
        Line::Field(..) => 46.0,
        // Wraps to the width; only Settings has it, which is not sized by it.
        Line::Pictures { .. } => 120.0,
        Line::Arrange { .. } => ARRANGE_H + 8.0,
    }
}

/// The width of a status panel, and its height for what it holds.
pub fn size(panel: Panel, lines: &[Line]) -> (f32, f32) {
    let width = if panel == Panel::Notices { 380.0 } else { 350.0 };
    let tall: f32 = lines.iter().map(height).sum();
    (width, (tall + 2.0 * PAD).clamp(100.0, 620.0))
}

/// Where a line sits in the rows, from the top: its top and its bottom.
fn span(lines: &[Line], at: usize) -> (f32, f32) {
    let top: f32 = lines[..at].iter().map(height).sum();
    (top, top + height(&lines[at]))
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

pub struct ControlView {
    model: Entity<Model>,
    panel: Panel,
    /// The page of the settings.
    page: usize,
    /// It is the Settings window, not a panel of the island.
    window: bool,
    /// In Settings, the keys are on the list of pages, not on a page.
    side: bool,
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
    /// Where each slider is on screen, by line.
    sliders: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    dragging: Option<usize>,
    /// The keys were used last: only then the chosen control shows a ring.
    keyed: bool,
    /// The button under a press: its glass swells.
    pressing: Option<(usize, usize)>,
    /// The knob under the pointer: its line and its part.
    hovering: Option<(usize, usize)>,
    /// A slider's level as moved, before the system says it again.
    /// Levels the user set, kept over what the system says until it agrees.
    held: HashMap<usize, (f32, Instant)>,
    requests: crate::link::Requests,
    knobs: Knobs,
    /// What the compositor was told last.
    sent: Rc<RefCell<Vec<[f32; 5]>>>,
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
            cx.notify();
        });
        let requests = model.read(cx).requests.clone();
        let own = panel == Panel::Settings;
        let mut view = ControlView {
            model,
            panel,
            page: page % pages::PAGES.len(),
            window: own,
            side: true,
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
            sliders: Rc::default(),
            dragging: None,
            keyed: false,
            pressing: None,
            hovering: None,
            held: HashMap::new(),
            requests,
            knobs: if own { Knobs::Drawn(Rc::default()) } else { Knobs::Glass(Rc::default()) },
            sent: Rc::default(),
            about: Vec::new(),
            size: (0.0, 0.0),
            focus,
            scroll: ScrollHandle::new(),
            canvas: Rc::default(),
            carry: None,
            _seen: seen,
        };
        view.load();
        if own {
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
                view.walls = found.clone();
                cx.notify();
                // The one in use too, wherever it is.
                let now = match &view.doc {
                    Some(Ok(doc)) => doc.wallpaper().map(PathBuf::from),
                    _ => None,
                };
                let made = &view.model.read(cx).thumbs;
                let mut new: Vec<PathBuf> = found.into_iter().chain(now).collect();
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
                    let made = made.into_iter().filter_map(|(p, t)| Some((p, t?)));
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

    /// "Choose a picture…": Files, as a chooser of pictures, starting in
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
        if !walls::is_picture(&path) {
            self.note = Some(format!("not a picture Jelly can show: {}", path.display()));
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
        let settings = self.panel == Panel::Settings;
        let bluetooth = self.panel == Panel::Bluetooth || settings && self.page == 2;
        if bluetooth != self.scan.is_some() {
            self.scan = if bluetooth { self.model.read(cx).scan() } else { None };
        }
        if self.panel == Panel::Wifi || settings && self.page == 1 {
            self.model.read(cx).look();
        }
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
            self.about = pages::about();
        }
    }

    fn lines(&self, cx: &Context<Self>) -> Vec<Line> {
        let model = self.model.read(cx);
        let radio_page = match self.panel {
            Panel::Wifi | Panel::Bluetooth => true,
            Panel::Settings => matches!(self.page, 1 | 2),
            _ => false,
        };
        let mut lines = match self.panel {
            _ if radio_page && self.detail.is_some() => {
                pages::details(&model.radios, self.detail.as_ref().unwrap())
            }
            Panel::Wifi => pages::wifi(&model.radios),
            Panel::Bluetooth => pages::bluetooth(&model.radios),
            Panel::Sound => pages::sound(&model.system),
            Panel::Power => pages::power(&model.system, model.battery),
            Panel::Notices => pages::notices(&model.shelf.past, model.quiet),
            Panel::Settings => {
                let world = World {
                    radios: &model.radios,
                    system: &model.system,
                    battery: model.battery,
                    about: &self.about,
                    update: &model.update,
                    walls: &self.walls,
                    layouts: &self.layouts,
                    apps: &model.apps,
                    known: &self.known,
                    quiet: model.quiet,
                    clock12: self.clock12,
                    displays: &model.displays,
                };
                match &self.doc {
                    Some(Ok(doc)) if !self.query.is_empty() => {
                        let all = (0..pages::PAGES.len())
                            .map(|page| (pages::PAGES[page].1, pages::settings(page, doc, &world)));
                        pages::search(all, &self.query)
                    }
                    Some(Ok(doc)) => pages::settings(self.page, doc, &world),
                    Some(Err(error)) => {
                        vec![Line::Note(format!("the config has a mistake: {error}"))]
                    }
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
                (self.detail, self.stop) = (None, 0);
                cx.notify();
            }
            Act::Unnamed => self.model.update(cx, |model, cx| {
                model.show_unnamed();
                cx.notify();
            }),
            Act::Change(command) => self.model.update(cx, |model, _| model.change(command)),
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
            Act::Wallpaper => self.choose_wallpaper(cx),
            Act::Type(kind) => {
                let now = match (&self.doc, kind) {
                    (Some(Ok(doc)), Typing::Command(key)) => doc.command(key).to_string(),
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

    // ponytail: one command per percent moved. wpctl takes a few ms; batch
    // them if a slow tool ever shows up here.
    fn slide(&mut self, at: usize, to: &Slide, level: f32, cx: &mut Context<Self>) {
        let level = level.clamp(0.0, 1.0);
        let before = self.held.insert(at, (level, Instant::now())).map(|(b, _)| b);
        if before.is_some_and(|b| (b * 100.0).round() == (level * 100.0).round()) {
            return;
        }
        let percent = (level * 100.0).round() as u32;
        let command = match to {
            Slide::Volume => format!("wpctl set-volume @DEFAULT_AUDIO_SINK@ {percent}%"),
            Slide::Mic => format!("wpctl set-volume @DEFAULT_AUDIO_SOURCE@ {percent}%"),
            Slide::Stream(id) => format!("pactl set-sink-input-volume {id} {percent}%"),
            Slide::Device(id) => format!("wpctl set-volume {id} {percent}%"),
            // Never quite dark: a black screen looks broken.
            Slide::Brightness => format!("brightnessctl -q set {}%", percent.max(2)),
            // Each write makes Jelly read the whole config again: these are
            // written once let go.
            Slide::Night(_) | Slide::Setting("Warmth") if self.dragging.is_some() => {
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
        self.model.update(cx, |model, _| model.change(command));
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
        match line {
            Line::Head { switch: Some((_, act)), .. } | Line::Row { act: Some(act), .. } => {
                self.act(act, window, cx)
            }
            Line::Buttons(buttons) => {
                if let Some((_, _, act)) = buttons.get(part).cloned() {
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
            Line::Pictures { pictures, chosen } => {
                let next = chosen.map_or(0, |c| c + 1) % pictures.len().max(1);
                self.wall(pictures.get(next).cloned().flatten(), cx);
            }
            Line::Slider { to: Slide::Volume, .. } => {
                let command = "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle".to_string();
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Slider { to: Slide::Device(id), .. } => {
                let command = format!("wpctl set-mute {id} toggle");
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Slider { to: Slide::Mic, .. } => {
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
            Line::Pictures { pictures, chosen } => {
                let next = (chosen.unwrap_or(0) as i32 + by).clamp(0, pictures.len() as i32 - 1);
                self.wall(pictures.get(next as usize).cloned().flatten(), cx);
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
        // What waits to be let go is written now.
        if let Some(at) = self.dragging.take() {
            match self.lines(cx).get(at) {
                Some(Line::Slider { level, to: Slide::Night(from), .. }) => {
                    let (from, minutes) = (*from, night_minutes(*level));
                    self.save(|doc| doc.set_night_time(from, minutes), cx);
                }
                Some(Line::Slider { level, to: Slide::Setting("Warmth"), .. }) => {
                    let level = *level;
                    self.save(|doc| doc.set_level("Warmth", level), cx);
                }
                _ => {}
            }
        }
        (self.dragging, self.pressing) = (None, None);
        self.release_later(cx);
        cx.notify();
    }

    /// If the system never reports back, what the user set is let go anyway.
    fn release_later(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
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
        if matches!(pages::PAGES[self.page].1, "Default apps" | "Date & time") {
            self.ask(cx);
        }
    }

    /// Shows a page, and nothing found. Asks nothing of the model, which
    /// may be busy: it calls this when Settings is asked for a page.
    pub fn turn_to(&mut self, page: usize, cx: &mut Context<Self>) {
        self.page = page % pages::PAGES.len();
        (self.stop, self.detail) = (0, None);
        self.query.clear();
        self.held.clear();
        self.still();
        self.radios_later(cx);
        cx.notify();
    }

    /// Other lines are shown: their knobs start where they are, not from
    /// where the last ones were.
    fn still(&self) {
        if let Knobs::Drawn(moving) = &self.knobs {
            moving.borrow_mut().clear();
        }
    }

    /// Words typed into the search of Settings; empty shows the page again.
    fn search_for(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        (self.stop, self.detail, self.side) = (0, None, self.query.is_empty() && self.side);
        self.held.clear();
        self.still();
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    /// The pointer came over a knob, or left it: the glass swells to meet it.
    fn hover(&mut self, knob: (usize, usize), on: bool, cx: &mut Context<Self>) {
        let was = self.hovering;
        if on {
            self.hovering = Some(knob);
        } else if self.hovering == Some(knob) {
            self.hovering = None;
        }
        if was != self.hovering {
            cx.notify();
        }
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
            match settings_key(key, typed, self.side, !self.query.is_empty()) {
                Key::Type(text) => return self.search_for(self.query.clone() + &text, cx),
                Key::Erase => {
                    let mut query = self.query.clone();
                    query.pop();
                    return self.search_for(query, cx);
                }
                Key::Clear => return self.search_for(String::new(), cx),
                Key::Side(side) => {
                    self.side = side;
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

    /// Scrolls the rows so the line the keys are on can be seen.
    fn show_stop(&self, cx: &Context<Self>) {
        let lines = self.lines(cx);
        let Some(&(at, _)) = Self::stops(&lines).get(self.stop) else { return };
        if self.window {
            // The page's name and words come first.
            return self.scroll.scroll_to_item(at + 2);
        }
        let shown = self.size.1 - 2.0 * PAD;
        let to = follow(-f32::from(self.scroll.offset().y), span(&lines, at), shown);
        self.scroll.set_offset(point(px(0.0), px(-to)));
    }

    fn slide_to(&mut self, at: usize, x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.sliders.borrow().get(&at).copied() else { return };
        let level = f32::from(x - bounds.left()) / f32::from(bounds.size.width);
        if let Some(Line::Slider { to, .. }) = self.lines(cx).get(at) {
            self.slide(at, &to.clone(), level, cx);
        }
    }

    fn draw(
        &self,
        at: usize,
        line: &Line,
        focus: Option<usize>,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ring = |el: gpui::Div, on: bool| focus_ring(el, on, accent);
        // Rows sit 4 px inside a window's card, 12 px inside a panel's glass.
        let row_radius = if self.window { ROW_RADIUS } else { PANEL_ROW_RADIUS };
        match line {
            Line::Head { title, value, switch } => {
                let mut right = div().flex().items_center().gap(px(S3));
                if let Some(value) = value {
                    right = right.child(
                        div()
                            .text_size(px(LABEL))
                            .text_color(quiet())
                            .child(SharedString::from(value.clone())),
                    );
                }
                if let Some((on, _)) = switch {
                    right = right.child(
                        toggle(
                            ("head", at),
                            *on,
                            focus.is_some(),
                            self.hovering == Some((at, 100)),
                            accent,
                            &self.knobs,
                            (at, 100),
                        )
                        .on_hover(
                            cx.listener(move |view, on: &bool, _, cx| {
                                view.hover((at, 100), *on, cx)
                            }),
                        )
                        .on_click(
                            cx.listener(move |view, _, window, cx| view.press(at, 0, window, cx)),
                        ),
                    );
                }
                div()
                    .h(px(height(line)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(S3))
                    .text_size(px(HEADLINE))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(SharedString::from(title.clone()))
                    .child(right)
                    .into_any_element()
            }
            Line::Row { icon: picture, title, about, tail, act } => {
                let tail = self.tail(at, tail, accent, cx);
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(SharedString::from(title.clone())))
                    .when(!about.is_empty(), |w| {
                        w.child(
                            div()
                                .truncate()
                                .text_size(px(CAPTION))
                                .text_color(quiet())
                                .child(SharedString::from(about.clone())),
                        )
                    });
                let clickable = act.is_some();
                let row =
                    div()
                        .id(("row", at))
                        .h(px(height(line) - 2.0))
                        .my(px(1.0))
                        .flex()
                        .items_center()
                        .gap(px(S3))
                        .px(px(S3))
                        .rounded(px(row_radius))
                        .when_some(*picture, |row, picture| row.child(icon(picture, ICON, quiet())))
                        .child(words)
                        .child(tail)
                        .when(focus.is_some(), |row| row.bg(chosen(accent)))
                        .when(clickable, |row| {
                            row.hover(|row| row.bg(lit()))
                                .active(|row| row.bg(pressed()))
                                .cursor_pointer()
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.press(at, 0, window, cx)
                                }))
                        });
                row.into_any_element()
            }
            Line::Label(text) => div()
                .h(px(height(line)))
                .flex()
                .items_end()
                .pb(px(S1))
                .px(px(S3))
                .text_size(px(CAPTION))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(quiet())
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Line::Slider { icon: picture, level, .. } => {
                let sliders = self.sliders.clone();
                let level = level.clamp(0.0, 1.0);
                let kind = match () {
                    _ if self.dragging == Some(at) => LIFTED,
                    _ if self.hovering == Some((at, 0)) => HOVERED_THUMB,
                    _ => THUMB,
                };
                // A thin track, the accent filling it, and a glass thumb.
                let track = div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(11.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(gpui::white().opacity(0.16))
                    .child(div().h_full().w(gpui::relative(level)).rounded_full().bg(accent));
                let bar = div()
                    .id(("slider", at))
                    .relative()
                    .h(px(28.0))
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                sliders.borrow_mut().insert(at, bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(track)
                    .child(spot(&self.knobs, (at, 0), move |b| {
                        let (x, y, w, h) = edges(b);
                        let (tw, th) = (38.0, 24.0);
                        let middle = (x + level * w).clamp(x + tw / 2.0, x + w - tw / 2.0);
                        [middle - tw / 2.0, y + (h - th) / 2.0, tw, th, kind]
                    }))
                    .cursor_pointer()
                    .on_hover(
                        cx.listener(move |view, on: &bool, _, cx| view.hover((at, 0), *on, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                            view.dragging = Some(at);
                            if let Some(stop) =
                                Self::stops(&view.lines(cx)).iter().position(|s| *s == (at, 0))
                            {
                                view.stop = stop;
                            }
                            view.slide_to(at, event.position.x, cx);
                        }),
                    )
                    .on_scroll(cx.listener(move |view, event: &ScrollEvent, window, cx| {
                        let delta = event.delta.pixel_delta(window.line_height());
                        let by = f32::from(delta.y - delta.x) / 400.0;
                        if let Some(Line::Slider { level, to, .. }) = view.lines(cx).get(at) {
                            view.slide(at, &to.clone(), level + by, cx);
                        }
                    }));
                ring(
                    div()
                        .h(px(height(line)))
                        .flex()
                        .items_center()
                        .gap(px(S3))
                        .px(px(S3 - 2.0))
                        .rounded(px(row_radius)),
                    focus.is_some(),
                )
                .child(icon(picture, ICON, quiet()))
                .child(div().flex_1().child(bar))
                .into_any_element()
            }
            Line::Choice { options, chosen, .. } => {
                let (n, now) = (options.len().max(1) as f32, *chosen as f32);
                // The chosen part is a raised piece of clear glass.
                let mark = spot(&self.knobs, (at, 200), move |b| {
                    let (x, y, w, h) = edges(b);
                    let part = w / n;
                    [x + now * part + 3.0, y + 3.0, part - 6.0, h - 6.0, CLEAR]
                });
                let mut seg =
                    div().relative().h(px(36.0)).flex().rounded_full().bg(well()).child(mark);
                for (i, option) in options.iter().enumerate() {
                    let to = match &line {
                        Line::Choice { to, .. } => to.clone(),
                        _ => unreachable!(),
                    };
                    let now = *chosen;
                    seg = seg.child(
                        div()
                            .id(("seg", at * 16 + i))
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(LABEL))
                            .text_color(if i == *chosen { ink() } else { quiet() })
                            .cursor_pointer()
                            // Exactly where the chosen one's glass lies.
                            .m(px(3.0))
                            .rounded_full()
                            .when(i != *chosen, |b| {
                                b.hover(|b| b.bg(lit()).text_color(ink()))
                                    .active(|b| b.bg(pressed()))
                            })
                            .child(SharedString::from(option.clone()))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if let Some(stop) =
                                    Self::stops(&view.lines(cx)).iter().position(|s| *s == (at, 0))
                                {
                                    view.stop = stop;
                                }
                                if i != now {
                                    view.pick(at, &to, i, cx);
                                }
                            })),
                    );
                }
                ring(
                    // Round all the way, as the capsule in it.
                    div().h(px(height(line))).flex().items_center().p(px(2.0)).rounded_full(),
                    focus.is_some(),
                )
                .child(div().flex_1().child(seg))
                .into_any_element()
            }
            Line::Swatches { colors, chosen } => {
                let mut row = div().flex().gap(px(S3)).items_center();
                for (i, rgb) in colors.iter().enumerate() {
                    let here = Some(i) == *chosen;
                    row = row.child(
                        div()
                            .id(("swatch", i))
                            .size(px(26.0))
                            .rounded_full()
                            .bg(color(*rgb))
                            .border_2()
                            .border_color(if here { ink() } else { gpui::transparent_black() })
                            .cursor_pointer()
                            .hover(|s| s.border_color(ink().opacity(0.5)))
                            .active(|s| s.border_color(ink()).opacity(0.75))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save(|doc| doc.set_choice("Accent", i), cx)
                            })),
                    );
                }
                ring(
                    div()
                        .h(px(height(line)))
                        .flex()
                        .items_center()
                        .px(px(S3 - 2.0))
                        .rounded(px(row_radius)),
                    focus.is_some(),
                )
                .child(row)
                .into_any_element()
            }
            Line::Big { text, about } => div()
                .h(px(height(line)))
                .flex()
                .items_end()
                .gap(px(S3))
                .px(px(S3))
                .pb(px(S3))
                .child(
                    div()
                        .text_size(px(DISPLAY))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(SharedString::from(text.clone())),
                )
                .child(
                    div().pb(px(S2)).text_color(quiet()).child(SharedString::from(about.clone())),
                )
                .into_any_element(),
            Line::Note(text) => div()
                .h(px(height(line)))
                .flex()
                .items_center()
                .px(px(S3))
                .text_color(quiet())
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Line::Sep => div()
                .h(px(height(line)))
                .flex()
                .items_center()
                .px(px(S3))
                .child(div().h(px(1.0)).flex_1().bg(rule()))
                .into_any_element(),
            Line::Buttons(buttons) => {
                let mut row =
                    div().h(px(height(line))).flex().items_center().justify_between().px(px(S1));
                for (part, (picture, words, _)) in buttons.iter().enumerate() {
                    let here = focus == Some(part);
                    let kind = match () {
                        _ if self.pressing == Some((at, part)) => PRESSED,
                        _ if self.hovering == Some((at, part)) => HOVERED,
                        _ => CLEAR,
                    };
                    row = row.child(
                        div()
                            .id(("button", at * 8 + part))
                            .on_hover(cx.listener(move |view, on: &bool, _, cx| {
                                view.hover((at, part), *on, cx)
                            }))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(S1))
                            .cursor_pointer()
                            .child(
                                // A drop of clear glass, which swells under a press.
                                div()
                                    .relative()
                                    .size(px(44.0))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(here, |b| b.bg(chosen(accent)))
                                    .child(spot(&self.knobs, (at, part), move |b| {
                                        let (x, y, w, h) = edges(b);
                                        [x, y, w, h, kind]
                                    }))
                                    .child(icon(picture, ICON_LARGE, ink())),
                            )
                            .child(
                                div()
                                    .text_size(px(CAPTION))
                                    .text_color(if here { ink() } else { quiet() })
                                    .child(*words),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, _, _, cx| {
                                    view.pressing = Some((at, part));
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.press(at, part, window, cx)
                            })),
                    );
                }
                row.into_any_element()
            }
            Line::Pictures { pictures, chosen } => {
                let mut grid = div().flex().flex_wrap().gap(px(S3)).p(px(S2));
                for (i, picture) in pictures.iter().enumerate() {
                    let here = Some(i) == *chosen;
                    let thumbs = &self.model.read(cx).thumbs;
                    let thumb = picture.as_ref().and_then(|p| thumbs.get(p)).cloned();
                    let name: SharedString = match picture {
                        None => "Jelly's own".into(),
                        Some(path) => path
                            .file_stem()
                            .map_or(String::new(), |n| n.to_string_lossy().into_owned())
                            .into(),
                    };
                    // Inside the chosen ring and its gap.
                    let tile = div()
                        .size_full()
                        .rounded(px(nested(CARD_RADIUS, 4.0)))
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(match picture {
                            // Ours is drawn by Jelly: its colours, roughly.
                            None => accent.opacity(0.35),
                            Some(_) => gpui::white().opacity(0.08),
                        })
                        .when_some(thumb, |tile, thumb| {
                            tile.child(img(thumb).size_full().object_fit(ObjectFit::Cover))
                        });
                    let picture = picture.clone();
                    grid = grid.child(
                        div()
                            .id(("wall", i))
                            .w(px(TILE.0))
                            .flex()
                            .flex_col()
                            .gap(px(S1))
                            .cursor_pointer()
                            .child(
                                div()
                                    .h(px(TILE.1))
                                    .p(px(2.0))
                                    .rounded(px(CARD_RADIUS))
                                    .border_2()
                                    .border_color(match here {
                                        true => accent,
                                        false => gpui::transparent_black(),
                                    })
                                    .hover(|b| b.border_color(ink().opacity(0.5)))
                                    .child(tile),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .px(px(S1))
                                    .text_size(px(CAPTION))
                                    .text_color(if here { ink() } else { quiet() })
                                    .child(name),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if let Some(stop) =
                                    Self::stops(&view.lines(cx)).iter().position(|s| *s == (at, 0))
                                {
                                    view.stop = stop;
                                }
                                view.side = false;
                                view.wall(picture.clone(), cx)
                            })),
                    );
                }
                ring(div().rounded(px(row_radius)), focus.is_some()).child(grid).into_any_element()
            }
            Line::Arrange { tiles, chosen } => {
                let carry = self.carry;
                let tiles = match carry {
                    Some(c) => self.model.read(cx).displays.tiles(Some((c.tile, c.to))),
                    None => tiles.clone(),
                };
                let width = self.canvas.borrow().map_or(560.0, |b| f32::from(b.size.width));
                let frame =
                    carry.map_or_else(|| displays::frame(&tiles, width, ARRANGE_H), |c| c.frame);
                let bounds = self.canvas.clone();
                let mut area = div()
                    .relative()
                    .h(px(ARRANGE_H))
                    .rounded(px(CARD_RADIUS))
                    .bg(gpui::white().opacity(0.04))
                    .child(
                        canvas(move |b, _, _| *bounds.borrow_mut() = Some(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    );
                for (i, tile) in tiles.iter().enumerate() {
                    let [x, y, w, h] = tile.rect.map(|n| n as f32 * frame.scale);
                    let here = i == *chosen;
                    let marks: Vec<&str> =
                        [(tile.builtin, "built-in"), (tile.primary, "bar"), (!tile.on, "off")]
                            .into_iter()
                            .filter_map(|(on, word)| on.then_some(word))
                            .collect();
                    area = area.child(
                        div()
                            .id(("tile", i))
                            .absolute()
                            .left(px(frame.x + x + 2.0))
                            .top(px(frame.y + y + 2.0))
                            .w(px((w - 4.0).max(8.0)))
                            .h(px((h - 4.0).max(8.0)))
                            .rounded(px(nested(CARD_RADIUS, 4.0)))
                            // Frosted glass, the chosen one in the accent.
                            .bg(if here {
                                accent.opacity(0.32)
                            } else {
                                gpui::white().opacity(0.14)
                            })
                            .border_1()
                            .border_color(if here { accent } else { gpui::white().opacity(0.3) })
                            .when(!tile.on, |t| t.opacity(0.45))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(LABEL))
                                    .child(SharedString::from(tile.label.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(CAPTION))
                                    .text_color(quiet())
                                    .child(SharedString::from(marks.join(" · "))),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                                    view.grab(at, i, event.position, cx)
                                }),
                            ),
                    );
                }
                // Around the canvas: its corners, its gap and the ring.
                ring(div().rounded(px(CARD_RADIUS + 4.0)).p(px(2.0)), focus.is_some())
                    .child(area)
                    .into_any_element()
            }
            Line::Field(kind, typed) => {
                let empty = typed.is_empty();
                let (hint, keys) = match kind {
                    Typing::Layout => ("German, fr, Japanese…", "Enter adds the first · Esc"),
                    Typing::Command(_) => ("a command", "Enter keeps it · Esc"),
                    Typing::Zone => ("a city or region", "Enter takes the first · Esc"),
                };
                let words: SharedString = match empty {
                    true => hint.into(),
                    false => format!("{typed}▏").into(),
                };
                div()
                    .h(px(height(line) - 4.0))
                    .my(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .px(px(S3))
                    .rounded(px(row_radius))
                    .bg(well())
                    .border_1()
                    .border_color(accent)
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(if empty { quiet() } else { ink() })
                            .child(words),
                    )
                    .child(div().text_size(px(CAPTION)).text_color(quiet()).child(keys))
                    .into_any_element()
            }
            Line::Ask { prompt, field } => self.question(at, line, prompt, *field, accent, cx),
        }
    }

    fn tail(&self, at: usize, tail: &Tail, accent: Hsla, cx: &mut Context<Self>) -> AnyElement {
        match tail {
            Tail::None => div().into_any_element(),
            Tail::Check => icon(crate::theme::icons::CHECK, ICON_SMALL, accent).into_any_element(),
            Tail::Text(text) => div()
                .text_size(px(LABEL))
                .text_color(quiet())
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Tail::Bars(n, lock) => bars(*n, *lock).into_any_element(),
            Tail::Switch(on) => toggle(
                ("row-switch", at),
                *on,
                false,
                self.hovering == Some((at, 101)),
                accent,
                &self.knobs,
                (at, 101),
            )
            .on_hover(cx.listener(move |view, on: &bool, _, cx| view.hover((at, 101), *on, cx)))
            .into_any_element(),
            Tail::More(inner, more) => {
                let more = more.clone();
                let button = div()
                    .id(("more", at))
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_color(quiet())
                    .cursor_pointer()
                    .hover(|b| b.bg(lit()).text_color(ink()))
                    .active(|b| b.bg(pressed()))
                    .child("›")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        // Not the row's own click as well.
                        cx.stop_propagation();
                        view.act(more.clone(), window, cx);
                    }));
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .child(self.tail(at, inner, accent, cx))
                    .child(button)
                    .into_any_element()
            }
        }
    }

    /// A small glass-less button inside a question.
    fn pill(
        &self,
        id: usize,
        words: &'static str,
        strong: bool,
        accent: Hsla,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(("ask", id))
            .px(px(S3))
            .h(px(28.0))
            .flex()
            .items_center()
            .rounded_full()
            .text_size(px(LABEL))
            .bg(if strong { accent.opacity(0.55) } else { well() })
            .cursor_pointer()
            .hover(|b| b.bg(lit()))
            .active(|b| b.bg(pressed()))
            .child(words)
            .on_click(cx.listener(move |view, _, _, cx| {
                then(view, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The radios' question: what it asks, the field, and its buttons.
    fn question(
        &self,
        at: usize,
        line: &Line,
        prompt: &str,
        field: Field,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut buttons = div().flex().items_center().gap(px(S2));
        let mut entry = None;
        match field {
            Field::Text { secret } => {
                let shown: SharedString = match () {
                    _ if self.typed.is_empty() => "type here".into(),
                    _ if secret && !self.reveal => "•".repeat(self.typed.chars().count()).into(),
                    _ => self.typed.clone().into(),
                };
                entry = Some(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .px(px(S3))
                        .rounded_full()
                        .bg(well())
                        .border_1()
                        .border_color(accent)
                        .truncate()
                        .text_color(if self.typed.is_empty() { quiet() } else { ink() })
                        .child(shown),
                );
                if secret {
                    let words = if self.reveal { "Hide" } else { "Show" };
                    buttons =
                        buttons.child(self.pill(at * 4, words, false, accent, cx, |view, _| {
                            view.reveal = !view.reveal;
                        }));
                }
                buttons =
                    buttons.child(self.pill(at * 4 + 1, "OK", true, accent, cx, |view, cx| {
                        let typed = std::mem::take(&mut view.typed);
                        view.reply(Answer::Text(typed), cx);
                    }));
            }
            Field::YesNo => {
                buttons =
                    buttons.child(self.pill(at * 4 + 1, "Yes", true, accent, cx, |view, cx| {
                        view.reply(Answer::Yes, cx)
                    }));
            }
            Field::Shown => {}
        }
        let cancel = if field == Field::YesNo { "No" } else { "Cancel" };
        buttons =
            buttons.child(self.pill(at * 4 + 2, cancel, false, accent, cx, |view, cx| {
                view.reply(Answer::No, cx)
            }));
        let row = div().flex().items_center().gap(px(S2)).children(entry).child(buttons);
        div()
            .h(px(height(line) - 4.0))
            .my(px(2.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(S2))
            .px(px(S3))
            .rounded(px(if self.window { ROW_RADIUS } else { PANEL_ROW_RADIUS }))
            .bg(pane())
            .child(
                div()
                    .truncate()
                    .text_size(px(LABEL))
                    .text_color(ink())
                    .child(SharedString::from(prompt.to_string())),
            )
            .child(row)
            .into_any_element()
    }

    fn body(&self, lines: &[Line], accent: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let stops = Self::stops(lines);
        // On the list of pages, no control on the page is the keys'.
        let focused =
            stops.get(self.stop).copied().filter(|_| self.keyed && !(self.window && self.side));
        lines
            .iter()
            .enumerate()
            .map(|(at, line)| {
                let focus = focused.filter(|(line, _)| *line == at).map(|(_, part)| part);
                self.draw(at, line, focus, accent, cx)
            })
            .collect()
    }

    fn nav(&self, accent: Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        let (page, searching) = (self.page, !self.query.is_empty());
        let words: SharedString = match searching {
            true => self.query.clone().into(),
            false => "Search".into(),
        };
        // Not a field to click into: typing anywhere goes here.
        let find = div()
            .h(px(NAV_STEP - 2.0))
            .mb(px(S2))
            .flex()
            .items_center()
            .gap(px(S3))
            .px(px(S3))
            .rounded(px(ROW_RADIUS))
            .bg(well())
            .border_1()
            .border_color(if searching { accent.opacity(0.9) } else { gpui::transparent_black() })
            .child(icon(icons::FIND, ICON, quiet()))
            .child(
                div().truncate().text_color(if searching { ink() } else { quiet() }).child(words),
            );
        let mut nav = div()
            .relative()
            .w(px(NAV))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(LIST_INSET))
            .gap(px(2.0))
            .rounded(px(PANE_RADIUS))
            .bg(pane())
            .child(find);
        for (i, (picture, name, _)) in pages::PAGES.iter().enumerate() {
            let here = i == page && !searching;
            let ringed = here && self.side && self.keyed;
            let row = focus_ring(div(), ringed, accent)
                .id(("page", i))
                .relative()
                .h(px(NAV_STEP - 2.0))
                .flex()
                .items_center()
                .gap(px(S3))
                .px(px(S3 - 2.0))
                .rounded(px(ROW_RADIUS))
                .cursor_pointer()
                .when(here, |row| row.bg(chosen(accent)))
                .when(!here, |row| {
                    row.hover(|b| b.bg(lit()).text_color(ink())).active(|b| b.bg(pressed()))
                })
                .child(icon(picture, ICON, if here { ink() } else { quiet() }))
                .child(SharedString::from(*name))
                .text_color(if here { ink() } else { quiet() })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.side = true;
                    view.page_to(i, cx)
                }));
            nav = nav.child(row);
        }
        nav
    }
}

impl Drop for ControlView {
    fn drop(&mut self) {
        // Its knobs go with it.
        if matches!(self.knobs, Knobs::Glass(_)) {
            self.requests.send(Request::Knobs(Vec::new()));
        }
    }
}

/// A switch: a pill with an oval glass knob, which the compositor slides
/// across on a spring.
fn toggle(
    id: impl Into<gpui::ElementId>,
    on: bool,
    focused: bool,
    hovered: bool,
    accent: Hsla,
    knobs: &Knobs,
    key: (usize, usize),
) -> gpui::Stateful<gpui::Div> {
    let kind = if hovered { HOVERED_THUMB } else { THUMB };
    div()
        .id(id.into())
        .relative()
        .flex_none()
        .w(px(48.0))
        .h(px(28.0))
        .rounded_full()
        // See-through, so the glass knob has something to bend and shows
        // its rim even on a light accent.
        .bg(if on { accent.opacity(0.5) } else { well() })
        .border_1()
        .border_color(if focused { accent } else { gpui::white().opacity(0.14) })
        .cursor_pointer()
        .hover(|b| b.border_color(gpui::white().opacity(0.4)))
        .active(|b| b.border_color(ink()))
        .child(spot(knobs, key, move |b| {
            let (x, y, w, h) = edges(b);
            let (kw, kh) = (28.0, 22.0);
            let left = if on { x + w - kw - 3.0 } else { x + 3.0 };
            [left, y + (h - kh) / 2.0, kw, kh, kind]
        }))
}

/// The config as it is on disk. Only a file that is not there counts as
/// empty: one that cannot be read would be written over by the first change.
fn read(path: Option<&std::path::Path>) -> Result<Doc, String> {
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
            div()
                .w(px(3.0))
                .h(px(h))
                .rounded(px(1.0))
                .bg(gpui::white().opacity(if (i as u8) < n { 1.0 } else { 0.3 })),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(px(S2))
        .when(lock, |d| d.child(icon(crate::theme::icons::LOCK, ICON_SMALL, quiet())))
        .child(row)
}

impl Render for ControlView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = color(self.model.read(cx).state.accent);
        let lines = self.lines(cx);
        let stops = Self::stops(&lines).len();
        if self.stop >= stops {
            self.stop = stops.saturating_sub(1);
        }
        // A window is sized by the user and the tiles; a panel by what it holds.
        let size = size(self.panel, &lines);
        if size != self.size && !self.window {
            self.size = size;
            window.resize(Size::new(px(size.0), px(size.1)));
        }
        if let Knobs::Glass(knobs) = &self.knobs {
            knobs.borrow_mut().clear();
        }
        let body = self.body(&lines, accent, cx);
        // Painted last: tells the compositor where the knobs are now.
        let (knobs, sent, requests) =
            (self.knobs.clone(), self.sent.clone(), self.requests.clone());
        let flush = canvas(
            move |_, _, _| {
                let Knobs::Glass(knobs) = &knobs else { return };
                let now = knobs.borrow().clone();
                if *sent.borrow() != now {
                    requests.send(Request::Knobs(now.clone()));
                    *sent.borrow_mut() = now;
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        let root = div()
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
                match (view.dragging, event.pressed_button) {
                    (Some(at), Some(MouseButton::Left)) => view.slide_to(at, event.position.x, cx),
                    (Some(_), _) => view.dragging = None,
                    _ => {}
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::let_go))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go))
            .size_full()
            .text_size(px(BODY))
            .text_color(ink());
        if self.panel != Panel::Settings {
            // The inner column keeps every row its height; the outer one scrolls.
            let rows = div()
                .id("rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(div().flex_none().flex().flex_col().children(body));
            return root.relative().flex().flex_col().p(px(PAD)).child(rows).child(flush);
        }
        let (_, name, sub) = pages::PAGES[self.page];
        let (name, sub) = match self.query.is_empty() {
            true => (name, sub),
            false => ("Search", "Found on every page; Esc shows the pages again"),
        };
        let hint: SharedString = match &self.note {
            Some(note) => note.clone().into(),
            None => "Type to search   ↑ ↓ choose   ← → change   Tab pages / page".into(),
        };
        let card = div()
            .id("card")
            .flex_1()
            .flex()
            .flex_col()
            // Rows 4 px from its edges, so their corners follow its own.
            .px(px(LIST_INSET))
            .py(px(S3))
            .rounded(px(PANE_RADIUS))
            .bg(pane())
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .px(px(S3))
                    .text_size(px(TITLE))
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(name),
            )
            .child(div().px(px(S3)).pb(px(S3)).text_color(quiet()).child(sub))
            // Each line keeps its height; the card scrolls.
            .children(body.into_iter().map(|line| div().flex_none().child(line)));
        root.relative()
            .flex()
            .flex_col()
            .p(px(WINDOW_INSET))
            .gap(px(WINDOW_INSET))
            // Smoke over the glass, as in Files, so words read on any wallpaper.
            .bg(smoke())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap(px(WINDOW_INSET))
                    .min_h_0()
                    .child(self.nav(accent, cx))
                    .child(card),
            )
            .child(
                div().px(px(S3)).pb(px(S1)).text_size(px(CAPTION)).text_color(quiet()).child(hint),
            )
            .child(flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawn_knob_glides_to_its_place_and_rests() {
        let start = Instant::now();
        let mut knob = Moving { left: Spring::new(3.0), width: Spring::new(28.0), when: start };
        let mut now = start;
        assert!(knob.glide(17.0, 28.0, now + Duration::from_millis(16)), "it sets off");
        assert!(knob.left.value > 3.0 && knob.left.value < 17.0, "not there at once");
        for _ in 0..200 {
            now += Duration::from_millis(16);
            if !knob.glide(17.0, 28.0, now) {
                break;
            }
        }
        assert!((knob.left.value - 17.0).abs() < 0.01, "{}", knob.left.value);
        assert!(!knob.glide(17.0, 28.0, now + Duration::from_millis(16)), "and rests");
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
    fn a_knob_scrolled_out_of_sight_is_dropped_and_one_half_seen_is_cut() {
        let seen = [0.0, 100.0, 300.0, 200.0];
        assert_eq!(clip([10.0, 120.0, 40.0, 20.0], seen), Some([10.0, 120.0, 40.0, 20.0]));
        assert_eq!(clip([10.0, 400.0, 40.0, 20.0], seen), None);
        assert_eq!(clip([10.0, 290.0, 40.0, 20.0], seen), Some([10.0, 290.0, 40.0, 10.0]));
        assert_eq!(clip([10.0, 296.0, 40.0, 20.0], seen), None);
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
        assert_eq!(size(Panel::Wifi, &rows).1, 620.0);
        assert_eq!(size(Panel::Wifi, &rows[..3]).1, 144.0);
        let shown = 596.0;
        assert_eq!(span(&rows, 2), (80.0, 120.0));
        assert_eq!(follow(0.0, span(&rows, 2), shown), 0.0, "in sight: still");
        assert_eq!(
            follow(0.0, span(&rows, 20), shown),
            840.0 - shown,
            "below: its bottom at the edge"
        );
        assert_eq!(follow(500.0, span(&rows, 2), shown), 80.0, "above: its top at the edge");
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
