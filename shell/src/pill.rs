//! The pill at rest, and the drop below it.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, ElementId, Entity, FontWeight, MouseButton,
    SharedString, Size, Subscription, Window, div, ease_out_quint, prelude::*, px, relative,
};
use jelly_core::desktop::Action;

use crate::{
    Model,
    device::{Battery, Flash},
    notices::{Closed, Icon, Notice, Urgency},
    theme::{
        BODY, CAPTION, CARD_RADIUS, ICON, ICON_SMALL, LABEL, PILL_HEIGHT, S1, S2, S3, S4, S5, S6,
        alarm, color, icon, icons, ink, quiet, recording, remote, rule, tabular, well,
    },
    ui::{self, Beat, Meter},
};

pub const DROP_WIDTH: f32 = 400.0;
/// With one line of text, and for every further one.
const NOTICE_HEIGHT: f32 = 62.0;
const LINE: f32 = 18.0;
const ACTIONS_HEIGHT: f32 = 34.0;
/// The bar for how far along it is, with its gap.
const BAR: f32 = 8.0;

pub struct PillView {
    model: Entity<Model>,
    monitor: String,
    /// The pointer is on it: what goes on opens into its controls.
    hovered: bool,
    /// The pointer left: the controls fade before the pill shrinks.
    leaving: bool,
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
        let ticks = cx.observe(&model.read(cx).share_clock.clone(), |_, _, cx| cx.notify());
        let (hovered, leaving) = (false, false);
        PillView { model, monitor, hovered, leaving, _seen: seen, _heard: heard, _ticks: ticks }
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
/// Sides of the clock this near in width are made equal, so it stays in the
/// middle.
const NEAR: f32 = 12.0;
/// Across: the microphone's dot, a cover and the battery.
const DOT: f32 = 6.0;
const COVER: f32 = 20.0;
const BATTERY: f32 = 24.0;

/// What sits at an end of the pill at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// The screen is seen: a red dot, and for how long.
    Recording,
    Elapsed,
    /// Another computer has the keys.
    Keyboard,
    Art,
    Meter,
    /// A critical notice waits.
    Critical,
    Deck,
    Battery,
}

/// What goes on, for the ends of the pill.
#[derive(Clone, Copy, Default)]
struct Going {
    sharing: bool,
    remote: bool,
    playing: bool,
    art: bool,
    critical: bool,
    deck: bool,
    low: bool,
}

/// One thing at each end, the most pressing first: a share, then remote
/// keys, then music; then a critical notice, the deck and a low battery.
fn ends(now: Going) -> (Option<End>, Option<End>) {
    let lead = if now.sharing {
        Some(End::Recording)
    } else if now.remote {
        Some(End::Keyboard)
    } else if now.playing {
        Some(if now.art { End::Art } else { End::Meter })
    } else {
        None
    };
    let trail = if now.sharing {
        Some(End::Elapsed)
    } else if now.playing && lead != Some(End::Meter) {
        Some(End::Meter)
    } else if now.critical {
        Some(End::Critical)
    } else if now.deck {
        Some(End::Deck)
    } else if now.low {
        Some(End::Battery)
    } else {
        None
    };
    (lead, trail)
}

/// The room to add before and after the clock, for what is on either side of
/// it: about as wide as each other, they are made equal; otherwise none, and
/// the clock slides a little.
fn evened(before: f32, after: f32) -> (f32, f32) {
    if (before - after).abs() > NEAR {
        return (0.0, 0.0);
    }
    let most = before.max(after);
    (most - before, most - after)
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

/// A part of the pill at rest, which fades in when it comes. Under its own
/// name, so that what was there already does not fade with it.
fn part(name: impl Into<SharedString>, what: impl IntoElement) -> AnyElement {
    let ease = Animation::new(FADE).with_easing(ease_out_quint());
    let part = div().flex_none().child(what);
    part.with_animation(ElementId::Name(name.into()), ease, |el, t| el.opacity(t))
        .into_any_element()
}

/// `m:ss`, as a phone counts a call.
pub fn elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub fn dot(size: f32, tone: gpui::Hsla) -> Div {
    div().size(px(size)).flex_none().rounded_full().bg(tone)
}

/// A number that changes in place: semibold, every digit as wide.
pub fn number(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).font_features(tabular()).child(text.into())
}

