//! What Reel draws: the film, which fills the window from under it (or
//! music's cover, or what shows instead), and over it the subtitles, the
//! title, the controls, the playlist and its menus. All from Jelly's parts.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ExternalPaths, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ScrollEvent,
    SharedString, Stateful, Window, WindowBackgroundAppearance, canvas, div, img, prelude::*, px,
    relative,
};

use super::{
    Act, Film, ReelView, VOLUME_STEP, engine,
    layout::{self, Fit, LEVEL},
    playlist::Repeat,
    preview,
};
use std::sync::{Arc, LazyLock};

use jelly_ui::{
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, HONEY, ICON_SMALL, LABEL, NAME_RADIUS, S1, S2, S3,
        S4, S5, SIDEBAR_RADIUS, SLATE, TILE_RADIUS, color, icon, icons, ink, quiet, sp, tabular,
        tx,
    },
    ui,
};

/// The Reel icon on the empty stage.
const EMPTY_ICON: f32 = 128.0;
/// How wide the picture over the seek line is.
const PREVIEW: f32 = 176.0;
/// How far a slider's bead keeps from the ends of its line.
const BEAD: f32 = 11.0;
/// How far the wheel turns for one step of volume.
const NOTCH: f32 = 20.0;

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
            ("Fill the window, or all of the picture", "Z"),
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
    /// It begins a group.
    parted: bool,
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
        let items = lines.into_iter().map(|Line { words, keys, on, chosen, parted, act }| {
            let view = view.clone();
            let chose = move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |view, cx| view.act(act.clone(), window, cx));
            };
            ui::MenuItem::new(words, chose).key(keys).ticked(chosen).disabled(!on).parted(parted)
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
            parted: false,
            act,
        };
        // Lines that only say something, and a menu's title.
        let said =
            |words: &str, value: String| Line { on: false, ..line(words, &value, Act::Nothing) };
        let title = |words: &str| said(words, String::new());
        let first = |line: Line| Line { parted: true, ..line };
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
                let fill = if self.fill { "Show the whole picture" } else { "Fill the window" };
                // The film, how it plays, its picture, and the window.
                vec![
                    line("Open…", "Ctrl+O", Act::Open),
                    line(other, "", Act::Subtitles),
                    first(line("Speed…", "[ ]", Act::SpeedMenu)),
                    line("Loop…", looping, Act::RepeatMenu),
                    line(mute, mute_keys, Act::Mute),
                    first(Line { on: picture, ..line(fill, "Z", Act::Fill) }),
                    Line { on: still, ..line("Back one frame", ",", Act::FrameBack) },
                    Line { on: still, ..line("On one frame", ".", Act::FrameOn) },
                    Line { on: picture, ..line("Save the picture", "S", Act::Snapshot) },
                    first(line(side, "L", Act::Side)),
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
    fn stage(&self, lift: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
                .pb(px(lift))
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
        // The film itself lies under the window; where it cannot, the window
        // draws each picture.
        let under = self.under.as_ref().filter(|under| under.usable());
        let drawn = film.picture.clone().filter(|_| under.is_none()).map(|picture| {
            let fit = if self.fill { ObjectFit::Cover } else { ObjectFit::Contain };
            div()
                .absolute()
                .size_full()
                .bg(theme::shot::shade(1.0))
                .child(img(picture).size_full().object_fit(fit))
        });
        let opening = film
            .picture
            .is_none()
            .then(|| words(icons::PICTURE, format!("Opening {}", film.name).into()));
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .children(
                under.map(|under| div().absolute().size_full().child(ui::film(under, self.fill))),
            )
            .children(drawn)
            .children(opening)
            .into_any_element()
    }

    /// The subtitles showing now, over the bottom of the picture, above the
    /// controls while they show: light words on a dark shade, readable on
    /// any picture, in either tone.
    fn captions(&self, bottom: f32, right: f32) -> Option<Div> {
        let film = self.film.as_ref().filter(|film| self.captions && film.picture.is_some())?;
        let text = film.words();
        if text.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .left_0()
                .right(px(right))
                .bottom(px(bottom))
                .flex()
                .justify_center()
                .child(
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

    /// The controls: one composition on a pane of glass over the bottom of
    /// the picture, `wide` across. Previous, play and next, the time gone,
    /// the line, the time left, and as far as there is room the volume,
    /// captions, speed (only when not the usual one), playlist, full screen
    /// and the rest, in one row; a narrow pane gives the line a row of its
    /// own. Bare glyphs: the pane is the only glass.
    fn controls(
        &self,
        wide: f32,
        fit: Fit,
        shown: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let film = self.film.as_ref().filter(|film| film.failed.is_none())?;
        let playing = film.wants_to_play();
        let time = |words: String, right: bool| {
            let time = div()
                .flex_none()
                .min_w(px(layout::TIME))
                .text_size(tx(LABEL))
                .font_features(tabular())
                .text_color(ink());
            // Each against the seek line it tells of.
            if right { time.child(words) } else { time.text_right().child(words) }
        };
        let left = time(engine::clock(film.at), false);
        let remaining = match film.total {
            Some(total) => format!("−{}", engine::clock(total.saturating_sub(film.at))),
            None => "–".to_string(),
        };
        let remaining = time(remaining, true);
        let seek =
            ui::slider("seek", engine::fraction(film.at, film.total)).name("Position").on_change(
                cx.listener(|view, at: &f32, window, cx| view.seek_fraction(*at, window, cx)),
            );
        let line = self.line.clone();
        let seek = div()
            .id("line")
            .relative()
            .flex_1()
            .min_w_0()
            .capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, _, _| {
                view.scrubbing = event.button == MouseButton::Left;
            }))
            .child(
                canvas(move |bounds, _, _| line.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(seek);

        let (play_icon, play_name) =
            if playing { (icons::PAUSE, "Pause") } else { (icons::PLAY, "Play") };
        let play = ui::Button::icon("play", play_icon, play_name)
            .on_glass()
            .key("Space")
            .on_click(cx.listener(|view, _, window, cx| view.toggle(window, cx)));
        // One with nowhere to go fades, as Files' back and forward do.
        let previous = ui::Button::icon("previous", icons::PREVIOUS, "Previous")
            .on_glass()
            .key("P")
            .disabled(!self.can_previous())
            .on_click(cx.listener(|view, _, window, cx| view.previous(window, cx)));
        let next = ui::Button::icon("next", icons::NEXT, "Next")
            .on_glass()
            .key("N")
            .disabled(!self.can_next())
            .on_click(cx.listener(|view, _, window, cx| view.next(true, window, cx)));

        let (mute_icon, mute_name) =
            if self.muted { (icons::MUTED, "Unmute") } else { (icons::SPEAKER, "Mute") };
        let mute = ui::Button::icon("mute", mute_icon, mute_name)
            .on_glass()
            .key("M")
            .on_click(cx.listener(|view, _, window, cx| view.toggle_mute(window, cx)));
        // The slider comes beside its glyph, on the side away from the row's
        // end, so the glyph stays under the pointer.
        let level = fit.volume.then(|| {
            let level = ui::slider("volume", self.volume)
                .name("Volume")
                .on_change(cx.listener(|view, at: &f32, _, cx| view.set_volume(*at, cx)));
            let level = ui::Tipped::new("volume-zone", "Volume").key("↑ ↓").child(level);
            div().w(px(LEVEL)).child(level)
        });
        let volume = fit.mute.then(|| {
            div()
                .id("volume-hover")
                .flex()
                .items_center()
                .gap(sp(S2))
                .on_hover(cx.listener(|view, over: &bool, _, cx| {
                    view.volume_over = *over;
                    cx.notify();
                }))
                .children(level)
                .child(mute)
        });

        let captions_place = self.captions_place.clone();
        let captions = fit.captions.then(|| {
            ui::Button::icon("captions", icons::CAPTIONS, "Captions")
                .on_glass()
                .key("C")
                .place(&self.captions_place)
                .chosen(self.captions)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_captions(cx)))
                .on_right_click(cx.listener(move |view, _, window, cx| {
                    let hang = captions_place.over(icons::CAPTIONS);
                    view.open_menu(Menu::Captions, hang, window, cx)
                }))
        });
        let speed_place = self.speed_place.clone();
        let speed = fit.speed.then(|| {
            ui::Button::new("speed", engine::speed_text(self.speed))
                .size(ui::Size::Small)
                .on_glass()
                .tip("Speed")
                .key("[ ]")
                .place(&self.speed_place)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.open_menu(Menu::Speed, speed_place.under(), window, cx)
                }))
        });

        let side_on = self.side_wanted();
        let side_name = if side_on { "Hide the playlist" } else { "Show the playlist" };
        let side = fit.playlist.then(|| {
            ui::Button::icon("side", icons::LIST, side_name)
                .on_glass()
                .key("L")
                .chosen(side_on)
                .on_click(cx.listener(|view, _, window, cx| view.toggle_side(window, cx)))
        });
        let (full_icon, full_name) = match self.full {
            true => (icons::CONTRACT, "Leave full screen"),
            false => (icons::EXPAND, "Full screen"),
        };
        let full = ui::Button::icon("full", full_icon, full_name)
            .on_glass()
            .key("F")
            .on_click(|_, window, _| window.toggle_fullscreen());
        let more_place = self.more.clone();
        let more = ui::Button::icon("more", icons::DOTS, "More")
            .on_glass()
            .place(&self.more)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_menu(Menu::More, more_place.over(icons::DOTS), window, cx)
            }));

        let row = || div().flex().items_center().gap(sp(S3));
        let buttons = row().h(px(theme::CONTROL)).child(previous).child(play).child(next);
        let (line, buttons) = match fit.two {
            true => {
                let line = row().h(px(theme::SMALL)).child(left).child(seek).child(remaining);
                (Some(line), buttons.child(div().flex_1()))
            }
            false => (None, buttons.child(left).child(seek).child(remaining)),
        };
        let buttons = buttons
            .children(volume)
            .children(captions)
            .children(speed)
            .children(side)
            .child(full)
            .child(more);
        let pane = div().id("controls").relative();
        Some(
            ui::film_pane(pane, Some(TILE_RADIUS), shown, self.under.as_ref(), window)
                .when(!ui::liquid(), |pane| pane.bg(theme::float_fill().opacity(0.92)))
                .w(px(wide))
                .flex()
                .flex_col()
                .gap(sp(S1))
                .px(sp(S3))
                .py(sp(S1))
                .text_color(ink())
                .on_hover(cx.listener(|view, over: &bool, window, cx| {
                    view.over_bar = *over;
                    if !over {
                        view.stirred(window, cx);
                    }
                }))
                // A press on the pane is not a press on the film.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(line)
                .child(buttons),
        )
    }

    /// A small capsule of glass with `words`, over the film.
    fn capsule(&self, words: SharedString, shown: f32, window: &Window) -> Div {
        ui::film_pane(div().relative(), None, shown, self.under.as_ref(), window)
            .when(!ui::liquid(), |pane| pane.bg(theme::float_fill().opacity(0.92)))
            .flex()
            .items_center()
            .h(px(theme::SMALL))
            .min_w_0()
            .px(sp(S3))
            .text_size(tx(LABEL))
            .text_color(ink())
            .child(div().min_w_0().truncate().child(words))
    }

    /// The picture and time of where the pointer is on the seek line, above
    /// the controls, kept within `room`.
    fn preview(&self, room: f32, bottom: f32, window: &Window) -> Option<Div> {
        let (at, x) = self.pointed?;
        let (preview, _) = self.preview.as_ref()?;
        let film = self.film.as_ref()?;
        let place = preview::place(at, film.total);
        let picture = preview.get(place).or_else(|| preview.last());
        let (w, h) = film.size.unwrap_or((16, 9));
        // The film's own shape, no side of it longer than [`PREVIEW`].
        let scale = PREVIEW / w.max(h).max(1) as f32;
        let (across, tall) = (w as f32 * scale, h as f32 * scale);
        let wide = across + 2.0 * f32::from(sp(S1));
        let edge = f32::from(sp(S3));
        let left = (x - wide / 2.0).clamp(edge, (room - wide - edge).max(edge));
        let inner = theme::nested(CARD_RADIUS, S1);
        let frame = div().w(px(across)).h(px(tall)).rounded(px(inner)).overflow_hidden();
        let frame = match picture {
            // GPUI cuts what is in a box square: the picture rounds itself.
            Some(picture) => frame
                .child(img(picture).size_full().rounded(px(inner)).object_fit(ObjectFit::Contain)),
            None => frame.bg(theme::well()),
        };
        let card =
            ui::film_pane(div().relative(), Some(CARD_RADIUS), 1.0, self.under.as_ref(), window)
                .when(!ui::liquid(), |pane| pane.bg(theme::float_fill().opacity(0.92)))
                .flex()
                .flex_col()
                .items_center()
                .gap(sp(S1))
                .p(sp(S1))
                .child(frame)
                .child(
                    div()
                        .text_size(tx(LABEL))
                        .font_features(tabular())
                        .text_color(ink())
                        .child(engine::clock(at)),
                );
        Some(div().absolute().left(px(left)).bottom(px(bottom)).child(card))
    }

    /// The pointer moved: the controls come back, and on the seek line it
    /// asks for that place's picture.
    fn pointer_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = self.line.get();
        let over = !self.calm && line.contains(&event.position);
        self.stirred(window, cx);
        let held = event.pressed_button == Some(MouseButton::Left);
        if over || self.scrubbing && held {
            let x = f32::from(event.position.x);
            let long = (f32::from(line.size.width) - 2.0 * BEAD).max(1.0);
            let at = ((x - f32::from(line.left()) - BEAD) / long).clamp(0.0, 1.0);
            self.point_at(at, x, window, cx);
        } else if event.pressed_button.is_none() && self.preview.is_some() {
            self.close_preview(cx);
        }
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
}

