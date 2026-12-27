//! What Reel draws: the stage (the picture, music's cover, the subtitles,
//! or what shows instead), the bar under it, the playlist beside it, and
//! its menus. All from Jelly's parts.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, IntoElement, MouseButton,
    MouseMoveEvent, ObjectFit, SharedString, Stateful, Window, div, img, prelude::*, px,
};

use super::{
    Act, ReelView, engine,
    layout::{self, LEVEL},
    playlist::Repeat,
};
use crate::{
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, HONEY, ICON_SMALL, LABEL, NAME_RADIUS, S1, S2, S3,
        S5, SLATE, TILE_RADIUS, color, icon, icons, ink, quiet, sp, tabular, tx,
    },
    ui::{self, Keyed},
};

/// Music's cover, on the stage.
const COVER: f32 = 220.0;
/// The Reel icon on the empty stage.
const EMPTY_ICON: f32 = 128.0;
/// A menu's width.
const MENU: f32 = 260.0;

/// The menus Reel opens.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    More,
    Speed,
    Repeat,
    Info,
    Captions,
}

/// Every key, by what it is for.
const KEYS: [(&str, &[(&str, &str)]); 3] = [
    (
        "Playing",
        &[
            ("Play or pause", "Space"),
            ("Back or on 5 seconds", "← →"),
            ("Previous or next", "P  N"),
            ("Slower or faster", "[ ]"),
            ("One frame back or on, paused", ", ."),
        ],
    ),
    (
        "Picture and sound",
        &[
            ("Louder or softer", "↑ ↓"),
            ("Mute", "M"),
            ("Full screen", "F"),
            ("Leave full screen", "Esc"),
            ("Captions", "C"),
            ("Save the picture", "S"),
        ],
    ),
    (
        "The window",
        &[
            ("Open", "Ctrl+O"),
            ("Show or hide the playlist", "L"),
            ("Take off the playlist", "Delete"),
            ("Info", "I"),
            ("This list", "?"),
            ("Close", "Ctrl+W"),
        ],
    ),
];

/// A film held to be moved in the playlist, drawn by the pointer.
#[derive(Clone)]
struct Held {
    index: usize,
    name: SharedString,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ui::chip(self.name.clone())
    }
}

impl ReelView {
    pub(super) fn open_menu(
        &mut self,
        menu: Menu,
        hang: ui::Hang,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = self.menu_lines(menu);
        if lines.is_empty() {
            if let Some(open) = self.menu.take() {
                open.close(cx);
            }
            return;
        }
        let picks = lines.iter().map(|(pick, _)| pick.clone()).collect();
        let acts: Vec<Act> = lines.into_iter().map(|(_, act)| act).collect();
        let view = cx.entity().downgrade();
        let chose = move |at: &usize, window: &mut Window, cx: &mut App| {
            if let Some(act) = acts.get(*at).cloned() {
                let _ = view.update(cx, |view, cx| view.act(act, window, cx));
            }
        };
        self.menu = Some(ui::popover(hang.clone(), MENU, picks, chose, window, cx));
        self.hang = Some(hang);
        cx.notify();
    }

