//! Every closed part, in every state, on one window: for the picture tests
//! and for whoever looks for a part. `JELLY_TEST_GALLERY=parts` opens it.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, IntoElement, Render, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, div, point, prelude::*, px,
    size,
};

use crate::{
    theme::{
        self, CAPTION, HONEY, LEAF, LILAC, ROSE, S2, S3, S4, S6, SKY, color, icons, quiet, sp, tx,
    },
    ui::{
        self, Beat, BigValue, Button, Card, Chip, Corner, Field, Fill, Group, Hang, IconTile, Lens,
        Link, List, Menu, MenuItem, Meter, PopUp, Pressable, Progress, Row, Section, Sidebar,
        SidebarItem, Size, Tipped,
    },
};

pub const APP_ID: &str = "jelly-parts";

/// How the window's lenses reach the compositor.
type Send = Rc<dyn Fn(Vec<Lens>)>;

struct Parts {
    send: Send,
    page: usize,
    sort: usize,
    emoji: usize,
    app: usize,
    on: bool,
    /// What was last done, so a click can be seen to have worked.
    said: &'static str,
}

pub fn open(send: impl Fn(Vec<Lens>) + 'static, cx: &mut App) {
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions { title: Some("Parts".into()), ..Default::default() }),
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1240.0), px(780.0)),
        })),
        app_id: Some(APP_ID.into()),
        window_background: WindowBackgroundAppearance::Blurred,
        ..WindowOptions::default()
    };
    // Not told apart from any other app's window (`ui::set_app`): its glass and
    // menus take the public way.
    let parts = |_: &mut Window, cx: &mut App| {
        let send: Send = Rc::new(send);
        cx.new(|_| Parts {
            send,
            page: 1,
            sort: 0,
            emoji: 1,
            app: 0,
            on: true,
            said: "nothing yet",
        })
    };
    cx.open_window(options, parts).detach_and_log_err(cx);
}

/// `jelly-gallery`: the parts as a program of their own.
pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        theme::choose_font(cx);
        crate::appearance::follow(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        open(|_| {}, cx);
    });
}

/// The code of the line called `name`, out of this very file.
fn code(name: &str) -> &'static str {
    const SOURCE: &str = include_str!("parts.rs");
    // The formatter may have broken the line after the bracket.
    let at = SOURCE.match_indices("line(").map(|(at, _)| at).find(|&at| {
        SOURCE[at + 5..]
            .trim_start()
            .strip_prefix('"')
            .is_some_and(|rest| rest.strip_prefix(name).is_some_and(|rest| rest.starts_with("\",")))
    });
    let Some(at) = at else { return "" };
    let mut deep = 0;
    let end = SOURCE[at..].char_indices().find(|(_, c)| {
        deep += i32::from(*c == '(') - i32::from(*c == ')');
        *c == ')' && deep == 0
    });
    end.map_or("", |(end, _)| &SOURCE[at..=at + end])
}

/// A name, then its states side by side. A click on the name copies the code.
fn line(name: &'static str, states: Vec<AnyElement>) -> impl IntoElement {
    let name = div()
        .id(name)
        .w(px(64.0))
        .flex_none()
        .text_size(tx(CAPTION))
        .text_color(quiet())
        .child(name)
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(code(name).to_string()))
        });
    div().flex().flex_wrap().items_center().gap(sp(S3)).child(name).children(states)
}

