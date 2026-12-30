//! The pill at rest, and the drop below it.

use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, DragMoveEvent, ElementId, Entity,
    ExternalPaths, FontWeight, MouseButton, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    Size, Subscription, Window, div, ease_out_quint, prelude::*, px,
};
use jelly_core::{
    activity::{Activity, Part, Rank, Room, arrange},
    desktop::Action,
    ipc::Carried,
    swipe::Swipe,
    timer::Timer,
};

use crate::{
    Model,
    cards::{self, Page},
    device::Flash,
    doing, held, nearby,
    notices::{Closed, Icon, Notice, Urgency},
    theme::{
        BODY, CAPTION, CARD_RADIUS, ICON, ICON_SMALL, LABEL, PILL_HEIGHT, S1, S2, S3, S4, S5,
        alarm, color, drop_tint_item, icon, icons, ink, quiet, recording, remote, rule, tabular,
        well,
    },
    ui::{self, Beat, Meter},
};

pub const DROP_WIDTH: f32 = 400.0;
/// A line of a notice's text.
const LINE: f32 = 18.0;

pub struct PillView {
    model: Entity<Model>,
    monitor: String,
    /// The pointer is on it: what goes on opens into its controls.
    hovered: bool,
    /// The pointer left: the controls fade before the pill shrinks.
    leaving: bool,
    /// Where the track is and how long, in seconds, while the card is open;
    /// and where the user is dragging it.
    place: Option<(f32, f32)>,
    seeking: Option<f32>,
    /// `place` is being followed.
    follows: bool,
    /// Its cards show; the one chosen, and the swipe that turns to another.
    open: bool,
    page: Option<Page>,
    swipe: Swipe,
    began: Instant,
    /// How far the shelf is scrolled, and the newest on it when its end was
    /// last brought into view.
    held: ScrollHandle,
    held_seen: Option<Option<PathBuf>>,
    /// Scrolling that is not a step of the volume yet.
    louder: std::cell::Cell<f32>,
    /// What the drag over it carries, once it came over it.
    carries: Vec<PathBuf>,
    /// A drag of files was under way when it was drawn last.
    dragging: bool,
    /// It lies over a fullscreen window, only while it has something to say.
    over: bool,
    _seen: Subscription,
    _heard: Subscription,
    _ticks: Subscription,
}

impl PillView {
    pub fn new(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        // The music's 30 a second only where this pill shows it: not under
        // a fullscreen window, nor on a bare monitor, where the master does.
        let heard = cx.observe(&model.read(cx).audio.clone(), |view: &mut Self, _, cx| {
            let model = view.model.read(cx);
            let mine = model.state.monitors.iter().find(|m| m.name == view.monitor);
            if !model.state.unseen && mine.is_some_and(|m| !m.covered && !m.bare) {
                cx.notify();
            }
        });
        // Another monitor's island may be the one that is seen.
        let ticks = cx.observe(&model.read(cx).share_clock.clone(), |view: &mut Self, _, cx| {
            if !view.under(view.model.read(cx)) {
                cx.notify();
            }
        });
        let (hovered, leaving, over) = (false, false, false);
        let (_seen, _heard, _ticks) = (seen, heard, ticks);
        let (place, seeking, follows, carries) = (None, None, false, Vec::new());
        PillView {
            model,
            monitor,
            hovered,
            leaving,
            place,
            seeking,
            follows,
            open: false,
            page: None,
            swipe: Swipe::default(),
            began: Instant::now(),
            held: ScrollHandle::new(),
            held_seen: None,
            louder: Default::default(),
            carries,
            dragging: false,
            over,
            _seen,
            _heard,
            _ticks,
        }
    }

    /// It lies under a fullscreen window, where nobody sees it.
    fn under(&self, model: &Model) -> bool {
        !self.over && model.state.monitors.iter().any(|m| m.name == self.monitor && m.covered)
    }

