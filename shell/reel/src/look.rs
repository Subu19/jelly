//! What Reel draws: the stage (the picture, music's cover, the subtitles,
//! or what shows instead), the bar under it, the playlist beside it, and
//! its menus. All from Jelly's parts.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ExternalPaths, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, SharedString, Stateful, Window, div, img,
    prelude::*, px,
};

use super::{
    Act, ReelView, engine,
    layout::{self, LEVEL},
    playlist::Repeat,
};
use std::sync::{Arc, LazyLock};

use jelly_ui::{
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, HONEY, ICON_SMALL, LABEL, NAME_RADIUS, S1, S2, S3,
        S4, S5, SLATE, TILE_RADIUS, color, icon, icons, ink, quiet, sp, tabular, tx,
    },
    ui,
};

/// The Reel icon on the empty stage.
const EMPTY_ICON: f32 = 128.0;

/// The menus Reel opens.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Menu {
    More,
    Speed,
    Repeat,
    Info,
    Captions,
    /// One of the films played before, on the empty window.
    Recent(usize),
}

/// Every key, by what it is for.
const KEYS: [(&str, &[(&str, &str)]); 3] = [
    (
        "Playing",
        &[
            ("Play or pause", "Space"),
            ("Back or on 5 seconds", "← →"),
            ("From the start", "Home"),
            ("To a tenth of the way", "0 – 9"),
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
            ("Move among the controls", "Tab"),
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

/// A line of a menu: its words, its keys or its value, and what it does.
struct Line {
    words: SharedString,
    keys: SharedString,
    on: bool,
    chosen: bool,
    act: Act,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ui::Chip::new(self.name.clone())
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
        let view = cx.entity().downgrade();
        let items = lines.into_iter().map(|Line { words, keys, on, chosen, act }| {
            let view = view.clone();
            let chose = move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| view.act(act.clone(), window, cx));
            };
            ui::MenuItem::new(words, chose).key(keys).ticked(chosen).disabled(!on)
        });
        self.menu = Some(ui::Menu::new(items).open(hang.clone(), window, cx));
        self.hang = Some(hang);
        cx.notify();
    }

    fn menu_lines(&self, menu: Menu) -> Vec<Line> {
        let film = self.film.as_ref();
        let line = |words: &str, keys: &str, act: Act| Line {
            words: words.to_string().into(),
            keys: keys.to_string().into(),
            on: true,
            chosen: false,
            act,
        };
        // Lines that only say something, and a menu's title.
        let said =
            |words: &str, value: String| Line { on: false, ..line(words, &value, Act::Nothing) };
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
                let other =
                    if subtitles { "Choose other subtitles…" } else { "Choose subtitles…" };
                let still = paused && picture;
                vec![
                    line("Open…", "Ctrl+O", Act::Open),
                    line(other, "", Act::Subtitles),
                    line("Speed…", "[ ]", Act::SpeedMenu),
                    line("Loop…", looping, Act::RepeatMenu),
                    line(mute, mute_keys, Act::Mute),
                    Line { on: still, ..line("Back one frame", ",", Act::FrameBack) },
                    Line { on: still, ..line("On one frame", ".", Act::FrameOn) },
                    line(side, "L", Act::Side),
                    Line { on: picture, ..line("Save the picture", "S", Act::Snapshot) },
                    line("Info", "I", Act::Info),
                    line("Keys…", "?", Act::Keys),
                ]
            }
            Menu::Speed => std::iter::once(title("Speed"))
                .chain(engine::SPEEDS.iter().map(|speed| {
                    let words = match *speed == 1.0 {
                        true => "Normal".to_string(),
                        false => engine::speed_text(*speed),
                    };
                    let chosen = (self.speed - speed).abs() < 1e-6;
                    Line { chosen, ..line(&words, "", Act::Speed(*speed)) }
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
                        let chosen = self.repeat == repeat;
                        Line { chosen, ..line(words, "", Act::Repeat(repeat)) }
                    }),
                )
                .collect(),
            Menu::Captions => {
                let has = film.is_some_and(|film| film.subtitles.is_some());
                let show = line("Show captions", "C", Act::Captions);
                vec![
                    title("Captions"),
                    Line { on: has, chosen: has && self.captions, ..show },
                    line("Choose a subtitle file…", "", Act::Subtitles),
                ]
            }
            Menu::Recent(at) => {
                let Some(recent) = self.recent.get(at) else { return Vec::new() };
                let path = recent.played.path.clone();
                let resumes = recent.played.at.is_some();
                let play = if resumes { "Resume" } else { "Play" };
                vec![
                    line(play, "Enter", Act::Play(path.clone())),
                    Line {
                        on: resumes,
                        ..line("Play from the start", "", Act::FromStart(path.clone()))
                    },
                    line("Remove from this list", "Delete", Act::Forget(path)),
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
    fn stage(&self, radius: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let words = |glyph, text: SharedString| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .px(sp(S5))
                .max_w_full()
                .text_center()
                .text_color(quiet())
                .child(icon(glyph, 2.0 * ICON_SMALL, quiet()))
                .child(text)
        };
        let Some(film) = self.film.as_ref() else {
            if !self.recent.is_empty() {
                return self.recent_page(window, cx);
            }
            // The empty stage: Reel's own picture, what to do, and the way to do it.
            static PICTURE: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
                let png = include_bytes!("../../../dist/icons/hicolor/128x128/apps/jelly-reel.png");
                Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.to_vec()))
            });
            let picture = img(PICTURE.clone()).size(px(EMPTY_ICON)).object_fit(ObjectFit::Contain);
            let open = ui::Button::primary("open", "Open…")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .px(sp(S5))
                .max_w_full()
                .text_center()
                .child(picture)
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
                        .child("Choose videos or music, or drop them on this window"),
                )
                .child(div().mt(sp(S1)).child(open))
                .into_any_element();
        };
        if let Some(error) = film.failed.clone() {
            let other = ui::Button::new("other", "Open another")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            // In a playlist, the rest need not wait on this one.
            let next = self.can_next().then(|| {
                ui::Button::primary("next-instead", "Play the next")
                    .on_click(cx.listener(|view, _, window, cx| view.next(true, window, cx)))
            });
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .px(sp(S5))
                .max_w_full()
                .text_center()
                .child(icon(icons::PICTURE, 2.0 * ICON_SMALL, quiet()))
                .child(
                    div()
                        .text_size(tx(HERO))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child(format!("Reel cannot play {}", film.name)),
                )
                .child(div().text_color(quiet()).child(error))
                .child(div().mt(sp(S1)).flex().gap(sp(S2)).child(other).children(next))
                .into_any_element();
        }
        if film.heard_only {
            let size = window.viewport_size();
            let cover = layout::cover(f32::from(size.width), f32::from(size.height));
            let picture = match film.cover.clone() {
                Some(art) => img(art)
                    .size(px(cover))
                    .object_fit(ObjectFit::Cover)
                    .rounded(px(CARD_RADIUS))
                    .into_any_element(),
                None => icon(icons::SPEAKER, 4.0 * ICON_SMALL, quiet()).into_any_element(),
            };
            let artist = film.artist.clone().map(|artist| div().text_color(quiet()).child(artist));
            // Its controls always show: what is over them is lifted clear.
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S3))
                .px(sp(S5))
                .pb(px(pane_height() + f32::from(sp(S3))))
                .max_w_full()
                .text_center()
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
        let playing = film.wants_to_play();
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
        let play = ui::Button::icon("play", play_icon, play_name)
            .key("Space")
            .on_click(cx.listener(|view, _, window, cx| view.toggle(window, cx)));
        // One with nowhere to go fades, as Files' back and forward do.
        let previous = ui::Button::icon("previous", icons::PREVIOUS, "Previous")
            .key("P")
            .disabled(!self.can_previous())
            .on_click(cx.listener(|view, _, window, cx| view.previous(window, cx)));
        let next = ui::Button::icon("next", icons::NEXT, "Next")
            .key("N")
            .disabled(!self.can_next())
            .on_click(cx.listener(|view, _, window, cx| view.next(true, window, cx)));

        let nearest = (0..engine::SPEEDS.len())
            .min_by(|a, b| {
                let gap = |at: &usize| (engine::SPEEDS[*at] - self.speed).abs();
                gap(a).total_cmp(&gap(b))
            })
            .unwrap_or(0);
        let speed = ui::Tipped::new("speed", "Speed").key("[ ]").child(
            ui::choice("speed-choice", engine::SPEEDS.map(engine::speed_text), nearest).on_change(
                cx.listener(|view, at: &usize, _, cx| {
                    if let Some(speed) = engine::SPEEDS.get(*at) {
                        view.set_speed(*speed, cx);
                    }
                }),
            ),
        );

        let has = film.subtitles.is_some();
        let words = if has { "Captions" } else { "No captions found" };
        let captions_place = self.captions_place.clone();
        let shut = captions_place.clone();
        let captions = ui::Button::icon("captions", icons::CAPTIONS, words)
            .place(&self.captions_place)
            .chosen(has && self.captions)
            .on_click(cx.listener(move |view, _, window, cx| match view.has_captions() {
                true => view.toggle_captions(cx),
                false => view.open_menu(Menu::Captions, shut.over(icons::CAPTIONS), window, cx),
            }))
            .on_right_click(cx.listener(move |view, _, window, cx| {
                view.open_menu(Menu::Captions, captions_place.over(icons::CAPTIONS), window, cx)
            }));
        // Without any it fades, and still offers to choose a file.
        let captions = match has {
            true => div().child(captions.key("C")),
            false => div().opacity(0.4).child(captions),
        };

        let (mute_icon, mute_name) =
            if self.muted { (icons::MUTED, "Unmute") } else { (icons::SPEAKER, "Mute") };
        let mute = ui::Button::icon("mute", mute_icon, mute_name)
            .key("M")
            .on_click(cx.listener(|view, _, window, cx| view.toggle_mute(window, cx)));
        let level = ui::slider("volume", self.volume)
            .name("Volume")
            .on_change(cx.listener(|view, at: &f32, _, cx| view.set_volume(*at, cx)));
        let level = ui::Tipped::new("volume-zone", "Volume").key("↑ ↓").child(level);
        let level = div().w(px(LEVEL)).mr(sp(S2)).child(level);

        let side_on = self.side_wanted();
        let side_name = if side_on { "Hide the playlist" } else { "Show the playlist" };
        let side = ui::Button::icon("side", icons::LIST, side_name)
            .key("L")
            .chosen(side_on)
            .on_click(cx.listener(|view, _, window, cx| view.toggle_side(window, cx)));
        let (full_icon, full_name) = match self.full {
            true => (icons::CONTRACT, "Leave full screen"),
            false => (icons::EXPAND, "Full screen"),
        };
        let full = ui::Button::icon("full", full_icon, full_name)
            .key("F")
            .on_click(|_, window, _| window.toggle_fullscreen());
        let more_place = self.more.clone();
        let more = ui::Button::icon("more", icons::DOTS, "More").place(&self.more).on_click(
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
                        .child(ui::Chip::new(*keys))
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
            // one-off: a sheet of the keys over the picture, not a page's card.
            let card = div()
                .id("keys-card")
                .flex()
                .flex_col()
                .rounded(px(CARD_RADIUS))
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
    fn sidebar(&self, cx: &mut Context<Self>) -> ui::Sidebar {
        let mut column = ui::Sidebar::new("playlist");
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
            let remove = ui::Button::icon(("drop", index), icons::CLOSE, "Take off the playlist")
                .size(ui::Size::Small)
                .key("Delete")
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.remove(index, window, cx)
                }));
            let held = Held { index, name: name.clone() };
            let row =
                ui::SidebarItem::new(("film", index), glyph, colour, name)
                    .chosen(chosen)
                    .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                        if view.list.at != Some(index) {
                            view.go(index, window, cx)
                        }
                    }))
                    .on_drag(held, |held, _, _, cx| cx.new(|_| held.clone()))
                    .on_drop(cx.listener(move |view, held: &Held, _, cx| {
                        view.reorder(held.index, index, cx)
                    }));
            let row = match length {
                Some(length) => row.end(length),
                None => row,
            };
            column = column.item(row.end(remove));
        }
        column
    }

    /// The empty window once films were played: the newest first, each by
    /// the picture it was left on and how much is left, as many to a row
    /// as there is room for. Click to go on where it was left; right-click
    /// for the rest; the arrows and Enter do the same.
    fn recent_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (_, wide) = layout::cards(page_room(window));
        let inner = theme::nested(CARD_RADIUS, S1);
        let cards = self.recent.iter().enumerate().map(|(index, recent)| {
            let gone = recent.played.path.clone();
            let played = &recent.played;
            let picture = match recent.picture.clone() {
                Some(picture) => {
                    img(picture).size_full().object_fit(ObjectFit::Cover).into_any_element()
                }
                None => {
                    let (glyph, colour) = match recent.music {
                        true => (icons::SPEAKER, color(HONEY)),
                        false => (icons::PICTURE, color(SLATE)),
                    };
                    let tile = ui::IconTile::new(glyph, colour).size(ui::Size::Large);
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(theme::well())
                        .child(tile)
                        .into_any_element()
                }
            };
            let fraction = played.at.map(|at| engine::fraction(at, played.total));
            let bar = fraction.filter(|done| *done > 0.0).map(|done| {
                div()
                    .absolute()
                    .left(sp(S2))
                    .right(sp(S2))
                    .bottom(sp(S2))
                    .child(ui::Progress::bar(done).thin().on_glass())
            });
            let frame = div()
                .relative()
                .w_full()
                .h(px((wide - 2.0 * f32::from(sp(S1))) * 9.0 / 16.0))
                .rounded(px(inner))
                .overflow_hidden()
                .child(picture)
                .children(bar);
            let caption = match (played.at, played.total) {
                (Some(at), Some(total)) => {
                    format!("{} left", engine::clock(total.saturating_sub(at)))
                }
                (Some(at), None) => format!("Left at {}", engine::clock(at)),
                (None, Some(total)) => engine::clock(total),
                (None, None) => String::new(),
            };
            let words = div()
                .flex()
                .flex_col()
                .px(sp(S1))
                .pb(sp(S1))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink())
                        .child(recent.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(tx(CAPTION))
                        .font_features(tabular())
                        .text_color(quiet())
                        .child(caption),
                );
            let path = played.path.clone();
            let card = ui::Pressable::flush(("recent", index), recent.name.clone())
                .corner(ui::Corner::Card)
                .option()
                .focused(self.pick == Some(index))
                .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                    view.replay(path.clone(), false, window, cx)
                }))
                .on_right_click(cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    view.pick = Some(index);
                    view.open_menu(Menu::Recent(index), ui::Hang::At(event.position), window, cx)
                }))
                .child(
                    div()
                        .w(px(wide))
                        .flex()
                        .flex_col()
                        .gap(sp(S2))
                        .p(sp(S1))
                        .child(frame)
                        .child(words),
                );
            // Delete on the card the keys' ring is on.
            div().child(card).on_key_down(cx.listener(
                move |view, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "delete" {
                        cx.stop_propagation();
                        view.forget(&gone, window, cx)
                    }
                },
            ))
        });
        let open = ui::Button::primary("open", "Open…")
            .key("Ctrl+O")
            .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
        let head = div()
            .w_full()
            .mb(sp(S4) - sp(S3))
            .flex()
            .items_center()
            .justify_between()
            .gap(sp(S3))
            .child(ui::page_title("Recently played").min_w_0().truncate())
            .child(div().flex_none().child(open));
        div()
            .id("recent")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.recent_scroll)
            .p(sp(S5))
            .flex()
            .flex_wrap()
            .content_start()
            .gap(sp(S3))
            // Each a child of its own, so the keys can scroll to one.
            .child(head)
            .children(cards)
            .child(
                div()
                    .w_full()
                    .pt(sp(S2))
                    .text_center()
                    .text_size(tx(LABEL))
                    .text_color(quiet())
                    .child("Drop videos or music on this window to play them"),
            )
            .into_any_element()
    }

    /// The playlist under the picture, in a narrow window, where a rail of
    /// icons would not tell one film from another: each by its title and
    /// length. Click to play, × to take it off.
    fn queue(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows = self.list.items.iter().enumerate().map(|(index, item)| {
            let chosen = self.list.at == Some(index);
            let music = engine::music(&item.path);
            let (glyph, colour) = match (chosen, music) {
                (true, _) => (icons::PLAY, color(if music { HONEY } else { SLATE })),
                (false, true) => (icons::SPEAKER, color(HONEY)),
                (false, false) => (icons::PICTURE, color(SLATE)),
            };
            let remove = ui::Button::icon(("drop", index), icons::CLOSE, "Take off the playlist")
                .size(ui::Size::Small)
                .key("Delete")
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.remove(index, window, cx)
                }));
            let length = item.length.map(engine::clock).unwrap_or_default();
            ui::Row::pick(("film", index), ui::IconTile::new(glyph, colour), item.name(), chosen)
                .explain(length)
                .end(remove)
                .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                    if view.list.at != Some(index) {
                        view.go(index, window, cx)
                    }
                }))
        });
        div()
            .id("queue")
            .flex_none()
            .max_h(gpui::relative(0.45))
            .overflow_y_scroll()
            .child(ui::List::new(rows))
    }

    /// A word of news over the top of the picture.
    fn news(&self) -> Option<Div> {
        let words = self.news.clone()?;
        Some(div().absolute().top(sp(S3)).left_0().right_0().flex().justify_center().child(
            ui::Card::new().child(
                div().px(sp(S3)).py(sp(S1)).text_size(tx(LABEL)).text_color(ink()).child(words),
            ),
        ))
    }
}

