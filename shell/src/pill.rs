//! The pill at rest, and the drop below it.

use gpui::{
    Context, Div, Entity, FontWeight, MouseButton, SharedString, Size, Subscription, Window, div,
    prelude::*, px, relative,
};
use jelly_core::desktop::Action;

use crate::{
    Model,
    device::{Battery, Flash},
    notices::{Closed, Icon, Notice, Urgency},
    theme::{
        BODY, CAPTION, ICON, ICON_LARGE, ICON_SMALL, LABEL, PILL_HEIGHT, S1, S2, S3, S4, S5, S6,
        alarm, chosen, color, faint, icon, icons, ink, lit, pressed, quiet, wave, well,
    },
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
    /// The pointer is on it: what plays opens into its controls.
    hovered: bool,
    _seen: Subscription,
    _heard: Subscription,
}

impl PillView {
    pub fn new(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let heard = cx.observe(&model.read(cx).audio.clone(), |_, _, cx| cx.notify());
        PillView { model, monitor, hovered: false, _seen: seen, _heard: heard }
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
        div()
            .id("bubble")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(crate::theme::meter(levels, accent, 18.0))
            .on_click(move |_, _, cx| {
                use jelly_core::desktop::Adjust;
                toggle.update(cx, |model, _| model.adjust(Adjust::PlayPause));
            })
    }
}

/// A vessel that is as full as the battery.
fn battery(battery: Battery, accent: gpui::Hsla) -> impl IntoElement {
    let low = battery.level <= 0.15 && !battery.charging;
    let fill = if low {
        alarm()
    } else if battery.charging {
        accent
    } else {
        ink().opacity(0.8)
    };
    div()
        .w(px(24.0))
        .h(px(12.0))
        .p(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(quiet())
        .child(div().h_full().w(relative(battery.level.clamp(0.08, 1.0))).rounded_full().bg(fill))
}

fn flash(flash: &Flash, accent: gpui::Hsla) -> Div {
    let row = div().flex().flex_none().h(px(PILL_HEIGHT)).items_center().gap(px(S3)).px(px(S4));
    let row = row.child(icon(flash.icon, ICON, accent));
    let row = match flash.level {
        Some(level) => row.child(wave(level, accent).w(px(150.0)).h(px(16.0))),
        None => row,
    };
    let text = div().min_w(px(26.0)).text_right().child(SharedString::from(flash.text.clone()));
    row.child(text)
}

/// The pill grown into a notice: who, what, and what can be done.
fn grown(notice: &Notice, model: &Entity<Model>, accent: gpui::Hsla) -> Div {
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
        .items_center()
        .gap(px(S2))
        .child(picture(notice, ICON_SMALL, tone))
        .child(div().text_size(px(CAPTION)).text_color(quiet()).child(short(&notice.app, 24)));
    let title = div().font_weight(FontWeight::SEMIBOLD).truncate().child(short(&notice.title, 60));
    let body = div()
        .text_size(px(LABEL))
        .line_height(px(LINE))
        .text_color(quiet())
        .line_clamp(2)
        .child(SharedString::from(notice.body.clone()));
    let mut choices = div().flex().gap(px(S2)).pt(px(S1));
    for (nth, (key, name)) in buttons(notice).enumerate() {
        let choose = close(Some(key.clone()));
        choices = choices.child(
            div()
                .id(("peek-choice", nth))
                .px(px(S3))
                .h(px(26.0))
                .flex()
                .items_center()
                .rounded_full()
                .bg(well())
                .hover(|b| b.bg(lit()))
                .active(|b| b.bg(pressed()))
                .text_size(px(LABEL))
                .child(SharedString::from(name.clone()))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    choose(cx);
                }),
        );
    }
    let click = close(default.then(|| "default".into()));
    let away = close(None);
    let card = div()
        .id("peek")
        .w(px(DROP_WIDTH))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(S5))
        .py(px(S3))
        .child(head)
        .child(title)
        .child(body)
        .children(progress(notice, tone))
        .when(buttons(notice).next().is_some(), |d| d.child(choices))
        .on_click(move |_, _, cx| click(cx))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| away(cx));
    div().child(card)
}