    /// Asks the player where it is, now and each second while its card shows.
    fn follow(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.follows, true) {
            return;
        }
        cx.spawn(async move |view, cx| {
            loop {
                let track = view.update(cx, |view, cx| {
                    let model = view.model.read(cx);
                    let open = view.hovered && view.page == Some(Page::Music);
                    let open = open && !model.state.unseen;
                    let track = model.track.as_ref().filter(|_| open);
                    view.follows = track.is_some();
                    track.map(|track| track.player.clone())
                });
                let Ok(Some(player)) = track else { return };
                let ask =
                    cx.background_executor().spawn(async move { crate::media::place(&player) });
                let place = ask.await;
                let told = view.update(cx, |view, cx| {
                    if view.seeking.is_none() && view.place != place {
                        view.place = place;
                        cx.notify();
                    }
                });
                if told.is_err() {
                    return;
                }
                // cost: players do not tell of time passing; one question a
                // second, only while the pointer holds the card open.
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    /// Dragged to this share of the track. The player hears of the last place
    /// only, once the hand has been still for a moment.
    fn seek(&mut self, to: f32, cx: &mut Context<Self>) {
        let Some((at, long)) = &mut self.place else { return };
        *at = to * *long;
        let to = *at;
        self.seeking = Some(to);
        cx.notify();
        cx.spawn(async move |view, cx| {
            // cost: one wake for each move of the hand.
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let player = view.update(cx, |view, cx| {
                let last = view.seeking == Some(to);
                let track = view.model.read(cx).track.as_ref().filter(|_| last);
                track.map(|track| track.player.clone())
            });
            let Ok(Some(player)) = player else { return };
            cx.background_executor().spawn(async move { crate::media::seek(&player, to) }).await;
            let _ = view.update(cx, |view, _| view.seeking = view.seeking.filter(|at| *at != to));
        })
        .detach();
    }

    fn pages(&self, cx: &gpui::App) -> Vec<Page> {
        let model = self.model.read(cx);
        cards::pages(model, &model.audio.read(cx).0, self.page)
    }

    fn turn_to(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != Some(page) {
            self.page = Some(page);
            self.follow(cx);
            cx.notify();
        }
    }

    /// Up and down turns the pages; over the shelf's cards the wheel goes
    /// through them first. With nothing to open, it is the volume.
    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let pages = self.pages(cx);
        if !self.open {
            if pages.is_empty() {
                use jelly_core::desktop::Adjust;
                let by = crate::bar::steps(&self.louder, event);
                let what = if by > 0 { Adjust::Quieter } else { Adjust::Louder };
                let requests = &self.model.read(cx).requests;
                (0..by.unsigned_abs()).for_each(|_| requests.act(Action::Adjust(what)));
            }
            return;
        }
        let at = self.page.and_then(|page| pages.iter().position(|p| *p == page)).unwrap_or(0);
        let now = self.began.elapsed();
        let by = match event.delta {
            ScrollDelta::Pixels(by) => self.swipe.fingers([by.x.into(), by.y.into()], now),
            ScrollDelta::Lines(by) => {
                // The toolkit counts a notch as three lines.
                let notches = by.y / 3.0;
                let over = self.held.bounds().contains(&event.position);
                if pages.get(at) == Some(&Page::Held) && over {
                    let (was, most) = (self.held.offset(), self.held.max_offset().x);
                    let x = (was.x + px(notches * cards::STEP)).clamp(-most, px(0.0));
                    if x != was.x {
                        self.held.set_offset(gpui::point(x, was.y));
                        return cx.notify();
                    }
                }
                self.swipe.wheel(notches, now)
            }
        };
        let to = (at as i32 + by).clamp(0, pages.len().max(1) as i32 - 1) as usize;
        if let Some(page) = pages.get(to).filter(|_| to != at) {
            self.turn_to(*page, cx);
        }
    }

    /// A dot for each page, down the right side; a click goes there.
    fn dots(&self, pages: &[Page], at: usize, cx: &Context<Self>) -> Div {
        let cell =
            |dot: Div| div().size(px(S3 + 2.0)).flex().items_center().justify_center().child(dot);
        let dots = pages.iter().enumerate().map(|(nth, page)| {
            if nth == at {
                return part(jelly_core::parts::PAGE, "", cell(dot(DOT, ink())));
            }
            let round = match page.tone(self.model.read(cx)) {
                Some(tone) => dot(DOT, tone),
                None => div().size(px(DOT)).rounded_full().border_1().border_color(quiet()),
            };
            let page = *page;
            // one-off: a dot of the pages.
            let goes = ui::Pressable::bare(("page", nth), page.name())
                .tip()
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.turn_to(page, cx);
                }))
                .child(cell(round));
            part(format!("{}.{nth}", jelly_core::parts::PAGE), "", goes)
        });
        div().flex_none().flex().flex_col().justify_center().children(dots)
    }

    /// The same island, come down over a fullscreen window.
    pub fn over(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        PillView { over: true, ..Self::new(model, monitor, cx) }
    }
}

/// Across, the round drop of a second activity.
pub const BUBBLE: f32 = 44.0;

/// What plays, in a round drop beside the grown pill. A click plays or
/// pauses it.
pub struct BubbleView {
    model: Entity<Model>,
    _seen: Subscription,
    _heard: Subscription,
}

impl BubbleView {
    pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let heard = cx.observe(&model.read(cx).audio.clone(), |_, _, cx| cx.notify());
        BubbleView { model, _seen: seen, _heard: heard }
    }
}

impl Render for BubbleView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let (levels, accent) = (model.audio.read(cx).0, color(model.state.accent));
        let toggle = self.model.clone();
        let meter = div().size(px(BUBBLE)).flex().items_center().justify_center();
        // one-off: the whole round drop is the button, and the music its face.
        let button = ui::Pressable::bare("bubble", "Play or pause")
            .on_click(move |_, _, cx| {
                use jelly_core::desktop::Adjust;
                toggle.update(cx, |model, _| model.adjust(Adjust::PlayPause));
            })
            .child(meter.child(Meter::music(levels, accent).beat(Beat::Drop)));
        div()
            .font_family(crate::theme::font())
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(button)
    }
}

