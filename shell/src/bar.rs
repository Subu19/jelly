//! The pieces beside the pill: workspaces on the left, status icons on the
//! right. Each sits on its own glass, drawn by the compositor.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, Role, ScrollEvent, SharedString, Size, Subscription, Window, div, img,
    prelude::*, px,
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
    notices::Icon,
    theme::{
        BODY, CAPTION, CARD_RADIUS, ICON_SMALL, LABEL, PANEL_INSET, PANEL_ROW_RADIUS, PILL_HEIGHT,
        S1, S2, S3, card_fill, color, disabled, icon, icons, ink, lit, pressed, quiet, recording,
        remote, rule, tabular,
    },
    tray::{self, Entry, Item},
    ui,
    update::Update,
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
        .font_family(crate::theme::font())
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
            let dot = dot.flex().items_center().justify_center().rounded_full();
            let dot = dot.child(SharedString::from(number.to_string()));
            // The compositor puts a lens of glass behind the active one.
            let dot = if active {
                dot.px(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(ink())
            } else {
                dot.text_color(quiet())
                    .cursor_pointer()
                    .hover(|dot| dot.bg(lit()).text_color(ink()))
                    .active(|dot| dot.bg(pressed()))
            };
            dot.on_click(move |_, _, _| requests.act(Action::Workspace(number)))
        });
        let active = monitor.workspaces.iter().position(|n| *n == monitor.workspace);
        let numbers = div().flex().items_center().gap(px(S2)).px(px(S2)).children(dots);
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
        let numbers = div().h_full().flex().items_center().font_features(tabular()).child(numbers);
        fit(numbers.text_size(px(BODY)))
    }
}

/// The panels that hang from the status icons.
const STATUS_PANELS: [Panel; 5] =
    [Panel::Wifi, Panel::Bluetooth, Panel::Sound, Panel::Power, Panel::Notices];

pub struct StatusView {
    model: Entity<Model>,
    monitor: String,
    scrolled: Rc<Cell<f32>>,
    _seen: Subscription,
    /// Its window growing or shrinking: the tray chip beside it moves too.
    resized: Option<Subscription>,
}

impl StatusView {
    pub fn new(model: Entity<Model>, monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        StatusView { model, monitor, scrolled: Rc::default(), _seen: seen, resized: None }
    }
}

/// A round button with an icon, and maybe a few words after it. Its name
/// is what screen readers say: the id, in words.
fn button(
    id: &'static str,
    glyph: &'static [u8],
    words: Option<SharedString>,
) -> gpui::Stateful<Div> {
    let name = match id {
        "wifi" => "Wi-Fi".to_string(),
        id => crate::pages::capital(id),
    };
    let named = match &words {
        Some(words) => format!("{name}, {words}"),
        None => name,
    };
    let button = div().id(id).role(Role::Button).aria_label(SharedString::from(named));
    let button = button.h(px(28.0)).min_w(px(28.0)).px(px(5.0)).rounded_full();
    let button = button.flex().items_center().justify_center().gap(px(5.0));
    // Lights under the pointer, more under a press.
    let button = button.cursor_pointer().hover(|b| b.bg(lit())).active(|b| b.bg(pressed()));
    button
        .child(icon(glyph, 17.0, ink()))
        .children(words.map(|w| div().text_size(px(LABEL)).font_features(tabular()).child(w)))
}

fn level(battery: Battery) -> SharedString {
    format!("{:.0}%", battery.level * 100.0).into()
}

