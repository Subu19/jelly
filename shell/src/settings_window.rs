//! The window of the settings app, started as `jelly-shell settings`.

use std::path::PathBuf;

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, SharedString, Size, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, div, point, prelude::*, px,
};

use crate::{
    settings::{self, Doc, GROUPS, Kind},
    theme::{color, faint, icon, icons, ink, quiet},
};

const WIDTH: f32 = 800.0;
const HEIGHT: f32 = 560.0;
/// The column of groups.
const COLUMN: f32 = 240.0;

/// Where Jelly reads its config: the folder Jelly says, else the usual one.
fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("JELLY_CONFIG") {
        return Some(path.into());
    }
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"));
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(home)?;
    Some(config.join("jelly/config.toml"))
}

struct SettingsView {
    path: Option<PathBuf>,
    doc: Result<Doc, String>,
    chosen: usize,
    /// What went wrong last, shown at the bottom.
    note: Option<String>,
    focus: FocusHandle,
}

impl SettingsView {
    fn change(&mut self, by: i32, cx: &mut Context<Self>) {
        let (Ok(doc), Some(path)) = (&mut self.doc, &self.path) else { return };
        let Some(setting) = settings::all().nth(self.chosen) else { return };
        self.note = doc.change(setting, by).err();
        if self.note.is_none() {
            // Written beside and moved over it, so Jelly never reads half a file.
            let new = path.with_extension("toml.new");
            let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
            let saved = folder
                .and_then(|()| std::fs::write(&new, doc.text()))
                .and_then(|()| std::fs::rename(&new, path));
            self.note = saved.err().map(|error| format!("not saved: {error}"));
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = settings::all().count();
        match event.keystroke.key.as_str() {
            "escape" | "q" => cx.quit(),
            "tab" => {
                let next = (settings::group_of(self.chosen) + 1) % GROUPS.len();
                self.chosen = settings::first_of(next);
            }
            "down" | "j" => self.chosen = (self.chosen + 1) % count,
            "up" | "k" => self.chosen = (self.chosen + count - 1) % count,
            "right" | "l" | "enter" | "space" => return self.change(1, cx),
            "left" | "h" => return self.change(-1, cx),
            _ => return,
        }
        cx.notify();
    }
}

/// A picture for each group, in the order of [`GROUPS`].
const SIGNS: &[&[u8]] = &[icons::PICTURE, icons::DECK, icons::SLEEP];

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = match &self.doc {
            Ok(doc) => color(doc.accent()),
            Err(_) => color([0xff, 0xb5, 0x70]),
        };
        let card_bg = gpui::white().opacity(0.07);
        let open = settings::group_of(self.chosen);
        // The column of groups. The open one is the colour of the card and
        // touches it: a bridge from the name to what it holds.
        let mut column =
            div().w(px(COLUMN)).flex_none().flex().flex_col().gap(px(4.0)).pt(px(52.0));
        for (group, (heading, _)) in GROUPS.iter().enumerate() {
            let here = group == open;
            let sign = SIGNS.get(group).copied().unwrap_or(icons::SETTINGS);
            let tab = div()
                .id(("group", group))
                .h(px(44.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .pl(px(14.0))
                .rounded_l(px(16.0))
                .child(icon(sign, 18.0, if here { accent } else { quiet() }))
                .child(div().truncate().child(*heading))
                .text_color(if here { ink() } else { quiet() })
                .when(here, |tab| tab.bg(card_bg))
                .when(!here, |tab| {
                    tab.rounded_r(px(16.0)).mr(px(10.0)).hover(|tab| tab.bg(faint()))
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.chosen = settings::first_of(group);
                    cx.notify();
                }));
            column = column.child(tab);
        }
        let first = settings::first_of(open);
        let mut card = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(12.0))
            .rounded(px(22.0))
            .when(open == 0, |card| card.rounded_tl(px(0.0)))
            .bg(card_bg)
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(4.0))
                    .pb(px(8.0))
                    .text_size(px(20.0))
                    .child(GROUPS[open].0),
            );
        for (n, setting) in GROUPS[open].1.iter().enumerate() {
            let index = first + n;
            let chosen = index == self.chosen;
            let shown = match &self.doc {
                Ok(doc) => doc.shown(setting),
                Err(_) => String::new(),
            };
            let swatch = matches!(setting.kind, Kind::Color(_)).then(|| {
                let rgb = u32::from_str_radix(shown.trim_start_matches('#'), 16).unwrap_or(0);
                let rgb = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
                div().size(px(14.0)).rounded(px(7.0)).bg(color(rgb))
            });
            let arrows = if chosen { quiet() } else { quiet().opacity(0.0) };
            let value = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().text_color(arrows).child("‹"))
                .children(swatch)
                .child(SharedString::from(shown))
                .child(div().text_color(arrows).child("›"));
            card = card.child(
                div()
                    .id(("setting", index))
                    .h(px(42.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .rounded(px(14.0))
                    .when(chosen, |row| row.bg(accent.opacity(0.2)))
                    .when(!chosen, |row| row.hover(|row| row.bg(faint())))
                    .child(setting.label)
                    .child(value)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.chosen = index;
                        view.change(1, cx);
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |view, _, _, cx| {
                            view.chosen = index;
                            view.change(-1, cx);
                        }),
                    ),
            );
        }
        let hint = match (&self.doc, &self.note) {
            (Err(error), _) => format!("the config has a mistake, fix it first: {error}"),
            (_, Some(note)) => note.clone(),
            _ => "↑ ↓ choose      ← → change      Tab next group      Esc close".into(),
        };
        let title = div().px(px(14.0)).pt(px(2.0)).text_size(px(22.0)).child("Settings");
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(14.0))
            .bg(gpui::black().opacity(0.35))
            .text_size(px(15.0))
            .text_color(ink())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .child(column.child(title.absolute().top(px(0.0))).relative())
                    .child(card),
            )
            .child(
                div()
                    .px(px(14.0))
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .child(SharedString::from(hint)),
            )
    }
}

pub fn run() {
    let path = config_path();
    let text = path.as_ref().and_then(|path| std::fs::read_to_string(path).ok());
    let doc = Doc::parse(&text.unwrap_or_default());
    gpui_platform::application().run(move |cx: &mut App| {
        let size = Size::new(px(WIDTH), px(HEIGHT));
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Settings".into()),
                ..Default::default()
            }),
            app_id: Some("jelly-settings".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.0), px(0.0)),
                size,
            })),
            window_min_size: Some(size),
            is_resizable: false,
            window_background: WindowBackgroundAppearance::Blurred,
            ..WindowOptions::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                SettingsView { path, doc, chosen: 0, note: None, focus }
            })
        });
        cx.spawn(async move |_| {
            if let Err(error) = opened.await {
                eprintln!("could not open the settings: {error}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
