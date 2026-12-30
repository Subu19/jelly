//! Reel, Jelly's player for films and music: an app of its own ([`app`])
//! built from Jelly's parts, that plays a playlist ([`playlist`]) with
//! alhazen-core's engine, and answers the media controls ([`mpris`]).
//!
//! The engine runs only while [`engine::wanted`]: playing in a window that
//! can be seen, or making one picture after opening or a seek. Paused,
//! ended, hidden, covered by a fullscreen window, on another workspace,
//! locked or with the screens off, it is closed: no decoder, no sound
//! stream, no timer. The last picture stays on screen, and the film opens
//! again from where it was. Music is heard, not seen: it plays on hidden,
//! with nothing drawn and no clock read.
//!
//! A film is not drawn by the window: it is a surface of its own under it
//! ([`jelly_ui::ui::Film`]), so the controls are glass that bends it, and a
//! new frame redraws nothing of the window.

mod app;
mod bus;
mod engine;
mod layout;
mod look;
mod mpris;
mod playlist;
mod preview;
mod resume;

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use alhazen_core::{Player, PlayerEvent, PlayerState, PlayerStats, subtitle::SubtitleTrack};
use futures::{StreamExt, channel::oneshot};
use gpui::{
    Bounds, Context, FocusHandle, KeyDownEvent, Pixels, RenderImage, ScrollHandle, SharedString,
    Subscription, Task, Window, px, size,
};

pub use self::resume::Left;
use self::{
    mpris::{Asked, Now},
    playlist::{Item, Playlist, Repeat},
    resume::Played,
};
use jelly_ui::ui;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // For the updater: a Reel that cannot even start is not installed.
    if args.first().is_some_and(|arg| arg == "--version") {
        return println!("jelly-reel {}", env!("CARGO_PKG_VERSION"));
    }
    std::process::exit(app::run(&args));
}

pub const APP_ID: &str = "jelly-reel";
/// It opens this size, then takes the shape of the film it opens.
pub const SIZE: (f32, f32) = (960.0, 600.0);
/// One press of the up or down arrow.
const VOLUME_STEP: f32 = 0.05;
/// How long a word of news ("Saved") stays.
const NEWS_FOR: Duration = Duration::from_secs(2);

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
    /// Its title, else its file's name.
    name: SharedString,
    artist: Option<String>,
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
    /// The smallest gap seen between two pictures: one frame.
    gap: Option<Duration>,
    /// Why it cannot be played, in the engine's words.
    failed: Option<SharedString>,
    /// No picture: music. Guessed from its name until it opens.
    heard_only: bool,
    /// Music's cover, and the same as a file for the media controls.
    cover: Option<Arc<RenderImage>>,
    art: Option<PathBuf>,
    subtitles: Option<Arc<SubtitleTrack>>,
    /// The picture last kept as the one it was left on, by its time.
    kept: Option<Option<Duration>>,
    /// For the info popover.
    size: Option<(u32, u32)>,
    stats: Option<PlayerStats>,
    bytes: Option<u64>,
    seekable: bool,
}

impl Film {
    fn new(path: PathBuf, name: String, at: Duration) -> Film {
        Film {
            heard_only: engine::music(&path),
            path,
            name: name.into(),
            artist: None,
            engine: None,
            opening: None,
            playing: true,
            ended: false,
            at,
            total: None,
            pending: None,
            needs_picture: true,
            picture: None,
            shown: None,
            gap: None,
            failed: None,
            cover: None,
            art: None,
            subtitles: None,
            kept: None,
            size: None,
            stats: None,
            bytes: None,
            seekable: true,
        }
    }

    /// The subtitles' words at the picture on screen.
    fn words(&self) -> Vec<String> {
        let Some(track) = &self.subtitles else { return Vec::new() };
        let at = self.shown.unwrap_or(self.at);
        let words = track.active_at(at).map(|cue| engine::cue_text(&cue.text));
        words.filter(|words| !words.is_empty()).collect()
    }

    /// A film with a picture to show: not music, nor one that failed.
    fn pictured(&self) -> bool {
        !self.heard_only && self.failed.is_none()
    }

    /// Playing as the user wants it, whether or not the engine runs now.
    fn wants_to_play(&self) -> bool {
        self.playing && !self.ended && self.failed.is_none()
    }

    /// Where it is now: the engine's clock while it runs.
    fn now(&self) -> Duration {
        if let Some(to) = self.pending {
            return to;
        }
        match &self.engine {
            Some(engine) if engine.running && !engine.seeking && !self.ended => {
                engine.player.position()
            }
            _ => self.at,
        }
    }
}

/// What the menus do.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    Open,
    Subtitles,
    Captions,
    Speed(f64),
    SpeedMenu,
    Repeat(Repeat),
    RepeatMenu,
    Side,
    Snapshot,
    Info,
    Keys,
    Mute,
    FrameBack,
    FrameOn,
    /// Fill the window with the picture, or show all of it.
    Fill,
    /// A film played before: where it was left, or from its start.
    Play(PathBuf),
    FromStart(PathBuf),
    Forget(PathBuf),
    Nothing,
}

/// A film played before, as the empty window offers it.
struct Recent {
    played: Played,
    name: SharedString,
    music: bool,
    /// The picture it was left on, or music's cover.
    picture: Option<Arc<RenderImage>>,
}