impl Render for StatusView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.resized.is_none() {
            // It is as wide as its icons, known only once they are laid out,
            // as when the update ring comes: the tray chip is placed after.
            let model = self.model.clone();
            self.resized = Some(cx.observe_window_bounds(window, move |_, _, cx| {
                model.update(cx, |model, cx| model.keep_trays(cx));
            }));
        }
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
            let tone = if now.charging { crate::theme::accent_text(accent) } else { ink() };
            button("battery", glyph, Some(level(now)))
                .text_color(tone)
                .on_click(act(Action::Power))
                .on_hover(hover(Panel::Power, Action::Power))
                .on_scroll(scroll(Adjust::Brighter, Adjust::Darker))
        });
        // While Jelly updates, a ring that fills with the build; then a
        // restart to finish, or a red mark when it did not. Seen even after
        // the island's notice tucked away.
        let update = &model.update;
        let mark = match update {
            _ if update.running() => {
                // Under a fullscreen window the ring holds still: nobody
                // sees it turn, and it would wake the bar 8 times a second.
                let covered =
                    model.state.monitors.iter().any(|m| m.name == self.monitor && m.covered);
                let done = update.percent().map(|p| f32::from(p) / 100.0);
                let done = if covered { Some(done.unwrap_or(0.3)) } else { done };
                let label = match update.percent() {
                    Some(p) => format!("Jelly is updating, {p}%"),
                    None => format!("Jelly is updating: {}", update.words()),
                };
                Some((label, ui::progress_ring(done, 15.0, accent).into_any_element()))
            }
            Update::Restart => {
                let glyph = icon(icons::RESTART, 17.0, crate::theme::accent_text(accent));
                Some((update.words(), glyph.into_any_element()))
            }
            Update::Failed(_) => {
                let glyph = icon(icons::INFO, 17.0, recording());
                Some(("Jelly did not update".into(), glyph.into_any_element()))
            }
            _ => None,
        };
        let restart = matches!(update, Update::Restart);
        let (about, requests) = (self.model.clone(), model.requests.clone());
        let mark = mark.map(|(label, glyph)| {
            div()
                .id("update")
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .hover(|b| b.bg(lit()))
                .active(|b| b.bg(pressed()))
                .role(Role::Button)
                .aria_label(SharedString::from(label))
                .child(glyph)
                .on_click(move |_, _, cx| {
                    if restart {
                        return requests.act(Action::Restart);
                    }
                    // How it goes, the reason it failed and its log.
                    let page = crate::pages::page("About");
                    about.update(cx, |model, cx| model.open_settings(Some(page), cx));
                })
        });
        // Asleep while notices wait quietly.
        let bell = if model.quiet { icons::SLEEP } else { icons::BELL };
        let row = div().h_full().flex().items_center().gap(px(2.0)).px(px(5.0)).text_color(ink());
        let row = row
            .children(mark)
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

/// The tray in its own drop, left of the status icons: a few of the apps'
/// icons, the rest in the drop it opens.
pub struct TrayChip {
    model: Entity<Model>,
    _seen: Subscription,
}

impl TrayChip {
    pub fn new(model: Entity<Model>, _monitor: String, cx: &mut Context<Self>) -> Self {
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        TrayChip { model, _seen: seen }
    }
}

impl Render for TrayChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        // Apps in the background: a few of their icons, and the rest in the drop.
        let tray = (!model.tray.is_empty()).then(|| {
            let more = model.tray.len().saturating_sub(TRAY_CHIP);
            let more = (more > 0).then(|| {
                div().text_size(px(CAPTION)).text_color(quiet()).child(format!("+{more}"))
            });
            let opens = self.model.clone();
            div()
                .id("tray")
                .h(px(28.0))
                .px(px(6.0))
                .rounded_full()
                .flex()
                .items_center()
                .gap(px(5.0))
                .cursor_pointer()
                .hover(|b| b.bg(lit()))
                .active(|b| b.bg(pressed()))
                .children(model.tray.iter().take(TRAY_CHIP).map(|item| picture(item, ICON_SMALL)))
                .children(more)
                .on_click(move |_, _, cx| opens.update(cx, |model, cx| model.open_tray(cx)))
        });
        let row = div().h_full().flex().items_center().px(px(3.0)).text_color(ink());
        fit(row.children(tray))
    }
}