    fn menu_lines(&self, menu: Menu) -> Vec<(ui::Pick, Act)> {
        let film = self.film.as_ref();
        let line = |words: &str, keys: &str, act: Act| {
            (ui::pick(words.to_string(), keys.to_string()), act)
        };
        let shown = |pick: ui::Pick, on: bool, chosen: bool| ui::Pick { on, chosen, ..pick };
        // Lines that only say something, and a menu's title.
        let said = |words: &str, value: String| {
            (ui::Pick { on: false, ..ui::pick(words.to_string(), value) }, Act::Nothing)
        };
        let title = |words: &str| said(words, String::new());
        match menu {
            Menu::More => {
                let subtitles = film.is_some_and(|film| film.subtitles.is_some());
                let picture = film.is_some_and(|film| film.picture.is_some() && !film.heard_only);
                let paused = film.is_some_and(|film| !film.wants_to_play());
                let side =
                    if self.side_wanted() { "Hide the playlist" } else { "Show the playlist" };
                let (mute, mute_keys) = if self.muted { ("Unmute", "M") } else { ("Mute", "M") };
                let looping = match self.repeat {
                    Repeat::Off => "Off",
                    Repeat::One => "This one",
                    Repeat::All => "Playlist",
                };
                let (snap, snap_act) = line("Save the picture", "S", Act::Snapshot);
                let (back, back_act) = line("Back one frame", ",", Act::FrameBack);
                let (on, on_act) = line("On one frame", ".", Act::FrameOn);
                vec![
                    line("Open…", "Ctrl+O", Act::Open),
                    line("Choose subtitles…", "", Act::Subtitles),
                    line("Speed…", "[ ]", Act::SpeedMenu),
                    line("Loop…", looping, Act::RepeatMenu),
                    line(mute, mute_keys, Act::Mute),
                    (shown(back, paused && picture, false), back_act),
                    (shown(on, paused && picture, false), on_act),
                    line(side, "L", Act::Side),
                    (shown(snap, picture, false), snap_act),
                    line("Info", "I", Act::Info),
                    line("Keys…", "?", Act::Keys),
                ]
                .into_iter()
                .map(|(pick, act)| match (act == Act::Subtitles, subtitles) {
                    (true, true) => {
                        (ui::Pick { words: "Choose other subtitles…".into(), ..pick }, act)
                    }
                    _ => (pick, act),
                })
                .collect()
            }
            Menu::Speed => std::iter::once(title("Speed"))
                .chain(engine::SPEEDS.iter().map(|speed| {
                    let words = match *speed == 1.0 {
                        true => "Normal".to_string(),
                        false => engine::speed_text(*speed),
                    };
                    let (pick, act) = line(&words, "", Act::Speed(*speed));
                    (shown(pick, true, (self.speed - speed).abs() < 1e-6), act)
                }))
                .collect(),
            Menu::Repeat => std::iter::once(title("Loop"))
                .chain(
                    [
                        ("Loop off", Repeat::Off),
                        ("Loop this one", Repeat::One),
                        ("Loop the playlist", Repeat::All),
                    ]
                    .into_iter()
                    .map(|(words, repeat)| {
                        let (pick, act) = line(words, "", Act::Repeat(repeat));
                        (shown(pick, true, self.repeat == repeat), act)
                    }),
                )
                .collect(),
            Menu::Captions => {
                let has = film.is_some_and(|film| film.subtitles.is_some());
                let (pick, act) = line("Show captions", "C", Act::Captions);
                vec![
                    title("Captions"),
                    (shown(pick, has, has && self.captions), act),
                    line("Choose a subtitle file…", "", Act::Subtitles),
                ]
            }
            Menu::Info => {
                let Some(film) = film else { return Vec::new() };
                let live = film.engine.as_ref().map(|engine| engine.player.stats());
                let stats = live.as_ref().or(film.stats.as_ref());
                let size = film.size.filter(|_| !film.heard_only);
                let mut lines: Vec<_> =
                    engine::info(size, stats.filter(|_| !film.heard_only), film.bytes)
                        .into_iter()
                        .map(|(words, value)| said(words, value))
                        .collect();
                if let Some(total) = film.total {
                    lines.insert(0, said("Length", engine::clock(total)));
                }
                lines.insert(0, title(&film.name));
                lines
            }
        }
    }