pub struct ReelView {
    film: Option<Film>,
    list: Playlist,
    repeat: Repeat,
    /// The playlist shown or hidden by the user; unsaid, it shows for more
    /// than one film.
    side: Option<bool>,
    /// The playable files before and after a film that plays alone, in its
    /// folder: what Previous and Next go to.
    folder: (Option<PathBuf>, Option<PathBuf>),
    /// Opens so far, to number each.
    opens: u64,
    /// Films played so far, to tell the media controls each is new.
    tracks: u64,
    /// Kept from film to film.
    volume: f32,
    muted: bool,
    speed: f64,
    captions: bool,
    left: Left,
    /// The films played before that are still there, for the empty window.
    recent: Vec<Recent>,
    /// The one of them the keys are on, once an arrow was pressed.
    pick: Option<usize>,
    /// How far they are scrolled: the keys bring theirs into view.
    recent_scroll: ScrollHandle,
    /// Looks for `recent` so far: an answer to an earlier one is stale.
    gathers: u64,
    /// Playlist headers being read.
    probing: bool,
    /// In full screen as last drawn.
    full: bool,
    /// The controls are away: a film playing, the pointer and keys still.
    calm: bool,
    /// The pointer is on the controls: they stay.
    over_bar: bool,
    /// The pointer is on the playlist floating over a film: it stays too.
    over_side: bool,
    /// The keys card shows.
    keys: bool,
    stirred: Instant,
    calming: Option<Task<()>>,
    news: Option<SharedString>,
    news_ends: Option<Task<()>>,
    menu: Option<ui::Open>,
    hang: Option<ui::Hang>,
    more: ui::Place,
    captions_place: ui::Place,
    speed_place: ui::Place,
    /// The surface under the window a film is shown on; none off Wayland.
    under: Option<ui::Film>,
    /// The window as last drawn had the film under it.
    under_drawn: bool,
    /// The window's background is see-through, for a film under it.
    see_through: bool,
    /// The picture fills the window, cut to it, instead of showing all.
    fill: bool,
    /// The size last asked for the window: it is still free to take a
    /// film's shape while it is that size.
    asked: (f32, f32),
    /// The small picture over the seek line, while the pointer is on it.
    preview: Option<(preview::Preview, Task<()>)>,
    /// Where on the line the pointer is: the time there, and how far across
    /// the window.
    pointed: Option<(Duration, f32)>,
    /// The seek line's place, as last drawn.
    line: Rc<Cell<Bounds<Pixels>>>,
    /// The line is being dragged.
    scrubbing: bool,
    /// The pointer is on the volume, or a key just changed it: its slider
    /// shows.
    volume_over: bool,
    volume_told: Option<Task<()>>,
    /// GPUI says what is drawn is presented (not minimised or suspended).
    visible: bool,
    focus: FocusHandle,
    _visibility: Subscription,
}

/// The engine's largest frame for this window: its size in device pixels,
/// or, `fill`ing it with a film `aspect` wide to 1 tall, large enough to.
fn largest(window: &Window, fill: Option<f32>) -> (u32, u32) {
    let size = window.viewport_size();
    let scale = window.scale_factor();
    let (mut w, mut h) = (f32::from(size.width) * scale, f32::from(size.height) * scale);
    if let Some(aspect) = fill {
        (w, h) = (w.max(h * aspect), h.max(w / aspect));
    }
    (w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)
}

/// Closes a film's engine, keeping where it was. The player ends on a
/// thread of its own.
fn shut(film: &mut Film) {
    if let Some(engine) = film.engine.take() {
        // A seek asked for already set `at`.
        if !engine.seeking && film.pending.is_none() && !film.ended {
            film.at = engine.player.position();
        }
        film.stats = Some(engine.player.stats());
        engine::close(engine.player);
    }
}

