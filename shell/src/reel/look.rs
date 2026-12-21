//! What Reel draws: the stage (the picture, music's cover, the subtitles,
//! or what shows instead), the bar under it, the playlist beside it, and
//! its menus. All from Jelly's parts.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, IntoElement, MouseMoveEvent, ObjectFit,
    SharedString, Window, div, img, prelude::*, px,
};

use super::{Act, ReelView, engine, playlist::Repeat};
use crate::{
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, HONEY, ICON_SMALL, LABEL, NAME_RADIUS, S1, S2, S3,
        S5, SLATE, color, icon, icons, ink, quiet, sp, tabular, tx,
    },
    ui,
};

/// Music's cover, on the stage.
const COVER: f32 = 220.0;
/// The volume slider's width in the bar.
const LEVEL: f32 = 110.0;
/// A menu's width.
const MENU: f32 = 260.0;

/// The menus Reel opens.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    More,
    Speed,
    Repeat,
    Info,
    Keys,
}

/// Every key, for the keys popover.
const KEYS: [(&str, &str); 17] = [
    ("Play or pause", "Space"),
    ("Back or on 5 seconds", "← →"),
    ("Louder or softer", "↑ ↓"),
    ("Mute", "M"),
    ("Full screen", "F"),
    ("Leave full screen", "Esc"),
    ("Next", "N"),
    ("Previous", "P"),
    ("Slower or faster", "[ ]"),
    ("One frame back or on, paused", ", ."),
    ("Captions", "C"),
    ("Save the picture", "S"),
    ("Info", "I"),
    ("Show or hide the playlist", "L"),
    ("Take off the playlist", "Delete"),
    ("Open", "Ctrl+O"),
    ("Close", "Ctrl+W"),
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
        if let Some(open) = self.menu.take() {
            open.close(cx);
        }
        let lines = self.menu_lines(menu);
        if lines.is_empty() {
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
        // Lines that only say something.
        let said = |words: &str, value: String| {
            (ui::Pick { on: false, ..ui::pick(words.to_string(), value) }, Act::Nothing)
        };
        match menu {
            Menu::More => {
                let subtitles = film.is_some_and(|film| film.subtitles.is_some());
                let picture = film.is_some_and(|film| film.picture.is_some() && !film.heard_only);
                let side =
                    if self.side_wanted() { "Hide the playlist" } else { "Show the playlist" };
                let (captions, act) = line("Captions", "C", Act::Captions);
                let (snap, snap_act) = line("Save the picture", "S", Act::Snapshot);
                vec![
                    line("Open…", "Ctrl+O", Act::Open),
                    line("Choose subtitles…", "", Act::Subtitles),
                    (shown(captions, subtitles, subtitles && self.captions), act),
                    line("Speed…", "[ ]", Act::SpeedMenu),
                    line("Loop…", "", Act::RepeatMenu),
                    line(side, "L", Act::Side),
                    (shown(snap, picture, false), snap_act),
                    line("Info", "I", Act::Info),
                    line("Keys…", "", Act::Keys),
                ]
            }
            Menu::Speed => engine::SPEEDS
                .iter()
                .map(|speed| {
                    let words = match *speed == 1.0 {
                        true => "Normal".to_string(),
                        false => engine::speed_text(*speed),
                    };
                    let (pick, act) = line(&words, "", Act::Speed(*speed));
                    (shown(pick, true, (self.speed - speed).abs() < 1e-6), act)
                })
                .collect(),
            Menu::Repeat => [
                ("Loop off", Repeat::Off),
                ("Loop this one", Repeat::One),
                ("Loop the playlist", Repeat::All),
            ]
            .into_iter()
            .map(|(words, repeat)| {
                let (pick, act) = line(words, "", Act::Repeat(repeat));
                (shown(pick, true, self.repeat == repeat), act)
            })
            .collect(),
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
                lines
            }
            Menu::Keys => KEYS.iter().map(|(words, keys)| said(words, keys.to_string())).collect(),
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
            let open = ui::primary_button("open", "Open a video")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            return words(
                icons::PICTURE,
                "Choose videos or music, or open them with Reel from Files".into(),
            )
            .child(open)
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

    /// The subtitles showing now, over the bottom of the picture: light
    /// words on a dark shade, readable on any picture, in either tone.
    fn captions(&self) -> Option<Div> {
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
        Some(
            div().absolute().left_0().right_0().bottom(sp(S5)).flex().justify_center().child(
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

    /// The bar under the picture: where it is, then play, the films before
    /// and after, the speed, the volume, the playlist and the rest.
    fn bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let film = self.film.as_ref().filter(|film| film.failed.is_none())?;
        let playing = film.wants_to_play();
        let clock = format!(
            "{} / {}",
            engine::clock(film.at),
            film.total.map(engine::clock).unwrap_or_else(|| "–".into())
        );
        let seek =
            ui::slider("seek", engine::fraction(film.at, film.total)).name("Position").on_change(
                cx.listener(|view, at: &f32, window, cx| view.seek_fraction(*at, window, cx)),
            );
        let (play_icon, play_name) =
            if playing { (icons::PAUSE, "Pause") } else { (icons::PLAY, "Play") };
        let play = ui::round_button("play", play_icon, play_name)
            .on_click(cx.listener(|view, _, window, cx| view.toggle(window, cx)));
        // One with nowhere to go fades, as Files' back and forward do.
        let step = |id: &'static str, glyph, on: bool, name: &'static str| {
            ui::round_button(id, glyph, name).when(!on, |b| b.opacity(0.4).cursor_default())
        };
        let previous = step("previous", icons::PREVIOUS, self.can_previous(), "Previous")
            .on_click(cx.listener(|view, _, window, cx| view.previous(window, cx)));
        let next = step("next", icons::NEXT, self.can_next(), "Next")
            .on_click(cx.listener(|view, _, window, cx| view.next(true, window, cx)));
        let speed_place = self.speed_place.clone();
        let speed = ui::button("speed", engine::speed_text(self.speed))
            .child(self.speed_place.keep())
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_menu(Menu::Speed, speed_place.under(), window, cx)
            }));
        let (mute_icon, mute_name) =
            if self.muted { (icons::MUTED, "Unmute") } else { (icons::SPEAKER, "Mute") };
        let mute = ui::round_button("mute", mute_icon, mute_name)
            .on_click(cx.listener(|view, _, window, cx| view.toggle_mute(window, cx)));
        let level = ui::slider("volume", self.volume)
            .name("Volume")
            .on_change(cx.listener(|view, at: &f32, _, cx| view.set_volume(*at, cx)));
        let side_name = if self.side_wanted() { "Hide the playlist" } else { "Show the playlist" };
        let side = ui::round_button("side", icons::GRID, side_name)
            .on_click(cx.listener(|view, _, window, cx| view.toggle_side(window, cx)));
        let more_place = self.more.clone();
        let more = ui::lens_button("more", icons::MORE, "More").child(self.more.keep()).on_click(
            cx.listener(move |view, _, window, cx| {
                view.open_menu(Menu::More, more_place.over(icons::MORE), window, cx)
            }),
        );
        let top = div()
            .flex()
            .items_center()
            .gap(sp(S3))
            .px(sp(S2))
            .child(div().flex_1().min_w_0().child(seek))
            .child(div().flex_none().text_size(tx(LABEL)).font_features(tabular()).child(clock));
        let bottom = div()
            .flex()
            .items_center()
            .gap(sp(S1))
            .child(previous)
            .child(play)
            .child(next)
            .child(div().flex_1())
            .child(speed)
            .child(mute)
            .child(div().w(px(LEVEL)).mr(sp(S2)).child(level))
            .child(side)
            .child(more);
        Some(ui::card().p(sp(S1)).gap(sp(S1)).child(top).child(bottom))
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
        let side = match self.side_wanted() && !full {
            true => Some(self.sidebar(window, cx)),
            false => None,
        };
        let bar = self.bar(cx).filter(|_| !(full && self.calm));
        // In full screen the bar lies over the picture, so the picture does
        // not jump when it goes.
        let (under, over) = match full {
            true => (
                None,
                bar.map(|bar| {
                    div().absolute().left(sp(S3)).right(sp(S3)).bottom(sp(S3)).child(bar)
                }),
            ),
            false => (bar, None),
        };
        let stage = div()
            .id("stage")
            .relative()
            .flex_1()
            .min_h_0()
            .rounded(px(radius))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            // Twice on the picture: the whole screen, or back.
            .on_click(|event: &ClickEvent, window, _| {
                if event.click_count() > 1 {
                    window.toggle_fullscreen();
                }
            })
            .child(self.stage(radius, cx))
            .children(self.captions())
            .children(self.news())
            .children(over);
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(sp(S1))
            .child(stage)
            .children(under);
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
            .children(side)
            .child(main)
    }
}