    /// The picture, or what shows instead: the error, the file being
    /// opened, music's cover, or how to start.
    fn stage(&self, radius: f32, cx: &mut Context<Self>) -> AnyElement {
        let words = |glyph, text: SharedString| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .text_color(quiet())
                .child(icon(glyph, 2.0 * ICON_SMALL, quiet()))
                .child(text)
        };
        let Some(film) = self.film.as_ref() else {
            // The empty stage: Reel's own picture, what to do, and the way to do it.
            let picture = crate::own::icon("reel")
                .map(|reel| img(reel).size(px(EMPTY_ICON)).object_fit(ObjectFit::Contain));
            let open = ui::primary_button("open", "Open…")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .children(picture)
                .child(
                    div()
                        .text_size(tx(HERO))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child("Nothing playing"),
                )
                .child(
                    div()
                        .text_color(quiet())
                        .child("Choose videos or music, or open them with Reel from Files"),
                )
                .child(div().mt(sp(S1)).child(open))
                .into_any_element();
        };
        if let Some(error) = film.failed.clone() {
            let other = ui::button("other", "Open another")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            return words(icons::PICTURE, error).child(other).into_any_element();
        }
        if film.heard_only {
            let picture = match film.cover.clone() {
                Some(cover) => img(cover)
                    .size(px(COVER))
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(CARD_RADIUS))
                    .into_any_element(),
                None => icon(icons::SPEAKER, 4.0 * ICON_SMALL, quiet()).into_any_element(),
            };
            let artist = film.artist.clone().map(|artist| div().text_color(quiet()).child(artist));
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .child(picture)
                .child(
                    div()
                        .text_size(tx(HERO))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child(film.name.clone()),
                )
                .children(artist)
                .into_any_element();
        }
        match film.picture.clone() {
            // The stage clips to a rectangle only: the picture rounds its own
            // corners, on the part `Contain` leaves showing.
            Some(picture) => img(picture)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(px(radius))
                .into_any_element(),
            None => {
                words(icons::PICTURE, format!("Opening {}", film.name).into()).into_any_element()
            }
        }
    }

    /// The subtitles showing now, over the bottom of the picture, above the
    /// controls while they show: light words on a dark shade, readable on
    /// any picture, in either tone.
    fn captions(&self, lifted: bool) -> Option<Div> {
        let film = self.film.as_ref().filter(|film| self.captions && film.picture.is_some())?;
        let track = film.subtitles.as_ref()?;
        let at = film.shown.unwrap_or(film.at);
        let text: Vec<String> = track
            .active_at(at)
            .map(|cue| engine::cue_text(&cue.text))
            .filter(|t| !t.is_empty())
            .collect();
        if text.is_empty() {
            return None;
        }
        let bottom = match lifted {
            true => f32::from(sp(S3)) * 2.0 + pane_height(),
            false => f32::from(sp(S5)),
        };
        Some(
            div().absolute().left_0().right_0().bottom(px(bottom)).flex().justify_center().child(
                div()
                    .max_w(gpui::relative(0.8))
                    .px(sp(S2))
                    .py(sp(S1))
                    .rounded(px(NAME_RADIUS))
                    .bg(theme::shot::shade(1.0))
                    .text_color(theme::on_dark())
                    .text_size(tx(HERO))
                    .text_center()
                    .child(text.join("\n")),
            ),
        )
    }

    /// The controls, a pane of glass floating over the bottom of the
    /// picture: where it is with the time gone and left; then play, the
    /// films before and after, and, as far as there is room for them, the
    /// speed, captions, volume, playlist, full screen and the rest. Every
    /// one says what it is when the pointer rests on it.
    fn controls(
        &self,
        room: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let film = self.film.as_ref().filter(|film| film.failed.is_none())?;
        let fit = layout::fit(room);
        let accent = theme::accent();
        let playing = film.wants_to_play();
        // One that is on, lit as a chosen thing is.
        let lit = |button: Stateful<Div>, on: bool| {
            button.when(on, |button| {
                button.child(div().absolute().size_full().rounded_full().bg(theme::chosen(accent)))
            })
        };
        // One with nowhere to go fades, as Files' back and forward do.
        let step =
            |button: Stateful<Div>, on: bool| button.when(!on, |b| b.opacity(0.4).cursor_default());

        let time = |words: String, right: bool| {
            let time = div()
                .flex_none()
                .min_w(px(44.0))
                .text_size(tx(LABEL))
                .font_features(tabular())
                .text_color(ink());
            if right { time.text_right().child(words) } else { time.child(words) }
        };
        let left = engine::clock(film.at);
        let remaining = match film.total {
            Some(total) => format!("−{}", engine::clock(total.saturating_sub(film.at))),
            None => "–".to_string(),
        };
        let seek =
            ui::slider("seek", engine::fraction(film.at, film.total)).name("Position").on_change(
                cx.listener(|view, at: &f32, window, cx| view.seek_fraction(*at, window, cx)),
            );
        let seek = div().flex_1().min_w_0().child(seek);

        let (play_icon, play_name) =
            if playing { (icons::PAUSE, "Pause") } else { (icons::PLAY, "Play") };
        let play = ui::round_button("play", play_icon, play_name)
            .key("Space")
            .on_click(cx.listener(|view, _, window, cx| view.toggle(window, cx)));
        let previous = step(
            ui::round_button("previous", icons::PREVIOUS, "Previous").key("P"),
            self.can_previous(),
        )
        .on_click(cx.listener(|view, _, window, cx| view.previous(window, cx)));
        let next = step(ui::round_button("next", icons::NEXT, "Next").key("N"), self.can_next())
            .on_click(cx.listener(|view, _, window, cx| view.next(true, window, cx)));

        let nearest = (0..engine::SPEEDS.len())
            .min_by(|a, b| {
                let gap = |at: &usize| (engine::SPEEDS[*at] - self.speed).abs();
                gap(a).total_cmp(&gap(b))
            })
            .unwrap_or(0);
        let speed = ui::tipped(
            div().id("speed").child(
                ui::choice("speed-choice", engine::SPEEDS.map(engine::speed_text), nearest)
                    .on_change(cx.listener(|view, at: &usize, _, cx| {
                        if let Some(speed) = engine::SPEEDS.get(*at) {
                            view.set_speed(*speed, cx);
                        }
                    })),
            ),
            "Speed",
        )
        .key("[ ]");

        let has = film.subtitles.is_some();
        let words = if has { "Captions" } else { "No captions found" };
        let captions_place = self.captions_place.clone();
        let shut = captions_place.clone();
        let captions = ui::round_button("captions", icons::CAPTIONS, words)
            .child(self.captions_place.keep())
            .when(!has, |b| b.opacity(0.4))
            .on_click(cx.listener(move |view, _, window, cx| match view.has_captions() {
                true => view.toggle_captions(cx),
                false => view.open_menu(Menu::Captions, shut.over(icons::CAPTIONS), window, cx),
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.open_menu(Menu::Captions, captions_place.over(icons::CAPTIONS), window, cx)
                }),
            );
        let captions = lit(if has { captions.key("C") } else { captions }, has && self.captions);

        let (mute_icon, mute_name) =
            if self.muted { (icons::MUTED, "Unmute") } else { (icons::SPEAKER, "Mute") };
        let mute = ui::round_button("mute", mute_icon, mute_name)
            .key("M")
            .on_click(cx.listener(|view, _, window, cx| view.toggle_mute(window, cx)));
        let level = ui::slider("volume", self.volume)
            .name("Volume")
            .on_change(cx.listener(|view, at: &f32, _, cx| view.set_volume(*at, cx)));
        let level =
            ui::tipped(div().id("volume-zone").w(px(LEVEL)).mr(sp(S2)).child(level), "Volume")
                .key("↑ ↓");

        let side_on = self.side_wanted();
        let side_name = if side_on { "Hide the playlist" } else { "Show the playlist" };
        let side = lit(
            ui::round_button("side", icons::LIST, side_name)
                .key("L")
                .on_click(cx.listener(|view, _, window, cx| view.toggle_side(window, cx))),
            side_on,
        );
        let (full_icon, full_name) = match self.full {
            true => (icons::CONTRACT, "Leave full screen"),
            false => (icons::EXPAND, "Full screen"),
        };
        let full = ui::round_button("full", full_icon, full_name)
            .key("F")
            .on_click(|_, window, _| window.toggle_fullscreen());
        let more_place = self.more.clone();
        let more = ui::round_button("more", icons::DOTS, "More").child(self.more.keep()).on_click(
            cx.listener(move |view, _, window, cx| {
                view.open_menu(Menu::More, more_place.over(icons::DOTS), window, cx)
            }),
        );

        let top = div()
            .flex()
            .items_center()
            .gap(sp(S3))
            .px(sp(S2))
            .child(time(left, false))
            .child(seek)
            .child(time(remaining, true));
        let bottom = div()
            .flex()
            .items_center()
            .gap(sp(S1))
            .child(previous)
            .child(play)
            .child(next)
            .child(div().flex_1())
            .when(fit.speed, |row| row.child(speed))
            .when(fit.captions, |row| row.child(captions))
            .when(fit.mute, |row| row.child(mute))
            .when(fit.mute && fit.volume, |row| row.child(level))
            .when(fit.playlist, |row| row.child(side))
            .child(full)
            .child(more);
        Some(
            // Panel glass that bends the picture behind it (the sidebar's
            // material: dark enough for white text). Solid and Minimal keep
            // the flat fill.
            ui::float(div().id("controls"), Some(TILE_RADIUS), ui::Material::Panel, window)
                .when(!ui::liquid(), |pane| pane.bg(theme::float_fill().opacity(0.92)))
                .absolute()
                .left(sp(S3))
                .right(sp(S3))
                .bottom(sp(S3))
                .flex()
                .flex_col()
                .gap(sp(S1))
                .p(sp(S2))
                .text_color(ink())
                .on_hover(cx.listener(|view, over: &bool, window, cx| {
                    view.over_bar = *over;
                    if !over {
                        view.stirred(window, cx);
                    }
                }))
                .child(top)
                .child(bottom),
        )
    }

    /// The keys, in a card over the picture: grouped, each as a chip.
    fn keys(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.keys.then(|| {
            let shut = |view: &mut ReelView, cx: &mut Context<ReelView>| {
                view.keys = false;
                cx.notify();
            };
            let groups = KEYS.iter().map(|(name, lines)| {
                let rows = lines.iter().map(|(words, keys)| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(sp(S3))
                        .h(px(theme::SMALL))
                        .child(div().min_w_0().truncate().child(*words))
                        .child(ui::chip(*keys))
                });
                div()
                    .flex()
                    .flex_col()
                    .w(px(230.0))
                    .child(
                        div()
                            .pb(sp(S1))
                            .text_color(quiet())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(*name),
                    )
                    .children(rows)
            });
            let card = ui::card()
                .id("keys-card")
                .bg(theme::float_fill())
                .shadow_lg()
                .max_h(gpui::relative(0.92))
                .overflow_y_scroll()
                .p(sp(S5))
                .gap(sp(S3))
                .text_size(tx(LABEL))
                .text_color(ink())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(ui::dialog_head("Keys", "Press ? or Esc to close"))
                .child(div().flex().flex_wrap().gap_x(sp(S5)).gap_y(sp(S3)).children(groups));
            div()
                .id("keys")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::scrim())
                .on_mouse_down(MouseButton::Left, cx.listener(move |view, _, _, cx| shut(view, cx)))
                .child(card)
        })
    }

    /// The playlist beside the picture: each film by its title and length,
    /// the one playing under the sliding glass marker. Click to play, drag
    /// onto another to move it there, × to take it off.
    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let accent = theme::accent();
        let mut column = div().flex().flex_col().gap(px(2.0));
        for (index, item) in self.list.items.iter().enumerate() {
            let chosen = self.list.at == Some(index);
            let music = engine::music(&item.path);
            let (glyph, colour) = match (chosen, music) {
                (true, _) => (icons::PLAY, color(if music { HONEY } else { SLATE })),
                (false, true) => (icons::SPEAKER, color(HONEY)),
                (false, false) => (icons::PICTURE, color(SLATE)),
            };
            let name: SharedString = item.name().into();
            let length = item.length.map(|length| {
                div()
                    .flex_none()
                    .text_size(tx(CAPTION))
                    .font_features(tabular())
                    .text_color(quiet())
                    .child(engine::clock(length))
            });
            let remove = ui::round_button(("drop", index), icons::CLOSE, "Take off the playlist")
                .size(px(theme::SMALL))
                .key("Delete")
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.remove(index, window, cx)
                }));
            let held = Held { index, name: name.clone() };
            let row =
                ui::sidebar_pick(("film", index), glyph, colour, name, chosen)
                    .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                        if view.list.at != Some(index) {
                            view.go(index, window, cx)
                        }
                    }))
                    .on_drag(held, |held, _, _, cx| cx.new(|_| held.clone()))
                    .drag_over::<Held>(move |s, _, _, _| s.bg(theme::drop_tint(accent)))
                    .on_drop(cx.listener(move |view, held: &Held, _, cx| {
                        view.reorder(held.index, index, cx)
                    }))
                    .child(div().flex_1())
                    .children(length)
                    .child(remove)
                    .pr(px(5.0));
            column = column.child(row);
        }
        // The marker scrolls with the films it marks, so it sits in the scroll.
        let scroll = div().id("playlist").flex_1().min_h_0().overflow_y_scroll();
        let scroll =
            scroll.when(self.list.at.is_some(), |s| s.child(ui::sidebar_marker("film-marker")));
        ui::sidebar(window).h_full().flex_none().child(scroll.child(column))
    }

    /// A word of news over the top of the picture.
    fn news(&self) -> Option<Div> {
        let words = self.news.clone()?;
        Some(div().absolute().top(sp(S3)).left_0().right_0().flex().justify_center().child(
            ui::card().px(sp(S3)).py(sp(S1)).text_size(tx(LABEL)).text_color(ink()).child(words),
        ))
    }
}

