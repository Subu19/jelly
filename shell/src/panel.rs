//! The panels to search: launcher, copied text and emoji. A line to type
//! in and a list.

use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton, ObjectFit,
    SharedString, Size, Subscription, Window, div, prelude::*, px,
};
use jelly_core::{
    desktop::Action,
    ipc::{Panel, Request},
};

use crate::{
    Model, appimage,
    find::{self, Do, Item, Picture, Sources},
    theme::{
        BODY, CAPTION, CARD_RADIUS, ICON_LARGE, LABEL, PANEL_INSET, S1, S2, S3, icon, icons, ink,
        nested, quiet, sp, tx,
    },
    ui::{self, PICK_ROW},
};

const ROWS: usize = 8;
/// The search line, and the gap under it.
const FIELD: f32 = 44.0 + S2;
/// Emoji are a grid, this many across and down.
const COLUMNS: usize = 10;
const GRID_ROWS: usize = 6;
const CELL: f32 = 56.0;

/// What was copied gets a preview beside the list.
const PREVIEW: f32 = 380.0;

/// A list of any length, and for copies a preview beside it.
pub fn size(panel: Panel) -> (f32, f32) {
    let wide = if panel == Panel::Clipboard { 640.0 + PREVIEW } else { 640.0 };
    (wide, 2.0 * PANEL_INSET + FIELD + ROWS as f32 * PICK_ROW)
}

pub struct PanelView {
    model: Entity<Model>,
    panel: Panel,
    typed: String,
    items: Vec<Item>,
    chosen: usize,
    /// The first row on screen.
    top: usize,
    /// The row that asks before it ends the session or turns the machine
    /// off: run once, it waits to be run again.
    armed: Option<usize>,
    focus: FocusHandle,
    _seen: Subscription,
}

impl PanelView {
    pub fn new(
        model: Entity<Model>,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Apps can still be loading, and a notice can come in.
        let seen = cx.observe(&model, |view, _, cx| view.search(cx));
        let (typed, items) = (String::new(), Vec::new());
        let mut view = PanelView {
            model,
            panel,
            typed,
            items,
            chosen: 0,
            top: 0,
            armed: None,
            focus,
            _seen: seen,
        };
        view.search(cx);
        view
    }

    pub fn show(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = size(panel);
        window.resize(Size::new(px(w), px(h)));
        self.panel = panel;
        self.typed.clear();
        self.choose(0);
        // Called while the model is being changed, so it reads it later.
        let view = cx.entity();
        cx.defer(move |cx| view.update(cx, |view, cx| view.search(cx)));
        cx.notify();
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        let from = Sources {
            apps: &model.apps,
            used: &|app| model.used(app),
            windows: &model.state.windows,
            copies: &model.copies,
            offers: &model.near.offers,
            held: if model.shared.is_empty() { &model.held.0 } else { &[] },
            system: &model.system,
            now: std::time::SystemTime::now(),
        };
        let items = find::items(self.panel, &self.typed, &from);
        if items != self.items {
            self.items = items;
            self.choose(self.chosen);
            cx.notify();
        }
    }

    /// How many sit side by side: a grid of emoji, else one.
    fn across(&self) -> usize {
        if self.panel == Panel::Emoji { COLUMNS } else { 1 }
    }

    /// How many show at once.
    fn page(&self) -> usize {
        if self.panel == Panel::Emoji { COLUMNS * GRID_ROWS } else { ROWS }
    }

    fn choose(&mut self, at: usize) {
        let (across, lines) = (self.across(), self.page() / self.across());
        self.chosen = at.min(self.items.len().saturating_sub(1));
        // Whole lines scroll, so the chosen one is always on show.
        let line = self.chosen / across;
        let top = (self.top / across).clamp((line + 1).saturating_sub(lines), line);
        self.top = top * across;
    }

    fn change(&mut self, typed: String, cx: &mut Context<Self>) {
        // Looked up once, as `send` is typed.
        let sends = |typed: &str| typed.to_lowercase().starts_with("send ");
        if self.panel == Panel::Launcher && sends(&typed) && !sends(&self.typed) {
            self.model.update(cx, |model, cx| model.near_offers(cx));
        }
        self.typed = typed;
        (self.chosen, self.top, self.armed) = (0, 0, None);
        self.search(cx);
        cx.notify();
    }