impl Parts {
    fn say(me: &Entity<Self>, said: &'static str) -> impl Fn(&mut Window, &mut App) + 'static {
        let me = me.clone();
        move |_, cx| {
            me.update(cx, |view, cx| {
                view.said = said;
                cx.notify();
            })
        }
    }

    fn menu(me: &Entity<Self>) -> Menu {
        let sort = Menu::new([
            MenuItem::new("Name", Self::say(me, "by name")).ticked(true),
            MenuItem::new("Size", Self::say(me, "by size")),
            MenuItem::new("Kind", Self::say(me, "by kind")),
            MenuItem::new("Modified", Self::say(me, "by date")),
            MenuItem::new("Created", Self::say(me, "by birth")),
        ]);
        Menu::new([
            MenuItem::new("Open", Self::say(me, "open")).key("Enter"),
            MenuItem::more("Sort by", sort),
            MenuItem::new("Share", Self::say(me, "share")).disabled(true),
            MenuItem::new("Delete", Self::say(me, "delete")).key("Del"),
        ])
    }

    fn buttons(&self, me: &Entity<Self>) -> impl IntoElement {
        let (more, right) = (me.clone(), me.clone());
        let said = Self::say(me, "pressed");
        let three = |id: &'static str, kind: fn(&'static str, &'static str) -> Button, word| {
            [("small", Size::Small), ("regular", Size::Regular), ("large", Size::Large)].map(
                |(size, of)| {
                    let id: &'static str = Box::leak(format!("{id}-{size}").into_boxed_str());
                    kind(id, word).size(of).into_any_element()
                },
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .child(line("Plain", three("plain", Button::new, "Cancel").into()))
            .child(line("Primary", three("primary", Button::primary, "Save").into()))
            .child(line("Danger", three("danger", Button::danger, "Forget").into()))
            .child(line(
                "Icon",
                three("icon", |id, w| Button::icon(id, icons::PLUS, w), "Add").into(),
            ))
            .child(line(
                "States",
                vec![
                    Button::new("focused", "Keys here").focused(true).into_any_element(),
                    Button::new("off", "Not now").disabled(true).into_any_element(),
                    Button::icon("chosen", icons::LIST, "List").chosen(true).into_any_element(),
                    Button::icon("next", icons::NEXT, "Next").disabled(true).into_any_element(),
                ],
            ))
            .child(line(
                "On glass",
                vec![
                    Button::icon("bare", icons::PLAY, "Play").on_glass().into_any_element(),
                    Button::new("flat", "Later").on_glass().into_any_element(),
                    Button::icon("lens", icons::PLUS, "Real glass").floating().into_any_element(),
                    Link::new("link", "Sound").into_any_element(),
                ],
            ))
            .child(line(
                "Menus",
                vec![
                    Button::icon("more", icons::DOTS, "More")
                        .floating()
                        .menu(move |_, _| Self::menu(&more))
                        .into_any_element(),
                    Button::new("right", "Right-click me")
                        .on_click(move |_, window, cx| said(window, cx))
                        .on_right_click(move |event, window, cx| {
                            Self::menu(&right).open(Hang::At(event.position), window, cx);
                        })
                        .into_any_element(),
                    Chip::new(self.said).into_any_element(),
                ],
            ))
    }

    /// What the pill and the bar draw smaller than a control.
    fn small(&self) -> impl IntoElement {
        line(
            "Small",
            vec![
                Button::stop("stop", "Stop").into_any_element(),
                Progress::ring(Some(0.6)).glyph().into_any_element(),
                Meter::music([0.2, 0.6, 1.0, 0.7, 0.5, 0.8, 0.4, 0.2], color(ROSE))
                    .beat(Beat::Art)
                    .into_any_element(),
                div()
                    .w(px(80.0))
                    .child(Progress::bar(0.6).thin().on_glass().fill(Fill::Alarm))
                    .into_any_element(),
                Group::new(Corner::Capsule)
                    .focused(true)
                    .child(Chip::new("A group"))
                    .into_any_element(),
                Tipped::new("hinted", "A hint")
                    .key("H")
                    .child(Chip::new("Hover"))
                    .into_any_element(),
            ],
        )
    }

    fn odd(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let faces = ["😀", "🦊", "🌊", "🍋"].into_iter().enumerate().map(|(at, face)| {
            Pressable::flush(("emoji", at), face)
                .chosen(at == self.emoji)
                .focused(at == 2)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.emoji = at;
                    cx.notify();
                }))
                .child(div().size(px(40.0)).flex().items_center().justify_center().child(face))
                .into_any_element()
        });
        let dot = |id: &'static str, off: bool| {
            Pressable::bare(id, "Workspace")
                .disabled(off)
                .tip()
                .child(div().size(px(28.0)).flex().items_center().justify_center().child("3"))
        };
        let wall = Pressable::flush("wall", "Wallpaper")
            .corner(Corner::Tile)
            .child(div().size_full().p(sp(S2)).child("Any content"));
        let odd = faces
            .chain([
                dot("dot", false).into_any_element(),
                dot("dot-off", true).into_any_element(),
                wall.into_any_element(),
            ])
            .collect();
        line("Pressable", odd)
    }
}

