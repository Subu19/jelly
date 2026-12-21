//! Reel, Jelly's video player: a window like Files and Settings that plays
//! one file at a time with alhazen-core's engine.
//!
//! The engine runs only while [`engine::wanted`]: playing in a window that
//! can be seen, or making one picture after opening or a seek. Paused,
//! ended, hidden, covered by a fullscreen window, on another workspace,
//! locked or with the screens off, it is closed: no decoder, no sound
//! stream, no timer. The last picture stays on screen, and the film opens
//! again from where it was.

pub mod bus;
pub mod engine;

use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};

use alhazen_core::{Player, PlayerEvent, PlayerState};
use futures::{StreamExt, channel::oneshot};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FocusHandle, KeyDownEvent, ObjectFit, RenderImage,
    SharedString, Subscription, Task, Window, div, img, prelude::*, px,
};

use crate::{
    awake,
    files::pick::Ask,
    link::{News, Teller},
    theme::{BODY, CARD_RADIUS, ICON_SMALL, LABEL, S1, S3, icon, icons, quiet, sp, tabular, tx},
    ui,
};

pub const APP_ID: &str = "jelly-reel";
/// It opens this size: a 16:9 film with its bar under it.
pub const SIZE: (f32, f32) = (960.0, 600.0);
/// One press of the up or down arrow.
const VOLUME_STEP: f32 = 0.05;

/// An open engine.
struct Engine {
    /// Which open made it: pictures and events of an engine since closed
    /// are not this one's.
    id: u64,
    player: Arc<Player>,
    /// The largest frame the engine was told to make, in pixels.
    largest: (u32, u32),
    /// Told to play.
    running: bool,
    /// A seek was asked whose picture has not come: the next one waits.
    seeking: bool,
    /// Reads the engine's events.
    _events: Task<()>,
    /// Looks for the next picture while it plays.
    frames: Option<Task<()>>,
}

struct Film {
    path: PathBuf,
    name: SharedString,
    engine: Option<Engine>,
    /// The open in flight, by its number; one asked later makes it stale.
    opening: Option<u64>,
    /// What the user wants: playing or paused.
    playing: bool,
    ended: bool,
    /// Where it is, kept while the engine is closed.
    at: Duration,
    total: Option<Duration>,
    /// A place asked for that the engine has not been told yet.
    pending: Option<Duration>,
    /// A picture is wanted though paused: after opening or a seek.
    needs_picture: bool,
    picture: Option<Arc<RenderImage>>,
    /// The time of the picture on screen.
    shown: Option<Duration>,
    failed: Option<SharedString>,
}

pub struct ReelView {
    film: Option<Film>,
    tell: Teller,
    /// Opens so far, to number each.
    opens: u64,
    /// Kept from film to film.
    volume: f32,
    muted: bool,
    /// The compositor says the window can be seen: on a workspace on
    /// screen, not under a fullscreen window, not locked, screens on.
    shown: bool,
    /// GPUI says what is drawn is presented (not minimised or suspended).
    visible: bool,
    focus: FocusHandle,
    _visibility: Subscription,
}

/// The engine's largest frame for this window: its size in device pixels.
fn largest(window: &Window) -> (u32, u32) {
    let size = window.viewport_size();
    let scale = window.scale_factor();
    let edge = |length: gpui::Pixels| (f32::from(length) * scale).ceil().max(1.0) as u32;
    (edge(size.width), edge(size.height))
}

/// Closes a film's engine, keeping where it was. The player ends on a
/// thread of its own.
fn shut(film: &mut Film) {
    if let Some(engine) = film.engine.take() {
        // A seek asked for already set `at`.
        if !engine.seeking && film.pending.is_none() && !film.ended {
            film.at = engine.player.position();
        }
        engine::close(engine.player);
    }
}

/// Looks for the next picture while the film plays, twice a frame, and
/// makes it off the UI thread. Ends when the engine is closed or stops.
fn frames(
    player: Weak<Player>,
    id: u64,
    mut shown: Option<Duration>,
    window: &Window,
    cx: &mut Context<ReelView>,
) -> Task<()> {
    cx.spawn_in(window, async move |view, cx| {
        let mut gap = None;
        loop {
            // cost: no event says a frame is due; wakes twice per frame of
            // the film (48 to 120 a second for 24 to 60 frames, at most 250)
            // only while it plays where it can be seen. The task is dropped when it pauses, ends or is hidden.
            cx.background_executor().timer(engine::tick(gap)).await;
            let weak = player.clone();
            let (grabbed, at) = cx
                .background_executor()
                .spawn(async move {
                    let at = weak.upgrade().map(|player| player.position());
                    (engine::grab(&weak, shown), at)
                })
                .await;
            let Some(at) = at else { break };
            let new = grabbed.as_ref().map(|(pts, _)| *pts);
            if let (Some(before), Some(now)) = (shown, new)
                && now > before
            {
                // The smallest gap seen: a skipped frame does not halve the looks.
                gap = Some(gap.map_or(now - before, |gap: Duration| gap.min(now - before)));
            }
            shown = new.or(shown);
            let kept =
                view.update_in(cx, |view, window, cx| view.ticked(id, grabbed, at, window, cx));
            if !matches!(kept, Ok(true)) {
                break;
            }
        }
    })
}