    // ponytail: the cursor is always at the end. Search words are short.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        let count = self.items.len();
        let next = |by: usize| (self.chosen + by) % count.max(1);
        let (across, page, last) = (self.across(), self.page(), count.saturating_sub(1));
        match key {
            "escape" => return window.remove_window(),
            "enter" | "return" => return self.run(self.chosen, held.shift, window, cx),
            "delete" if held.shift && self.panel != Panel::Clipboard => {
                return self.uninstall(self.chosen, window, cx);
            }
            "delete" if self.panel == Panel::Clipboard => {
                let chosen = self.items.get(self.chosen).map(|item| item.does.clone());
                let copy = match chosen {
                    Some(Do::Copy(copy)) => Some(copy),
                    _ => None,
                };
                // Shift: everything. Otherwise the one chosen.
                if held.shift || copy.is_some() {
                    let all = held.shift;
                    self.model.update(cx, |model, model_cx| {
                        model.forget(if all { None } else { copy.as_ref() });
                        model_cx.notify();
                    });
                }
            }
            // In the grid of emoji the arrows go by line and stop at the ends.
            "down" if across > 1 => self.choose((self.chosen + across).min(last)),
            "up" if across > 1 => self.choose(self.chosen.saturating_sub(across)),
            "right" if across > 1 => self.choose((self.chosen + 1).min(last)),
            "left" if across > 1 => self.choose(self.chosen.saturating_sub(1)),
            "down" => self.choose(next(1)),
            "up" => self.choose(next(count.max(1) - 1)),
            "tab" if held.shift => self.choose(next(count.max(1) - 1)),
            "tab" => self.choose(next(1)),
            "pagedown" => self.choose(self.chosen + page),
            "pageup" => self.choose(self.chosen.saturating_sub(page)),
            "j" | "n" if held.control => self.choose(next(1)),
            "k" | "p" if held.control => self.choose(next(count.max(1) - 1)),
            "u" if held.control => self.change(String::new(), cx),
            "backspace" | "w" if held.control => {
                let rest = self.typed.trim_end();
                let end = rest.rfind(' ').map_or(0, |at| at + 1);
                self.change(rest[..end].into(), cx);
            }
            "backspace" => {
                let mut typed = self.typed.clone();
                typed.pop();
                self.change(typed, cx);
            }
            "v" if held.control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let line = text.lines().next().unwrap_or_default();
                    self.change(format!("{}{line}", self.typed), cx);
                }
            }
            number if held.alt => {
                if let Some(nth) = number.parse::<usize>().ok().filter(|n| (1..=ROWS).contains(n)) {
                    return self.run(self.top + nth - 1, false, window, cx);
                }
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                if !held.control && !typed.is_empty() && !typed.contains(char::is_control) {
                    self.change(format!("{}{typed}", self.typed), cx);
                }
            }
        }
        cx.notify();
    }

    /// `fresh` (Shift+Enter) starts a new instance where the row would go to an open window.
    fn run(&mut self, at: usize, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut item) = self.items.get(at).cloned() else { return };
        if find::asks_first(&item.does) && self.armed.replace(at) != Some(at) {
            return cx.notify();
        }
        if let (true, Do::Focus(_, Some(app))) = (fresh, &item.does) {
            item.does = Do::Launch(app.clone());
        }
        match item.does {
            Do::Change(command) => {
                return self.model.update(cx, |model, _| model.change(command));
            }
            Do::Timer(time) => {
                self.model.update(cx, |model, cx| model.hear(crate::link::News::Timer(time), cx));
                return window.remove_window();
            }
            Do::Nearby(paths) => {
                match paths.is_empty() {
                    true => crate::nearby::open(cx),
                    false => crate::nearby::send_to(paths, cx),
                }
                return window.remove_window();
            }
            _ => {}
        }
        self.model.update(cx, |model, _| {
            let requests = &model.requests;
            match item.does {
                Do::Focus(id, _) => requests.send(Request::FocusWindow(id)),
                Do::Launch(app) => {
                    let command = if app.terminal {
                        format!("{} -e {}", model.state.terminal, app.command)
                    } else {
                        app.command
                    };
                    requests.act(Action::Spawn(command));
                    model.count_use(&app.id);
                }
                Do::Run(command) => requests.act(Action::Spawn(command)),
                Do::Copy(copy) => model.copy(copy),
                Do::Lock => requests.act(Action::Lock),
                Do::LogOut => requests.act(Action::Quit),
                Do::Settings => requests.act(Action::Settings),
                Do::Files => requests.act(Action::Files),
                Do::Change(_) | Do::Timer(_) | Do::Nearby(_) => {}
            }
        });
        window.remove_window();
    }

    /// Its picture; `letters` is how big an emoji is drawn.
    fn picture(item: &Item, here: bool, letters: f32) -> AnyElement {
        match &item.picture {
            Picture::Icon(data) => {
                icon(data, ICON_LARGE, if here { ink() } else { quiet() }).into_any_element()
            }
            Picture::File(path) => ui::picture(path.clone()).size(px(32.0)).into_any_element(),
            Picture::Text(text) => div()
                .text_size(px(letters))
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            Picture::Image(image) => ui::picture(image.clone())
                .size(px(32.0))
                .rounded(sp(S1))
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
        }
    }

    /// Laid round a row or cell: the choice follows the pointer over it.
    fn pointed(el: impl IntoElement, at: usize, cx: &mut Context<Self>) -> Div {
        div().flex_none().child(el).on_mouse_move(cx.listener(move |view, _, _, cx| {
            if view.chosen != at {
                view.chosen = at;
                cx.notify();
            }
        }))
    }

    fn row(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let here = at == self.chosen;
        // The key that runs it: Enter for the chosen one, Alt and its place for the rest.
        let key = if here { "Enter".to_string() } else { format!("Alt {}", at - self.top + 1) };
        let about = match self.armed == Some(at) {
            true => format!("Again to {}", item.title.to_lowercase()),
            false => item.about.clone(),
        };
        let picture = Self::picture(item, here, 22.0);
        let row = ui::Row::pick(("row", at), picture, item.title.clone(), here)
            .explain(about)
            .end(ui::Chip::new(key))
            .on_click(cx.listener(move |view, _, window, cx| view.run(at, false, window, cx)));
        // Right click: an installed AppImage is asked about in Files.
        Self::pointed(row, at, cx).on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, _, window, cx| view.uninstall(at, window, cx)),
        )
    }

    /// Shift+Delete or a right click on an app installed from an AppImage.
    fn uninstall(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let app = match self.items.get(at).map(|item| &item.does) {
            Some(Do::Launch(app) | Do::Focus(_, Some(app))) => app,
            _ => return,
        };
        let Some(file) = appimage::Dirs::user().file_of(&app.id) else { return };
        self.model.update(cx, |model, cx| model.offer(file, appimage::Offer::Uninstall, cx));
        window.remove_window();
    }

    /// An emoji in the grid; its name shows under the grid when chosen.
    fn cell(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let here = at == self.chosen;
        // one-off: an emoji in the grid.
        let cell = ui::Pressable::bare(("emoji", at), item.title.clone())
            .corner(ui::Corner::Card)
            .chosen(here)
            .on_click(cx.listener(move |view, _, window, cx| view.run(at, false, window, cx)))
            .child(
                div()
                    .size(px(CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Self::picture(item, here, 30.0)),
            );
        Self::pointed(cell, at, cx)
    }
}