/// Looks for the next picture while the film plays, twice a frame, and
/// makes it off the UI thread; for music, reads its clock four times a
/// second. Ends when the engine is closed, stops, or is not seen.
fn frames(
    player: Weak<Player>,
    id: u64,
    mut shown: Option<Duration>,
    heard_only: bool,
    under: Option<ui::Film>,
    window: &Window,
    cx: &mut Context<ReelView>,
) -> Task<()> {
    let under = under.map(|under| (under.run(), under));
    cx.spawn_in(window, async move |view, cx| {
        let mut gap = None;
        loop {
            let wait = if heard_only { engine::MUSIC_TICK } else { engine::tick(gap) };
            // cost: no event says a frame or a new second is due; wakes twice
            // per frame of a film (48 to 120 a second for 24 to 60 frames, at
            // most 250), or 4 a second for music's clock, only while it plays
            // where it can be seen. Dropped when it pauses, ends or is hidden.
            cx.background_executor().timer(wait).await;
            let weak = player.clone();
            let under = under.clone();
            let (grabbed, at) = cx
                .background_executor()
                .spawn(async move {
                    let at = weak.upgrade().map(|player| player.position());
                    let grabbed = if heard_only { None } else { engine::grab(&weak, shown) };
                    // Straight to the screen: the window is not redrawn.
                    if let (Some((run, under)), Some((_, picture))) = (&under, &grabbed) {
                        under.frame(*run, picture);
                    }
                    (grabbed, at)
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
            let kept = view
                .update_in(cx, |view, window, cx| view.ticked(id, grabbed, at, gap, window, cx));
            if !matches!(kept, Ok(true)) {
                break;
            }
        }
    })
}

/// What is found beside a film: its subtitles, its neighbours, its size.
#[derive(Default)]
struct Around {
    subtitles: Option<SubtitleTrack>,
    neighbours: (Option<PathBuf>, Option<PathBuf>),
    bytes: Option<u64>,
}

/// Reads a film's folder. Waits on the disk: off the UI thread.
fn look_around(film: &Path) -> Around {
    let names: Vec<String> = film
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let subtitles = engine::subtitles_beside(film, names.iter().map(String::as_str))
        .and_then(|name| std::fs::read(film.with_file_name(name)).ok())
        .map(|bytes| SubtitleTrack::from_srt_bytes(&bytes))
        .filter(|track| !track.cues().is_empty());
    let bytes = std::fs::metadata(film).ok().map(|meta| meta.len());
    Around { subtitles, neighbours: engine::neighbours(film, names), bytes }
}

/// Music's cover, small enough to show, blue first as GPUI keeps pictures;
/// and the same as a file the media controls can show. Off the UI thread.
fn cover(data: &[u8], track: u64) -> (Option<Arc<RenderImage>>, Option<PathBuf>) {
    let picture = image::load_from_memory(data).ok().map(|picture| {
        let mut small = picture.thumbnail(512, 512).to_rgba8();
        small.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        Arc::new(RenderImage::new(vec![image::Frame::new(small)]))
    });
    // One file at a time in the user's runtime folder (memory, not disk).
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let file = dir.map(|dir| dir.join(format!("jelly-reel-cover-{track}")));
    let file = file.filter(|file| std::fs::write(file, data).is_ok());
    (picture, file)
}

impl ReelView {
    pub fn new(left: Left, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        let visibility = window.observe_window_visibility(move |visibility, window, cx| {
            let visible = visibility.is_visible();
            let _ = weak.update(cx, |view, cx| view.set_visible(visible, window, cx));
        });
        let mut view = ReelView {
            film: None,
            list: Playlist::default(),
            repeat: Repeat::Off,
            side: None,
            folder: (None, None),
            opens: 0,
            tracks: 0,
            volume: 1.0,
            muted: false,
            speed: 1.0,
            captions: true,
            left,
            recent: Vec::new(),
            pick: None,
            recent_scroll: ScrollHandle::new(),
            gathers: 0,
            probing: false,
            full: false,
            calm: false,
            over_bar: false,
            over_side: false,
            keys: false,
            stirred: Instant::now(),
            calming: None,
            news: None,
            news_ends: None,
            menu: None,
            hang: None,
            more: ui::Place::default(),
            captions_place: ui::Place::default(),
            speed_place: ui::Place::default(),
            under: ui::Film::new(window),
            under_drawn: false,
            see_through: false,
            fill: false,
            asked: SIZE,
            preview: None,
            pointed: None,
            line: Rc::default(),
            scrubbing: false,
            volume_over: false,
            volume_told: None,
            visible: window.is_visible(),
            focus,
            _visibility: visibility,
        };
        view.gather(window, cx);
        view
    }

    fn seen(&self) -> bool {
        self.visible
    }

    /// The playlist shows: as the user said, else for more than one film.
    fn side_wanted(&self) -> bool {
        self.side.unwrap_or(self.list.items.len() > 1)
    }

    /// Adds files to the playlist, in their order. The first of them plays
    /// when nothing plays now, or when `now`.
    pub fn open(
        &mut self,
        paths: Vec<PathBuf>,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let busy = self.film.as_ref().is_some_and(Film::wants_to_play);
        let Some(first) = self.list.add(paths) else { return };
        if now || !busy {
            self.go(first, window, cx);
        }
        self.probe(window, cx);
        self.tell(false);
        cx.notify();
    }

    /// Plays the film at `index` of the playlist.
    fn go(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.list.items.get(index) else { return };
        let (path, name) = (item.path.clone(), item.name());
        self.leave(cx);
        self.list.at = Some(index);
        self.drop_film(window, cx);
        self.let_go_of_recent(window, cx);
        let start = self.left.at(&path).unwrap_or_default();
        if !start.is_zero() {
            let words = format!("Playing from {} · Home starts over", engine::clock(start));
            self.say(words.into(), window, cx);
        }
        self.tracks += 1;
        window.set_window_title(&name);
        self.film = Some(Film::new(path.clone(), name, start));
        self.folder = (None, None);
        // Its subtitles, its neighbours and its size, read off the UI thread.
        cx.spawn_in(window, async move |view, cx| {
            let at = path.clone();
            let around = cx.background_executor().spawn(async move { look_around(&at) }).await;
            let _ = view.update(cx, |view, cx| view.looked(&path, around, cx));
        })
        .detach();
        self.settle(window, cx);
    }

    fn looked(&mut self, path: &Path, around: Around, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_mut().filter(|film| film.path == path) else { return };
        film.subtitles = around.subtitles.map(Arc::new);
        film.bytes = around.bytes;
        self.folder = around.neighbours;
        self.tell(false);
        cx.notify();
    }

    /// The film on screen goes, its pictures leaving the GPU.
    fn drop_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_preview(cx);
        if let Some(under) = &self.under {
            under.clear();
        }
        if let Some(mut old) = self.film.take() {
            shut(&mut old);
            for picture in [old.picture, old.cover].into_iter().flatten() {
                cx.drop_image(picture, Some(&mut *window));
            }
            if let Some(art) = old.art {
                let _ = std::fs::remove_file(art);
            }
        }
    }

    /// Notes where the film on screen was left, and saves that off the UI
    /// thread when it changed anything.
    fn leave(&mut self, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_mut().filter(|film| film.failed.is_none()) else { return };
        let at = if film.ended { film.total.unwrap_or(film.at) } else { film.now() };
        let keep = keep_left_on(film);
        if self.left.note(&film.path, at, film.total) {
            let left = self.left.clone();
            cx.background_executor().spawn(async move { left.save() }).detach();
        }
        if let Some((picture, to)) = keep {
            cx.background_executor()
                .spawn(async move {
                    if let Err(error) = engine::save_left_on(&picture, &to) {
                        log::warn!("reel: cannot keep the picture a film was left on: {error}");
                    }
                })
                .detach();
        }
    }

    /// Looks, off the UI thread, for the films played before that are
    /// still there, with their names and the pictures they were left on.
    /// Only for the empty window: a film playing makes the answer stale.
    fn gather(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gathers += 1;
        let ticket = self.gathers;
        // More than are shown: some may have gone.
        let played = self.left.recent(3 * layout::RECENT);
        cx.spawn_in(window, async move |view, cx| {
            let found = cx.background_executor().spawn(async move { still_there(played) }).await;
            let _ = view.update_in(cx, |view, window, cx| {
                let stale = ticket != view.gathers || view.film.is_some();
                let old = match stale {
                    true => found,
                    false => std::mem::replace(&mut view.recent, found),
                };
                for picture in old.into_iter().filter_map(|recent| recent.picture) {
                    cx.drop_image(picture, Some(&mut *window));
                }
                view.pick = view.pick.filter(|at| *at < view.recent.len());
                cx.notify();
            });
        })
        .detach();
    }

    /// The empty window's films go, their pictures leaving the GPU.
    fn let_go_of_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gathers += 1;
        self.pick = None;
        for picture in self.recent.drain(..).filter_map(|recent| recent.picture) {
            cx.drop_image(picture, Some(&mut *window));
        }
    }

    /// Plays a film played before, where it was left or from its start.
    fn replay(
        &mut self,
        path: PathBuf,
        from_start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from_start {
            let total = self.recent.iter().find(|r| r.played.path == path);
            let total = total.and_then(|recent| recent.played.total);
            // Now, not only at the end: too near its start then, nothing is
            // new to note, and it would open at the old place next time.
            if self.left.note(&path, Duration::ZERO, total) {
                let left = self.left.clone();
                cx.background_executor().spawn(async move { left.save() }).detach();
            }
        }
        self.open(vec![path], true, window, cx);
    }

    /// Takes a film off the films played before.
    fn forget(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.left.forget(path) {
            let left = self.left.clone();
            cx.background_executor().spawn(async move { left.save() }).detach();
            self.gather(window, cx);
        }
    }

    /// Files dropped on the window: played when nothing plays, else added
    /// to the playlist. A folder brings the films and music in it.
    fn dropped(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |view, cx| {
            let paths = cx.background_executor().spawn(async move { playable_files(paths) }).await;
            let _ = view.update_in(cx, |view, window, cx| {
                if paths.is_empty() {
                    return view.say("Reel plays videos and music".into(), window, cx);
                }
                let busy = view.film.as_ref().is_some_and(Film::wants_to_play);
                let added = paths.len();
                view.open(paths, false, window, cx);
                if busy {
                    let words = match added {
                        1 => "Added to the playlist".to_string(),
                        n => format!("Added {n} to the playlist"),
                    };
                    view.say(words.into(), window, cx);
                }
            });
        })
        .detach();
    }

    /// Ends the film on screen: the empty state shows.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
        self.drop_film(window, cx);
        self.list.at = None;
        self.folder = (None, None);
        window.set_window_title("Reel");
        self.gather(window, cx);
        self.settle(window, cx);
    }

    fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if !visible {
                self.close_preview(cx);
            }
            self.settle(window, cx);
        }
    }

    /// A floating window takes the shape of the film just opened. One whose
    /// size is no longer the one Reel asked for was given it by the desktop
    /// (tiled, full screen) or the user, and keeps it.
    // shortcut: a floating window the user only moved still counts as free.
    fn take_shape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.film.as_ref().filter(|film| film.pictured());
        let Some((w, h)) = film.and_then(|film| film.size).filter(|(w, h)| *w > 0 && *h > 0) else {
            return;
        };
        let now = window.viewport_size();
        let (wide, tall) = (f32::from(now.width), f32::from(now.height));
        let free = (wide - self.asked.0).abs() < 1.0 && (tall - self.asked.1).abs() < 1.0;
        let Some(screen) = window.display(cx).map(|screen| screen.bounds().size) else { return };
        if window.is_fullscreen() || !free {
            return;
        }
        let screen = (f32::from(screen.width), f32::from(screen.height));
        // From the size it opens at, not the last film's: a portrait film does
        // not leave the next one small.
        let to = layout::shape(w as f32 / h as f32, SIZE, screen);
        if to != self.asked {
            self.asked = to;
            window.resize(size(px(to.0), px(to.1)));
        }
    }

    /// The largest frame the engine should make now.
    fn largest(&self, window: &Window) -> (u32, u32) {
        let size = self.film.as_ref().and_then(|film| film.size);
        let aspect = size.filter(|_| self.fill).map(|(w, h)| w as f32 / h.max(1) as f32);
        largest(window, aspect)
    }

    /// The pointer is at `fraction` of the seek line, `x` across the window:
    /// its time shows, with the picture there once it is made.
    fn point_at(&mut self, fraction: f32, x: f32, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.film.as_ref().filter(|film| film.pictured());
        let Some((path, total)) = film.and_then(|film| Some((film.path.clone(), film.total?)))
        else {
            return;
        };
        if self.preview.is_none()
            && let Some((preview, mut pictures)) = preview::Preview::open(&path)
        {
            let task = cx.spawn_in(window, async move |view, cx| {
                while let Some((at, picture)) = pictures.next().await {
                    let kept = view.update(cx, |view, cx| {
                        if let Some((preview, _)) = view.preview.as_mut() {
                            if let Some(old) = preview.keep(at, picture) {
                                cx.drop_image(old, None);
                            }
                            cx.notify();
                        }
                    });
                    if kept.is_err() {
                        break;
                    }
                }
            });
            self.preview = Some((preview, task));
        }
        let at = engine::at_fraction(fraction, total);
        if let Some((preview, _)) = self.preview.as_mut() {
            preview.at(preview::place(at, Some(total)));
        }
        if self.pointed != Some((at, x)) {
            self.pointed = Some((at, x));
            cx.notify();
        }
    }

    /// The pointer left the seek line: the preview's decoder closes.
    fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.scrubbing = false;
        let pointed = self.pointed.take();
        if let Some((preview, _)) = self.preview.take() {
            preview.pictures().for_each(|picture| cx.drop_image(picture, None));
        }
        if pointed.is_some() {
            cx.notify();
        }
    }

    /// Opens or closes the engine as [`engine::wanted`] says, and tells it
    /// to play or pause. Every change of wish, sight or film comes here.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = self.seen();
        let Some(film) = self.film.as_mut() else {
            app::hold(false);
            self.tell(false);
            self.calm_later(window, cx);
            cx.notify();
            return;
        };
        let playing = film.wants_to_play();
        app::hold(engine::holds(playing, seen, film.heard_only));
        let wanted = film.failed.is_none()
            && engine::wanted(playing, seen, film.needs_picture, film.heard_only);
        if !wanted {
            shut(film);
            film.opening = None;
        } else if film.engine.is_none() && film.opening.is_none() {
            self.opens += 1;
            let ticket = self.opens;
            film.opening = Some(ticket);
            let (path, size) = (film.path.clone(), largest(window, None));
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
            // Pictures and the clock are only for a window seen.
            let look = run && seen;
            if look && engine.frames.is_none() {
                let player = Arc::downgrade(&engine.player);
                let under = self.under.clone().filter(|under| under.usable());
                let (shown, heard_only) = (film.shown, film.heard_only);
                engine.frames =
                    Some(frames(player, engine.id, shown, heard_only, under, window, cx));
            } else if !look {
                engine.frames = None;
            }
        }
        self.tell(false);
        self.calm_later(window, cx);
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
        let (volume, speed, track) = (self.volume, self.speed, self.tracks);
        let Some(film) = self.film.as_mut().filter(|film| film.opening == Some(ticket)) else {
            // Stale: another file, or no longer wanted.
            if let Ok(opened) = opened {
                engine::close(opened.player);
            }
            return;
        };
        film.opening = None;
        match opened {
            Err(error) => film.failed = Some(error.to_string().into()),
            Ok(engine::Opened { player, events }) => {
                player.set_volume(volume);
                player.set_speed(speed);
                film.total = player.duration();
                film.size = player.video_size();
                film.seekable = player.is_seekable();
                film.heard_only = !player.has_video();
                if film.heard_only {
                    film.needs_picture = false;
                }
                let tags = player.metadata();
                let title = tags.as_ref().and_then(|tags| tags.title.clone());
                let item = self.list.position(&film.path);
                if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
                    window.set_window_title(&title);
                    film.name = title.clone().into();
                    if let Some(at) = item {
                        self.list.items[at].title = Some(title);
                    }
                }
                if let Some(at) = item {
                    let item = &mut self.list.items[at];
                    item.length = film.total.or(item.length);
                }
                film.artist = tags.as_ref().and_then(|tags| tags.artist.clone());
                let picture = tags.and_then(|tags| tags.cover).filter(|_| film.cover.is_none());
                if let Some(picture) = picture {
                    let path = film.path.clone();
                    cx.spawn_in(window, async move |view, cx| {
                        let made = cx
                            .background_executor()
                            .spawn(async move { cover(&picture.data, track) })
                            .await;
                        let _ = view.update_in(cx, |view, window, cx| {
                            view.covered(&path, made, window, cx)
                        });
                    })
                    .detach();
                }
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
                    largest: largest(window, None),
                    running: false,
                    // `open` sought to `start`; its picture is not there yet.
                    seeking: !start.is_zero(),
                    _events: task,
                    frames: None,
                });
            }
        }
        self.take_shape(window, cx);
        self.settle(window, cx);
    }

    fn covered(
        &mut self,
        path: &Path,
        (picture, art): (Option<Arc<RenderImage>>, Option<PathBuf>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(film) = self.film.as_mut().filter(|film| film.path == path) else {
            if let Some(picture) = picture {
                cx.drop_image(picture, Some(window));
            }
            if let Some(art) = art {
                let _ = std::fs::remove_file(art);
            }
            return;
        };
        film.cover = picture;
        film.art = art;
        self.tell(false);
        cx.notify();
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
                self.leave(cx);
                self.settle(window, cx);
                self.next(false, window, cx);
            }
            PlayerEvent::Error(error) => {
                film.failed = Some(error.to_string().into());
                self.settle(window, cx);
            }
            PlayerEvent::Warning(text) => log::warn!("reel: {text}"),
            PlayerEvent::StateChanged(PlayerState::Error(error)) => {
                film.failed = Some(error.to_string().into());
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
        // A film under the window is on screen already: the window redraws
        // only until it knows that, and for other words in the captions.
        let under = self.under.as_ref().filter(|under| under.usable());
        let known = under.is_some() && self.under_drawn;
        let Some(film) = self.film_of(id) else { return };
        let words = film.words();
        let old = film.picture.replace(picture);
        film.shown = Some(pts);
        let spoke = words != film.words();
        if let Some(old) = old {
            cx.drop_image(old, Some(&mut *window));
        }
        if !known || spoke {
            cx.notify();
        }
    }

    /// One look of [`frames`]: a new picture, and where the film is. Redraws
    /// only for what of the window changes with it: with the controls away
    /// and the film under the window, nothing. False: stop.
    fn ticked(
        &mut self,
        id: u64,
        grabbed: Option<(Duration, Arc<RenderImage>)>,
        at: Duration,
        gap: Option<Duration>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(film) = self.film_of(id) else { return false };
        let seeking = film.engine.as_ref().is_some_and(|e| e.seeking) || film.pending.is_some();
        let before = engine::clock(film.at);
        if !seeking {
            film.at = at;
        }
        film.gap = gap.or(film.gap);
        let moved = before != engine::clock(film.at);
        // The picture asked for while paused is here: the engine can close.
        let done = film.needs_picture && !seeking && grabbed.is_some();
        if done {
            film.needs_picture = false;
        }
        if grabbed.is_some() {
            self.framed(id, grabbed, window, cx);
        }
        // The clock is on the controls.
        if moved && !self.calm {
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
        if !film.playing {
            self.leave(cx);
        }
        self.settle(window, cx);
    }

    fn play_or_pause(&mut self, play: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.film.as_ref().is_some_and(|film| film.wants_to_play() != play) {
            self.toggle(window, cx);
        }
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
        film.needs_picture = !film.heard_only;
        match film.engine.as_mut() {
            Some(engine) if !engine.seeking => {
                engine.player.seek(to);
                engine.seeking = true;
                film.pending = None;
            }
            _ => film.pending = Some(to),
        }
        self.settle(window, cx);
        self.tell(true);
    }

    fn seek_fraction(&mut self, fraction: f32, window: &mut Window, cx: &mut Context<Self>) {
        // A bar being dragged is the user still at it.
        self.stirred = Instant::now();
        if self.scrubbing {
            let line = self.line.get();
            let x = f32::from(line.left()) + fraction * f32::from(line.size.width);
            self.point_at(fraction, x, window, cx);
        }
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

    /// One frame on or back, while paused: a seek by the gap between two
    /// pictures (as for 30 a second until one was seen).
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_ref().filter(|f| !f.wants_to_play() && !f.heard_only) else {
            return;
        };
        let gap = film.gap.unwrap_or(Duration::from_micros(33_333));
        let from = film.pending.or(film.shown).unwrap_or(film.at);
        let to = engine::skip(from, gap, forward, film.total);
        self.seek(to, window, cx);
    }

    /// The next film: at the end of one (`by_hand` false), or asked for.
    /// A film alone goes on to the next in its folder, when asked.
    fn next(&mut self, by_hand: bool, window: &mut Window, cx: &mut Context<Self>) {
        if by_hand
            && self.list.items.len() == 1
            && let Some(path) = self.folder.1.clone()
        {
            self.list.items = vec![Item::new(path)];
            return self.go(0, window, cx);
        }
        match self.list.after(self.repeat, by_hand) {
            Some(at) if Some(at) == self.list.at => self.again(window, cx),
            Some(at) => self.go(at, window, cx),
            None => {}
        }
    }

    fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.list.items.len() == 1
            && let Some(path) = self.folder.0.clone()
        {
            self.list.items = vec![Item::new(path)];
            return self.go(0, window, cx);
        }
        match self.list.before(self.repeat) {
            Some(at) => self.go(at, window, cx),
            None => self.again(window, cx),
        }
    }

    /// The same film from its start.
    fn again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(film) = self.film.as_mut() {
            film.playing = true;
            film.ended = true;
        }
        self.seek(Duration::ZERO, window, cx);
    }

    fn can_next(&self) -> bool {
        let alone = self.list.items.len() == 1 && self.folder.1.is_some();
        alone || self.list.after(self.repeat, true).is_some()
    }

    fn can_previous(&self) -> bool {
        let alone = self.list.items.len() == 1 && self.folder.0.is_some();
        alone || self.list.before(self.repeat).is_some()
    }

    /// Takes a film off the playlist. The one playing: the next plays in
    /// its place, else nothing.
    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let playing = self.list.at == Some(index);
        if playing {
            self.leave(cx);
        }
        match self.list.remove(index) {
            Ok(Some(next)) => self.go(next, window, cx),
            Ok(None) if playing => self.stop(window, cx),
            _ => {}
        }
        self.tell(false);
        cx.notify();
    }

    fn reorder(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.list.reorder(from, to);
        self.tell(false);
        cx.notify();
    }

    /// Reads the headers of films listed but not yet read, for their names
    /// and lengths, while the playlist shows. One at a time, off the UI thread.
    fn probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.probing || !self.side_wanted() {
            return;
        }
        let paths: Vec<PathBuf> =
            self.list.items.iter().filter(|item| !item.probed).map(|i| i.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        self.probing = true;
        cx.spawn_in(window, async move |view, cx| {
            let probed = cx
                .background_executor()
                .spawn(async move {
                    paths.into_iter().map(|path| (engine::probe(&path), path)).collect::<Vec<_>>()
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.probing = false;
                for (found, path) in probed {
                    let Some(at) = view.list.position(&path) else { continue };
                    let item = &mut view.list.items[at];
                    item.probed = true;
                    item.title = item.title.take().or(found.title);
                    item.length = item.length.or(found.length);
                }
                cx.notify();
                // Any added meanwhile.
                view.probe(window, cx);
            });
        })
        .detach();
    }

    fn toggle_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side = Some(!self.side_wanted());
        self.probe(window, cx);
        cx.notify();
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.stirred = Instant::now();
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

    fn set_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        self.speed = speed.clamp(0.25, 4.0);
        if let Some(engine) = self.film.as_ref().and_then(|film| film.engine.as_ref()) {
            engine.player.set_speed(self.speed);
        }
        self.tell(false);
        cx.notify();
    }

    /// Subtitles were found beside the film or chosen.
    fn has_captions(&self) -> bool {
        self.film.as_ref().is_some_and(|film| film.subtitles.is_some())
    }

    fn toggle_captions(&mut self, cx: &mut Context<Self>) {
        if self.has_captions() {
            self.captions = !self.captions;
            cx.notify();
        }
    }

    /// Asks the portal's file chooser (Jelly's Files) for films or music.
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (answer, picked) = oneshot::channel();
        std::thread::spawn(move || answer.send(app::pick(app::Kind::Films)));
        cx.spawn_in(window, async move |view, cx| {
            let Ok(paths) = picked.await else { return };
            let _ = view.update_in(cx, |view, window, cx| view.open(paths, true, window, cx));
        })
        .detach();
    }

    /// Asks the chooser for subtitles for the film on screen.
    fn choose_subtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.film.as_ref().map(|film| film.path.clone()) else { return };
        let (answer, picked) = oneshot::channel();
        std::thread::spawn(move || {
            let file = app::pick(app::Kind::Subtitles).into_iter().next();
            let track = file.and_then(|file| std::fs::read(file).ok());
            answer.send(track.map(|bytes| SubtitleTrack::from_srt_bytes(&bytes)))
        });
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Some(track)) = picked.await else { return };
            let _ = view.update_in(cx, |view, window, cx| {
                if track.cues().is_empty() {
                    let words = "Those subtitles have no lines Reel can read";
                    return view.say(words.into(), window, cx);
                }
                if let Some(film) = view.film.as_mut().filter(|film| film.path == path) {
                    film.subtitles = Some(Arc::new(track));
                    view.captions = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Saves the picture on screen to ~/Pictures/Screenshots, off the UI
    /// thread, and says so.
    fn snapshot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_ref() else { return };
        let Some(picture) = film.picture.clone().filter(|_| !film.heard_only) else { return };
        // shortcut: ~/Pictures, not XDG_PICTURES_DIR from user-dirs.dirs; read that if asked.
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
        let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string();
        let to = engine::snapshot_path(&home.join("Pictures"), &film.path, &stamp);
        cx.spawn_in(window, async move |view, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move { engine::save_snapshot(&picture, &to) })
                .await;
            let words = match saved {
                Ok(()) => "Saved to Pictures › Screenshots".to_string(),
                Err(error) => format!("Could not save the picture: {error}"),
            };
            let _ = view.update_in(cx, |view, window, cx| view.say(words.into(), window, cx));
        })
        .detach();
    }

    /// A word of news over the picture, for a moment.
    fn say(&mut self, words: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.news = Some(words);
        self.news_ends = Some(cx.spawn_in(window, async move |view, cx| {
            // cost: a one-shot deadline: the news goes after 2 s.
            cx.background_executor().timer(NEWS_FOR).await;
            let _ = view.update(cx, |view, cx| {
                view.news = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The pointer moved or a key was pressed: the controls come back, and
    /// go again once everything rests.
    fn stirred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stirred = Instant::now();
        if self.calm {
            self.calm = false;
            cx.notify();
        }
        self.calm_later(window, cx);
    }

    /// While a film plays in a window that is seen, the controls go once
    /// nothing has moved for [`layout::STILL`], in a window as in full
    /// screen, and never while a menu, the keys card or the pointer on them
    /// holds them. Paused, music, hidden: they stay, and nothing waits.
    fn calm_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let film = self.film.as_ref();
        let playing = film.is_some_and(Film::wants_to_play);
        let music = film.is_some_and(|film| film.heard_only);
        if !layout::runs(playing, self.seen(), music) {
            self.calming = None;
            if self.calm {
                self.calm = false;
                cx.notify();
            }
            return;
        }
        if self.calming.is_some() || self.calm {
            return;
        }
        self.calming = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                let looked = view.update_in(cx, |view, window, cx| {
                    // Also while the keys' ring is on one of them.
                    let ringed = ui::ringed(window, cx);
                    let menu = view.menu.as_ref().is_some_and(|menu| menu.is_open(cx));
                    // GPUI keeps the last place of a pointer that left, and
                    // calls what was there hovered.
                    let over = window.is_window_hovered() && (view.over_bar || view.over_side);
                    (view.stirred.elapsed(), over || view.keys || menu || ringed)
                });
                let Ok((still, held)) = looked else { return };
                if layout::goes(still, held) {
                    break;
                }
                // cost: one wake per 2 s of stillness (or per whole 2 s while
                // a menu or the pointer holds the controls), only while a
                // film plays where it can be seen; it ends once the controls
                // are away, and is dropped on a pause, a hide or a stir.
                cx.background_executor().timer(layout::wait(still, held)).await;
            }
            let _ = view.update(cx, |view, cx| {
                view.calming = None;
                view.calm = true;
                // What was under the pointer is gone with the controls.
                view.volume_told = None;
                view.volume_over = false;
                view.close_preview(cx);
                cx.notify();
            });
        }));
    }

    /// What the media controls ask.
    pub fn asked(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        let (at, total) =
            self.film.as_ref().map_or((Duration::ZERO, None), |film| (film.now(), film.total));
        let micros = |us: i64| Duration::from_micros(us.unsigned_abs());
        let inside = |to: Duration| total.map_or(to, |total| to.min(total));
        match asked {
            Asked::PlayPause => self.toggle(window, cx),
            Asked::Play => self.play_or_pause(true, window, cx),
            Asked::Pause => self.play_or_pause(false, window, cx),
            Asked::Stop => {
                self.play_or_pause(false, window, cx);
                self.seek(Duration::ZERO, window, cx);
            }
            Asked::Next => self.next(true, window, cx),
            Asked::Previous => self.previous(window, cx),
            Asked::Seek(us) if us < 0 => self.seek(at.saturating_sub(micros(us)), window, cx),
            Asked::Seek(us) => self.seek(inside(at + micros(us)), window, cx),
            Asked::SetPosition(us) => self.seek(inside(micros(us)), window, cx),
            Asked::Rate(rate) => self.set_speed(rate, cx),
            Asked::Raise => window.activate_window(),
        }
    }

    /// Tells the media controls what plays now; only what changed goes out.
    fn tell(&self, seeked: bool) {
        let mut now = Now { status: "Stopped", rate: self.speed, ..Now::default() };
        if let Some(film) = &self.film {
            let running = film.wants_to_play() && (self.seen() || film.heard_only);
            now = Now {
                status: if running { "Playing" } else { "Paused" },
                track: self.tracks,
                title: film.name.to_string(),
                artist: film.artist.clone(),
                length: film.total,
                art: film.art.as_deref().map(jelly_ui::files::to_uri),
                can_next: self.can_next(),
                can_previous: self.can_previous(),
                can_seek: film.seekable && film.failed.is_none(),
                at: film.now(),
                since: Some(Instant::now()),
                ..now
            };
        }
        mpris::tell(now, seeked);
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let hang =
            self.hang.clone().unwrap_or_else(|| self.more.over(jelly_ui::theme::icons::DOTS));
        match act {
            Act::Open => self.choose(window, cx),
            Act::Subtitles => self.choose_subtitles(window, cx),
            Act::Captions => self.toggle_captions(cx),
            Act::Speed(speed) => self.set_speed(speed, cx),
            Act::SpeedMenu => self.open_menu(look::Menu::Speed, hang, window, cx),
            Act::Repeat(repeat) => {
                self.repeat = repeat;
                self.tell(false);
                cx.notify();
            }
            Act::RepeatMenu => self.open_menu(look::Menu::Repeat, hang, window, cx),
            Act::Side => self.toggle_side(window, cx),
            Act::Snapshot => self.snapshot(window, cx),
            Act::Info => self.open_menu(look::Menu::Info, hang, window, cx),
            Act::Keys => {
                self.keys = true;
                // The card takes the keys, not what is under it.
                window.focus(&self.focus, cx);
                cx.notify();
            }
            Act::Mute => self.toggle_mute(window, cx),
            Act::FrameBack => self.step(false, window, cx),
            Act::FrameOn => self.step(true, window, cx),
            Act::Fill => self.toggle_fill(cx),
            Act::Play(path) => self.replay(path, false, window, cx),
            Act::FromStart(path) => self.replay(path, true, window, cx),
            Act::Forget(path) => self.forget(&path, window, cx),
            Act::Nothing => {}
        }
    }

    fn toggle_fill(&mut self, cx: &mut Context<Self>) {
        self.fill = !self.fill;
        cx.notify();
    }

    /// A key changed the volume: its slider shows for a moment.
    fn tell_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.volume_told = Some(cx.spawn_in(window, async move |view, cx| {
            // cost: a one-shot deadline: the slider goes after 2 s.
            cx.background_executor().timer(NEWS_FOR).await;
            let _ = view.update(cx, |view, cx| {
                view.volume_told = None;
                cx.notify();
            });
        }));
    }

    /// The wheel on the film: `by` of the volume up or down.
    fn wheel(&mut self, by: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.volume + by, cx);
        match self.calm {
            true => {
                let words = format!("Volume {}%", (self.volume * 100.0).round());
                self.say(words.into(), window, cx);
            }
            false => self.tell_volume(window, cx),
        }
    }

    /// With the controls away, a key says what it changed.
    fn notice(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film.as_ref() else { return };
        let words = match key {
            "m" if self.muted => "Muted".to_string(),
            "m" => "Sound on".to_string(),
            "up" | "down" => format!("Volume {}%", (self.volume * 100.0).round()),
            "[" | "]" => format!("Speed {}", engine::speed_text(self.speed)),
            "c" if !self.has_captions() => "No captions found".to_string(),
            "c" if self.captions => "Captions on".to_string(),
            "c" => "Captions off".to_string(),
            "n" | "p" => film.name.to_string(),
            _ => match film.total {
                Some(total) => {
                    format!("{} of {}", engine::clock(film.at), engine::clock(total))
                }
                None => engine::clock(film.at),
            },
        };
        self.say(words.into(), window, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        // What these change shows in a notice while the controls are away;
        // they do not bring them back.
        let quiet = matches!(
            keys.key.as_str(),
            "space"
                | "home"
                | "left"
                | "right"
                | "up"
                | "down"
                | "m"
                | "n"
                | "p"
                | "["
                | "]"
                | ","
                | "."
                | "c"
                | "s"
                | "z"
        ) || keys.key.parse::<u8>().is_ok_and(|digit| digit < 10);
        let away = self.calm && quiet && !keys.modifiers.modified();
        if away {
            self.stirred = Instant::now();
        } else {
            self.stirred(window, cx);
        }
        if keys.modifiers.control && keys.key == "o" {
            return self.choose(window, cx);
        }
        if keys.modifiers.control || keys.modifiers.alt || keys.modifiers.platform {
            return;
        }
        // Tab has its own ring: the arrows' goes.
        if keys.key == "tab" && self.pick.take().is_some() {
            cx.notify();
        }
        // The keys card takes Esc and its own key; no other key goes on under it.
        if self.keys {
            window.focus(&self.focus, cx);
            if matches!(keys.key.as_str(), "escape" | "enter")
                || keys.key_char.as_deref() == Some("?")
            {
                self.keys = false;
                cx.notify();
            }
            return;
        }
        if keys.key_char.as_deref() == Some("?") || keys.key == "f1" {
            self.keys = true;
            window.focus(&self.focus, cx);
            return cx.notify();
        }
        // Out of full screen works whatever the window shows.
        match keys.key.as_str() {
            "f" => return window.toggle_fullscreen(),
            "escape" if window.is_fullscreen() => return window.toggle_fullscreen(),
            _ => {}
        }
        if self.film.is_none() && !self.recent.is_empty() {
            return self.on_recent_key(keys.key.as_str(), window, cx);
        }
        if let Some(tenth) = keys.key.parse::<u8>().ok().filter(|digit| *digit < 10) {
            self.seek_fraction(f32::from(tenth) / 10.0, window, cx);
            if away {
                self.notice(&keys.key, window, cx);
            }
            return;
        }
        match keys.key.as_str() {
            "space" => self.toggle(window, cx),
            "home" => self.seek(Duration::ZERO, window, cx),
            "left" => self.skip(false, window, cx),
            "right" => self.skip(true, window, cx),
            "up" | "down" => {
                let step = if keys.key == "up" { VOLUME_STEP } else { -VOLUME_STEP };
                self.wheel(step, window, cx);
                // A narrow window has no room for the slider: say it.
                if !away && ui::narrow(window) {
                    self.notice(&keys.key, window, cx);
                }
            }
            "z" => self.toggle_fill(cx),
            "m" => self.toggle_mute(window, cx),
            "n" => self.next(true, window, cx),
            "p" => self.previous(window, cx),
            "[" => self.set_speed(engine::speed_step(self.speed, false), cx),
            "]" => self.set_speed(engine::speed_step(self.speed, true), cx),
            "," => self.step(false, window, cx),
            "." => self.step(true, window, cx),
            "c" => self.toggle_captions(cx),
            "s" => self.snapshot(window, cx),
            "l" => self.toggle_side(window, cx),
            "i" if self.film.is_some() => {
                let hang = self.more.over(jelly_ui::theme::icons::DOTS);
                self.open_menu(look::Menu::Info, hang, window, cx)
            }
            "delete" => {
                if let Some(at) = self.list.at {
                    self.remove(at, window, cx)
                }
            }
            _ => {}
        }
        // Paused, the controls are back and say it themselves; the volume and
        // a saved picture said theirs.
        if away && self.calm && !matches!(keys.key.as_str(), "up" | "down" | "s" | "z") {
            self.notice(&keys.key, window, cx);
        }
    }

    /// The keys on the empty window's films: the arrows move among them,
    /// Enter plays the one they are on (the newest at first), Delete takes
    /// it off.
    fn on_recent_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.pick.unwrap_or(0);
        let path = self.recent.get(at).map(|recent| recent.played.path.clone());
        match (key, path) {
            ("enter", Some(path)) => self.replay(path, false, window, cx),
            ("delete", Some(path)) if self.pick.is_some() => self.forget(&path, window, cx),
            _ => {
                let (cols, _) = layout::cards(look::page_room(window));
                let moved = layout::step(self.pick, key, cols, self.recent.len());
                if moved != self.pick {
                    self.pick = moved;
                    if let Some(at) = moved {
                        // The page's head comes before them.
                        self.recent_scroll.scroll_to_item(at + 1);
                    }
                    window.focus(&self.focus, cx);
                    cx.notify();
                }
            }
        }
    }
}