/// How many of the tray's icons show in the bar.
const TRAY_CHIP: usize = 3;
/// The tray's drop as it opens; it fits what it shows once drawn.
pub const TRAY_SIZE: (f32, f32) = (300.0, 2.0 * PANEL_INSET + TRAY_ROW);
const TRAY_ROW: f32 = 40.0;
/// An app in the drop: a tile with its icon and name, three to a line.
const TRAY_TILE: f32 = 76.0;
const TRAY_ICON: f32 = 28.0;
const TRAY_ACROSS: usize = 3;
const TRAY_LINE: f32 = 9.0;
const TRAY_TALLEST: f32 = 560.0;

/// An app's icon, or a plain glyph if it has none that can be read.
fn picture(item: &Item, size: f32) -> AnyElement {
    let glyph = move || icon(icons::WINDOW, size, quiet()).into_any_element();
    let source: gpui::ImageSource = match &item.icon {
        Some(Icon::File(path)) => path.clone().into(),
        Some(Icon::Pixels(image)) => image.clone().into(),
        _ => return glyph(),
    };
    img(source).size(px(size)).flex_none().with_fallback(glyph).into_any_element()
}

/// An app's menu, open in the tray's drop.
struct Menu {
    item: Item,
    entries: Vec<Entry>,
    /// The menu above, while one of its submenus shows: one level deep.
    up: Option<Vec<Entry>>,
}

/// The tray's drop: every app in the tray, and the menu of one.
pub struct TrayView {
    model: Entity<Model>,
    menu: Option<Menu>,
    focus: FocusHandle,
    scrolled: Rc<Cell<f32>>,
    _seen: Subscription,
}

