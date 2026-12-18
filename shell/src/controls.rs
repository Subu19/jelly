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
    MouseMoveEvent, Pixels, ScrollEvent, ScrollHandle, SharedString, Size, Subscription, Window,
    canvas, div, point, prelude::*, px,
};
use jelly_core::{
    desktop::Action,
    ipc::{Panel, Request},
};

use crate::{
    Model,
    device::Flash,
    link::News,
    pages::{self, Act, Detail, Line, Pick, Slide, Tail, World},
    radio::{Answer, Field, Job, Question, Scan},
    settings::{self, Doc},
    theme::{color, icon, icons, ink, lit, pressed, quiet},
};

const PAD: f32 = 14.0;
pub const SETTINGS_SIZE: (f32, f32) = (840.0, 600.0);
const NAV: f32 = 176.0;
const NAV_STEP: f32 = 40.0;

/// Kinds of glass knob, as the compositor reads them.
const THUMB: f32 = 0.0;
const LIFTED: f32 = 1.0;
const CLEAR: f32 = 2.0;
const PRESSED: f32 = 3.0;
/// Under the pointer: a clear drop, or a thumb, swollen a little.
const HOVERED: f32 = 4.0;
const HOVERED_THUMB: f32 = 5.0;

/// Where the knobs of a panel are; the compositor makes them glass.
type Knobs = Rc<RefCell<Vec<[f32; 5]>>>;