/// How long new content takes to come, and the controls to go.
const FADE: Duration = Duration::from_millis(200);
const CLOSE: Duration = Duration::from_millis(140);
/// The least the pill is across, so it stays the same drop for a small thing.
const LEAST: f32 = 120.0;
/// Across: the microphone's dot and a cover.
const DOT: f32 = 6.0;
const COVER: f32 = 20.0;

/// What sits beside the clock at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// The screen is seen: a red dot, and for how long.
    Recording,
    Elapsed,
    /// A ring that fills, and the time left.
    Timer,
    Left,
    /// A ring that fills as files are copied.
    Work,
    /// Another computer has the keys.
    Keyboard,
    Art,
    Meter,
    /// A critical notice waits.
    Critical,
    /// How much the shelf holds.
    Held,
    Deck,
    Battery,
}

/// How wide a [`number`] is drawn in the pill.
fn number_width(text: impl Into<SharedString>, window: &Window) -> f32 {
    let text = text.into();
    let font = gpui::Font {
        weight: FontWeight::SEMIBOLD,
        features: tabular(),
        ..gpui::font(crate::theme::font())
    };
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: ink(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(window.text_system().shape_line(text, px(BODY), &[run], None).width)
}

/// A part of what the pill holds, under its own name: Jelly moves it from
/// where it was. An older one does not, and it fades in when it comes, so
/// that what was there already does not fade with it.
pub fn part(
    name: impl Into<SharedString>,
    face: impl Into<SharedString>,
    what: impl IntoElement,
) -> AnyElement {
    let name = name.into();
    if ui::parts_move() {
        return ui::Part::new(name, what).face(face).into_any_element();
    }
    let ease = Animation::new(FADE).with_easing(ease_out_quint());
    let part = div().child(what);
    part.with_animation(ElementId::Name(name), ease, |el, t| el.opacity(t)).into_any_element()
}

/// The time, each digit a part of its own: from one minute to the next only
/// one changes. Counted from the right, where the minutes stay.
fn clock_parts(time: &str) -> Div {
    let long = time.chars().count();
    let digit = |(at, digit): (usize, char)| {
        let digit = digit.to_string();
        part(format!("clock.{}", long - at), digit.clone(), number(digit))
    };
    div().flex().children(time.chars().enumerate().map(digit))
}

/// What tells one cover from another.
pub fn cover_of(track: &crate::media::Track) -> String {
    track.art.as_ref().map(|path| path.display().to_string()).unwrap_or_default()
}

/// `m:ss`, as a phone counts a call.
pub fn elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// What is left of it: ten minutes begin as 10:00, and 0:00 is the end.
pub fn remaining(timer: &Timer) -> String {
    elapsed(timer.left(SystemTime::now()) + Duration::from_millis(999))
}

pub fn dot(size: f32, tone: gpui::Hsla) -> Div {
    div().size(px(size)).flex_none().rounded_full().bg(tone)
}

/// A number that changes in place: semibold, every digit as wide.
pub fn number(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).font_features(tabular()).child(text.into())
}

/// The track's cover, rounded as an app icon is, or `instead`.
pub fn art(
    track: &crate::media::Track,
    size: f32,
    instead: impl Fn() -> AnyElement + 'static,
) -> AnyElement {
    let Some(path) = track.art.clone() else { return instead() };
    let picture = ui::picture(path).size(px(size)).flex_none().rounded(px(size * 0.22));
    picture.with_fallback(instead).into_any_element()
}

/// An app that plays sound while no music does: a game, a call. Shown
/// only while it is heard and the visualizer is on; named and pictured as
/// installed when it can be found.
pub fn app_sound(
    model: &Model,
    levels: &crate::audio::Levels,
) -> Option<(String, Option<std::path::PathBuf>)> {
    let music = model.track.as_ref().is_some_and(|track| track.playing);
    if music || model.state.still || levels.iter().all(|level| *level <= 0.0) {
        return None;
    }
    let (name, app_id) = model.sounding.as_ref()?;
    let key = app_id.as_deref().unwrap_or(name);
    let ranked = model.apps.iter().filter_map(|app| Some((crate::apps::owns(app, key)?, app)));
    Some(match ranked.min_by_key(|(rank, _)| *rank) {
        Some((_, app)) => (app.name.clone(), app.icon.clone()),
        None => (name.clone(), None),
    })
}

/// The app's icon, or `instead`.
pub fn app_icon(
    icon: Option<std::path::PathBuf>,
    size: f32,
    instead: impl Fn() -> AnyElement + 'static,
) -> AnyElement {
    let Some(path) = icon else { return instead() };
    ui::picture(path).size(px(size)).flex_none().with_fallback(instead).into_any_element()
}

/// A glyph and how far the level goes, in one straight line; or the words.
fn flash(flash: &Flash) -> Div {
    let row = div().flex().flex_none().h(px(PILL_HEIGHT)).items_center().gap(px(S3)).px(px(S4));
    // Another glyph is another picture; the same one stays as the level moves.
    let glyph = format!("{:p}", flash.icon.as_ptr());
    let row = row.child(part("flash.icon", glyph, icon(flash.icon, ICON, ink())));
    match flash.level {
        Some(level) => {
            let bar = ui::Progress::bar(level).on_glass().fill(ui::Fill::Ink);
            row.child(part("flash.level", "", div().w(px(120.0)).child(bar)))
        }
        None => {
            let words = SharedString::from(flash.text.clone());
            row.child(part("flash.words", words.clone(), words))
        }
    }
}