/// The track's cover, rounded as an app icon is, or `instead`.
fn art(
    track: &crate::media::Track,
    size: f32,
    instead: impl Fn() -> AnyElement + 'static,
) -> AnyElement {
    let Some(path) = track.art.clone() else { return instead() };
    let picture = gpui::img(path).size(px(size)).flex_none().rounded(px(size * 0.22));
    picture.with_fallback(instead).into_any_element()
}

/// An app that plays sound while no music does: a game, a call. Shown
/// only while it is heard and the visualizer is on; named and pictured as
/// installed when it can be found.
fn app_sound(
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
fn app_icon(
    icon: Option<std::path::PathBuf>,
    size: f32,
    instead: impl Fn() -> AnyElement + 'static,
) -> AnyElement {
    let Some(path) = icon else { return instead() };
    gpui::img(path).size(px(size)).flex_none().with_fallback(instead).into_any_element()
}

/// A vessel that is as full as the battery.
fn battery(battery: Battery, accent: gpui::Hsla) -> impl IntoElement {
    let low = battery.level <= 0.15 && !battery.charging;
    let fill = if low {
        alarm()
    } else if battery.charging {
        accent
    } else {
        crate::theme::soft_ink()
    };
    // one-off: a drawing of a battery, not a control.
    div()
        .w(px(BATTERY))
        .h(px(12.0))
        .p(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(quiet())
        .child(div().h_full().w(relative(battery.level.clamp(0.08, 1.0))).rounded_full().bg(fill))
}

/// A glyph and how far the level goes, in one straight line; or the words.
fn flash(flash: &Flash) -> Div {
    let row = div().flex().flex_none().h(px(PILL_HEIGHT)).items_center().gap(px(S3)).px(px(S4));
    let row = row.child(icon(flash.icon, ICON, ink()));
    match flash.level {
        Some(level) => {
            let bar = ui::Progress::bar(level).on_glass().fill(ui::Fill::Ink);
            row.child(div().w(px(120.0)).child(bar))
        }
        None => row.child(SharedString::from(flash.text.clone())),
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
        card.when(at > 0, |card| card.border_t_1().border_color(rule()))
    });
    let rest = stack.len().saturating_sub(SHOWN);
    let rest = (rest > 0).then(|| {
        let words = SharedString::from(format!("{rest} more in the notices"));
        div().pb(px(S3)).text_size(px(CAPTION)).text_color(quiet()).text_center().child(words)
    });
    div().flex().flex_col().children(cards).children(rest)
}

/// One activity, opened: what it is, and the button that ends it.
fn activity(
    id: &'static str,
    lead: impl IntoElement,
    what: &'static str,
    since: Option<String>,
    stop: impl Fn() + 'static,
) -> Div {
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_baseline()
        .gap(px(S2))
        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(what))
        .children(since.map(|since| number(since).text_color(quiet())));
    div()
        .flex()
        .items_center()
        .gap(px(S3))
        .child(div().size(px(ICON)).flex_none().flex().items_center().justify_center().child(lead))
        .child(words)
        .child(ui::Button::stop(id, "Stop").on_click(move |_, _, cx| {
            cx.stop_propagation();
            stop();
        }))
}