impl ReelView {
    pub fn new(tell: Teller, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        let visibility = window.observe_window_visibility(move |visibility, window, cx| {
            let visible = visibility.is_visible();
            let _ = weak.update(cx, |view, cx| view.set_visible(visible, window, cx));
        });
        ReelView {
            film: None,
            tell,
            opens: 0,
            volume: 1.0,
            muted: false,
            shown: true,
            visible: window.is_visible(),
            focus,
            _visibility: visibility,
        }
    }

    fn seen(&self) -> bool {
        self.shown && self.visible
    }

    /// Plays a file in this window, in place of the one before it.
    pub fn play(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut old) = self.film.take() {
            shut(&mut old);
            if let Some(picture) = old.picture {
                cx.drop_image(picture, Some(&mut *window));
            }
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned().into();
        self.film = Some(Film {
            path,
            name,
            engine: None,
            opening: None,
            playing: true,
            ended: false,
            at: Duration::ZERO,
            total: None,
            pending: None,
            needs_picture: true,
            picture: None,
            shown: None,
            failed: None,
        });
        self.settle(window, cx);
    }

    /// From the compositor's state: whether the window can be seen.
    pub fn set_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            self.settle(window, cx);
        }
    }

    fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            self.settle(window, cx);
        }
    }

    /// Opens or closes the engine as [`engine::wanted`] says, and tells it
    /// to play or pause. Every change of wish, sight or film comes here.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.seen();
        let Some(film) = self.film.as_mut() else {
            awake::film(false);
            cx.notify();
            return;
        };
        let playing = film.playing && !film.ended && film.failed.is_none();
        awake::film(playing && seen);
        let wanted = film.failed.is_none() && engine::wanted(playing, seen, film.needs_picture);
        if !wanted {
            shut(film);
            film.opening = None;
        } else if film.engine.is_none() && film.opening.is_none() {
            self.opens += 1;
            let ticket = self.opens;
            film.opening = Some(ticket);
            let (path, size) = (film.path.clone(), largest(window));
            // Back to where it was, for a film opened again.
            let start = film.pending.take().unwrap_or(film.at);
            cx.spawn_in(window, async move |view, cx| {
                // Reading the file's header waits on the disk.
                let opened = cx
                    .background_executor()
                    .spawn(async move { engine::open(&path, size, start) })
                    .await;
                let mut opened = Some(opened);
                let _ = view.update_in(cx, |view, window, cx| {
                    if let Some(opened) = opened.take() {
                        view.opened(ticket, start, opened, window, cx);
                    }
                });
                // The window closed while it opened.
                if let Some(Ok(opened)) = opened {
                    engine::close(opened.player);
                }
            })
            .detach();
        }
        if let Some(engine) = film.engine.as_mut() {
            // A picture wanted while paused is made by playing, muted.
            let run = wanted;
            engine.player.set_muted(self.muted || !playing);
            if run != engine.running {
                engine.running = run;
                if run { engine.player.play() } else { engine.player.pause() }
            }
            if run && engine.frames.is_none() {
                let player = Arc::downgrade(&engine.player);
                engine.frames = Some(frames(player, engine.id, film.shown, window, cx));
            } else if !run {
                engine.frames = None;
            }
        }
        cx.notify();
    }

    fn opened(
        &mut self,
        ticket: u64,
        start: Duration,
        opened: Result<engine::Opened, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let volume = self.volume;
        let Some(film) = self.film.as_mut().filter(|film| film.opening == Some(ticket)) else {
            // Stale: another file, or no longer wanted.
            if let Ok(opened) = opened {
                engine::close(opened.player);
            }
            return;
        };
        film.opening = None;
        match opened {
            Err(error) => {
                film.failed = Some(format!("Reel cannot play {}: {error}", film.name).into())
            }
            Ok(engine::Opened { player, events }) => {
                player.set_volume(volume);
                film.total = player.duration();
                let mut events = events;
                let task = cx.spawn_in(window, async move |view, cx| {
                    while let Some(event) = events.next().await {
                        let heard = view.update_in(cx, |view, window, cx| {
                            view.heard(ticket, event, window, cx)
                        });
                        if heard.is_err() {
                            break;
                        }
                    }
                });
                film.engine = Some(Engine {
                    id: ticket,
                    player,
                    largest: largest(window),
                    running: false,
                    // `open` sought to `start`; its picture is not there yet.
                    seeking: !start.is_zero(),
                    _events: task,
                    frames: None,
                });
            }
        }
        self.settle(window, cx);
    }

    /// The film of this engine, if it is still the one open.
    fn film_of(&mut self, id: u64) -> Option<&mut Film> {
        self.film.as_mut().filter(|film| film.engine.as_ref().is_some_and(|e| e.id == id))
    }

    fn heard(&mut self, id: u64, event: PlayerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film_of(id) else { return };
        match event {
            // The first picture after opening or a seek is queued: the
            // frame task shows it. Seeks asked meanwhile: only the last.
            PlayerEvent::FrameReady => {
                let Some(engine) = film.engine.as_mut() else { return };
                engine.seeking = false;
                if let Some(to) = film.pending.take() {
                    engine.player.seek(to);
                    engine.seeking = true;
                }
            }
            PlayerEvent::Ended => {
                film.ended = true;
                film.playing = false;
                film.needs_picture = false;
                film.pending = None;
                film.at = film.total.unwrap_or(film.at);
                self.settle(window, cx);
            }
            PlayerEvent::Error(error) => {
                film.failed = Some(format!("Reel cannot play {}: {error}", film.name).into());
                self.settle(window, cx);
            }
            PlayerEvent::Warning(text) => log::warn!("reel: {text}"),
            PlayerEvent::StateChanged(PlayerState::Error(error)) => {
                film.failed = Some(format!("Reel cannot play {}: {error}", film.name).into());
                self.settle(window, cx);
            }
            _ => {}
        }
    }

    /// A new picture of engine `id`: the old one leaves the GPU, or they
    /// would pile up.
    fn framed(
        &mut self,
        id: u64,
        grabbed: Option<(Duration, Arc<RenderImage>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pts, picture)) = grabbed else { return };
        let Some(film) = self.film_of(id) else { return };
        let old = film.picture.replace(picture);
        film.shown = Some(pts);
        if let Some(old) = old {
            cx.drop_image(old, Some(&mut *window));
        }
        cx.notify();
    }

    /// One look of [`frames`]: a new picture, and where the film is. Redraws
    /// only for a new picture or a new second on the clock. False: stop.
    fn ticked(
        &mut self,
        id: u64,
        grabbed: Option<(Duration, Arc<RenderImage>)>,
        at: Duration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(film) = self.film_of(id) else { return false };
        let seeking = film.engine.as_ref().is_some_and(|e| e.seeking) || film.pending.is_some();
        let before = engine::clock(film.at);
        if !seeking {
            film.at = at;
        }
        let moved = before != engine::clock(film.at);
        // The picture asked for while paused is here: the engine can close.
        let done = film.needs_picture && !seeking && grabbed.is_some();
        if done {
            film.needs_picture = false;
        }
        if grabbed.is_some() {
            self.framed(id, grabbed, window, cx);
        } else if moved {
            cx.notify();
        }
        if done {
            self.settle(window, cx);
        }
        true
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_mut().filter(|film| film.failed.is_none()) else { return };
        if film.ended {
            film.playing = true;
            return self.seek(Duration::ZERO, window, cx);
        }
        film.playing = !film.playing;
        self.settle(window, cx);
    }

    /// Goes to `to`. While a seek runs, only the last asked is kept: a
    /// dragged bar does not seek on every move.
    fn seek(&mut self, to: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_mut().filter(|film| film.failed.is_none()) else { return };
        if to == film.at && film.pending.is_none() && !film.ended {
            return;
        }
        film.at = to;
        film.ended = false;
        film.needs_picture = true;
        match film.engine.as_mut() {
            Some(engine) if !engine.seeking => {
                engine.player.seek(to);
                engine.seeking = true;
                film.pending = None;
            }
            _ => film.pending = Some(to),
        }
        self.settle(window, cx);
    }

    fn seek_fraction(&mut self, fraction: f32, window: &mut Window, cx: &mut Context<Self>) {
        let total = self.film.as_ref().and_then(|film| film.total);
        if let Some(total) = total {
            self.seek(engine::at_fraction(fraction, total), window, cx);
        }
    }

    fn skip(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_ref() else { return };
        let from = film.pending.unwrap_or(film.at);
        let to = engine::skip(from, engine::STEP, forward, film.total);
        self.seek(to, window, cx);
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(engine) = self.film.as_ref().and_then(|film| film.engine.as_ref()) {
            engine.player.set_volume(self.volume);
        }
        cx.notify();
    }

    fn toggle_mute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        self.settle(window, cx);
    }

    /// Asks Files for a video, in a chooser of its own.
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (answer, picked) = oneshot::channel();
        if self.tell.unbounded_send(News::Pick(Box::new(Ask::video()), answer)).is_err() {
            return;
        }
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Some(picked)) = picked.await else { return };
            let Some(path) = picked.paths.into_iter().last() else { return };
            let _ = view.update_in(cx, |view, window, cx| view.play(path, window, cx));
        })
        .detach();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.modifiers.control && keys.key == "o" {
            return self.choose(window, cx);
        }
        if keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform {
            return;
        }
        match keys.key.as_str() {
            "space" => self.toggle(window, cx),
            "left" => self.skip(false, window, cx),
            "right" => self.skip(true, window, cx),
            "up" => self.set_volume(self.volume + VOLUME_STEP, cx),
            "down" => self.set_volume(self.volume - VOLUME_STEP, cx),
            "m" => self.toggle_mute(window, cx),
            "f" => window.toggle_fullscreen(),
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            _ => {}
        }
    }

    /// The picture, or what shows instead: the error, the file being
    /// opened, or how to start.
    fn stage(&self, cx: &mut Context<Self>) -> AnyElement {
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
                "Choose a video, or open one with Reel from Files".into(),
            )
            .child(open)
            .into_any_element();
        };
        if let Some(error) = film.failed.clone() {
            let other = ui::button("other", "Open another")
                .on_click(cx.listener(|view, _, window, cx| view.choose(window, cx)));
            return words(icons::PICTURE, error).child(other).into_any_element();
        }
        match film.picture.clone() {
            Some(picture) => {
                img(picture).size_full().object_fit(ObjectFit::Contain).into_any_element()
            }
            None => {
                words(icons::PICTURE, format!("Opening {}", film.name).into()).into_any_element()
            }
        }
    }

    /// The bar under the picture: play, the position, the volume.
    fn bar(&self, film: &Film, cx: &mut Context<Self>) -> Div {
        let playing = film.playing && !film.ended;
        let clock = format!(
            "{} / {}",
            engine::clock(film.at),
            film.total.map(engine::clock).unwrap_or_else(|| "–".into())
        );
        let (play_icon, play_name) =
            if playing { (icons::PAUSE, "Pause") } else { (icons::PLAY, "Play") };
        let play = ui::round_button("play", play_icon, play_name)
            .on_click(cx.listener(|view, _, window, cx| view.toggle(window, cx)));
        let seek =
            ui::slider("seek", engine::fraction(film.at, film.total)).name("Position").on_change(
                cx.listener(|view, at: &f32, window, cx| view.seek_fraction(*at, window, cx)),
            );
        let (mute_icon, mute_name) =
            if self.muted { (icons::MUTED, "Unmute") } else { (icons::SPEAKER, "Mute") };
        let mute = ui::round_button("mute", mute_icon, mute_name)
            .on_click(cx.listener(|view, _, window, cx| view.toggle_mute(window, cx)));
        let level = ui::slider("volume", self.volume)
            .name("Volume")
            .on_change(cx.listener(|view, at: &f32, _, cx| view.set_volume(*at, cx)));
        ui::card().p(sp(S1)).child(
            div()
                .flex()
                .items_center()
                .gap(sp(S3))
                .child(play)
                .child(div().flex_1().min_w_0().child(seek))
                .child(div().flex_none().text_size(tx(LABEL)).font_features(tabular()).child(clock))
                .child(mute)
                .child(div().w(px(120.0)).child(level)),
        )
    }
}

impl Render for ReelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Frames are made the size they are shown.
        let size = largest(window);
        if let Some(engine) = self.film.as_mut().and_then(|film| film.engine.as_mut())
            && engine.largest != size
        {
            engine.player.set_max_output_size(Some(size));
            engine.largest = size;
        }
        let controls =
            self.film.as_ref().filter(|film| film.failed.is_none()).map(|film| self.bar(film, cx));
        let stage = self.stage(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(sp(S1))
            .p(sp(S1))
            .font_family(crate::theme::font())
            .text_size(tx(BODY))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .id("stage")
                    .flex_1()
                    .min_h_0()
                    .rounded(px(CARD_RADIUS))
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
                    .child(stage),
            )
            .children(controls)
    }
}

impl Drop for ReelView {
    fn drop(&mut self) {
        if let Some(mut film) = self.film.take() {
            shut(&mut film);
        }
        awake::film(false);
    }
}