/// The pill grown into a notice: who, what, and what can be done. `more`:
/// how many wait under it in the stack.
fn grown(notice: &Notice, more: usize, model: &Entity<Model>, accent: gpui::Hsla) -> Div {
    let id = notice.id;
    let close = |action: Option<String>| {
        let model = model.clone();
        move |cx: &mut gpui::App| {
            let action = action.clone();
            model.update(cx, |model, cx| model.close_notice(id, action, Closed::Dismissed, cx));
        }
    };
    let default = notice.actions.iter().any(|(key, _)| key == "default");
    let tone = if notice.urgency == Urgency::Critical { alarm() } else { accent };
    let head = div()
        .flex()
        .items_baseline()
        .gap(px(S2))
        .child(
            div()
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(short(&notice.title, 60)),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(CAPTION))
                .text_color(quiet())
                .child(short(&notice.app, 24)),
        )
        .when(more > 0, |head| {
            let count = SharedString::from(format!("+{more}"));
            head.child(div().flex_none().text_size(px(CAPTION)).text_color(quiet()).child(count))
        });
    let body = div()
        .text_size(px(LABEL))
        .line_height(px(LINE))
        .text_color(quiet())
        .line_clamp(2)
        .child(SharedString::from(notice.body.clone()));
    let mut choices = div().flex().gap(px(S2)).pt(px(S2));
    for (nth, (key, name)) in buttons(notice).enumerate() {
        let choose = close(Some(key.clone()));
        let key = id as usize * 8 + nth;
        choices = choices.child(
            ui::Button::new(("peek-choice", key), name.clone()).size(ui::Size::Small).on_click(
                move |_, _, cx| {
                    cx.stop_propagation();
                    choose(cx);
                },
            ),
        );
    }
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(head)
        .child(body)
        .children(progress(notice, notice.urgency == Urgency::Critical))
        .when(buttons(notice).next().is_some(), |d| d.child(choices));
    let click = close(default.then(|| "default".into()));
    let away = close(None);
    let card = div()
        .id(("peek", id as usize))
        .w(px(DROP_WIDTH))
        .flex()
        .gap(px(S3))
        .px(px(S5))
        .py(px(S4))
        .child(picture(notice, 28.0, tone))
        .child(words)
        .on_click(move |_, _, cx| click(cx))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| away(cx));
    // Drop's question can be dragged onto a folder in Files: that says yes.
    // A screenshot goes into any app.
    let shot = match &notice.icon {
        Some(Icon::File(path)) if notice.id == doing::SHOT => Some(path.clone()),
        _ => None,
    };
    let card = match nearby::dragged(notice).or(shot) {
        Some(path) => cards::goes_out(card, vec![(path, false)], model),
        None => card,
    };
    div().child(card)
}

/// The edges of the notices stacked under the one on top, one sliver each
/// for up to two, narrower and fainter as they go back.
fn lip(more: usize) -> Div {
    let sliver = |n: usize| {
        let inset = S5 + S3 * n as f32;
        // one-off: the edge of a card underneath.
        div().mx(px(inset)).h(px(4.0)).rounded_b(px(4.0)).bg(well().opacity(1.0 - 0.35 * n as f32))
    };
    div().flex().flex_col().pb(px(S2)).gap(px(2.0)).children((0..more.min(2)).map(sliver))
}

/// The stack under the pointer, fanned out: every notice in it, newest
/// first, each with its own buttons.
fn fanned(stack: &[&Notice], model: &Entity<Model>, accent: gpui::Hsla) -> Div {
    const SHOWN: usize = 4;
    let cards = stack.iter().take(SHOWN).enumerate().map(|(at, notice)| {
        let card = grown(notice, 0, model, accent);
        let card = card.when(at > 0, |card| card.border_t_1().border_color(rule()));
        part(format!("notice.{}", notice.id), "", card)
    });
    let rest = stack.len().saturating_sub(SHOWN);
    let rest = (rest > 0).then(|| {
        let words = SharedString::from(format!("{rest} more in the notices"));
        let rest_face = words.clone();
        let rest =
            div().pb(px(S3)).text_size(px(CAPTION)).text_color(quiet()).text_center().child(words);
        part("rest-of-them", rest_face, rest)
    });
    div().flex().flex_col().children(cards).children(rest)
}

fn short(text: &str, most: usize) -> SharedString {
    if text.chars().count() <= most {
        return text.to_string().into();
    }
    let cut: String = text.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end()).into()
}