/// The picture a film is left on and where it is kept, when it is not the
/// one kept last: the frame on screen, or music's cover.
fn keep_left_on(film: &mut Film) -> Option<(Arc<RenderImage>, PathBuf)> {
    let picture = film.picture.clone().filter(|_| !film.heard_only).or(film.cover.clone())?;
    if film.kept == Some(film.shown) {
        return None;
    }
    film.kept = Some(film.shown);
    Some((picture, resume::picture_file(&film.path)?))
}

/// Of the films played before, those still there, at most
/// [`layout::RECENT`], with their titles and the pictures they were left
/// on. Reads the disk: off the UI thread.
fn still_there(played: Vec<Played>) -> Vec<Recent> {
    let there = played.into_iter().filter(|played| played.path.is_file());
    let recent = there.take(layout::RECENT).map(|mut played| {
        let probed = engine::probe(&played.path);
        played.total = played.total.or(probed.length);
        let item = playlist::Item { title: probed.title, ..Item::new(played.path.clone()) };
        let picture = resume::picture_file(&played.path).and_then(|at| engine::load_left_on(&at));
        Recent { name: item.name().into(), music: engine::music(&played.path), picture, played }
    });
    recent.collect()
}

/// The films and music among files dropped, and in folders dropped, in
/// their order. Reads the disk: off the UI thread.
fn playable_files(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for path in paths {
        if path.is_dir() {
            let names = std::fs::read_dir(&path).into_iter().flatten().flatten();
            let names = names.map(|entry| entry.file_name().to_string_lossy().into_owned());
            found.extend(engine::playable_names(names.collect()).iter().map(|n| path.join(n)));
        } else if engine::playable(&path) {
            found.push(path);
        }
    }
    found
}

impl Drop for ReelView {
    fn drop(&mut self) {
        if let Some(mut film) = self.film.take() {
            let at = if film.ended { film.total.unwrap_or(film.at) } else { film.now() };
            // The window is going: nothing waits on this thread any more,
            // and a thread of its own could be cut off as Reel ends.
            if film.failed.is_none() && self.left.note(&film.path, at, film.total) {
                self.left.save();
            }
            if let Some((picture, to)) = keep_left_on(&mut film).filter(|_| film.failed.is_none()) {
                let _ = engine::save_left_on(&picture, &to);
            }
            if let Some(art) = film.art.take() {
                let _ = std::fs::remove_file(art);
            }
            shut(&mut film);
        }
        app::hold(false);
    }
}
