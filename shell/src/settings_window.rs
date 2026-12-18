//! The window of the settings app, started as `jelly-shell settings`.

use std::path::PathBuf;

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, SharedString, Size, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, div, point, prelude::*, px,
};

use crate::{
    settings::{self, Doc, GROUPS, Kind},
    theme::{color, ink, quiet},
};

const WIDTH: f32 = 520.0;
const HEIGHT: f32 = 740.0;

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
            "down" | "j" | "tab" => self.chosen = (self.chosen + 1) % count,
            "up" | "k" => self.chosen = (self.chosen + count - 1) % count,
            "right" | "l" | "enter" | "space" => return self.change(1, cx),
            "left" | "h" => return self.change(-1, cx),
            _ => return,
        }
        cx.notify();
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = match &self.doc {
            Ok(doc) => color(doc.accent()),
            Err(_) => color([0xff, 0xb5, 0x70]),
        };
        let mut list = div().flex().flex_col().flex_1().gap(px(2.0));
        let mut at = 0;
        for (heading, group) in GROUPS {
            list = list.child(
                div()
                    .pt(px(14.0))
                    .pb(px(4.0))
                    .px(px(14.0))
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .child(*heading),
            );
            for setting in group.iter() {
                let index = at;
                at += 1;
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
                list = list.child(
                    div()
                        .id(("setting", index))
                        .h(px(40.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(14.0))
                        .rounded(px(14.0))
                        .when(chosen, |row| row.bg(accent.opacity(0.2)))
                        .child(setting.label)
                        .child(value)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.chosen = index;
                            view.change(1, cx);
                        })),
                );
            }
        }
        let hint = match (&self.doc, &self.note) {
            (Err(error), _) => format!("the config has a mistake, fix it first: {error}"),
            (_, Some(note)) => note.clone(),
            _ => "↑ ↓ choose      ← → change      Esc close".into(),
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .p(px(14.0))
            .bg(gpui::black().opacity(0.35))
            .text_size(px(15.0))
            .text_color(ink())
            .child(div().px(px(14.0)).pt(px(4.0)).text_size(px(22.0)).child("Settings"))
            .child(list)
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