impl PillView {
    /// Files are dragged somewhere: the island is a place to let them go.
    /// Once they are over it, it says what it can do with them.
    fn drop_place(&self, what: Carried, accent: gpui::Hsla, cx: &Context<Self>) -> Div {
        type Does = std::rc::Rc<dyn Fn(Vec<PathBuf>, &mut gpui::App)>;
        let picture = matches!(self.carries.as_slice(), [one] if held::picture(one));
        // An older compositor does not tell where these are let go.
        let places = self.model.read(cx).state.places;
        let picture = picture || (what == Carried::Picture && places);
        let over = self.model.read(cx).over.clone();
        let named = |id: SharedString, place: gpui::Stateful<Div>| {
            div().flex_1().min_w_0().child(part(id, "", place)).into_any_element()
        };
        let place = |id: SharedString, glyph, words: SharedString, does: Does| {
            let lit = over.as_deref() == Some(id.as_ref());
            let tint = if lit { drop_tint_item(accent) } else { well() };
            // one-off: a place to drop things on, which no button is.
            let place = div().id(id.clone()).h(px(44.0)).rounded(px(CARD_RADIUS));
            let place = place
                .bg(tint)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(S2))
                .child(icon(glyph, ICON, ink()))
                .child(words);
            // Only files come here themselves; the rest the compositor takes.
            if what != Carried::Files {
                return named(id, place);
            }
            let place = place
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop_tint_item(accent)))
                .on_drop(cx.listener(move |view, paths: &ExternalPaths, _, cx| {
                    cx.stop_propagation();
                    view.carries.clear();
                    does(paths.paths().to_vec(), cx);
                }));
            named(id, place)
        };
        let hold: Does = std::rc::Rc::new(held::hold);
        let copy: Does = std::rc::Rc::new(held::copy);
        let wall: Does = std::rc::Rc::new(|mut paths: Vec<PathBuf>, _: &mut gpui::App| {
            paths.pop().map(held::wallpaper);
        });
        let first = match what {
            Carried::Window => "Float, or a tile again",
            Carried::Files if self.carries.is_empty() => "Hold it here",
            _ => "Hold",
        };
        let glyph = if what == Carried::Window { icons::WINDOW } else { icons::TRAY };
        let places = [
            Some(place(held::HOLD.into(), glyph, first.into(), hold)),
            picture.then(|| place(held::WALL.into(), icons::PICTURE, "Wallpaper".into(), wall)),
            match what {
                Carried::Files => !self.carries.is_empty(),
                Carried::Window => false,
                _ => places,
            }
            .then(|| place(held::COPY.into(), icons::COPY, "Copy".into(), copy)),
        ];
        let row = div().w(px(DROP_WIDTH)).flex().gap(px(S2)).p(px(S3));
        let row = row.children(places.into_iter().flatten());
        // The devices near, to send to at once: the trusted ones first.
        let near = &self.model.read(cx).near;
        let devices = if what == Carried::Files { near.devices() } else { Vec::new() };
        let devices: Vec<_> = (devices.iter().take(3))
            .map(|device| {
                let to = device.fingerprint.clone();
                let send: Does = std::rc::Rc::new(move |paths, cx| {
                    nearby::send(to.clone(), paths, cx);
                });
                let id = format!("drop-{}", device.fingerprint);
                place(id.into(), device.glyph(), short(&device.name, 16), send)
            })
            .collect();
        let near = (!devices.is_empty()).then(|| {
            div().w(px(DROP_WIDTH)).flex().gap(px(S2)).px(px(S3)).pb(px(S3)).children(devices)
        });
        div().child(row).children(near)
    }

    /// The pill at rest: the clock, and one thing on either side of it. As
    /// wide as what it holds.
    fn rest(
        &self,
        model: &Model,
        levels: crate::audio::Levels,
        accent: gpui::Hsla,
        window: &Window,
    ) -> Div {
        let track = model.track.as_ref().filter(|track| track.playing);
        let app = app_sound(model, &levels);
        let left = model.timer.map(|timer| remaining(&timer)).unwrap_or_default();
        let held = cards::shelf(model).len();
        let charge = model.battery.map(crate::bar::level).unwrap_or_default();
        let low = cards::low(model).is_some();
        let playing = track.is_some() || app.is_some();
        let cover = match track {
            Some(track) => track.art.is_some(),
            None => app.as_ref().is_some_and(|(_, icon)| icon.is_some()),
        };
        let critical = model.shelf.shown.iter().any(|n| n.urgency == Urgency::Critical);
        let shown = |end: End| -> AnyElement {
            match end {
                End::Recording => dot(8.0, recording()).into_any_element(),
                End::Elapsed => {
                    let since = model.shared_since.map(|since| since.elapsed()).unwrap_or_default();
                    number(elapsed(since)).text_color(recording()).into_any_element()
                }
                End::Timer => {
                    let done = model.timer.map(|timer| timer.done(SystemTime::now()));
                    ui::Progress::ring(done).glyph().into_any_element()
                }
                End::Left => number(left.clone()).into_any_element(),
                End::Work => {
                    let done = match model.works.shown() {
                        Some((job, _)) => job.part(),
                        None => model.near.moving().and_then(|(moving, _)| moving.part()),
                    };
                    // Unseen it holds still: turning wakes the bar 8 times a second.
                    let done = done.or(self.under(model).then_some(0.3));
                    ui::Progress::ring(done).glyph().into_any_element()
                }
                End::Keyboard => icon(icons::KEYBOARD, ICON_SMALL, remote()).into_any_element(),
                End::Art => {
                    let still =
                        move || Meter::music(levels, accent).beat(Beat::Glyph).into_any_element();
                    match track {
                        Some(track) => art(track, COVER, still),
                        None => app_icon(app.as_ref().and_then(|app| app.1.clone()), COVER, still),
                    }
                }
                End::Meter => Meter::music(levels, accent).beat(Beat::Glyph).into_any_element(),
                End::Critical => dot(DOT, recording()).into_any_element(),
                End::Held => div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(quiet())
                    .child(icon(icons::TRAY, ICON_SMALL, quiet()))
                    .child(number(held.to_string()))
                    .into_any_element(),
                End::Deck => div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(quiet())
                    .child(icon(icons::DECK, ICON_SMALL, quiet()))
                    .child(number(model.state.deck.to_string()))
                    .into_any_element(),
                End::Battery => div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(alarm())
                    .child(icon(icons::POWER, ICON_SMALL, alarm()))
                    .child(number(charge.clone()))
                    .into_any_element(),
            }
        };
        let wide = |end: End| match end {
            End::Recording => 8.0,
            End::Elapsed => {
                let since = model.shared_since.map(|since| since.elapsed()).unwrap_or_default();
                number_width(elapsed(since), window)
            }
            End::Keyboard | End::Timer | End::Work => ICON_SMALL,
            End::Left => number_width(left.clone(), window),
            End::Art => COVER,
            End::Meter => Beat::Glyph.width(),
            End::Critical => DOT,
            End::Held => ICON_SMALL + S1 + number_width(held.to_string(), window),
            End::Deck => ICON_SMALL + S1 + number_width(model.state.deck.to_string(), window),
            End::Battery => ICON_SMALL + S1 + number_width(charge.clone(), window),
        };
        // Like a phone: a dot while something listens, or sees through the
        // camera. It is the clock's own.
        let mic = cards::watched(model).map(|tone| dot(DOT, tone));
        let seen = if model.filming.is_empty() { "" } else { "camera" };
        let part_of = |end: End| Part { what: end, wide: wide(end) };
        let goes = |on: bool, rank, lead: Option<End>, trail: Option<End>| {
            on.then(|| Activity { rank, lead: lead.map(part_of), trail: trail.map(part_of) })
        };
        let works = model.works.shown().is_some() || model.near.moving().is_some();
        let still = if cover { End::Art } else { End::Meter };
        let list = [
            goes(!model.shared.is_empty(), Rank::Share, Some(End::Recording), Some(End::Elapsed)),
            goes(model.inputs_on, Rank::Keys, Some(End::Keyboard), None),
            goes(model.timer.is_some(), Rank::Timer, Some(End::Timer), Some(End::Left)),
            goes(works, Rank::Work, Some(End::Work), None),
            goes(playing, Rank::Music, Some(still), Some(End::Meter)),
            goes(critical, Rank::Critical, None, Some(End::Critical)),
            goes(held > 0, Rank::Held, Some(End::Held), None),
            goes(model.state.deck > 0, Rank::Deck, None, Some(End::Deck)),
            goes(low, Rank::Battery, None, Some(End::Battery)),
        ];
        let room = Room {
            most: model.rooms.get(&self.monitor).copied().unwrap_or(f32::MAX),
            clock: number_width(model.clock.clone(), window),
            dot: if mic.is_some() { S1 + DOT } else { 0.0 },
            gap: S2,
            pad: S3,
        };
        let jelly_core::activity::Shown { lead, trail, before, after } =
            arrange(list.into_iter().flatten().collect(), room);
        let space = |wide: f32| div().flex_none().w(px(wide));
        let requests = model.requests.clone();
        let clock = clock_parts(&model.clock).id("clock");
        // A click on the clock opens the launcher; right click the notices.
        let clock = clock.on_click(move |_, _, _| requests.act(Action::Launcher));
        let named = |end: End| {
            let (name, face) = match end {
                // The same cover and bars as in the card.
                End::Art => (
                    "cover".into(),
                    match (track, &app) {
                        (Some(track), _) => cover_of(track),
                        (None, Some((_, Some(icon)))) => icon.display().to_string(),
                        _ => String::new(),
                    },
                ),
                End::Meter => ("meter".into(), String::new()),
                end => (format!("rest.{end:?}"), String::new()),
            };
            part(name, face, shown(end))
        };
        div()
            .flex()
            .flex_none()
            .h(px(PILL_HEIGHT))
            .min_w(px(LEAST))
            .items_center()
            .justify_center()
            .px(px(S3))
            .children(lead.map(|end| div().flex_none().mr(px(S2)).child(named(end))))
            .child(space(before))
            .child(clock)
            .children(mic.map(|dot| div().flex_none().ml(px(S1)).child(part("mic", seen, dot))))
            .child(space(after))
            .children(trail.map(|end| div().flex_none().ml(px(S2)).child(named(end))))
    }
}