/// The pill grown into what plays: its name, who, and the buttons.
fn playing(
    track: &crate::media::Track,
    levels: crate::audio::Levels,
    model: &Entity<Model>,
    accent: gpui::Hsla,
) -> Div {
    use jelly_core::desktop::Adjust;
    let button = |id: &'static str, picture: &'static [u8], what: Adjust, big: bool| {
        let model = model.clone();
        let size = if big { 44.0 } else { 36.0 };
        div()
            .id(id)
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .when(big, |b| b.bg(well()))
            .hover(|b| b.bg(lit()))
            .active(|b| b.bg(pressed()))
            .cursor_pointer()
            .child(icon(picture, if big { ICON_LARGE } else { ICON }, ink()))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                model.update(cx, |model, _| model.adjust(what));
            })
    };
    let toggle = if track.playing { icons::PAUSE } else { icons::PLAY };
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(short(&track.title, 40)))
        .child(
            div()
                .text_size(px(CAPTION))
                .text_color(quiet())
                .truncate()
                .child(short(&track.artist, 40)),
        );
    div().child(
        div()
            .w(px(380.0))
            .flex()
            .flex_col()
            .gap(px(S2))
            .px(px(S5))
            .py(px(S3))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(words)
                    .child(crate::theme::meter(levels, accent, 22.0)),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .items_center()
                    .gap(px(S4))
                    .child(button("previous", icons::PREVIOUS, Adjust::PreviousTrack, false))
                    .child(button("play", toggle, Adjust::PlayPause, true))
                    .child(button("next", icons::NEXT, Adjust::NextTrack, false)),
            ),
    )
}