/// The pill opened under the pointer: every activity, one row each, and
/// what plays with its buttons.
fn opened(
    model: &Model,
    entity: &Entity<Model>,
    levels: crate::audio::Levels,
    accent: gpui::Hsla,
) -> Div {
    use jelly_core::desktop::Adjust;
    let mut card = div().w(px(DROP_WIDTH)).flex().flex_col().gap(px(S3)).px(px(S5)).py(px(S4));
    if !model.shared.is_empty() {
        let sharing = model.sharing.clone();
        let since = model.shared_since.map(|since| elapsed(since.elapsed()));
        let stop = move || sharing.stop_all();
        card = card.child(activity(
            "stop-sharing",
            dot(8.0, recording()),
            "Sharing your screen",
            since,
            stop,
        ));
    }
    if model.inputs_on {
        let inputs = model.inputs.clone();
        let keys = icon(icons::KEYBOARD, ICON, remote());
        let stop = move || inputs.stop_all();
        card = card.child(activity(
            "stop-inputs",
            keys,
            "Another computer controls this one",
            None,
            stop,
        ));
    }
    // An app's sound has no buttons: what it is, and that it plays.
    if let Some((name, picture)) = app_sound(model, &levels) {
        let still = move || {
            let well = div().size(px(52.0)).rounded(px(CARD_RADIUS)).bg(well());
            well.flex()
                .items_center()
                .justify_center()
                .child(Meter::music(levels, accent).beat(Beat::Art))
                .into_any_element()
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(short(&name, 40)))
            .child(div().text_color(quiet()).child("Playing"));
        let about = div()
            .flex()
            .items_center()
            .gap(px(S3))
            .child(app_icon(picture, 52.0, still))
            .child(words)
            .child(Meter::music(levels, accent).beat(Beat::Art));
        return card.child(about);
    }
    let Some(track) = &model.track else { return card };
    let button = |id: &'static str, picture: &'static [u8], name: &'static str, what, size: f32| {
        let model = entity.clone();
        let glyph = div().p(px(4.0)).child(icon(picture, size, ink()));
        // one-off: a bare glyph larger than a button's; its jelly reaches a
        // little past it, in room it gives back.
        let button = ui::Pressable::bare(id, name)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                model.update(cx, |model, _| model.adjust(what));
            })
            .child(glyph);
        div().flex_none().m(px(-4.0)).child(button)
    };
    let toggle = if track.playing { icons::PAUSE } else { icons::PLAY };
    let still = move || {
        let well = div().size(px(52.0)).rounded(px(CARD_RADIUS)).bg(well());
        well.flex()
            .items_center()
            .justify_center()
            .child(Meter::music(levels, accent).beat(Beat::Art))
            .into_any_element()
    };
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(short(&track.title, 40)))
        .child(div().text_color(quiet()).truncate().child(short(&track.artist, 40)));
    let about = div()
        .flex()
        .items_center()
        .gap(px(S3))
        .child(art(track, 52.0, still))
        .child(words)
        .child(Meter::music(levels, accent).beat(Beat::Art));
    let buttons = div()
        .flex()
        .justify_center()
        .items_center()
        .gap(px(S6))
        .child(button("previous", icons::PREVIOUS, "Previous", Adjust::PreviousTrack, 22.0))
        .child(button("play", toggle, "Play or pause", Adjust::PlayPause, 28.0))
        .child(button("next", icons::NEXT, "Next", Adjust::NextTrack, 22.0));
    card.child(about).child(buttons)
}

fn short(text: &str, most: usize) -> SharedString {
    if text.chars().count() <= most {
        return text.to_string().into();
    }
    let cut: String = text.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end()).into()
}

impl PillView {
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
        let low = model.battery.filter(|b| b.level <= 0.15 && !b.charging);
        let now = Going {
            sharing: !model.shared.is_empty(),
            remote: model.inputs_on,
            playing: track.is_some() || app.is_some(),
            art: match track {
                Some(track) => track.art.is_some(),
                None => app.as_ref().is_some_and(|(_, icon)| icon.is_some()),
            },
            critical: model.shelf.shown.iter().any(|n| n.urgency == Urgency::Critical),
            deck: model.state.deck > 0,
            low: low.is_some(),
        };
        let (lead, trail) = ends(now);
        let shown = |end: End| -> AnyElement {
            match end {
                End::Recording => dot(8.0, recording()).into_any_element(),
                End::Elapsed => {
                    let since = model.shared_since.map(|since| since.elapsed()).unwrap_or_default();
                    number(elapsed(since)).text_color(recording()).into_any_element()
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
                End::Deck => div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(quiet())
                    .child(icon(icons::DECK, ICON_SMALL, quiet()))
                    .child(number(model.state.deck.to_string()))
                    .into_any_element(),
                End::Battery => match low {
                    Some(now) => battery(now, accent).into_any_element(),
                    None => div().into_any_element(),
                },
            }
        };
        let wide = |end: End| match end {
            End::Recording => 8.0,
            End::Elapsed => {
                let since = model.shared_since.map(|since| since.elapsed()).unwrap_or_default();
                number_width(elapsed(since), window)
            }
            End::Keyboard => ICON_SMALL,
            End::Art => COVER,
            End::Meter => Beat::Glyph.width(),
            End::Critical => DOT,
            End::Deck => ICON_SMALL + S1 + number_width(model.state.deck.to_string(), window),
            End::Battery => BATTERY,
        };
        // Like a phone: a dot while something listens. It is the clock's own.
        let mic = model.listening.then(|| dot(DOT, crate::theme::microphone()));
        let before = lead.map_or(0.0, |end| wide(end) + S2);
        let after =
            trail.map_or(0.0, |end| S2 + wide(end)) + if mic.is_some() { S1 + DOT } else { 0.0 };
        let (before, after) = evened(before, after);
        let room = |wide: f32| div().flex_none().w(px(wide));
        let requests = model.requests.clone();
        let clock = number(model.clock.clone()).id("clock");
        // A click on the clock opens the launcher; right click the notices.
        let clock = clock.on_click(move |_, _, _| requests.act(Action::Launcher));
        let named = |end: End| part(format!("rest-{end:?}"), shown(end));
        div()
            .flex()
            .flex_none()
            .h(px(PILL_HEIGHT))
            .min_w(px(LEAST))
            .items_center()
            .justify_center()
            .px(px(S3))
            .children(lead.map(|end| div().flex_none().mr(px(S2)).child(named(end))))
            .child(room(before))
            .child(part("rest-clock", clock))
            .children(mic.map(|dot| div().flex_none().ml(px(S1)).child(part("rest-mic", dot))))
            .child(room(after))
            .children(trail.map(|end| div().flex_none().ml(px(S2)).child(named(end))))
    }
}