impl TrayView {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        TrayView { model, menu: None, focus, scrolled: Rc::default(), _seen: seen }
    }

    /// Asks the app for its menu, or for a submenu `under` an entry, whose
    /// children as known so far stand in if the app does not answer.
    fn open_menu(
        &mut self,
        item: Item,
        under: Option<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = under.as_ref().map_or(0, |entry| entry.id);
        cx.spawn_in(window, async move |view, cx| {
            let asked = item.clone();
            let read = cx.background_executor().spawn(async move { tray::menu(&asked, parent) });
            let read = read.await.or(under.map(|entry| entry.children));
            let _ = view.update(cx, |view, cx| {
                let Some(entries) = read.filter(|entries| !entries.is_empty()) else { return };
                let up = match view.menu.take() {
                    Some(menu) if parent != 0 => Some(menu.entries),
                    _ => None,
                };
                view.menu = Some(Menu { item, entries, up });
                cx.notify();
            });
        })
        .detach();
    }

    /// A click: the app shows its window, or its menu if that is all it has.
    fn activate(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        if item.only_menu && item.menu.is_some() {
            return self.open_menu(item, None, window, cx);
        }
        cx.spawn_in(window, async move |view, cx| {
            let asked = item.clone();
            let done =
                cx.background_executor().spawn(async move { tray::activate(&asked, "Activate") });
            let done = done.await;
            let _ = view.update_in(cx, |view, window, cx| match done {
                true => window.remove_window(),
                // Many apps only have a menu, and say so by refusing.
                false => view.open_menu(item, None, window, cx),
            });
        })
        .detach();
    }

    fn back(&mut self, window: &mut Window) {
        match self.menu.as_mut() {
            Some(menu) if menu.up.is_some() => menu.entries = menu.up.take().unwrap_or_default(),
            Some(_) => self.menu = None,
            None => window.remove_window(),
        }
    }

    fn row(id: (&'static str, usize)) -> gpui::Stateful<Div> {
        let row = div().id(id).h(px(TRAY_ROW)).flex_none().flex().items_center();
        row.gap(px(S3)).px(px(S3)).rounded(px(PANEL_ROW_RADIUS))
    }

    fn items(&self, cx: &mut Context<Self>) -> Vec<(AnyElement, f32)> {
        let items = self.model.read(cx).tray.clone();
        if items.is_empty() {
            let row = Self::row(("none", 0))
                .text_color(quiet())
                .child("Apps in the background show up here");
            return vec![(row.into_any_element(), TRAY_ROW)];
        }
        // The apps as tiles, three to a line: their icons, not a list of names.
        let mut tiles = Vec::new();
        for (at, item) in items.iter().enumerate() {
            let more = item.menu.is_some().then(|| {
                let item = item.clone();
                div()
                    .id(("menu", at))
                    .absolute()
                    .top(px(S1))
                    .right(px(S1))
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|b| b.bg(lit()))
                    .active(|b| b.bg(pressed()))
                    .role(Role::Button)
                    .aria_label(format!("{} menu", item.title))
                    .child(icon(icons::MORE, ICON_SMALL, quiet()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        // Not the tile's own click as well.
                        cx.stop_propagation();
                        view.open_menu(item.clone(), None, window, cx);
                    }))
            });
            let (click, menu, middle, scroll) =
                (item.clone(), item.clone(), item.clone(), item.clone());
            let scrolled = self.scrolled.clone();
            let tile = div()
                .id(("item", at))
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(TRAY_TILE))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(S2))
                .px(px(S2))
                .rounded(px(CARD_RADIUS))
                .bg(card_fill())
                .cursor_pointer()
                .hover(|tile| tile.bg(lit()))
                .active(|tile| tile.bg(pressed()))
                .role(Role::Button)
                .aria_label(item.title.clone())
                .child(picture(item, TRAY_ICON))
                .child(
                    div()
                        .w_full()
                        .text_size(px(CAPTION))
                        .text_center()
                        .truncate()
                        .child(item.title.clone()),
                )
                .children(more)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.activate(click.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |view, _: &MouseDownEvent, window, cx| {
                        view.open_menu(menu.clone(), None, window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |_, _: &MouseDownEvent, window, cx| {
                        let item = middle.clone();
                        let asked = cx
                            .background_executor()
                            .spawn(async move { tray::activate(&item, "SecondaryActivate") });
                        asked.detach();
                        window.remove_window();
                    }),
                )
                .on_scroll(cx.listener(move |_, event: &ScrollEvent, _, cx| {
                    // The wheel's way: up is more, 120 a notch.
                    let by = steps(&scrolled, event);
                    if by != 0 {
                        let item = scroll.clone();
                        cx.background_executor()
                            .spawn(async move { tray::scroll(&item, -by * 120) })
                            .detach();
                    }
                }));
            tiles.push(tile.into_any_element());
        }
        let mut rows = Vec::new();
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let line: Vec<_> = tiles.by_ref().take(TRAY_ACROSS).collect();
            // A short last line keeps the tiles' width.
            let gaps = (0..TRAY_ACROSS - line.len()).map(|_| div().flex_1().into_any_element());
            // The gap goes under every line but the last.
            let under = if tiles.peek().is_some() { S2 } else { 0.0 };
            let line = div().flex().gap(px(S2)).pb(px(under)).children(line).children(gaps);
            rows.push((line.into_any_element(), TRAY_TILE + under));
        }
        rows
    }

    fn menu(
        &self,
        menu: &Menu,
        accent: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<(AnyElement, f32)> {
        let head = Self::row(("back", 0))
            .cursor_pointer()
            .hover(|row| row.bg(lit()))
            .active(|row| row.bg(pressed()))
            .text_color(quiet())
            .child(icon(icons::BACK, ICON_SMALL, quiet()))
            .child(div().flex_1().min_w_0().truncate().child(menu.item.title.clone()))
            .on_click(cx.listener(|view, _, window, cx| {
                view.back(window);
                cx.notify();
            }));
        let mut rows = vec![(head.into_any_element(), TRAY_ROW)];
        let checks = menu.entries.iter().any(|entry| entry.check.is_some());
        let deeper = menu.up.is_none();
        for (at, entry) in menu.entries.iter().enumerate() {
            if entry.separator {
                let line = div().h(px(TRAY_LINE)).flex_none().flex().items_center().px(px(S3));
                let line = line.child(div().h(px(1.0)).w_full().bg(rule()));
                rows.push((line.into_any_element(), TRAY_LINE));
                continue;
            }
            let tick = checks.then(|| match entry.check {
                Some(true) => icon(icons::CHECK, ICON_SMALL, accent).into_any_element(),
                _ => div().size(px(ICON_SMALL)).flex_none().into_any_element(),
            });
            let opens = entry.submenu && deeper;
            let row = Self::row(("entry", at))
                .children(tick)
                .child(div().flex_1().min_w_0().truncate().child(entry.label.clone()))
                .children(opens.then(|| icon(icons::MORE, ICON_SMALL, quiet())));
            let row = if !entry.enabled {
                row.text_color(disabled())
            } else {
                let (item, entry) = (menu.item.clone(), entry.clone());
                row.cursor_pointer()
                    .hover(|row| row.bg(lit()))
                    .active(|row| row.bg(pressed()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if opens {
                            return view.open_menu(item.clone(), Some(entry.clone()), window, cx);
                        }
                        let (item, id) = (item.clone(), entry.id);
                        cx.background_executor()
                            .spawn(async move { tray::click(&item, id) })
                            .detach();
                        window.remove_window();
                    }))
            };
            rows.push((row.into_any_element(), TRAY_ROW));
        }
        rows
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.back(window);
            cx.notify();
        }
    }
}

