//! The panel that takes the keys: launcher, power, copied text, emoji and
//! earlier notifications. All are a line to type in and a list.

use gpui::{
    ClipboardItem, Context, Entity, FocusHandle, KeyDownEvent, SharedString, Size, Subscription,
    Window, div, img, prelude::*, px,
};
use jelly_core::{
    desktop::Action,
    ipc::{Panel, Request},
};

use crate::{
    Model,
    find::{self, Do, Item, Picture, Sources},
    notices::Closed,
    radio::Job,
    theme::{color, icon, icons, ink, quiet},
};

const ROWS: usize = 8;
const ROW: f32 = 46.0;

/// Five things to do with the power, and a list of any length otherwise.
pub fn size(panel: Panel) -> (f32, f32) {
    let rows = match panel {
        Panel::Sound => 6,
        _ => ROWS,
    };
    (640.0, 64.0 + rows as f32 * ROW + 48.0)
}

pub struct PanelView {
    model: Entity<Model>,
    panel: Panel,
    typed: String,
    items: Vec<Item>,
    chosen: usize,
    /// The first row on screen.
    top: usize,
    focus: FocusHandle,
    /// The network whose password is being typed.
    asking: Option<String>,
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
            focus,
            asking: None,
            _seen: seen,
        };
        view.search(cx);
        view
    }

    pub fn show(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = size(panel);
        window.resize(Size::new(px(w), px(h)));
        self.panel = panel;
        self.asking = None;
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
            notices: &model.past,
            radios: &model.radios,
            system: &model.system,
            quiet: model.quiet,
        };
        let items = match self.asking {
            Some(_) => Vec::new(),
            None => find::items(self.panel, &self.typed, &from),
        };
        if items != self.items {
            // Never start on a switch or a connection: Enter would cut it.
            let joins = |item: &Item| match &item.does {
                Do::Radio(Job::Join { .. } | Job::Connect(_)) | Do::Password(_) => true,
                _ => false,
            };
            let fresh = self.typed.is_empty() && self.chosen == 0;
            let radio = matches!(self.panel, Panel::Wifi | Panel::Bluetooth);
            if fresh && radio {
                self.chosen = items.iter().position(joins).unwrap_or(items.len().saturating_sub(1));
            }
            self.items = items;
            self.choose(self.chosen);
            cx.notify();
        }
    }

    fn choose(&mut self, at: usize) {
        self.chosen = at.min(self.items.len().saturating_sub(1));
        self.top = self.top.clamp((self.chosen + 1).saturating_sub(ROWS), self.chosen);
    }

    fn change(&mut self, typed: String, cx: &mut Context<Self>) {
        self.typed = typed;
        (self.chosen, self.top) = (0, 0);
        self.search(cx);
        cx.notify();
    }

    // ponytail: the cursor is always at the end. Search words are short.
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let held = event.keystroke.modifiers;
        let count = self.items.len();
        let next = |by: usize| (self.chosen + by) % count.max(1);
        if let Some(ssid) = self.asking.clone() {
            match key {
                "escape" => {
                    self.asking = None;
                    return self.change(String::new(), cx);
                }
                "enter" | "return" => {
                    let password = Some(std::mem::take(&mut self.typed));
                    let job = Job::Join { ssid, password };
                    self.model.update(cx, |model, _| model.radio(job));
                    self.asking = None;
                    return self.change(String::new(), cx);
                }
                _ => {}
            }
        }
        // Left and right change the volume in the sound panel.
        let step = match key {
            "left" => Some("5%-"),
            "right" => Some("5%+"),
            _ => None,
        };
        if let Some(step) = step.filter(|_| self.panel == Panel::Sound) {
            let command = format!("wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ {step}");
            return self.model.update(cx, |model, _| model.change(command));
        }
        match key {
            "escape" => return window.remove_window(),
            "enter" | "return" => return self.run(self.chosen, window, cx),
            "down" => self.choose(next(1)),
            "up" => self.choose(next(count.max(1) - 1)),
            "tab" if held.shift => self.choose(next(count.max(1) - 1)),
            "tab" => self.choose(next(1)),
            "pagedown" => self.choose(self.chosen + ROWS),
            "pageup" => self.choose(self.chosen.saturating_sub(ROWS)),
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
                    return self.run(self.top + nth - 1, window, cx);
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

    fn run(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(at).cloned() else { return };
        match item.does {
            Do::Radio(job) => {
                return self.model.update(cx, |model, cx| {
                    model.radio(job);
                    cx.notify();
                });
            }
            Do::Password(ssid) => {
                self.asking = Some(ssid);
                return self.change(String::new(), cx);
            }
            Do::Change(command) => {
                return self.model.update(cx, |model, _| model.change(command));
            }
            Do::Quiet => {
                return self.model.update(cx, |model, cx| {
                    model.quiet = !model.quiet;
                    cx.notify();
                });
            }
            Do::ClearNotices => {
                return self.model.update(cx, |model, cx| {
                    model.past.clear();
                    cx.notify();
                });
            }
            _ => {}
        }
        self.model.update(cx, |model, cx| {
            let requests = &model.requests;
            match item.does {
                Do::Focus(id) => requests.send(Request::FocusWindow(id)),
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
                Do::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Do::Lock => requests.act(Action::Lock),
                Do::LogOut => requests.act(Action::Quit),
                Do::Notice(id) => {
                    let notice = model.past.iter().find(|notice| notice.id == id);
                    let mut keys = notice.into_iter().flat_map(|notice| &notice.actions);
                    let key = keys.find(|(key, _)| key == "default").map(|(key, _)| key.clone());
                    model.past.retain(|notice| notice.id != id);
                    model.close_notice(id, key, Closed::Dismissed, cx);
                }
                Do::Radio(_) | Do::Password(_) | Do::Change(_) | Do::Quiet | Do::ClearNotices => {}
            }
        });
        window.remove_window();
    }

    fn row(&self, at: usize, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let accent = color(self.model.read(cx).state.accent);
        let chosen = at == self.chosen;
        let picture = div().size(px(28.0)).flex().flex_none().items_center().justify_center();
        let picture = match &item.picture {
            Picture::Icon(data) => {
                picture.child(icon(data, 20.0, if chosen { accent } else { quiet() }))
            }
            Picture::File(path) => picture.child(img(path.clone()).size(px(28.0))),
            Picture::Text(text) => {
                picture.text_size(px(22.0)).child(SharedString::from(text.clone()))
            }
        };
        let nth = at - self.top + 1;
        div()
            .id(("row", at))
            .h(px(ROW))
            .flex()
            .items_center()
            .gap(px(14.0))
            .px(px(14.0))
            .rounded(px(16.0))
            .when(chosen, |row| row.bg(accent.opacity(0.2)))
            .child(picture)
            .child(
                div().flex_1().min_w_0().truncate().child(SharedString::from(item.title.clone())),
            )
            .child(
                div()
                    .max_w(px(220.0))
                    .truncate()
                    .text_size(px(13.0))
                    .text_color(quiet())
                    .child(SharedString::from(item.about.clone())),
            )
            .child(
                div()
                    .w(px(38.0))
                    .text_right()
                    .text_size(px(12.0))
                    .text_color(quiet().opacity(0.8))
                    .child(if chosen { "Enter".into() } else { format!("Alt {nth}") }),
            )
            .on_mouse_move(cx.listener(move |view, _, _, cx| {
                if view.chosen != at {
                    view.chosen = at;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |view, _, window, cx| view.run(at, window, cx)))
    }
}

impl Render for PanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.read(cx);
        let accent = color(model.state.accent);
        let radios = model.radios.clone();
        let (sign, ask, hint) = match self.panel {
            Panel::Launcher => {
                (icons::FIND, "apps, windows, sums", "> run a command      : emoji      6*7 sums")
            }
            Panel::Power => (icons::POWER, "power", "Esc back"),
            Panel::Clipboard => (icons::COPY, "copied before", "Enter copies it again, then paste"),
            Panel::Emoji => (icons::FIND, "emoji", "Enter copies it, then paste"),
            Panel::Notices => (icons::BELL, "earlier notifications", "Enter opens it"),
            Panel::Wifi => (icons::WIFI, "Wi-Fi networks", "Enter joins or leaves"),
            Panel::Bluetooth => {
                (icons::BLUETOOTH, "Bluetooth devices", "Enter connects or disconnects")
            }
            Panel::Sound => (icons::SPEAKER, "sound", "← → volume      Enter picks it"),
        };
        let asking = self.asking.as_ref().map(|ssid| format!("password for {ssid}"));
        let ask: SharedString = asking.clone().unwrap_or(ask.into()).into();
        let hint: SharedString = match (&radios.trouble, radios.busy, &asking) {
            (_, _, Some(_)) => "Enter joins      Esc back".into(),
            (_, true, _) => "working…".into(),
            (Some(trouble), _, _) => trouble.clone().into(),
            _ => hint.into(),
        };
        let shown_text = if self.asking.is_some() {
            "•".repeat(self.typed.chars().count())
        } else {
            self.typed.clone()
        };
        let typed = if self.typed.is_empty() {
            div().text_color(quiet().opacity(0.8)).child(ask)
        } else {
            div().truncate().child(SharedString::from(shown_text))
        };
        let cursor = div().w(px(2.0)).h(px(22.0)).rounded(px(1.0)).bg(accent);
        let line = div().h(px(52.0)).flex().items_center().gap(px(12.0)).px(px(16.0));
        let line = line.text_size(px(19.0)).child(icon(sign, 20.0, accent));
        let line = if self.typed.is_empty() {
            line.child(cursor).child(typed)
        } else {
            line.child(
                div().flex().min_w_0().items_center().gap(px(2.0)).child(typed).child(cursor),
            )
        };
        let shown: Vec<(usize, Item)> =
            self.items.iter().cloned().enumerate().skip(self.top).take(ROWS).collect();
        let rows: Vec<_> = shown.iter().map(|(at, item)| self.row(*at, item, cx)).collect();
        let nothing = rows.is_empty().then(|| {
            let radio = matches!(self.panel, Panel::Wifi | Panel::Bluetooth);
            let missing = match self.panel {
                Panel::Wifi => radios.wifi.is_none(),
                _ => radios.bluetooth.is_none(),
            };
            let words = if self.asking.is_some() {
                ""
            } else if radio && !radios.loaded {
                "looking…"
            } else if radio && missing && self.panel == Panel::Wifi {
                "Wi-Fi is not available"
            } else if radio && missing {
                "Bluetooth is not available"
            } else if self.typed.is_empty() {
                "nothing here yet"
            } else {
                "nothing found"
            };
            div().px(px(16.0)).py(px(12.0)).text_color(quiet()).child(words)
        });
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .p(px(10.0))
            .text_size(px(15.0))
            .text_color(ink())
            .child(line)
            .child(div().flex_1().flex().flex_col().children(rows).children(nothing))
            .child(
                div()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .px(px(16.0))
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .child(hint),
            )
    }
}