fn short(text: &str, most: usize) -> SharedString {
    if text.chars().count() <= most {
        return text.to_string().into();
    }
    let cut: String = text.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end()).into()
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
        let peek = model.peek.and_then(|id| model.shelf.shown.iter().find(|n| n.id == id));
        let content = if let Some(now) = model.flash.as_ref().filter(|_| monitor.focused) {
            flash(now, accent)
        } else if let Some(notice) = peek.filter(|_| monitor.focused) {
            grown(notice, &self.model, accent)
        } else if let Some(track) = model.track.as_ref().filter(|_| self.hovered) {
            // Never narrower than it was when the pointer came: a long title
            // makes the pill at rest wider than its controls, and shrinking
            // from under the pointer on its edge would end the hover.
            let now = window.viewport_size().width;
            playing(track, levels, &self.model, accent).min_w(now).flex().justify_center()
        } else {
            let row =
                div().flex().flex_none().h(px(PILL_HEIGHT)).items_center().gap(px(S3)).px(px(S4));
            let playing = model.track.as_ref().filter(|track| track.playing);
            let row = row.children(playing.map(|track| {
                let words = div().text_color(quiet()).child(short(&track.title, 28));
                let note = crate::theme::meter(levels, accent, 16.0);
                div().flex().items_center().gap(px(S2)).child(note).child(words)
            }));
            let row = row.children((model.state.deck > 0).then(|| {
                let count = SharedString::from(model.state.deck.to_string());
                let cards = icon(icons::DECK, ICON_SMALL, quiet());
                div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(quiet())
                    .child(cards)
                    .child(count)
            }));
            // What came and is not dealt with: a bell and how many.
            let waiting = model.shelf.shown.len();
            let row = row.children((waiting > 0).then(|| {
                let tone = if model.shelf.shown.iter().any(|n| n.urgency == Urgency::Critical) {
                    alarm()
                } else {
                    accent
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(S1))
                    .text_color(quiet())
                    .child(icon(icons::BELL, ICON_SMALL, tone))
                    .child(SharedString::from(waiting.to_string()))
            }));
            // Like a phone: a dot while something listens.
            let row = row.when(model.listening, |row| {
                row.child(div().size(px(8.0)).rounded_full().bg(gpui::rgb(0xff9f0a)))
            });
            // A red one while an app sees the screen; a click stops it.
            let row = row.when(!model.shared.is_empty(), |row| {
                let sharing = model.sharing.clone();
                row.child(
                    div()
                        .id("sharing")
                        .h(px(S6))
                        .pl(px(S2))
                        .pr(px(S1))
                        .flex()
                        .items_center()
                        .gap(px(S1))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(chosen(alarm()))
                        .hover(|b| b.bg(alarm().opacity(0.38)))
                        .text_size(px(CAPTION))
                        .child(div().size(px(S2)).rounded_full().bg(alarm()))
                        .child("Sharing")
                        .child(icon(icons::CLOSE, 12.0, ink()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, _| sharing.stop_all()),
                )
            });
            // The same while an app takes or sends keys and pointer.
            let row = row.when(model.inputs_on, |row| {
                let inputs = model.inputs.clone();
                row.child(
                    div()
                        .id("inputs")
                        .h(px(S6))
                        .pl(px(S2))
                        .pr(px(S1))
                        .flex()
                        .items_center()
                        .gap(px(S1))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(chosen(alarm()))
                        .hover(|b| b.bg(alarm().opacity(0.38)))
                        .text_size(px(CAPTION))
                        .child(div().size(px(S2)).rounded_full().bg(alarm()))
                        .child("Keyboard")
                        .child(icon(icons::CLOSE, 12.0, ink()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, _, _| inputs.stop_all()),
                )
            });
            let low = model.battery.filter(|b| b.level <= 0.15 && !b.charging);
            let row = row.children(low.map(|now| battery(now, accent)));
            let requests = model.requests.clone();
            let clock =
                div().id("clock").font_weight(FontWeight::SEMIBOLD).child(model.clock.clone());
            // A click on the master opens the launcher; right click the notices.
            row.child(clock.on_click(move |_, _, _| requests.act(Action::Launcher)))
        };
        let requests = model.requests.clone();
        // Only a real move counts: before any, the window thinks the
        // pointer sits at its corner, which is on the pill.
        let content = div()
            .id("master")
            .child(content)
            .on_mouse_move(cx.listener(|view, _: &gpui::MouseMoveEvent, _, cx| {
                if !view.hovered {
                    view.hovered = true;
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !hovered && view.hovered {
                    view.hovered = false;
                    cx.notify();
                }
            }));
        let content = content.on_mouse_down(MouseButton::Right, move |_, _, _| {
            requests.act(Action::Notices);
        });
        div()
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
}

impl DropView {
    pub fn new(model: Entity<Model>, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        DropView { model, _seen: seen }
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

/// The app's own picture, or a bell.
fn picture(notice: &Notice, size: f32, tone: gpui::Hsla) -> gpui::AnyElement {
    let source: gpui::ImageSource = match &notice.icon {
        Some(Icon::File(path)) => path.clone().into(),
        Some(Icon::Pixels(image)) => image.clone().into(),
        _ => return icon(icons::BELL, size, tone).into_any_element(),
    };
    let rounded = px(size / 4.0);
    let bell = move || icon(icons::BELL, size, tone).into_any_element();
    let picture = gpui::img(source).size(px(size)).flex_none().rounded(rounded);
    picture.with_fallback(bell).into_any_element()
}

/// A thin bar for how far along it is.
fn progress(notice: &Notice, tone: gpui::Hsla) -> Option<Div> {
    let done = f32::from(notice.progress?) / 100.0;
    let bar = div().h(px(3.0)).w(relative(done)).rounded_full().bg(tone);
    Some(div().mt(px(S1)).h(px(3.0)).w_full().rounded_full().bg(faint()).child(bar))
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
            .size_full()
            .overflow_hidden()
            .text_size(px(BODY))
            .line_height(px(20.0))
            .text_color(ink());
        if model.shelf.shown.is_empty() {
            let now = model.flash.as_ref().map(|now| flash(now, accent));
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
            let words = words.children(progress(notice, tone));
            let mut choices = div().flex().gap(px(S2)).pt(px(S2));
            let mut any = false;
            for (nth, (key, name)) in buttons(notice).enumerate() {
                any = true;
                let choose = close(Some(key.clone()));
                choices = choices.child(
                    div()
                        .id(("choice", at * 10 + nth))
                        .px(px(S3))
                        .h(px(26.0))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(well())
                        .hover(|choice| choice.bg(lit()))
                        .active(|choice| choice.bg(pressed()))
                        .text_size(px(LABEL))
                        .child(SharedString::from(name.clone()))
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
                .child(div().pt(px(1.0)).child(picture(notice, ICON, tone)))
                .child(words.children(any.then_some(choices)))
                .on_click(move |_, _, cx| click(cx))
                .on_mouse_down(MouseButton::Right, move |_, _, cx| away(cx))
        };
        all.flex().flex_col().children(model.shelf.shown.iter().enumerate().map(row))
    }
}