impl Render for TrayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = color(self.model.read(cx).state.accent);
        let rows = match self.menu.take() {
            Some(menu) => {
                let rows = self.menu(&menu, accent, cx);
                self.menu = Some(menu);
                rows
            }
            None => self.items(cx),
        };
        let tall: f32 = rows.iter().map(|(_, tall)| tall).sum();
        let to = Size::new(px(TRAY_SIZE.0), px((tall + 2.0 * PANEL_INSET).min(TRAY_TALLEST)));
        if window.viewport_size() != to {
            window.defer(cx, move |window, _| window.resize(to));
        }
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .p(px(PANEL_INSET))
            .text_size(px(BODY))
            .text_color(ink())
            .child(
                div()
                    .id("tray-rows")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(rows.into_iter().map(|(row, _)| row)),
            )
    }
}

pub struct CentreView {
    model: Entity<Model>,
    _seen: Subscription,
    _ticks: Subscription,
}

impl CentreView {
    pub fn new(model: Entity<Model>, _monitor: String, cx: &mut Context<Self>) -> Self {
        // The music shows in the master's glass itself, not here.
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let ticks = cx.observe(&model.read(cx).share_clock.clone(), |_, _, cx| cx.notify());
        CentreView { model, _seen: seen, _ticks: ticks }
    }
}

impl Render for CentreView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let date = chrono::Local::now().format("%A %-d %B").to_string();
        let requests = model.requests.clone();
        // Never thin on glass: it would vanish on a busy wallpaper.
        let clock =
            crate::pill::number(model.clock.clone()).text_size(px(58.0)).line_height(px(62.0));
        // The one thing going on, in its own colour, as the pill shows it.
        let going = if let Some(since) = model.shared_since.filter(|_| !model.shared.is_empty()) {
            let time = crate::pill::number(crate::pill::elapsed(since.elapsed()));
            let dot = crate::pill::dot(8.0, recording());
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .text_color(recording())
                    .child(dot)
                    .child(time),
            )
        } else if model.inputs_on {
            let keys = icon(icons::KEYBOARD, ICON_SMALL, remote());
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .text_color(quiet())
                    .child(keys)
                    .child("Remote control"),
            )
        } else {
            model.track.as_ref().filter(|track| track.playing).map(|track| {
                let title = SharedString::from(track.title.clone());
                div().max_w(px(150.0)).truncate().text_color(quiet()).child(title)
            })
        };
        let hint = div().text_size(px(CAPTION)).text_color(quiet()).child("Type to search");
        div()
            .font_family(crate::theme::font())
            .id("centre")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(S1))
            .text_color(ink())
            .text_size(px(BODY))
            .child(div().text_color(quiet()).child(SharedString::from(date)))
            .child(clock)
            .children(going.map(|going| going.mt(px(S1))))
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
