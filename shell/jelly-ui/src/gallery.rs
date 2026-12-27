//! Every part in `ui`, on one window, for pictures and for trying them by
//! hand. Opened by tests through `JELLY_TEST_GALLERY`; see
//! `pictures_of_the_parts` in the compositor's session tests.

#![allow(deprecated)] // it shows the old functions, and goes with them in step 5

use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, Context, FontWeight, IntoElement, MouseButton, Render, Size,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    div, point, prelude::*, px,
};

use crate::{
    theme::{
        self, CAPTION, HONEY, LEAF, LILAC, MINT, ROSE, S2, S3, S4, S6, SKY, SLATE, Tone, color,
        icons, quiet, smoke, sp, tx,
    },
    ui::{
        Hang, Lens, Pick, Place, bare_glyph, big_value, button, card, chip, choice, dial,
        dialog_head, glass_capsule, hero_row, icon_tile, lens_button, lenses, list, meter,
        music_meter, page_title, pick, pick_row, popover, primary_button, progress_ring,
        round_button, row, search_field, section, sidebar, sidebar_item, sketch_pill, slider,
        switch, tabs, tile, typing_field, word_capsule,
    },
};

pub const APP_ID: &str = "jelly-gallery";

struct Gallery {
    send: Send,
    on: bool,
    level: f32,
    look: usize,
    tab: usize,
    volume: f32,
    page: usize,
    sort: usize,
    /// What a menu's last line chosen said.
    said: &'static str,
}

/// How the window's lenses reach the compositor.
type Send = Rc<dyn Fn(Vec<Lens>)>;

pub fn open(send: impl Fn(Vec<Lens>) + 'static, cx: &mut App) {
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some("Parts".into()), ..Default::default() }),
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.0), px(0.0)),
            size: Size::new(px(1240.0), px(780.0)),
        })),
        kind: WindowKind::Normal,
        app_id: Some(APP_ID.into()),
        window_background: WindowBackgroundAppearance::Blurred,
        ..WindowOptions::default()
    };
    let gallery = |window: &mut Window, cx: &mut App| {
        crate::ui::set_app(window, APP_ID);
        cx.new(|_| Gallery {
            send: Rc::new(send),
            on: true,
            level: 0.6,
            look: 0,
            tab: 0,
            volume: 0.62,
            page: 1,
            sort: 0,
            said: "nothing yet",
        })
    };
    cx.open_window(options, gallery).detach_and_log_err(cx);
}