impl PanelView {
    /// The chosen copy, whole: the text as it was, or the picture.
    fn preview(&self) -> impl IntoElement + use<> {
        // Long words on a card, never on the clear glass. The card stands in
        // a row, so that it is as tall as the list beside it.
        let pane = div().w(px(PREVIEW - S3)).flex_1().min_h_0().flex().flex_col();
        let pane = pane.gap(sp(S3)).p(sp(S3)).overflow_hidden();
        let carded = |pane: Div| div().flex().flex_none().child(ui::Card::new().child(pane));
        let Some(item) = self.items.get(self.chosen) else { return carded(pane) };
        let Do::Copy(copy) = &item.does else { return carded(pane) };
        let (body, about) = match copy {
            crate::copies::Copy::Text(text) => {
                // Enough to see what it is; the rest is copied all the same.
                let shown: String = text.chars().take(2000).collect();
                let words = text.split_whitespace().count();
                let plural =
                    |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
                let about = format!(
                    "{} · {}",
                    plural(text.chars().count(), "character"),
                    plural(words, "word")
                );
                let body = div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .text_size(tx(LABEL))
                    .line_height(px(19.0))
                    .child(SharedString::from(shown));
                (body, about)
            }
            crate::copies::Copy::Image { picture, kind } => {
                let size = copy.size().map(|(w, h)| format!("{w}×{h} · ")).unwrap_or_default();
                let kind = kind.trim_start_matches("image/").to_uppercase();
                let about = format!("{size}{kind} · {}", kilobytes(picture.bytes.len()));
                let body = div().flex_1().min_h_0().flex().items_center().justify_center().child(
                    ui::picture(picture.clone())
                        .size_full()
                        .rounded(px(nested(CARD_RADIUS, S3)))
                        .object_fit(ObjectFit::Contain),
                );
                (body, about)
            }
            crate::copies::Copy::Files(files) => {
                let shown: Vec<String> =
                    files.paths.iter().take(200).map(|p| p.display().to_string()).collect();
                let how = if files.cut { "cut" } else { "copied" };
                let about = format!("{} files · {how}", files.paths.len());
                let body = div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .text_size(tx(LABEL))
                    .line_height(px(19.0))
                    .child(SharedString::from(shown.join("\n")));
                (body, about)
            }
        };
        let foot = div()
            .flex()
            .justify_between()
            .text_size(tx(CAPTION))
            .text_color(quiet())
            .child(SharedString::from(about))
            .child(SharedString::from(item.about.rsplit(" · ").next().unwrap_or("").to_string()));
        carded(pane.child(body).child(foot))
    }
}

