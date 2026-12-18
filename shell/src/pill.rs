//! The pill at rest, and the drop below it.

use gpui::{
    Context, Div, Entity, FontWeight, MouseButton, SharedString, Size, Subscription, Window, div,
    prelude::*, px, relative,
};
use jelly_core::{desktop::Action, ipc::Request};
use std::{cell::Cell, rc::Rc};

use crate::{
    Model,
    device::{Battery, Flash},
    notices::{Closed, Notice},
    theme::{PILL_HEIGHT, alarm, color, faint, icon, icons, ink, quiet, wave},
};

pub const DROP_WIDTH: f32 = 400.0;
/// With one line of text, and for every further one.
const NOTICE_HEIGHT: f32 = 62.0;
const LINE: f32 = 18.0;
const ACTIONS_HEIGHT: f32 = 34.0;

pub struct PillView {
    model: Entity<Model>,
    monitor: String,
    /// Where the compositor was last told the active workspace is.
    told: Rc<Cell<Option<Option<(f32, f32)>>>>,
    _seen: Subscription,
}

impl PillView {
    pub fn new(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        PillView { model, monitor, told: Rc::default(), _seen: seen }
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
        .rounded(px(6.0))
        .border_1()
        .border_color(quiet())
        .child(div().h_full().w(relative(battery.level.clamp(0.08, 1.0))).rounded(px(3.0)).bg(fill))
}

fn flash(flash: &Flash, accent: gpui::Hsla) -> Div {
    let row = div().flex().flex_none().h_full().items_center().gap(px(12.0)).px(px(18.0));
    let row = row.child(icon(flash.icon, 18.0, accent));
    let row = match flash.level {
        Some(level) => row.child(wave(level, accent).w(px(150.0)).h(px(16.0))),
        None => row,
    };
    let text = div().min_w(px(26.0)).text_right().child(SharedString::from(flash.text.clone()));
    row.child(text)
}

fn short(text: &str, most: usize) -> SharedString {
    if text.chars().count() <= most {
        return text.to_string().into();
    }
    let cut: String = text.chars().take(most - 1).collect();
    format!("{}…", cut.trim_end()).into()
}

impl Render for PillView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let accent = color(model.state.accent);
        let Some(monitor) = model.state.monitors.iter().find(|m| m.name == self.monitor) else {
            return div();
        };
        let (told, name, requests) =
            (self.told.clone(), self.monitor.clone(), model.requests.clone());
        let tell = move |at: Option<(f32, f32)>| {
            if told.get() != Some(at) {
                told.set(Some(at));
                requests.send(Request::Selector { monitor: name.clone(), at });
            }
        };
        let content = if let Some(now) = model.flash.as_ref().filter(|_| monitor.focused) {
            tell(None);
            flash(now, accent)
        } else {
            let requests = model.requests.clone();
            let workspaces = monitor.workspaces.iter().map(|number| {
                let (number, requests) = (*number, requests.clone());
                let active = number == monitor.workspace;
                let dot = div().id(("workspace", number as usize)).h(px(22.0)).min_w(px(22.0));
                let dot = dot.flex().items_center().justify_center().rounded(px(11.0));
                let dot = dot.child(SharedString::from(number.to_string()));
                // The compositor puts a lens of glass behind it.
                let dot = if active {
                    // Light, so it reads on the lens and while the lens comes.
                    dot.px(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(ink())
                } else {
                    dot.text_color(quiet()).hover(|dot| dot.bg(faint()))
                };
                dot.on_click(move |_, _, _| requests.act(Action::Workspace(number)))
            });
            let row = div().flex().flex_none().h_full().items_center().gap(px(14.0)).px(px(8.0));
            let active = monitor.workspaces.iter().position(|n| *n == monitor.workspace);
            let numbers = div().flex().items_center().gap(px(10.0)).children(workspaces);
            let numbers = numbers.on_children_prepainted(move |dots, _, _| {
                let dot = active.and_then(|at| dots.get(at));
                tell(dot.map(|dot| (f32::from(dot.origin.x), f32::from(dot.size.width))));
            });
            let row = row.child(numbers);
            let playing = model.track.as_ref().filter(|track| track.playing);
            let row = row.children(playing.map(|track| {
                let words = div().text_color(quiet()).child(short(&track.title, 28));
                let note = icon(icons::NOTE, 16.0, accent);
                div().flex().items_center().gap(px(5.0)).child(note).child(words)
            }));
            let row = row.children((model.state.deck > 0).then(|| {
                let count = SharedString::from(model.state.deck.to_string());
                let cards = icon(icons::DECK, 16.0, quiet());
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(quiet())
                    .child(cards)
                    .child(count)
            }));
            let row = row.children(model.battery.map(|now| battery(now, accent)));
            row.child(
                div().pr(px(8.0)).font_weight(FontWeight::SEMIBOLD).child(model.clock.clone()),
            )
        };
        div()
            .size_full()
            .flex()
            .justify_center()
            .overflow_hidden()
            .text_size(px(14.0))
            .text_color(ink())
            .child(content)
            .on_children_prepainted(|children, window, cx| {
                // The surface is exactly as wide as what it shows.
                let Some(wanted) = children.first().map(|child| child.size.width.ceil()) else {
                    return;
                };
                if (wanted - window.viewport_size().width).abs() >= px(1.0) {
                    let to = Size::new(wanted, px(PILL_HEIGHT));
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
        if model.notices.is_empty() {
            return if model.flash.is_some() && model.covered() { PILL_HEIGHT + 10.0 } else { 0.0 };
        }
        model.notices.iter().map(notice_height).sum()
    }
}

/// The actions that get a button. The one called `default` is the click.
fn buttons(notice: &Notice) -> impl Iterator<Item = &(String, String)> {
    notice.actions.iter().filter(|(key, _)| key != "default").take(3)
}

fn notice_height(notice: &Notice) -> f32 {
    // ponytail: counts letters, about 46 fit. Measure the text if it clips.
    let more = if notice.body.chars().count() > 44 { LINE } else { 0.0 };
    NOTICE_HEIGHT + more + if buttons(notice).next().is_some() { ACTIONS_HEIGHT } else { 0.0 }
}

impl Render for DropView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let accent = color(model.state.accent);
        let all = div()
            .size_full()
            .overflow_hidden()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(ink());
        if model.notices.is_empty() {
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
            let tone = if notice.urgent { alarm() } else { accent };
            let head = div().flex().items_baseline().gap(px(8.0)).child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(short(&notice.title, 80)),
            );
            let head = head.child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(quiet())
                    .child(short(&notice.app, 18)),
            );
            let body = div().text_color(quiet()).text_size(px(13.0)).line_height(px(LINE));
            let body = body.line_clamp(2);
            let words = div().flex_1().min_w_0().flex().flex_col().gap(px(1.0));
            let words =
                words.child(head).child(body.child(SharedString::from(notice.body.clone())));
            let mut choices = div().flex().gap(px(6.0)).pt(px(6.0));
            let mut any = false;
            for (nth, (key, name)) in buttons(notice).enumerate() {
                any = true;
                let choose = close(Some(key.clone()));
                choices = choices.child(
                    div()
                        .id(("choice", at * 10 + nth))
                        .px(px(12.0))
                        .h(px(26.0))
                        .flex()
                        .items_center()
                        .rounded(px(13.0))
                        .bg(faint())
                        .hover(|choice| choice.bg(tone.opacity(0.45)))
                        .text_size(px(13.0))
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
                .gap(px(12.0))
                .px(px(18.0))
                .py(px(10.0))
                .child(div().pt(px(1.0)).child(icon(icons::BELL, 18.0, tone)))
                .child(words.children(any.then_some(choices)))
                .on_click(move |_, _, cx| click(cx))
                .on_mouse_down(MouseButton::Right, move |_, _, cx| away(cx))
        };
        all.flex().flex_col().children(model.notices.iter().enumerate().map(row))
    }
}