impl Render for PillView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let going = model.track.is_some()
            || app_sound(model, &levels).is_some()
            || !model.shared.is_empty()
            || model.inputs_on;
        let (content, key) = if let Some(now) = model.flash.as_ref().filter(|_| monitor.focused) {
            (flash(now), Some("flash".to_string()))
        } else if let Some(top) = stack.first().filter(|_| monitor.focused) {
            let more = stack.len() - 1;
            if self.hovered && more > 0 {
                (fanned(&stack, &self.model, accent), Some(format!("stack-{}", top.id)))
            } else {
                let card = grown(top, more, &self.model, accent).child(lip(more));
                (card, Some(format!("notice-{}", top.id)))
            }
        } else if going && self.hovered {
            // Never narrower than it was when the pointer came: shrinking
            // from under the pointer on its edge would end the hover.
            let now = window.viewport_size().width;
            let card = opened(model, &self.model, levels, accent).min_w(now);
            (card, Some(if self.leaving { "closing" } else { "open" }.to_string()))
        } else {
            // Its parts come in one by one, each under its own name.
            (self.rest(model, levels, accent, window), None)
        };
        // What is new comes in softly once the glass holds it; the controls
        // go before the glass shrinks.
        let content = match key {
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
            .on_mouse_move(cx.listener(|view, _: &gpui::MouseMoveEvent, _, cx| {
                if !view.hovered || view.leaving {
                    (view.hovered, view.leaving) = (true, false);
                    // The stack stays while the pointer is on it.
                    view.model.update(cx, |model, _| model.peek_held = true);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if *hovered || !view.hovered || view.leaving {
                    return;
                }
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

pub struct DropView {
    model: Entity<Model>,
    _seen: Subscription,
    _ticks: Subscription,
}

impl DropView {
    pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let ticks = cx.observe(&model.read(cx).share_clock.clone(), |_, _, cx| cx.notify());
        DropView { model, _seen: seen, _ticks: ticks }
    }

    /// What it needs. 0: nothing to show.
    pub fn height(model: &Model) -> f32 {
        // The pill shows them itself, unless a fullscreen window covers it.
        if !model.covered() {
            return 0.0;
        }
        if model.shelf.shown.is_empty() {
            return if model.flash.is_some() && model.covered() { PILL_HEIGHT + 10.0 } else { 0.0 };
        }
        model.shelf.shown.iter().map(notice_height).sum()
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
    let picture = gpui::img(source).size(px(size)).flex_none().rounded(rounded);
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

fn notice_height(notice: &Notice) -> f32 {
    // ponytail: counts letters, about 46 fit. Measure the text if it clips.
    let more = if notice.body.chars().count() > 44 { LINE } else { 0.0 };
    let more = more + if notice.progress.is_some() { BAR } else { 0.0 };
    NOTICE_HEIGHT + more + if buttons(notice).next().is_some() { ACTIONS_HEIGHT } else { 0.0 }
}

impl Render for DropView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let accent = color(model.state.accent);
        let all = div()
            .font_family(crate::theme::font())
            .size_full()
            .overflow_hidden()
            .text_size(px(BODY))
            .line_height(px(20.0))
            .text_color(ink());
        if model.shelf.shown.is_empty() {
            let now = model.flash.as_ref().map(flash);
            return all.flex().justify_center().children(now);
        }
        let row = |(at, notice): (usize, &Notice)| {
            let id = notice.id;
            let close = |action: Option<String>| {
                let model = self.model.clone();
                move |cx: &mut gpui::App| {
                    let action = action.clone();
                    model.update(cx, |model, cx| {
                        model.close_notice(id, action, Closed::Dismissed, cx);
                    });
                }
            };
            let default = notice.actions.iter().any(|(key, _)| key == "default");
            let click = close(default.then(|| "default".into()));
            let away = close(None);
            let tone = if notice.urgency == Urgency::Critical { alarm() } else { accent };
            let head = div().flex().items_baseline().gap(px(S2)).child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(short(&notice.title, 80)),
            );
            let head = head.child(
                div()
                    .flex_none()
                    .text_size(px(CAPTION))
                    .text_color(quiet())
                    .child(short(&notice.app, 18)),
            );
            let body = div().text_color(quiet()).text_size(px(LABEL)).line_height(px(LINE));
            let body = body.line_clamp(2);
            let words = div().flex_1().min_w_0().flex().flex_col().gap(px(1.0));
            let words =
                words.child(head).child(body.child(SharedString::from(notice.body.clone())));
            let words = words.children(progress(notice, notice.urgency == Urgency::Critical));
            let mut choices = div().flex().gap(px(S2)).pt(px(S2));
            let mut any = false;
            for (nth, (key, name)) in buttons(notice).enumerate() {
                any = true;
                let choose = close(Some(key.clone()));
                choices = choices.child(
                    ui::Button::new(("choice", at * 10 + nth), name.clone())
                        .size(ui::Size::Small)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            choose(cx);
                        }),
                );
            }
            div()
                .id(("notice", id as usize))
                .h(px(notice_height(notice)))
                .flex()
                .gap(px(S3))
                .px(px(S4))
                .py(px(10.0))
                .child(div().pt(px(1.0)).child(picture(notice, 28.0, tone)))
                .child(words.children(any.then_some(choices)))
                .on_click(move |_, _, cx| click(cx))
                .on_mouse_down(MouseButton::Right, move |_, _, cx| away(cx))
        };
        all.flex().flex_col().children(model.shelf.shown.iter().enumerate().map(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_end_holds_the_most_pressing_thing() {
        let rest = Going::default();
        assert_eq!(ends(rest), (None, None), "at rest: only the clock");
        let music = Going { playing: true, ..rest };
        assert_eq!(ends(music), (Some(End::Meter), None));
        let cover = Going { art: true, ..music };
        assert_eq!(ends(cover), (Some(End::Art), Some(End::Meter)));
        let shared = Going { sharing: true, remote: true, ..cover };
        assert_eq!(ends(shared), (Some(End::Recording), Some(End::Elapsed)));
        let keys = Going { remote: true, ..music };
        assert_eq!(ends(keys), (Some(End::Keyboard), Some(End::Meter)), "music keeps its end");
        let all = Going { critical: true, deck: true, low: true, ..rest };
        assert_eq!(ends(all), (None, Some(End::Critical)));
        assert_eq!(ends(Going { deck: true, low: true, ..rest }), (None, Some(End::Deck)));
        assert_eq!(ends(Going { low: true, ..rest }), (None, Some(End::Battery)));
        assert_eq!(ends(Going { deck: true, ..music }), (Some(End::Meter), Some(End::Deck)));
    }

    #[test]
    fn the_clock_stays_in_the_middle_between_sides_about_as_wide() {
        assert_eq!(evened(0.0, 0.0), (0.0, 0.0), "alone");
        assert_eq!(evened(0.0, S1 + DOT), (S1 + DOT, 0.0), "the microphone does not move it");
        assert_eq!(evened(30.0, 24.0), (0.0, 6.0));
        assert_eq!(evened(28.0, 28.0 + NEAR), (NEAR, 0.0), "just near enough");
        assert_eq!(evened(28.0, 0.0), (0.0, 0.0), "one side only: nothing is reserved");
        assert_eq!(evened(16.0, 40.0), (0.0, 0.0));
    }

    #[test]
    fn a_share_counts_minutes_and_seconds() {
        assert_eq!(elapsed(Duration::from_secs(0)), "0:00");
        assert_eq!(elapsed(Duration::from_millis(65_900)), "1:05");
        assert_eq!(elapsed(Duration::from_secs(3725)), "62:05");
    }
}