/// Puts a knob where `at` says, from the bounds of what it sits in.
fn spot(knobs: &Knobs, at: impl Fn(Bounds<Pixels>) -> [f32; 5] + 'static) -> impl IntoElement {
    let knobs = knobs.clone();
    canvas(
        move |bounds, window, _| {
            let [x, y, w, h, kind] = at(bounds);
            if let Some([x, y, w, h]) = clip([x, y, w, h], seen(window)) {
                knobs.borrow_mut().push([x, y, w, h, kind]);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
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
    }
}

/// The width of a status panel, and its height for what it holds.
pub fn size(panel: Panel, lines: &[Line]) -> (f32, f32) {
    if panel == Panel::Settings {
        return SETTINGS_SIZE;
    }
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
    doc: Option<Result<Doc, String>>,
    path: Option<PathBuf>,
    /// What went wrong last.
    note: Option<String>,
    /// The place the keys are on.
    stop: usize,
    /// The answer being typed to the radios' question, and that question.
    typed: String,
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
    sent: Knobs,
    about: Vec<(String, String)>,
    size: (f32, f32),
    focus: FocusHandle,
    /// The rows of a status panel taller than the panel.
    scroll: ScrollHandle,
    _seen: Subscription,
}

impl ControlView {
    pub fn new(
        model: Entity<Model>,
        panel: Panel,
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
        let page = model.update(cx, |m, _| std::mem::take(&mut m.settings_page));
        let mut view = ControlView {
            model,
            panel,
            page,
            doc: None,
            path: None,
            note: None,
            stop: 0,
            typed: String::new(),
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
            knobs: Rc::default(),
            sent: Rc::default(),
            about: Vec::new(),
            size: (0.0, 0.0),
            focus,
            scroll: ScrollHandle::new(),
            _seen: seen,
        };
        view.load();
        view.follow_question(cx);
        view.look_for_radios(cx);
        view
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

    /// Answers the radios' question.
    fn reply(&mut self, answer: Answer, cx: &mut Context<Self>) {
        self.typed.clear();
        self.model.update(cx, |model, cx| {
            model.answer(answer);
            cx.notify();
        });
    }

    /// Shows another panel in the same place.
    /// The model gives `page`: this runs while the model is busy, so it
    /// cannot be asked here.
    pub fn show(&mut self, panel: Panel, page: usize, _: &mut Window, cx: &mut Context<Self>) {
        self.panel = panel;
        self.page = page;
        (self.stop, self.detail, self.dragging, self.keyed) = (0, None, None, false);
        self.held.clear();
        self.load();
        self.look_for_radios(cx);
        cx.notify();
    }

    fn load(&mut self) {
        if self.panel == Panel::Settings && self.doc.is_none() {
            self.path = settings::config_path();
            // Only a file that is not there counts as empty: one we cannot
            // read would be written over by the first change.
            let text = match self.path.as_ref().map(std::fs::read_to_string) {
                Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("it cannot be read: {error}"))
                }
                Some(Ok(text)) => Ok(text),
                _ => Ok(String::new()),
            };
            self.doc = Some(text.and_then(|text| Doc::parse(&text)));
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
                let monitor =
                    model.state.monitors.iter().find(|m| m.focused).map(|m| m.name.as_str());
                let world = World {
                    radios: &model.radios,
                    system: &model.system,
                    battery: model.battery,
                    monitor,
                    about: &self.about,
                };
                match &self.doc {
                    Some(Ok(doc)) => pages::settings(self.page, doc, &world),
                    Some(Err(error)) => {
                        vec![Line::Note(format!("the config has a mistake: {error}"))]
                    }
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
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
        let (Some(Ok(doc)), Some(path)) = (&mut self.doc, &self.path) else { return };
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
                self.close(window);
            }
            Act::Lock => {
                self.model.update(cx, |model, _| model.requests.act(Action::Lock));
                self.close(window);
            }
            Act::Settings(page) => {
                self.model.update(cx, |model, _| {
                    model.settings_page = page;
                    model.requests.act(Action::Settings);
                });
            }
            Act::LogOut => {
                self.model.update(cx, |model, _| model.requests.act(Action::Quit));
                self.close(window);
            }
        }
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
            // Never quite dark: a black screen looks broken.
            Slide::Brightness => format!("brightnessctl -q set {}%", percent.max(2)),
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
            Pick::Scale(monitor) => {
                let Some(scale) = pages::SCALES.get(chosen).copied() else { return };
                self.save(|doc| doc.set_scale(&monitor, scale), cx);
            }
        }
        cx.notify();
    }

    /// Enter, Space or a click on a place.
    fn press(&mut self, at: usize, part: usize, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines(cx);
        let Some(line) = lines.get(at).cloned() else { return };
        if let Some(stop) = Self::stops(&lines).iter().position(|s| *s == (at, part)) {
            self.stop = stop;
        }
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
                self.pick(at, &to, (chosen + 1) % options.len().max(1), cx)
            }
            Line::Swatches { colors, chosen } => {
                let next = (chosen.unwrap_or(0) + 1) % colors.len().max(1);
                self.save(|doc| doc.set_choice("Accent", next), cx);
            }
            Line::Slider { to: Slide::Volume, .. } => {
                let command = "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle".to_string();
                self.model.update(cx, |model, _| model.change(command));
            }
            Line::Slider { to: Slide::Mic, .. } => {
                let command = "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle".to_string();
                self.model.update(cx, |model, _| model.change(command));
            }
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
            Line::Slider { level, to, .. } => {
                self.slide(at, &to.clone(), level + by as f32 * 0.05, cx)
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
        self.page = page % pages::PAGES.len();
        (self.stop, self.detail) = (0, None);
        self.held.clear();
        self.look_for_radios(cx);
        // The radios and the sound are read again when their page opens.
        self.model.update(cx, |model, cx| model.refresh_for(self.page, cx));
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
        // A question takes the keys until it is answered.
        if let Some(question) = self.model.read(cx).radios.question.clone() {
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
        let count = Self::stops(&self.lines(cx)).len().max(1);
        let settings = self.panel == Panel::Settings;
        match key {
            "escape" if self.detail.is_some() => {
                (self.detail, self.stop) = (None, 0);
                return cx.notify();
            }
            "escape" => return self.close(window),
            "tab" if settings && held.shift => {
                return self.page_to(self.page + pages::PAGES.len() - 1, cx);
            }
            "tab" if settings => return self.page_to(self.page + 1, cx),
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
        if self.panel == Panel::Settings {
            return;
        }
        let lines = self.lines(cx);
        let Some(&(at, _)) = Self::stops(&lines).get(self.stop) else { return };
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
        let ring = |el: gpui::Div, on: bool| {
            el.border_2().border_color(if on {
                accent.opacity(0.9)
            } else {
                gpui::transparent_black()
            })
        };
        match line {
            Line::Head { title, value, switch } => {
                let mut right = div().flex().items_center().gap(px(10.0));
                if let Some(value) = value {
                    right = right.child(
                        div()
                            .text_size(px(13.0))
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
                    .px(px(6.0))
                    .text_size(px(16.0))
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
                                .text_size(px(12.0))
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
                        .gap(px(10.0))
                        .px(px(10.0))
                        .rounded_full()
                        .when_some(*picture, |row, picture| row.child(icon(picture, 18.0, quiet())))
                        .child(words)
                        .child(tail)
                        .when(focus.is_some(), |row| row.bg(accent.opacity(0.22)))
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
                .pb(px(4.0))
                .px(px(6.0))
                .text_size(px(12.5))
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
                    .rounded(px(3.0))
                    .bg(gpui::white().opacity(0.16))
                    .child(div().h_full().w(gpui::relative(level)).rounded(px(3.0)).bg(accent));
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
                    .child(spot(&self.knobs, move |b| {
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
                        .gap(px(12.0))
                        .px(px(6.0))
                        .rounded(px(17.0)),
                    focus.is_some(),
                )
                .child(icon(picture, 18.0, quiet()))
                .child(div().flex_1().child(bar))
                .into_any_element()
            }
            Line::Choice { options, chosen, .. } => {
                let (n, now) = (options.len().max(1) as f32, *chosen as f32);
                // The chosen part is a raised piece of clear glass.
                let mark = spot(&self.knobs, move |b| {
                    let (x, y, w, h) = edges(b);
                    let part = w / n;
                    [x + now * part + 3.0, y + 3.0, part - 6.0, h - 6.0, CLEAR]
                });
                let mut seg = div()
                    .relative()
                    .h(px(36.0))
                    .flex()
                    .rounded_full()
                    .bg(gpui::white().opacity(0.12))
                    .child(mark);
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
                            .text_size(px(13.0))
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
                    div().h(px(height(line))).flex().items_center().p(px(2.0)).rounded(px(15.0)),
                    focus.is_some(),
                )
                .child(div().flex_1().child(seg))
                .into_any_element()
            }
            Line::Swatches { colors, chosen } => {
                let mut row = div().flex().gap(px(10.0)).items_center();
                for (i, rgb) in colors.iter().enumerate() {
                    let here = Some(i) == *chosen;
                    row = row.child(
                        div()
                            .id(("swatch", i))
                            .size(px(26.0))
                            .rounded(px(13.0))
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
                    div().h(px(height(line))).flex().items_center().px(px(6.0)).rounded(px(14.0)),
                    focus.is_some(),
                )
                .child(row)
                .into_any_element()
            }
            Line::Big { text, about } => div()
                .h(px(height(line)))
                .flex()
                .items_end()
                .gap(px(12.0))
                .px(px(6.0))
                .pb(px(10.0))
                .child(
                    div()
                        .text_size(px(38.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(SharedString::from(text.clone())),
                )
                .child(
                    div().pb(px(6.0)).text_color(quiet()).child(SharedString::from(about.clone())),
                )
                .into_any_element(),
            Line::Note(text) => div()
                .h(px(height(line)))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(quiet())
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Line::Sep => div()
                .h(px(height(line)))
                .flex()
                .items_center()
                .px(px(4.0))
                .child(div().h(px(1.0)).flex_1().bg(gpui::white().opacity(0.12)))
                .into_any_element(),
            Line::Buttons(buttons) => {
                let mut row =
                    div().h(px(height(line))).flex().items_center().justify_between().px(px(2.0));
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
                            .gap(px(5.0))
                            .cursor_pointer()
                            .child(
                                // A drop of clear glass, which swells under a press.
                                div()
                                    .relative()
                                    .size(px(44.0))
                                    .rounded(px(22.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(here, |b| b.bg(accent.opacity(0.4)))
                                    .child(spot(&self.knobs, move |b| {
                                        let (x, y, w, h) = edges(b);
                                        [x, y, w, h, kind]
                                    }))
                                    .child(icon(picture, 20.0, ink())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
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
            Line::Ask { prompt, field } => self.ask(at, line, prompt, *field, accent, cx),
        }
    }

    fn tail(&self, at: usize, tail: &Tail, accent: Hsla, cx: &mut Context<Self>) -> AnyElement {
        match tail {
            Tail::None => div().into_any_element(),
            Tail::Check => icon(crate::theme::icons::CHECK, 16.0, accent).into_any_element(),
            Tail::Text(text) => div()
                .text_size(px(12.5))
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
            )
            .on_hover(cx.listener(move |view, on: &bool, _, cx| view.hover((at, 101), *on, cx)))
            .into_any_element(),
            Tail::More(inner, more) => {
                let more = more.clone();
                let button = div()
                    .id(("more", at))
                    .size(px(26.0))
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
                    .gap(px(6.0))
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
            .px(px(12.0))
            .h(px(28.0))
            .flex()
            .items_center()
            .rounded_full()
            .text_size(px(13.0))
            .bg(if strong { accent.opacity(0.55) } else { gpui::white().opacity(0.1) })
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
    fn ask(
        &self,
        at: usize,
        line: &Line,
        prompt: &str,
        field: Field,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut buttons = div().flex().items_center().gap(px(6.0));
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
                        .h(px(30.0))
                        .flex()
                        .items_center()
                        .px(px(10.0))
                        .rounded(px(10.0))
                        .bg(gpui::white().opacity(0.08))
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
        let row = div().flex().items_center().gap(px(8.0)).children(entry).child(buttons);
        div()
            .h(px(height(line) - 4.0))
            .my(px(2.0))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(8.0))
            .px(px(12.0))
            .rounded(px(16.0))
            .bg(gpui::white().opacity(0.08))
            .child(
                div()
                    .truncate()
                    .text_size(px(13.0))
                    .text_color(ink())
                    .child(SharedString::from(prompt.to_string())),
            )
            .child(row)
            .into_any_element()
    }

    fn body(&self, lines: &[Line], accent: Hsla, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let stops = Self::stops(lines);
        let focused = stops.get(self.stop).copied().filter(|_| self.keyed);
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
        let page = self.page;
        let mut nav = div()
            .relative()
            .w(px(NAV))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(8.0))
            .gap(px(2.0))
            .rounded(px(26.0))
            .bg(gpui::white().opacity(0.06));
        for (i, (picture, name, _)) in pages::PAGES.iter().enumerate() {
            let here = i == page;
            let row = div()
                .id(("page", i))
                .relative()
                .h(px(NAV_STEP - 2.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(12.0))
                .rounded(px(19.0))
                .cursor_pointer()
                .when(here, |row| row.bg(accent.opacity(0.22)))
                .when(!here, |row| {
                    row.hover(|b| b.bg(lit()).text_color(ink())).active(|b| b.bg(pressed()))
                })
                .child(icon(picture, 18.0, if here { ink() } else { quiet() }))
                .child(SharedString::from(*name))
                .text_color(if here { ink() } else { quiet() })
                .on_click(cx.listener(move |view, _, _, cx| view.page_to(i, cx)));
            nav = nav.child(row);
        }
        nav
    }
}

impl Drop for ControlView {
    fn drop(&mut self) {
        // Its knobs go with it.
        self.requests.send(Request::Knobs(Vec::new()));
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
) -> gpui::Stateful<gpui::Div> {
    let kind = if hovered { HOVERED_THUMB } else { THUMB };
    div()
        .id(id.into())
        .relative()
        .flex_none()
        .w(px(48.0))
        .h(px(28.0))
        .rounded(px(14.0))
        // See-through, so the glass knob has something to bend and shows
        // its rim even on a light accent.
        .bg(if on { accent.opacity(0.5) } else { gpui::white().opacity(0.1) })
        .border_1()
        .border_color(if focused { ink() } else { gpui::white().opacity(0.14) })
        .cursor_pointer()
        .hover(|b| b.border_color(gpui::white().opacity(0.4)))
        .active(|b| b.border_color(ink()))
        .child(spot(knobs, move |b| {
            let (x, y, w, h) = edges(b);
            let (kw, kh) = (28.0, 22.0);
            let left = if on { x + w - kw - 3.0 } else { x + 3.0 };
            [left, y + (h - kh) / 2.0, kw, kh, kind]
        }))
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
        .gap(px(8.0))
        .when(lock, |d| d.child(icon(crate::theme::icons::LOCK, 14.0, quiet())))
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
        let size = size(self.panel, &lines);
        if size != self.size {
            self.size = size;
            window.resize(Size::new(px(size.0), px(size.1)));
        }
        self.knobs.borrow_mut().clear();
        let body = self.body(&lines, accent, cx);
        // Painted last: tells the compositor where the knobs are now.
        let (knobs, sent, requests) =
            (self.knobs.clone(), self.sent.clone(), self.requests.clone());
        let flush = canvas(
            move |_, _, _| {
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
                match (view.dragging, event.pressed_button) {
                    (Some(at), Some(MouseButton::Left)) => view.slide_to(at, event.position.x, cx),
                    (Some(_), _) => view.dragging = None,
                    _ => {}
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::let_go))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go))
            .size_full()
            .text_size(px(14.5))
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
        let hint: SharedString = match &self.note {
            Some(note) => note.clone().into(),
            None => "↑ ↓ choose   ← → change   Tab next page   Esc close".into(),
        };
        let card = div()
            .id("card")
            .flex_1()
            .flex()
            .flex_col()
            .p(px(20.0))
            .rounded(px(26.0))
            .bg(gpui::white().opacity(0.06))
            .overflow_y_scroll()
            .child(div().text_size(px(26.0)).font_weight(gpui::FontWeight::BOLD).child(name))
            .child(div().pb(px(12.0)).text_color(quiet()).child(sub))
            .children(body);
        root.relative()
            .flex()
            .flex_col()
            .p(px(PAD))
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap(px(16.0))
                    .min_h_0()
                    .child(self.nav(accent, cx))
                    .child(card),
            )
            .child(div().px(px(8.0)).text_size(px(12.0)).text_color(quiet()).child(hint))
            .child(flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(size(Panel::Wifi, &rows[..3]).1, 148.0);
        let shown = 592.0;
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