/// How wide the films played before have to lie in: the window less the
/// page's padding.
pub(super) fn page_room(window: &Window) -> f32 {
    f32::from(window.viewport_size().width) - 2.0 * f32::from(sp(S5))
}

impl Render for ReelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Frames are made the size they are shown.
        let size = self.largest(window);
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
        // A film is under the window: the window is see-through over it.
        let video = self.film.as_ref().is_some_and(Film::pictured);
        if !video && self.under.as_ref().is_some_and(ui::Film::shown) {
            self.under.iter().for_each(ui::Film::clear);
        }
        let under = self.under.as_ref().filter(|under| video && under.shown());
        self.under_drawn = under.is_some();
        if self.see_through != self.under_drawn {
            self.see_through = self.under_drawn;
            window.set_background_appearance(match self.see_through {
                true => WindowBackgroundAppearance::Transparent,
                false => WindowBackgroundAppearance::Blurred,
            });
        }
        // On a Jelly that cannot lay glass over the film, all is flat. And
        // the keys card lies over the pane, while a lens lies above all the
        // window draws.
        let flat = under.is_some_and(|under| !under.glass_between());
        ui::cover(window, self.keys || flat);

        let side = self.side_wanted() && !full;
        // A narrow window has the playlist under the picture, not beside it.
        let queued = side && ui::narrow(window);
        // Beside a film it floats over it; else it has a place of its own.
        let floating = side && !queued && video;
        let room = f32::from(window.viewport_size().width);
        let taken = match side && !queued {
            true => ui::SIDEBAR_WIDTH + f32::from(sp(S3)),
            false => 0.0,
        };
        let right = if floating { taken } else { 0.0 };
        let edge = f32::from(sp(S3));
        // The pane in the middle of what the playlist leaves.
        let across = (room - taken - 2.0 * edge).clamp(0.0, layout::PANE);
        let asked = self.volume_over && window.is_window_hovered()
            || self.volume_told.is_some()
            || ui::ringed(window, cx);
        let captioned = self.film.as_ref().is_some_and(|film| film.subtitles.is_some());
        let fit = layout::fit(across, captioned, (self.speed - 1.0).abs() > 1e-6, asked);
        let (shown, rise) = ui::appear("come", !self.calm, window, cx);
        let lifted = shown > 0.0 && self.film.as_ref().is_some_and(|film| film.failed.is_none());
        let tall = layout::pane_height(fit.two);
        let over_pane = edge + tall + f32::from(sp(S2));

        let controls = lifted.then(|| self.controls(across, fit, shown, window, cx)).flatten();
        let controls = controls.map(|pane| {
            div()
                .absolute()
                .left_0()
                .right(px(right))
                .bottom(px(edge - rise))
                .flex()
                .justify_center()
                .child(pane)
        });
        let title =
            self.film.as_ref().filter(|film| video && film.picture.is_some() && shown > 0.0);
        let title = title.map(|film| {
            div()
                .absolute()
                .left(px(edge))
                .right(px(right + edge))
                .top(px(edge + rise))
                .flex()
                .child(self.capsule(film.name.clone(), shown, window).max_w(relative(0.6)))
        });
        let top = match title.is_some() {
            true => edge + theme::SMALL + f32::from(sp(S2)),
            false => edge,
        };
        let news = self.news.clone().map(|words| {
            let capsule = self.capsule(words, 1.0, window);
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right(px(right))
                .flex()
                .justify_center()
                .child(capsule)
        });
        let preview = controls.is_some().then(|| self.preview(room - right, over_pane, window));
        let captions =
            self.captions(if lifted && !self.calm { over_pane } else { f32::from(sp(S5)) }, right);

        let stage = div()
            .id("stage")
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            // Once on a film: pause or play. Twice: the whole screen, or back,
            // with the film playing on as it was.
            .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                if view.film.as_ref().is_some_and(Film::pictured) {
                    view.toggle(window, cx);
                }
                let twice = event.click_count().is_multiple_of(2);
                if twice && (view.film.is_some() || window.is_fullscreen()) {
                    window.toggle_fullscreen();
                }
            }))
            .on_scroll(cx.listener(|view, event: &ScrollEvent, window, cx| {
                if view.film.as_ref().is_some_and(|film| film.failed.is_none()) {
                    let by = f32::from(event.delta.pixel_delta(px(NOTCH)).y) / NOTCH;
                    view.wheel(by * VOLUME_STEP, window, cx);
                }
            }))
            .child(self.stage(over_pane, window, cx));
        // Lit while files are dragged over the window.
        let accent = theme::accent();
        let landing = div()
            .id("landing")
            .absolute()
            .size_full()
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(theme::drop_tint(accent)));
        // The picture is the window's: everything else lies over it.
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(stage)
            .child(landing)
            .children(captions)
            .children(title)
            .children(news)
            .children(controls)
            .children(preview.flatten())
            .children(self.keys(cx));
        let playlist = match (side, queued) {
            (false, _) => None,
            // Not in a box of its own: its height is a share of the window's.
            (true, true) => Some(self.queue(cx).p(sp(S1)).into_any_element()),
            (true, false) if !floating => {
                Some(div().flex_none().flex().p(sp(S1)).child(self.sidebar(cx)).into_any_element())
            }
            // It comes and goes with the controls.
            (true, false) => (shown > 0.5).then(|| {
                div()
                    .id("floating")
                    .absolute()
                    .top(px(edge))
                    .right(px(edge))
                    .bottom(px(edge))
                    .flex()
                    .when(flat, |side| side.rounded(px(SIDEBAR_RADIUS)).bg(theme::float_fill()))
                    .on_hover(cx.listener(|view, over: &bool, window, cx| {
                        view.over_side = *over;
                        if !over {
                            view.stirred(window, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.sidebar(cx))
                    .into_any_element()
            }),
        };
        ui::tab_keys(div(), &self.focus, window, cx)
            .size_full()
            .relative()
            .flex()
            .when(queued, |root| root.flex_col())
            .font_family(jelly_ui::theme::font())
            .text_size(tx(BODY))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::pointer_moved))
            // Gone from the window: no move says so.
            .on_mouse_exit(cx.listener(|view, _: &MouseExitEvent, _, cx| view.close_preview(cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, _| view.scrubbing = false),
            )
            .on_drop(cx.listener(|view, paths: &ExternalPaths, window, cx| {
                view.dropped(paths.paths().to_vec(), window, cx)
            }))
            .child(main)
            .children(playlist)
            .child(ui::lenses(|_| {}))
    }
}