/// How tall the controls are: two rows in their padding.
fn pane_height() -> f32 {
    2.0 * f32::from(sp(S2)) + theme::SMALL + f32::from(sp(S1)) + theme::CONTROL
}

impl Render for ReelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Frames are made the size they are shown.
        let size = super::largest(window);
        if let Some(engine) = self.film.as_mut().and_then(|film| film.engine.as_mut())
            && engine.largest != size
        {
            engine.player.set_max_output_size(Some(size));
            engine.largest = size;
        }
        let full = window.is_fullscreen();
        if full != self.full {
            self.full = full;
            self.calm_later(window, cx);
        }
        // Full screen: the picture edge to edge with square corners, as the
        // screen's; in a window it sits in the window as a card does.
        let radius = if full { 0.0 } else { CARD_RADIUS };
        let side = self.side_wanted() && !full;
        // What the controls have to lie in: the window less its padding, the
        // playlist, the pane's margin and its padding.
        let room = f32::from(window.viewport_size().width)
            - if full { 0.0 } else { 2.0 * f32::from(sp(S1)) }
            - if side { ui::SIDEBAR_WIDTH + f32::from(sp(S1)) } else { 0.0 }
            - 2.0 * f32::from(sp(S3))
            - 2.0 * f32::from(sp(S2));
        // The keys card lies over the pane, and a lens lies above all it draws.
        ui::cover(window, self.keys);
        let controls = self.controls(room, window, cx).filter(|_| !self.calm);
        let lifted = controls.is_some();
        let stage = div()
            .id("stage")
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            // Twice on the picture: the whole screen, or back.
            .on_click(|event: &ClickEvent, window, _| {
                if event.click_count() > 1 {
                    window.toggle_fullscreen();
                }
            })
            .child(self.stage(radius, cx));
        // The picture is the window's: everything else lies over it.
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(radius))
            .overflow_hidden()
            .child(stage)
            .children(self.captions(lifted))
            .children(self.news())
            .children(controls)
            .children(self.keys(cx));
        div()
            .size_full()
            .flex()
            .gap(sp(S1))
            .when(!full, |root| root.p(sp(S1)))
            .font_family(crate::theme::font())
            .text_size(tx(BODY))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(
                cx.listener(|view, _: &MouseMoveEvent, window, cx| view.stirred(window, cx)),
            )
            .child(main)
            .children(side.then(|| self.sidebar(window, cx)))
            .child({
                let requests = self.requests.clone();
                ui::lenses(move |lenses| {
                    let _ = requests.send(ui::lens_request(super::APP_ID, &lenses));
                })
            })
    }
}