fn kilobytes(bytes: usize) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f32 / 1_000_000.0)
    } else {
        format!("{} kB", bytes.div_ceil(1000))
    }
}

impl Render for PanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (sign, ask) = match self.panel {
            Panel::Launcher => (icons::FIND, "Type to search apps, windows, sums"),
            Panel::Clipboard => (icons::COPY, "Search what you copied"),
            Panel::Emoji => (icons::FIND, "Search emoji"),
            // The rest are switches and sliders, in controls.rs.
            _ => (icons::FIND, ""),
        };
        let field = ui::Field::search("find", ask)
            .icon(sign)
            .value(self.typed.clone())
            .caret(Some(self.typed.chars().count()))
            .size(ui::Size::Large);
        let shown: Vec<(usize, Item)> =
            self.items.iter().cloned().enumerate().skip(self.top).take(self.page()).collect();
        // What to do when there is nothing: never a bare "nothing found".
        let typed = !self.typed.trim().is_empty();
        let nothing = shown.is_empty().then(|| {
            let words = match self.panel {
                Panel::Launcher if self.typed.starts_with(':') => {
                    "No emoji by that name. Try another word, like smile or heart"
                }
                Panel::Launcher if typed => "Type a command after > to run it",
                Panel::Launcher => ask,
                Panel::Clipboard if typed => "Nothing you copied has these words",
                Panel::Clipboard => "Nothing copied yet. What you copy shows up here",
                _ => "No emoji by that name. Try another word, like smile or heart",
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(sp(S3))
                .text_size(tx(BODY))
                .text_color(quiet())
                .child(icon(sign, 28.0, quiet()))
                .child(words)
        });
        let list = if self.panel == Panel::Emoji {
            let name = self.items.get(self.chosen).map(|item| item.title.clone());
            let mut grid = div().flex().flex_wrap().w(px(COLUMNS as f32 * CELL));
            for (at, item) in &shown {
                grid = grid.child(self.cell(*at, item, cx));
            }
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S2))
                .child(grid)
                .children(name.map(|name| {
                    div().text_size(tx(LABEL)).text_color(quiet()).child(SharedString::from(name))
                }))
        } else {
            let rows: Vec<_> = shown.iter().map(|(at, item)| self.row(*at, item, cx)).collect();
            div().flex_1().min_w_0().flex().flex_col().children(rows)
        };
        let list = if nothing.is_some() { div().flex_1().children(nothing) } else { list };
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .gap(sp(S2))
            .p(px(PANEL_INSET))
            .text_size(tx(BODY))
            .text_color(ink())
            .child(field)
            .child(div().flex_1().min_h_0().flex().gap(sp(S3)).child(list).children(
                (self.panel == Panel::Clipboard && !self.items.is_empty()).then(|| self.preview()),
            ))
    }
}