impl Render for Parts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity();
        let send = self.send.clone();
        let sort = PopUp::new("sort", ["Name", "Size"], self.sort).on_change(cx.listener(
            |view, at: &usize, _, cx| {
                view.sort = *at;
                cx.notify();
            },
        ));
        let left = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .w(px(440.0))
            .flex_none()
            .child(self.buttons(&me))
            .child(self.odd(cx))
            .child(line("Pop-up", vec![sort.into_any_element()]))
            .child(line(
                "Progress",
                vec![
                    Progress::ring(Some(0.6)).into_any_element(),
                    Progress::ring(None).into_any_element(),
                    div().w(px(160.0)).child(Progress::bar(0.4)).into_any_element(),
                ],
            ))
            .child(line(
                "Values",
                vec![
                    BigValue::new("84", "%").into_any_element(),
                    Meter::level(&[0.3, 0.8, 1.0, 0.45, 0.0]).into_any_element(),
                    Meter::music([0.2, 0.6, 1.0, 0.7, 0.5, 0.8, 0.4, 0.2], color(ROSE))
                        .into_any_element(),
                    IconTile::new(icons::BELL, color(HONEY)).into_any_element(),
                ],
            ))
            // Below all the above, so what the pictures hold does not move.
            .child(self.small())
            .child(line(
                "Typed",
                vec![
                    div()
                        .w(px(300.0))
                        .child(
                            Field::text("end", "Command")
                                .value("notes.txt")
                                .selected(Some(0..5))
                                .focused(true)
                                .end(Chip::new("Enter")),
                        )
                        .into_any_element(),
                ],
            ));
        let pages = [
            (icons::SUN, LILAC, "Appearance"),
            (icons::WIFI, SKY, "Wi-Fi"),
            (icons::SPEAKER, ROSE, "Sound"),
            (icons::CHARGE, LEAF, "Power"),
        ];
        let mut side = Sidebar::new("side").top(Field::search("find", "Search")).heading("Pages");
        for (at, (glyph, colour, name)) in pages.into_iter().enumerate() {
            let item = SidebarItem::new(("page", at), glyph, color(colour), name)
                .chosen(at == self.page)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.page = at;
                    cx.notify();
                }));
            side = side.item(item);
        }
        let fields = div()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .child(Field::text("name", "Name").value("Holiday").caret(Some(3)).focused(true))
            .child(Field::password("password", "Password").value("secret").caret(Some(6)))
            .child(Field::text("large", "Type a name").icon(icons::FIND).size(Size::Large));
        let apps = ["Files", "Reel"].into_iter().enumerate().map(|(at, name)| {
            Row::pick(("app", at), IconTile::new(icons::FOLDER, color(SKY)), name, at == self.app)
                .explain("An app")
                .end(Chip::new(["1", "2"][at]))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.app = at;
                    cx.notify();
                }))
        });
        let middle =
            div()
                .flex()
                .flex_col()
                .gap(sp(S4))
                .w(px(236.0))
                .flex_none()
                .child(side)
                .child(fields)
                .child(div().flex().flex_col().children(apps))
                .child(div().h(px(150.0)).flex_none().child(
                    Card::tile("whole", "A tile").focused(true).child("A tile").child("Card"),
                ));
        let on = self.on;
        let right = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .flex_1()
            .min_w_0()
            .child(Row::hero(icons::WIFI, color(SKY), "Wi-Fi").explain("Connected to Home").end(
                ui::switch("wifi", on).name("Wi-Fi").on_toggle(cx.listener(
                    |view, on: &bool, _, cx| {
                        view.on = *on;
                        cx.notify();
                    },
                )),
            ))
            .child(Section::new("Sound").child(List::new([
                Row::new("output", "Output").explain("AirPods Pro").icon(icons::INFO).opens(),
                Row::new("input", "Input").focused(true).on_click(|_, _, _| {}),
                Row::new("chime", "Chime").end(Button::new("play", "Play").size(Size::Small)),
            ])))
            .child(
                Card::new()
                    .inset()
                    .child("A card holds words")
                    .child(div().flex().child(Button::primary("connect", "Connect").key("Enter"))),
            );
        let right = right
            .child(line(
                "Slider",
                vec![
                    div()
                        .w(px(140.0))
                        .child(ui::slider("slider", 0.4).name("Level"))
                        .into_any_element(),
                    div()
                        .w(px(140.0))
                        .child(ui::slider("slider-keys", 0.8).colour(color(HONEY)).focused(true))
                        .into_any_element(),
                    ui::switch("off", false).name("Off").into_any_element(),
                    ui::switch("keys", true).name("Keys").focused(true).into_any_element(),
                ],
            ))
            .child(line(
                "Choice",
                vec![
                    ui::choice("choice", ["Day", "Week", "Month"], 1).into_any_element(),
                    ui::tabs("tabs", [(icons::GRID, "Icons"), (icons::LIST, "List")], 0)
                        .focused(true)
                        .into_any_element(),
                ],
            ))
            .child(
                div()
                    .flex()
                    .gap(sp(S4))
                    .child(ui::dial("dial", 0.45, "Volume").size(120.0))
                    .child(ui::tile("tile", icons::WIFI, color(SKY)).title("Wi-Fi").caption("Home"))
                    .child(
                        ui::tile("tile-keys", icons::CHARGE, color(LEAF))
                            .value("84", "%")
                            .caption("Charging")
                            .focused(true),
                    ),
            );
        // While a menu is up nothing is drawn over the floats: it is a window.
        ui::cover(window, false);
        div()
            .id("parts")
            .size_full()
            .overflow_y_scroll()
            .font_family(theme::font())
            .text_size(tx(theme::BODY))
            .bg(theme::smoke())
            .text_color(theme::ink())
            .flex()
            .gap(sp(S6))
            .p(sp(S6))
            .child(left)
            .child(middle)
            .child(right)
            .child(ui::lenses(move |lenses| send(lenses)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_gives_its_own_code() {
        let choice = code("Choice");
        assert!(choice.starts_with("line(") && choice.ends_with(')'), "{choice}");
        assert!(choice.contains("ui::tabs(") && !choice.contains("ui::dial("), "{choice}");
        assert_eq!(code("Nothing"), "");
    }
}
