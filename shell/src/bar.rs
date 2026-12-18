//! The pieces beside the pill: workspaces on the left, status icons on the
//! right. Each sits on its own glass, drawn by the compositor.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, Div, Entity, FontWeight, MouseButton, ScrollEvent, SharedString, Size, Subscription,
    Window, div, prelude::*, px,
};
use jelly_core::ipc::Panel;
use jelly_core::{
    desktop::{Action, Adjust},
    ipc::Request,
};

use crate::{
    Model,
    device::Battery,
    link::Requests,
    theme::{PILL_HEIGHT, color, faint, icon, icons, ink, quiet},
};

/// Scrolling this far, in pixels, is one step.
const STEP: f32 = 40.0;

/// Adds up scrolling until it is a step, so a touchpad does not race.
fn steps(sum: &Cell<f32>, event: &ScrollEvent) -> i32 {
    let moved = sum.get() + f32::from(event.delta.pixel_delta(px(STEP)).y);
    let whole = (moved / STEP).trunc();
    sum.set(moved - whole * STEP);
    // Down is next, as on a page.
    -(whole as i32)
}

/// The surface is exactly as wide as what it shows.
fn fit(content: Div) -> Div {
    div()
        .size_full()
        .flex()
        .justify_center()
        .overflow_hidden()
        .child(content)
        .on_children_prepainted(|children, window, cx| {
            let Some(wanted) = children.first().map(|child| child.size.width.ceil()) else {
                return;
            };
            if (wanted - window.viewport_size().width).abs() >= px(1.0) {
                let to = Size::new(wanted, px(PILL_HEIGHT));
                window.defer(cx, move |window, _| window.resize(to));
            }
        })
}

pub struct WorkspacesView {
    model: Entity<Model>,
    monitor: String,
    /// Where the compositor was last told the active workspace is.
    told: Rc<Cell<Option<Option<(f32, f32)>>>>,
    scrolled: Rc<Cell<f32>>,
    _seen: Subscription,
}

impl WorkspacesView {
    pub fn new(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let (told, scrolled) = (Rc::default(), Rc::default());
        WorkspacesView { model, monitor, told, scrolled, _seen: seen }
    }
}

/// The workspace `by` steps from `now`: those in use, and one empty one
/// past the last.
fn neighbour(used: &[u8], now: u8, by: i32) -> u8 {
    let mut all: Vec<u8> = used.to_vec();
    let past = used.iter().max().map_or(1, |last| last + 1);
    all.extend([now, past].into_iter().filter(|n| *n <= 9));
    all.sort_unstable();
    all.dedup();
    let at = all.iter().position(|n| *n == now).unwrap_or(0) as i32;
    all[(at + by).clamp(0, all.len() as i32 - 1) as usize]
}

impl Render for WorkspacesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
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
        let requests = model.requests.clone();
        let dots = monitor.workspaces.iter().map(|number| {
            let (number, requests) = (*number, requests.clone());
            let active = number == monitor.workspace;
            let dot = div().id(("workspace", number as usize)).h(px(24.0)).min_w(px(24.0));
            let dot = dot.flex().items_center().justify_center().rounded(px(12.0));
            let dot = dot.child(SharedString::from(number.to_string()));
            // The compositor puts a lens of glass behind the active one.
            let dot = if active {
                dot.px(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(ink())
            } else {
                dot.text_color(quiet())
                    .cursor_pointer()
                    .hover(|dot| dot.bg(faint()).text_color(ink()))
                    .active(|dot| dot.bg(ink().opacity(0.28)))
            };
            dot.on_click(move |_, _, _| requests.act(Action::Workspace(number)))
        });
        let active = monitor.workspaces.iter().position(|n| *n == monitor.workspace);
        let numbers = div().flex().items_center().gap(px(8.0)).px(px(8.0)).children(dots);
        let numbers = numbers.on_children_prepainted(move |dots, _, _| {
            let dot = active.and_then(|at| dots.get(at));
            // From the left of the surface: the numbers start 8 in.
            tell(dot.map(|dot| (f32::from(dot.origin.x), f32::from(dot.size.width))));
        });
        let (used, now, scrolled) =
            (monitor.workspaces.clone(), monitor.workspace, self.scrolled.clone());
        let numbers = numbers.h_full().id("workspaces").on_scroll(move |event, _, _| {
            let by = steps(&scrolled, event);
            if by != 0 {
                requests.act(Action::Workspace(neighbour(&used, now, by)));
            }
        });
        fit(div().h_full().flex().items_center().text_size(px(14.0)).child(numbers))
    }
}

/// The panels that hang from the status icons.
const STATUS_PANELS: [Panel; 5] =
    [Panel::Wifi, Panel::Bluetooth, Panel::Sound, Panel::Power, Panel::Notices];

pub struct StatusView {
    model: Entity<Model>,
    scrolled: Rc<Cell<f32>>,
    _seen: Subscription,
}

impl StatusView {
    pub fn new(model: Entity<Model>, _monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        StatusView { model, scrolled: Rc::default(), _seen: seen }
    }
}

/// A round button with an icon, and maybe a few words after it.
fn button(
    id: &'static str,
    glyph: &'static [u8],
    words: Option<SharedString>,
) -> gpui::Stateful<Div> {
    let button = div().id(id).h(px(28.0)).min_w(px(28.0)).px(px(5.0)).rounded(px(14.0));
    let button = button.flex().items_center().justify_center().gap(px(5.0));
    // Lights under the pointer, more under a press.
    let button = button
        .cursor_pointer()
        .hover(|b| b.bg(faint()))
        .active(|b| b.bg(ink().opacity(0.28)).opacity(0.8));
    button
        .child(icon(glyph, 17.0, ink()))
        .children(words.map(|w| div().text_size(px(13.0)).child(w)))
}