/// How wide the films played before have to lie in: the window less its
/// padding and the page's.
pub(super) fn page_room(window: &Window) -> f32 {
    f32::from(window.viewport_size().width) - 2.0 * f32::from(sp(S1)) - 2.0 * f32::from(sp(S5))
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
        // A narrow window has the playlist under the picture, not beside it.
        let under = side && ui::narrow(window);
        // What the controls have to lie in: the window less its padding, the
        // playlist, the pane's margin and its padding.
        let room = f32::from(window.viewport_size().width)
            - if full { 0.0 } else { 2.0 * f32::from(sp(S1)) }
            - if side && !under { ui::SIDEBAR_WIDTH + f32::from(sp(S1)) } else { 0.0 }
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
            .on_click(cx.listener(|view, event: &ClickEvent, window, _| {
                if event.click_count() > 1 && (view.film.is_some() || window.is_fullscreen()) {
                    window.toggle_fullscreen();
                }
            }))
            .child(self.stage(radius, window, cx));
        // Lit while files are dragged over the window.
        let accent = theme::accent();
        let landing = div()
            .id("landing")
            .absolute()
            .size_full()
            .rounded(px(radius))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(theme::drop_tint(accent)));
        // The picture is the window's: everything else lies over it.
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded(px(radius))
            .overflow_hidden()
            .child(stage)
            .child(landing)
            .children(self.captions(lifted))
            .children(self.news())
            .children(controls)
            .children(self.keys(cx));
        let playlist = match (side, under) {
            (false, _) => None,
            (true, true) => Some(self.queue(cx).into_any_element()),
            (true, false) => Some(self.sidebar(cx).into_any_element()),
        };
        ui::tab_keys(div(), &self.focus, window, cx)
            .size_full()
            .flex()
            .when(under, |root| root.flex_col())
            .gap(sp(S1))
            .when(!full, |root| root.p(sp(S1)))
            .font_family(jelly_ui::theme::font())
            .text_size(tx(BODY))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(
                cx.listener(|view, _: &MouseMoveEvent, window, cx| view.stirred(window, cx)),
            )
            .on_drop(cx.listener(|view, paths: &ExternalPaths, window, cx| {
                view.dropped(paths.paths().to_vec(), window, cx)
            }))
            .child(main)
            .children(playlist)
            .child(ui::lenses(|_| {}))
    }
}
