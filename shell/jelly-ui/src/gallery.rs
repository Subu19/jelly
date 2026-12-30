//! The parts in use on one window, held mid-motion and next to each other,
//! for tests that click them: `pictures_of_the_parts` and
//! `frames_of_lenses` in the compositor's session tests, through
//! `JELLY_TEST_GALLERY`. Those click fixed places: keep the left column's
//! layout. Every closed part in every state is [`crate::parts`].

use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, Context, FontWeight, IntoElement, Render, Size, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point,
    prelude::*, px,
};

use crate::{
    theme::{
        self, CAPTION, HONEY, LEAF, LILAC, MINT, ROSE, S2, S3, S4, S6, SKY, SLATE, Tone, color,
        icons, quiet, smoke, sp, tx,
    },
    ui::{
        BigValue, Button, Card, Chip, Field, Hang, IconTile, Lens, List, Menu, MenuItem, Meter,
        Progress, Row, Section, Sidebar, SidebarItem, Size as Tall, choice, dial, dialog_head,
        lenses, page_title, sketch_pill, slider, switch, tabs, tile,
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
        // For the test that holds drawn glass to the real one.
        super::ui::cover(window, std::env::var_os("JELLY_TEST_DRAWN").is_some());
        let send = self.send.clone();
        let tone = if theme::tone() == Tone::Light { "Light" } else { "Dark" };
        let looks = ["Liquid", "Solid", "Minimal"];
        let said = self.said;
        let me = cx.entity();
        let menu = move || {
            let line = |words: &'static str, keys: &'static str| {
                let me = me.clone();
                MenuItem::new(words, move |_, cx| {
                    me.update(cx, |view, cx| {
                        view.said = words;
                        cx.notify();
                    });
                })
                .key(keys)
            };
            Menu::new([
                line("Open", "Enter"),
                line("Rename", "F2"),
                line("Share", "").disabled(true),
                line("Delete", "Del"),
            ])
        };
        // Poured out of its own button: the menu hangs over it and carries its glyph.
        let again = menu.clone();
        let menu_button = Button::icon("menu", icons::DOTS, "More").menu(move |_, _| menu());
        // At the pointer, where a right-click was.
        let right_click = Button::new("right-click", "Right-click me").on_right_click(
            move |event, window, cx| {
                again().open(Hang::At(event.position), window, cx);
            },
        );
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
                    (Button::icon("add", icons::PLUS, "Add").into_any_element(), "round"),
                    (Button::new("cancel", "Cancel").into_any_element(), "plain"),
                    (Button::primary("connect", "Connect").into_any_element(), "main action"),
                    (
                        Button::new("focused", "Forget").focused(true).into_any_element(),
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
                    (BigValue::new("84", "%").into_any_element(), "big value"),
                    (
                        Meter::level(&[0.3, 0.55, 0.8, 1.0, 0.7, 0.45, 0.0, 0.0, 0.0])
                            .size(Tall::Large)
                            .into_any_element(),
                        "meter",
                    ),
                    (BigValue::new("21:40", "").huge().into_any_element(), "huge"),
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
                        Button::icon("k-less", icons::MINUS, "Quieter")
                            .focused(true)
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
        let mut side = Sidebar::new("side").top(Field::search("search", "Search"));
        for (at, (glyph, colour, name)) in pages.into_iter().enumerate() {
            let item = SidebarItem::new(("page", at), glyph, color(colour), name)
                .chosen(at == self.page)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.page = at;
                    cx.notify();
                }));
            side = side.item(item);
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
        let rows = Section::new("Sound").child(List::new([
            Row::new("chime", "Play a sound when the volume changes")
                .icon(icons::BELL)
                .end(switch("chime-on", !on).name("Chime")),
            Row::new("output", "Output")
                .explain("AirPods Pro · 80% battery")
                .icon(icons::INFO)
                .focused(true)
                .opens()
                .on_click(|_, _, _| {}),
            Row::new("wobble", "Jelly")
                .explain("Calm, wobbly")
                .tall()
                .end(div().w(px(180.0)).flex().child(slider("wobble-level", 0.4))),
        ]));
        let microphone = div()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Microphone"))
            .child(Meter::level(&[0.2, 0.5, 0.7, 0.9, 0.6, 0.4, 0.0, 0.0]))
            .child(
                div()
                    .flex()
                    .gap(sp(S2))
                    .child(Button::icon("mute", icons::MUTED, "Mute"))
                    .child(Button::icon("mic", icons::MIC, "Microphone")),
            );
        let volume = dial("volume", self.volume, "Volume").size(150.0).on_change(cx.listener(
            |view, volume: &f32, _, cx| {
                view.volume = *volume;
                cx.notify();
            },
        ));
        let sound = Card::new()
            .inset()
            .child(div().flex().items_center().gap(sp(S6)).child(volume).child(microphone));
        // The parts the screens above do not show: under the rest, so nothing
        // the tests click moves.
        let line = || div().flex().flex_wrap().items_center().gap(sp(S3));
        let small = line()
            .child(Button::icon("lens", icons::PLUS, "Real glass"))
            .child(tabs("views", [(icons::GRID, "Icons"), (icons::CLOCK, "Recent")], 0))
            .child(Chip::new("Alt 2"))
            .child(IconTile::new(icons::BELL, color(HONEY)))
            .child(Button::primary("open", "Open").size(Tall::Small))
            .child(Button::new("later", "Later").size(Tall::Small))
            .child(Button::icon("play", icons::PLAY, "Play").on_glass())
            .child(sketch_pill(46.0, 11.0, theme::sketch_glass()))
            .child(Meter::music([0.2, 0.6, 1.0, 0.7, 0.5, 0.8, 0.4, 0.2], color(ROSE)))
            .child(Progress::ring(Some(0.6)));
        let pick = |id, glyph, colour, name, about: &'static str, chosen| {
            let row = Row::pick(id, IconTile::new(glyph, color(colour)), name, chosen);
            if about.is_empty() { row } else { row.explain(about) }
        };
        let wide = div()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .child(Field::text("typing", "Search").value("jel").icon(icons::FIND).size(Tall::Large))
            .child(pick("pick", icons::FOLDER, SKY, "Files", "Folders", true))
            .child(pick("pick-other", icons::BELL, HONEY, "Alerts", "", false));
        let side = middle.child(wide);
        let content = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(sp(S4))
            .child(
                Row::hero(icons::WIFI, color(SKY), "Wi-Fi")
                    .explain("Connected to Home")
                    .end(switch("hero", on).name("Wi-Fi")),
            )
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