fn level(battery: Battery) -> SharedString {
    format!("{:.0}%", battery.level * 100.0).into()
}

impl Render for StatusView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let accent = color(model.state.accent);
        let act = |action: Action| {
            let requests: Requests = model.requests.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, _: &mut gpui::App| {
                requests.act(action.clone())
            }
        };
        // Scrolling changes a level: up for more, down for less.
        let scroll = |more: Adjust, less: Adjust| {
            let (scrolled, requests) = (self.scrolled.clone(), model.requests.clone());
            move |event: &ScrollEvent, _: &mut Window, _: &mut gpui::App| {
                let by = steps(&scrolled, event);
                let what = if by > 0 { less } else { more };
                (0..by.unsigned_abs()).for_each(|_| requests.act(Action::Adjust(what)));
            }
        };
        // Once one of their panels is open, the icons open theirs on hover,
        // like a menu bar.
        let hover = |panel: Panel, action: Action| {
            let (model, requests) = (self.model.clone(), model.requests.clone());
            move |hovered: &bool, _: &mut Window, cx: &mut gpui::App| {
                let shown = Model::shown_panel(&model, cx);
                let ours = |p: &Panel| STATUS_PANELS.contains(p);
                if *hovered && shown.is_some_and(|p| ours(&p) && p != panel) {
                    requests.act(action.clone());
                }
            }
        };
        let mute = model.requests.clone();
        // A click opens the sound panel; a right click mutes.
        let sound = button("sound", icons::SPEAKER, None)
            .on_click(act(Action::Sound))
            .on_hover(hover(Panel::Sound, Action::Sound))
            .on_mouse_down(MouseButton::Right, move |_, _, _| {
                mute.act(Action::Adjust(Adjust::Mute));
            })
            .on_scroll(scroll(Adjust::Louder, Adjust::Quieter));
        let battery = model.battery.map(|now| {
            let glyph = if now.charging { icons::CHARGE } else { icons::POWER };
            let tone = if now.charging { accent } else { ink() };
            button("battery", glyph, Some(level(now)))
                .text_color(tone)
                .on_click(act(Action::Power))
                .on_hover(hover(Panel::Power, Action::Power))
                .on_scroll(scroll(Adjust::Brighter, Adjust::Darker))
        });
        // Asleep while notices wait quietly.
        let bell = if model.quiet { icons::SLEEP } else { icons::BELL };
        let row = div().h_full().flex().items_center().gap(px(2.0)).px(px(5.0)).text_color(ink());
        let row = row
            .child(
                button("wifi", icons::WIFI, None)
                    .on_click(act(Action::Wifi))
                    .on_hover(hover(Panel::Wifi, Action::Wifi)),
            )
            .child(
                button("bluetooth", icons::BLUETOOTH, None)
                    .on_click(act(Action::Bluetooth))
                    .on_hover(hover(Panel::Bluetooth, Action::Bluetooth)),
            )
            .child(sound)
            .children(battery)
            .child(
                button("notices", bell, None)
                    .on_click(act(Action::Notices))
                    .on_hover(hover(Panel::Notices, Action::Notices)),
            );
        fit(row)
    }
}

/// The clock on the master in the middle of an empty workspace.
pub const CENTRE_SIZE: f32 = 250.0;

pub struct CentreView {
    model: Entity<Model>,
    _seen: Subscription,
    _heard: Subscription,
}

impl CentreView {
    pub fn new(model: Entity<Model>, _monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let heard = cx.observe(&model.read(cx).audio.clone(), |_, _, cx| cx.notify());
        CentreView { model, _seen: seen, _heard: heard }
    }
}

impl Render for CentreView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let levels = model.audio.read(cx).0;
        let accent = color(model.state.accent);
        let date = chrono::Local::now().format("%A %-d %B").to_string();
        let requests = model.requests.clone();
        let clock = div()
            .text_size(px(58.0))
            .line_height(px(62.0))
            .font_weight(FontWeight::LIGHT)
            .child(model.clock.clone());
        let playing = model.track.as_ref().filter(|track| track.playing).map(|track| {
            let words =
                div().max_w(px(150.0)).truncate().child(SharedString::from(track.title.clone()));
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .text_color(accent)
                .child(crate::theme::meter(levels, accent, 14.0))
                .child(words)
        });
        let hint =
            div().text_size(px(12.0)).text_color(quiet().opacity(0.7)).child("type to search");
        div()
            .id("centre")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .text_color(ink())
            .text_size(px(14.0))
            .child(clock)
            .child(div().text_color(quiet()).child(SharedString::from(date)))
            .children(playing)
            .child(hint)
            // A click on it searches too.
            .on_click(move |_, _, _| requests.act(Action::Launcher))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_walks_the_workspaces_in_use() {
        assert_eq!(neighbour(&[1, 3, 5], 3, 1), 5);
        assert_eq!(neighbour(&[1, 3, 5], 3, -1), 1);
        assert_eq!(neighbour(&[1, 3, 5], 1, -1), 1, "stops at the first");
        assert_eq!(neighbour(&[1, 3, 5], 5, 1), 6, "one empty one past the last");
        assert_eq!(neighbour(&[1, 3, 5], 6, 1), 6);
        assert_eq!(neighbour(&[], 1, 1), 1, "nothing open: nowhere to go");
        assert_eq!(neighbour(&[1, 2, 3, 4, 5, 6, 7, 8, 9], 9, 1), 9);
    }
}