impl Render for PillView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A drag that ends says nothing of the pointer: it is taken to have
        // left, and the next move over the island opens it again.
        let dragging = self.model.read(cx).dragging.is_some();
        if std::mem::replace(&mut self.dragging, dragging) && !dragging {
            (self.hovered, self.leaving) = (false, false);
            self.carries.clear();
            // Not while the model's change is being drawn.
            let model = self.model.clone();
            cx.defer(move |cx| model.update(cx, |model, _| model.peek_held = false));
        }
        // What its card shows can end, or start, under the pointer.
        let pages = self.pages(cx);
        let page = self.page.filter(|page| pages.contains(page));
        if let Some(page) = page.or(pages.first().copied()).filter(|_| self.hovered)
            && self.page != Some(page)
        {
            self.page = Some(page);
            self.follow(cx);
        }
        let model = self.model.read(cx);
        let levels = model.audio.read(cx).0;
        let accent = color(model.state.accent);
        let Some(monitor) = model.state.monitors.iter().find(|m| m.name == self.monitor) else {
            return div();
        };
        // The master: the clock, and whatever the moment needs.
        let stack: Vec<&Notice> = (model.peek.iter())
            .filter_map(|id| model.shelf.shown.iter().find(|n| n.id == *id))
            .collect();
        self.open = false;
        let takes = model
            .dragging
            .filter(|what| !model.taking && monitor.focused && *what != Carried::Other);
        let (content, key) = if let Some(what) = takes {
            (self.drop_place(what, accent, cx), Some("hold".to_string()))
        } else if let Some(now) = model.flash.as_ref().filter(|_| monitor.focused) {
            (flash(now), Some("flash".to_string()))
        } else if let Some(top) = stack.first().filter(|_| monitor.focused) {
            let more = stack.len() - 1;
            if self.hovered && more > 0 {
                (fanned(&stack, &self.model, accent), Some(format!("stack-{}", top.id)))
            } else {
                let card = grown(top, more, &self.model, accent);
                let card = div().child(part(format!("notice.{}", top.id), "", card));
                let card =
                    card.children((more > 0).then(|| part("lip", more.to_string(), lip(more))));
                (card, Some(format!("notice-{}", top.id)))
            }
        } else if self.over {
            return div();
        } else if !pages.is_empty() && self.hovered {
            self.open = true;
            // Never narrower than it was when the pointer came: shrinking
            // from under the pointer on its edge would end the hover.
            let now = window.viewport_size().width;
            let scrub = self.place.map(|(at, long)| {
                let time = |secs: f32| {
                    let time = elapsed(Duration::from_secs_f32(secs.max(0.0)));
                    number(time).flex_none().text_size(px(CAPTION)).text_color(quiet())
                };
                let bar = ui::slider("scrub", at / long)
                    .name("Place in the track")
                    .on_change(cx.listener(|view, to: &f32, _, cx| view.seek(*to, cx)));
                let row = div().flex().items_center().gap(px(S2));
                row.child(time(at)).child(bar).child(time(long))
            });
            let at = self.page.and_then(|page| pages.iter().position(|p| *p == page));
            let (at, held) = (at.unwrap_or(0), cards::shelf(model));
            // The newest is at the end: that is what shows first.
            if pages[at] != Page::Held {
                self.held_seen = None;
            } else {
                let newest = held.first().map(|thing| thing.path.clone());
                if self.held_seen.as_ref() != Some(&newest) {
                    // The empty place after it, if there is one.
                    self.held.scroll_to_item(held.len().min(held::MOST - 1));
                    self.held_seen = Some(newest);
                }
            }
            let page = pages[at].card(model, &self.model, levels, accent, scrub, &self.held);
            let page = div().flex_1().min_w_0().child(page);
            let dots = (pages.len() > 1).then(|| self.dots(&pages, at, cx));
            let card = div().w(px(DROP_WIDTH)).min_w(now).flex().gap(px(S3)).px(px(S5));
            let card = card.py(px(S4)).child(page).children(dots);
            (card, Some(if self.leaving { "closing" } else { "open" }.to_string()))
        } else {
            // Its parts come in one by one, each under its own name.
            (self.rest(model, levels, accent, window), None)
        };
        if !self.open {
            self.held_seen = None;
        }
        // What is new comes in softly once the glass holds it; the controls
        // go before the glass shrinks.
        let content = match key.filter(|_| self.over || !ui::parts_move()) {
            None => content.into_any_element(),
            Some(key) => {
                let leaving = key == "closing";
                let ease = if key.starts_with("notice") {
                    // A drop flies up and grows into it: the words wait for the glass.
                    let late = |t: f32| ease_out_quint()(((t - 0.45) / 0.55).clamp(0.0, 1.0));
                    Animation::new(FADE * 2).with_easing(late)
                } else {
                    Animation::new(if leaving { CLOSE } else { FADE }).with_easing(ease_out_quint())
                };
                content
                    .with_animation(ElementId::Name(key.into()), ease, move |el, t| {
                        el.opacity(if leaving { 1.0 - t } else { t })
                    })
                    .into_any_element()
            }
        };
        let requests = model.requests.clone();
        // Only a real move counts: before any, the window thinks the
        // pointer sits at its corner, which is on the pill.
        let content = div()
            .id("master")
            .child(content)
            .on_drag_move(cx.listener(|view, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let files = view.model.read(cx).dragging == Some(Carried::Files);
                let paths = event.drag(cx).paths().to_vec();
                if files && view.carries != paths {
                    view.carries = paths;
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| view.scrolled(event, cx)))
            // Beside a place is on the first one: nothing is lost by it.
            .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                view.carries.clear();
                // A web page's picture says it is files too.
                let web = [Some(Carried::Picture), Some(Carried::Text)];
                if paths.paths().is_empty() || web.contains(&view.model.read(cx).dragged) {
                    return;
                }
                held::hold(paths.paths().to_vec(), cx);
            }))
            .on_mouse_move(cx.listener(|view, _: &gpui::MouseMoveEvent, _, cx| {
                if !view.hovered || view.leaving {
                    if !view.hovered {
                        // What is most pressing now, until it is turned.
                        view.page = None;
                        let pages = view.pages(cx);
                        view.page = pages.first().copied();
                        if pages.contains(&Page::Battery) {
                            // How long it lasts, as it is now.
                            crate::system::refresh(view.model.read(cx).tell.clone());
                        }
                    }
                    (view.hovered, view.leaving) = (true, false);
                    view.follow(cx);
                    view.model.update(cx, |model, cx| model.look_at_held(cx));
                    // The stack stays while the pointer is on it.
                    view.model.update(cx, |model, _| model.peek_held = true);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if *hovered || !view.hovered || view.leaving {
                    return;
                }
                // As it grows its surface moves under the pointer, which leaves
                // it for a moment: only a pointer that stays away closes it.
                view.leaving = true;
                cx.notify();
                cx.spawn(async move |view, cx| {
                    // cost: one wake, as the pill closes.
                    cx.background_executor().timer(CLOSE).await;
                    let _ = view.update(cx, |view, cx| {
                        if view.leaving {
                            (view.hovered, view.leaving) = (false, false);
                            view.model.update(cx, |model, _| model.peek_held = false);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }));
        let content = content.on_mouse_down(MouseButton::Right, move |_, _, _| {
            requests.act(Action::Notices);
        });
        div()
            .font_family(crate::theme::font())
            .size_full()
            .flex()
            .justify_center()
            // Its own height, not the surface's: the surface follows it.
            .items_start()
            .overflow_hidden()
            .text_size(px(BODY))
            .text_color(ink())
            .child(content)
            .child(ui::name_parts())
            .on_children_prepainted(|children, window, cx| {
                // The surface is exactly as big as what it shows: it grows
                // for a notice, and the glass grows with it.
                let Some(size) = children.first().map(|child| child.size) else { return };
                let (w, h) = (size.width.ceil(), size.height.ceil().max(px(PILL_HEIGHT)));
                let now = window.viewport_size();
                if (w - now.width).abs() >= px(1.0) || (h - now.height).abs() >= px(1.0) {
                    let to = Size::new(w, h);
                    window.defer(cx, move |window, _| window.resize(to));
                }
            })
    }
}

/// The app's own picture, or a bell on a tile of the same shape.
fn picture(notice: &Notice, size: f32, tone: gpui::Hsla) -> gpui::AnyElement {
    let rounded = px(size * 0.22);
    let bell = move || {
        let tile = div().size(px(size)).flex_none().rounded(rounded).bg(well());
        tile.flex()
            .items_center()
            .justify_center()
            .child(icon(icons::BELL, ICON_SMALL, tone))
            .into_any_element()
    };
    let source: gpui::ImageSource = match &notice.icon {
        Some(Icon::File(path)) => path.clone().into(),
        Some(Icon::Pixels(image)) => image.clone().into(),
        _ => return bell(),
    };
    let picture = ui::picture(source).size(px(size)).flex_none().rounded(rounded);
    picture.with_fallback(bell).into_any_element()
}

/// A thin bar for how far along it is.
fn progress(notice: &Notice, urgent: bool) -> Option<Div> {
    let done = f32::from(notice.progress?) / 100.0;
    let fill = if urgent { ui::Fill::Alarm } else { ui::Fill::Accent };
    Some(div().mt(px(S1)).child(ui::Progress::bar(done).thin().on_glass().fill(fill)))
}

/// The actions that get a button. The one called `default` is the click.
fn buttons(notice: &Notice) -> impl Iterator<Item = &(String, String)> {
    notice.actions.iter().filter(|(key, _)| key != "default").take(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_counts_minutes_and_seconds() {
        assert_eq!(elapsed(Duration::from_secs(0)), "0:00");
        assert_eq!(elapsed(Duration::from_millis(65_900)), "1:05");
        assert_eq!(elapsed(Duration::from_secs(3725)), "62:05");
    }
}