/// A line of the left half: what it is, then its states, each named.
fn line(name: &str, states: Vec<(gpui::AnyElement, &str)>) -> impl IntoElement {
    // Wraps when its states do not fit side by side: nothing runs under the
    // next column.
    let mut line = div().flex().flex_wrap().items_start().gap_x(sp(S6)).gap_y(sp(S3)).child(
        div()
            .w(px(64.0))
            .flex_none()
            .pt(sp(S2))
            .text_size(tx(CAPTION))
            .text_color(quiet())
            .child(name.to_string()),
    );
    for (el, said) in states {
        line = line.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S2))
                .child(el)
                .child(div().text_size(px(11.0)).text_color(quiet()).child(said.to_string())),
        );
    }
    line
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = self.send.clone();
        let tone = if theme::tone() == Tone::Light { "Light" } else { "Dark" };
        let looks = ["Liquid", "Solid", "Minimal"];
        let said = self.said;
        let menu_lines = ["Open", "Rename", "Share", "Delete"];
        let menu = move |me: gpui::Entity<Gallery>| {
            move |at: &usize, _: &mut Window, cx: &mut App| {
                let line = menu_lines[*at % menu_lines.len()];
                me.update(cx, |view, cx| {
                    view.said = line;
                    cx.notify();
                });
            }
        };
        let picks = || -> Vec<Pick> {
            vec![
                pick("Open", "Enter"),
                pick("Rename", "F2"),
                Pick { on: false, ..pick("Share", "") },
                pick("Delete", "Del"),
            ]
        };
        // Poured out of its own button: the menu hangs over it and carries its glyph.
        let more = Place::default();
        let (here, again) = (cx.entity(), cx.entity());
        let menu_button = {
            let place = more.clone();
            lens_button("menu", icons::DOTS, "More").child(more.keep()).on_click(
                move |_, window, cx| {
                    let hang = place.over(icons::DOTS);
                    let _ = popover(hang, 200.0, picks(), menu(here.clone()), window, cx);
                },
            )
        };
        // At the pointer, where a right-click was.
        let right_click = glass_capsule("right-click", theme::CONTROL)
            .px(px(S4))
            .child("Right-click me")
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                let at = Hang::At(event.position);
                let _ = popover(at, 200.0, picks(), menu(again.clone()), window, cx);
            });
        let controls = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .w(px(640.0))
            .flex_none()
            .child(page_title(tone))
            .child(line(
                "Switch",
                vec![
                    (switch("off", false).name("Off").into_any_element(), "off"),
                    (switch("sliding", true).pose(0.5, 1.0).into_any_element(), "sliding"),
                    (
                        switch("on", self.on)
                            .name("Try me")
                            .on_toggle(cx.listener(|view, on: &bool, _, cx| {
                                view.on = *on;
                                cx.notify();
                            }))
                            .into_any_element(),
                        "on",
                    ),
                ],
            ))
            .child(line(
                "Slider",
                vec![
                    (
                        div()
                            .w(px(200.0))
                            .flex()
                            .child(slider("level", self.level).name("Level").on_change(
                                cx.listener(|view, level: &f32, _, cx| {
                                    view.level = *level;
                                    cx.notify();
                                }),
                            ))
                            .into_any_element(),
                        "at rest",
                    ),
                    (
                        div()
                            .w(px(200.0))
                            .flex()
                            .child(slider("held", 0.6).pose(true))
                            .into_any_element(),
                        "dragging",
                    ),
                ],
            ))
            .child(line(
                "Choice",
                vec![
                    (
                        choice("look", looks, self.look)
                            .on_change(cx.listener(|view, at: &usize, _, cx| {
                                view.look = *at;
                                cx.notify();
                            }))
                            .into_any_element(),
                        "chosen",
                    ),
                    (choice("moving", looks, 1).pose(0.5).into_any_element(), "moving"),
                    // Too narrow for its words: it fits, the words cut short.
                    (
                        div()
                            .w(px(190.0))
                            .flex()
                            .child(choice("narrow", ["Off", "Clear voice", "Studio"], 2))
                            .into_any_element(),
                        "narrow",
                    ),
                ],
            ))
            .child(line(
                "Popover",
                vec![
                    // More choices than fit side by side: a pop-up of them.
                    (
                        choice("sort", ["Name", "Size", "Modified", "Kind"], self.sort)
                            .on_change(cx.listener(|view, at: &usize, _, cx| {
                                view.sort = *at;
                                cx.notify();
                            }))
                            .into_any_element(),
                        "pop-up",
                    ),
                    (menu_button.into_any_element(), said),
                    (right_click.into_any_element(), "at the pointer"),
                ],
            ))
            .child(line(
                "Buttons",
                vec![
                    (round_button("add", icons::PLUS, "Add").into_any_element(), "round"),
                    (button("cancel", "Cancel").into_any_element(), "plain"),
                    (primary_button("connect", "Connect").into_any_element(), "main action"),
                    (
                        button("focused", "Forget").child(crate::ui::ring(20.0)).into_any_element(),
                        "keys here",
                    ),
                ],
            ))
            .child(line(
                "Tabs",
                vec![
                    (
                        tabs(
                            "tabs",
                            [
                                (icons::HOME, "Home"),
                                (icons::CLOCK, "Recent"),
                                (icons::SAVED, "Saved"),
                            ],
                            self.tab,
                        )
                        .on_change(cx.listener(|view, at: &usize, _, cx| {
                            view.tab = *at;
                            cx.notify();
                        }))
                        .into_any_element(),
                        "default, 40",
                    ),
                    (
                        tabs(
                            "tabs-large",
                            [
                                (icons::HOME, "Home"),
                                (icons::CLOCK, "Recent"),
                                (icons::SAVED, "Saved"),
                            ],
                            self.tab,
                        )
                        .large()
                        .on_change(cx.listener(|view, at: &usize, _, cx| {
                            view.tab = *at;
                            cx.notify();
                        }))
                        .into_any_element(),
                        "large, 44",
                    ),
                ],
            ))
            .child(line(
                "Values",
                vec![
                    (big_value("84", "%", theme::DISPLAY).into_any_element(), "big value"),
                    (
                        meter(
                            &[0.3, 0.55, 0.8, 1.0, 0.7, 0.45, 0.0, 0.0, 0.0],
                            theme::live(),
                            42.0,
                        )
                        .into_any_element(),
                        "meter",
                    ),
                    (big_value("21:40", "", theme::HUGE).into_any_element(), "huge"),
                ],
            ))
            .child(line(
                "Keys",
                vec![
                    (switch("k-switch", true).focused(true).into_any_element(), "switch"),
                    (
                        div()
                            .w(px(140.0))
                            .flex()
                            .child(slider("k-slider", 0.8).colour(color(HONEY)).focused(true))
                            .into_any_element(),
                        "slider",
                    ),
                    (
                        choice("k-choice", ["Day", "Week"], 1).focused(true).into_any_element(),
                        "choice",
                    ),
                    (
                        round_button("k-less", icons::MINUS, "Quieter")
                            .child(crate::ui::ring(20.0))
                            .into_any_element(),
                        "round",
                    ),
                ],
            ));
        let pages = [
            (icons::GRID, SLATE, "Overview"),
            (icons::SUN, LILAC, "Appearance"),
            (icons::WIFI, SKY, "Wi-Fi"),
            (icons::SPEAKER, ROSE, "Sound"),
            (icons::SCREEN, MINT, "Displays"),
            (icons::CHARGE, LEAF, "Power"),
            (icons::BELL, HONEY, "Notifications"),
        ];
        let mut side = sidebar(window)
            .child(search_field("search", "", "Search", false))
            .child(div().h(sp(S2)));
        for (at, (glyph, colour, name)) in pages.into_iter().enumerate() {
            side = side.child(
                sidebar_item(("page", at), glyph, color(colour), name, at == self.page).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.page = at;
                        cx.notify();
                    }),
                ),
            );
        }
        let swatches =
            div().flex().flex_wrap().gap(sp(S2)).children(
                theme::PALETTE.map(|hue| div().size(px(22.0)).rounded_full().bg(color(hue))),
            );
        let middle = div()
            .w(px(236.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .child(side)
            .child(line("Palette", vec![(swatches.into_any_element(), "amber is the accent")]))
            .child(dialog_head("Forget Home?", "It asks again next time"));
        let on = self.on;
        let tiles = div()
            .flex()
            .gap(sp(S4))
            .child(
                div().flex_1().min_w(px(0.0)).child(
                    tile("wifi", icons::WIFI, color(SKY))
                        .corner(switch("wifi-on", on).name("Wi-Fi").on_toggle(cx.listener(
                            |view, on: &bool, _, cx| {
                                view.on = *on;
                                cx.notify();
                            },
                        )))
                        .title("Home 5G")
                        .caption("Wi-Fi · strong"),
                ),
            )
            .child(
                div().flex_1().min_w(px(0.0)).child(
                    tile("power", icons::CHARGE, color(LEAF))
                        .focused(self.page == 5)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.page = 5;
                            cx.notify();
                        }))
                        .corner("Balanced")
                        .value("84", "%")
                        .caption("3 h 10 min left"),
                ),
            );
        let rows = section("Sound").child(list([
            row("chime", "Play a sound when the volume changes")
                .icon(icons::BELL)
                .end(switch("chime-on", !on).name("Chime"))
                .into_any_element(),
            row("output", "Output")
                .explain("AirPods Pro · 80% battery")
                .icon(icons::INFO)
                .focused(true)
                .opens()
                .on_click(|_, _, _| {})
                .into_any_element(),
            row("wobble", "Jelly")
                .explain("Calm, wobbly")
                .tall()
                .end(div().w(px(180.0)).flex().child(slider("wobble-level", 0.4)))
                .into_any_element(),
        ]));
        let sound = card()
            .flex_row()
            .items_center()
            .gap(sp(S6))
            .p(sp(S4))
            .child(dial("volume", self.volume, "Volume").size(150.0).on_change(cx.listener(
                |view, volume: &f32, _, cx| {
                    view.volume = *volume;
                    cx.notify();
                },
            )))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(S3))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Microphone"))
                    .child(meter(&[0.2, 0.5, 0.7, 0.9, 0.6, 0.4, 0.0, 0.0], theme::live(), 36.0))
                    .child(
                        div()
                            .flex()
                            .gap(sp(S2))
                            .child(round_button("mute", icons::MUTED, "Mute"))
                            .child(round_button("mic", icons::MIC, "Microphone")),
                    ),
            );
        // The parts the screens above do not show: under the rest, so nothing
        // the tests click moves.
        let line = || div().flex().flex_wrap().items_center().gap(sp(S3));
        let small = line()
            .child(lens_button("lens", icons::PLUS, "Real glass"))
            .child(tabs("views", [(icons::GRID, "Icons"), (icons::CLOCK, "Recent")], 0))
            .child(glass_capsule("capsule", theme::CONTROL).px(px(S4)).child("Capsule"))
            .child(chip("Alt 2"))
            .child(icon_tile(icons::BELL, color(HONEY), 32.0))
            .child(word_capsule("open", "Open", theme::accent()).text_color(theme::on_accent()))
            .child(word_capsule("later", "Later", theme::well()))
            .child(bare_glyph("play", icons::PLAY, theme::ICON))
            .child(sketch_pill(46.0, 11.0, theme::sketch_glass()))
            .child(music_meter([0.2, 0.6, 1.0, 0.7, 0.5, 0.8, 0.4, 0.2], color(ROSE), 24.0))
            .child(progress_ring(Some(0.6), 24.0, theme::accent()));
        let wide = div()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .child(typing_field("typing", Some(icons::FIND), "jel", "Search").w_full())
            .child(
                pick_row(
                    "pick",
                    icon_tile(icons::FOLDER, color(SKY), 32.0),
                    "Files",
                    "Folders",
                    true,
                )
                .w_full(),
            )
            .child(
                pick_row(
                    "pick-other",
                    icon_tile(icons::BELL, color(HONEY), 32.0),
                    "Alerts",
                    "",
                    false,
                )
                .w_full(),
            );
        let side = middle.child(wide);
        let content = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(sp(S4))
            .child(hero_row(
                icons::WIFI,
                color(SKY),
                "Wi-Fi",
                "Connected to Home",
                switch("hero", on).name("Wi-Fi"),
            ))
            .child(tiles)
            .child(rows)
            .child(sound)
            .child(small);
        div()
            .id("parts")
            .size_full()
            // However small the window, it scrolls: nothing is cut off.
            .overflow_y_scroll()
            .font_family(theme::font())
            .bg(smoke())
            .text_color(theme::ink())
            .flex()
            .gap(sp(S6))
            .p(sp(S6))
            .child(controls)
            .child(side)
            .child(content)
            .child(lenses(move |lenses| send(lenses)))
    }
}
