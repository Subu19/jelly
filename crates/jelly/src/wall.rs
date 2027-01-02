//! The wallpaper: our own, or a picture or a video from the config.
//!
//! A video played through rests on its last picture, and dissolves back to
//! its first as it goes out of sight, so the next play starts from what is
//! there. At rest it costs nothing. It plays when the wallpaper comes into
//! sight (once), or while it is seen (loop), by an `ffmpeg` that runs only
//! while it plays. Each play dissolves out of the picture that was there.
//! Without `ffmpeg` it is our own: a decoder in its own process, so a bad
//! file never takes the session.

use std::{
    collections::HashMap,
    io::Read,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use jelly_core::{
    config::{WallpaperPlays, is_video},
    desktop::OutputId,
    loopwall,
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Frame, ImportMem, Offscreen, Renderer,
            gles::{GlesPixelProgram, GlesRenderer, GlesTexture},
        },
    },
    reexports::calloop::channel::{Event, SyncSender, sync_channel},
    utils::{Physical, Rectangle, Size, Transform},
};
use tracing::{debug, info, warn};

use crate::state::Jelly;

type Res<T> = Result<T, Box<dyn std::error::Error>>;
type Pixels = Size<i32, Physical>;

struct Loaded {
    path: PathBuf,
    size: Pixels,
    pixels: Vec<u8>,
}

/// A video's first picture, at the size it is played at, and its pace.
struct Poster {
    w: i32,
    h: i32,
    pixels: Arc<Vec<u8>>,
    /// Pictures a second, when the file says.
    rate: f64,
}

enum Msg {
    Picture(Loaded),
    Poster(PathBuf, Arc<Poster>),
    /// A picture of the play numbered so; older plays' are let go.
    Frame(u64, Vec<u8>),
    Ended(u64),
    /// A picture on the way back to the first, numbered as plays are.
    Back(u64, Arc<Vec<u8>>),
    /// A looping video's seamless copy is made (`None`: none, or not needed).
    Baked(PathBuf, Option<PathBuf>),
}

/// A bake's ffmpeg, while it runs, and what is wanted of it.
#[derive(Default)]
struct Bake {
    stop: bool,
    held: bool,
    pid: Option<i32>,
}

impl Bake {
    fn signal(&self, signal: i32) {
        if let Some(pid) = self.pid {
            // SAFETY: a signal to the bake's own ffmpeg, which is still waited on.
            unsafe { libc::kill(pid, signal) };
        }
    }

    /// Its ffmpeg has started: it may be unwanted, or to wait, already.
    fn started(&mut self, pid: i32) {
        self.pid = Some(pid);
        if self.stop {
            self.signal(libc::SIGKILL);
        } else if self.held {
            self.signal(libc::SIGSTOP);
        }
    }
}

/// A running bake: killed once this is dropped.
struct Baking(Arc<Mutex<Bake>>);

fn locked(bake: &Mutex<Bake>) -> std::sync::MutexGuard<'_, Bake> {
    bake.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Baking {
    /// Stands still while the wallpaper cannot be seen, and goes on from
    /// there: begun anew each time, it might never be done.
    fn hold(&self, held: bool) {
        let mut bake = locked(&self.0);
        if std::mem::replace(&mut bake.held, held) != held {
            bake.signal(if held { libc::SIGSTOP } else { libc::SIGCONT });
        }
    }
}

impl Drop for Baking {
    fn drop(&mut self) {
        let mut bake = locked(&self.0);
        bake.stop = true;
        // Also ends one that stands still.
        bake.signal(libc::SIGKILL);
    }
}

/// The thread of a play stops its `ffmpeg` once this is dropped.
struct Player(Arc<AtomicBool>);

impl Drop for Player {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Live {
    poster: Option<Arc<Poster>>,
    asked: bool,
    texture: Option<GlesTexture>,
    /// The newest picture, until it is drawn.
    pending: Option<Arc<Vec<u8>>>,
    /// The picture on screen: the next play dissolves out of it.
    shown: Option<Arc<Vec<u8>>>,
    player: Option<Player>,
    /// The way back to the first picture, after it went out of sight.
    back: Option<Player>,
    /// A play asked for before the poster was there.
    wanted: bool,
    plays: u64,
}

#[derive(Default)]
pub struct Wall {
    path: Option<PathBuf>,
    textures: HashMap<(i32, i32), GlesTexture>,
    /// Sizes that are being loaded, or could not be.
    asked: Vec<Pixels>,
    sender: Option<SyncSender<Msg>>,
    loaded: Vec<Loaded>,
    /// Goes up with every new picture, so the screen is drawn again.
    pub version: usize,
    plays: Option<WallpaperPlays>,
    live: Live,
    /// Whether it can be seen anywhere, and the monitors it lies bare on.
    seen: bool,
    bare: Vec<OutputId>,
    /// The monitors it can be seen on: a video's pictures are drawn there.
    shows: Vec<OutputId>,
    /// The loop's seamless copy being made, and the one that is made.
    baking: Option<Baking>,
    baked: Option<PathBuf>,
    /// Videos whose copy failed or was not needed: not tried again.
    no_bake: Vec<PathBuf>,
}

impl Wall {
    pub fn set_path(&mut self, path: Option<PathBuf>, plays: WallpaperPlays) {
        let changed = self.path != path;
        if changed {
            let version = self.version + 1;
            let (seen, bare) = (self.seen, std::mem::take(&mut self.bare));
            let shows = std::mem::take(&mut self.shows);
            let no_bake = std::mem::take(&mut self.no_bake);
            // Plays are never numbered the same, so an old one's last
            // pictures are never taken for the new one's.
            let live = Live { plays: self.live.plays, ..Live::default() };
            let sender = self.sender.take();
            *self =
                Wall { path, sender, version, seen, bare, shows, live, no_bake, ..Wall::default() };
            // A new one shows itself, as it does when the session starts.
            self.play();
        }
        if self.plays.replace(plays) != Some(plays) {
            if self.live.player.take().is_some() {
                self.live.pending = self.live.poster.as_ref().map(|p| p.pixels.clone());
            }
            self.see(self.seen, plays == WallpaperPlays::Loop, false);
        }
        if self.plays == Some(WallpaperPlays::Loop) {
            self.bake();
        } else {
            self.baking = None;
            if changed {
                // Another wallpaper, so the old copies go.
                std::thread::spawn(|| sweep(None));
            }
        }
    }

    /// Makes the seamless copy of a looping video, once, in the background,
    /// begun only while the wallpaper is seen.
    fn bake(&mut self) {
        if !self.seen || self.baking.is_some() || self.baked.is_some() {
            return;
        }
        let (Some(path), Some(poster), Some(sender)) =
            (self.video().cloned(), self.live.poster.clone(), self.sender.clone())
        else {
            return;
        };
        if self.no_bake.contains(&path) {
            return;
        }
        let shared = Arc::new(Mutex::new(Bake::default()));
        let (job, size) = (shared.clone(), (poster.w, poster.h));
        let rate = poster.rate;
        // cost: one thread and one niced ffmpeg, once per wallpaper and size;
        // it ends with the copy made, or killed when the wallpaper changes or
        // stops looping, and stands still while it cannot be seen. Nothing is
        // made when the copy is already there.
        std::thread::spawn(move || {
            let made = bake(&path, size, rate, &job);
            if locked(&job).stop {
                return;
            }
            let copy = made.unwrap_or_else(|error| {
                warn!("no seamless loop for {}: {error}", path.display());
                None
            });
            let _ = sender.send(Msg::Baked(path, copy));
        });
        self.baking = Some(Baking(shared));
    }

    fn video(&self) -> Option<&PathBuf> {
        self.path.as_ref().filter(|path| is_video(path))
    }

    /// Whether it can be seen, and whether it just came into sight. Once:
    /// it plays through when it comes into sight. Loop: while it is seen.
    /// Either way it stops when it cannot be seen.
    /// Out of sight it goes back to its first picture: at once where
    /// nothing is drawn (`dark`), or else dissolving, as it still slides away
    /// and shows between tiles and through glass.
    fn see(&mut self, seen: bool, again: bool, dark: bool) {
        let left = std::mem::replace(&mut self.seen, seen) && !seen;
        if let Some(baking) = &self.baking {
            baking.hold(!seen);
        } else if self.plays == Some(WallpaperPlays::Loop) {
            self.bake();
        }
        if !seen {
            self.live.player = None;
            self.live.wanted = false;
            if left && dark {
                self.live.back = None;
                self.live.pending = self.live.poster.as_ref().map(|p| p.pixels.clone());
            } else if left {
                self.rewind();
            }
        } else if again || self.plays == Some(WallpaperPlays::Loop) {
            self.play();
        }
    }

    /// The newest picture: on screen, or about to be.
    fn newest(&self) -> Option<Arc<Vec<u8>>> {
        self.live.pending.clone().or_else(|| self.live.shown.clone())
    }

    /// Dissolves back to the video's first picture.
    fn rewind(&mut self) {
        let (Some(from), Some(poster), Some(sender)) =
            (self.newest(), self.live.poster.clone(), self.sender.clone())
        else {
            return;
        };
        if Arc::ptr_eq(&from, &poster.pixels) {
            return;
        }
        self.live.plays += 1;
        let stop = Arc::new(AtomicBool::new(false));
        let (play, stopped) = (self.live.plays, stop.clone());
        std::thread::spawn(move || {
            const RATE: f64 = 60.0;
            for over in (0..).map_while(|n| loopwall::begins(n, RATE)) {
                let mut picture = poster.pixels.to_vec();
                loopwall::dissolve(&from, &mut picture, over);
                if stopped.load(Ordering::Relaxed)
                    || sender.send(Msg::Back(play, Arc::new(picture))).is_err()
                {
                    return;
                }
                // cost: 60 wakes a second for the 0.6 s it takes, once each
                // time the wallpaper goes out of sight after a play; sooner
                // when it is seen again.
                std::thread::sleep(Duration::from_secs_f64(1.0 / RATE));
            }
            let _ = sender.send(Msg::Back(play, poster.pixels.clone()));
        });
        self.live.back = Some(Player(stop));
    }

    /// Plays the video from the start, unless it is playing.
    fn play(&mut self) {
        let Some(path) = self.video().cloned() else { return };
        if self.live.player.is_some() || !self.seen {
            debug!(playing = self.live.player.is_some(), self.seen, "the wallpaper stays");
            return;
        }
        let (Some(poster), Some(sender)) = (self.live.poster.clone(), self.sender.clone()) else {
            self.live.wanted = true;
            return;
        };
        self.live.wanted = false;
        self.live.back = None;
        self.live.plays += 1;
        info!("playing the wallpaper");
        let looped = self.plays == Some(WallpaperPlays::Loop);
        let stop = Arc::new(AtomicBool::new(false));
        let (play, stopped) = (self.live.plays, stop.clone());
        // None to dissolve out of when it is at its first already.
        let from = self.newest().filter(|from| !Arc::ptr_eq(from, &poster.pixels));
        // The seamless copy, once it is made; the original until then.
        let path = self.baked.clone().filter(|_| looped).unwrap_or(path);
        std::thread::spawn(move || {
            let ended = run(&path, &poster, from, looped, &stopped, |pixels| {
                sender.send(Msg::Frame(play, pixels)).is_ok()
            });
            if let Err(error) = ended {
                warn!("cannot play {}: {error}", path.display());
            }
            debug!("the wallpaper's play ends");
            let _ = sender.send(Msg::Ended(play));
        });
        self.live.player = Some(Player(stop));
    }

    fn take(&mut self, msg: Msg) {
        match msg {
            Msg::Picture(loaded) => self.loaded.push(loaded),
            Msg::Poster(path, poster) if Some(&path) == self.path.as_ref() => {
                self.live.pending = Some(poster.pixels.clone());
                self.live.poster = Some(poster);
                if std::mem::take(&mut self.live.wanted) {
                    self.play();
                }
                if self.plays == Some(WallpaperPlays::Loop) {
                    self.bake();
                }
            }
            Msg::Baked(path, copy) if Some(&path) == self.path.as_ref() => {
                self.baking = None;
                match copy {
                    // Played from the next play on.
                    Some(copy) => self.baked = Some(copy),
                    None => self.no_bake.push(path),
                }
            }
            Msg::Frame(play, pixels) if play == self.live.plays && self.live.player.is_some() => {
                self.live.pending = Some(Arc::new(pixels));
            }
            Msg::Back(play, pixels) if play == self.live.plays && self.live.back.is_some() => {
                self.live.pending = Some(pixels);
            }
            Msg::Ended(play) if play == self.live.plays => {
                debug!("the wallpaper has played");
                self.live.player = None;
            }
            _ => {}
        }
    }

    /// The video's picture as it is now, and its first picture asked for.
    fn live(&mut self, renderer: &mut GlesRenderer) -> Res<Option<GlesTexture>> {
        let Some(path) = self.video().cloned() else { return Ok(None) };
        if let (false, Some(sender)) = (self.live.asked, &self.sender) {
            self.live.asked = true;
            let sender = sender.clone();
            std::thread::spawn(move || match poster(&path) {
                Ok(poster) => drop(sender.send(Msg::Poster(path, Arc::new(poster)))),
                Err(error) => warn!("cannot show {}: {error}", path.display()),
            });
        }
        let Some(poster) = self.live.poster.clone() else { return Ok(None) };
        if let Some(pixels) = self.live.pending.take() {
            let size = (poster.w, poster.h).into();
            if pixels.len() == (poster.w * poster.h * 4) as usize {
                let texture = match self.live.texture.take() {
                    Some(texture) => {
                        renderer.update_memory(&texture, &pixels, Rectangle::from_size(size))?;
                        texture
                    }
                    None => renderer.import_memory(&pixels, Fourcc::Abgr8888, size, false)?,
                };
                self.live.texture = Some(texture);
                self.live.shown = Some(pixels);
                self.version += 1;
            }
        }
        Ok(self.live.texture.clone())
    }

    /// The wallpaper at this size. Pictures take a moment to load; ours is
    /// there until then.
    pub fn get(
        &mut self,
        renderer: &mut GlesRenderer,
        program: &GlesPixelProgram,
        size: Pixels,
    ) -> Res<GlesTexture> {
        if let Some(texture) = self.live(renderer)? {
            return Ok(texture);
        }
        for loaded in std::mem::take(&mut self.loaded) {
            if Some(&loaded.path) == self.path.as_ref() {
                let Loaded { size, pixels, .. } = loaded;
                let buffer = (size.w, size.h).into();
                let texture = renderer.import_memory(&pixels, Fourcc::Abgr8888, buffer, false)?;
                self.textures.insert((size.w, size.h), texture);
                self.version += 1;
            }
        }
        if let (Some(path), Some(sender)) = (&self.path, &self.sender)
            && !self.asked.contains(&size)
            && !is_video(path)
        {
            self.asked.push(size);
            let (path, sender) = (path.clone(), sender.clone());
            std::thread::spawn(move || match load(&path, size) {
                Ok(pixels) => drop(sender.send(Msg::Picture(Loaded { path, size, pixels }))),
                Err(error) => warn!("cannot show {}: {error}", path.display()),
            });
        }
        if let Some(texture) = self.textures.get(&(size.w, size.h)) {
            return Ok(texture.clone());
        }
        let texture = paint(renderer, program, size)?;
        self.textures.insert((size.w, size.h), texture.clone());
        Ok(texture)
    }

    /// Drops the textures of sizes no monitor has any more.
    pub fn keep_only(&mut self, sizes: &[Pixels]) {
        self.textures.retain(|(w, h), _| sizes.contains(&(*w, *h).into()));
        self.asked.retain(|size| sizes.contains(size));
    }
}

fn walls_dir() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    Some(cache.join("jelly/walls"))
}

/// Removes every copy and half-made copy but `keep`'s. The shell's posters
/// in the same folder are not ours.
fn sweep(keep: Option<&Path>) {
    let Some(entries) = walls_dir().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = matches!(path.extension().and_then(|e| e.to_str()), Some("mp4" | "part"));
        if ours && Some(path.as_path()) != keep {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Bakes the seamless copy of `path` at `size` (see `loopwall`) into the
/// cache, and says where it is. `None` when the clip is too short.
fn bake(path: &Path, size: (i32, i32), rate: f64, job: &Mutex<Bake>) -> Res<Option<PathBuf>> {
    let dir = walls_dir().ok_or("no cache folder")?;
    std::fs::create_dir_all(&dir)?;
    let mtime = std::fs::metadata(path)?
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let key = loopwall::cache_key(path, mtime, size.0, size.1);
    let (copy, part) = (dir.join(format!("{key}.mp4")), dir.join(format!("{key}.part")));
    sweep(Some(&copy));
    if copy.is_file() {
        return Ok(Some(copy));
    }
    let probed = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    let secs: f64 = String::from_utf8_lossy(&probed.stdout).trim().parse()?;
    let Some(args) = loopwall::bake_args(path, &part, secs, rate, size.0, size.1) else {
        return Ok(None);
    };
    let mut command = Command::new("nice");
    command.args(["-n", "19"]);
    if on_path("ionice") {
        command.args(["ionice", "-c", "3"]);
    }
    // SAFETY: only a system call, between fork and exec. One that stands
    // still would outlive a session that crashed, so it goes with its thread.
    unsafe {
        command.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
    let mut child = command
        .arg("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    locked(job).started(child.id() as i32);
    let status = child.wait();
    let stopped = {
        let mut job = locked(job);
        job.pid = None;
        job.stop
    };
    if stopped || !status.is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_file(&part);
        return Err("it was stopped or ffmpeg failed".into());
    }
    std::fs::rename(&part, &copy)?;
    info!("the wallpaper's seamless loop is made");
    Ok(Some(copy))
}

/// Fills `size` with the middle of the picture.
fn load(path: &PathBuf, size: Pixels) -> Res<Vec<u8>> {
    let picture = image::ImageReader::open(path)?.with_guessed_format()?.decode()?;
    let (w, h) = (size.w as u32, size.h as u32);
    Ok(picture.resize_to_fill(w, h, image::imageops::FilterType::Triangle).into_rgba8().into_raw())
}

fn paint(
    renderer: &mut GlesRenderer,
    program: &GlesPixelProgram,
    size: Pixels,
) -> Res<GlesTexture> {
    let buffer = (size.w, size.h).into();
    let mut texture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer)?;
    {
        let mut target = renderer.bind(&mut texture)?;
        let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
        let src = Rectangle::from_size(buffer.to_f64());
        let whole = Rectangle::from_size(size);
        frame.render_pixel_shader_to(program, src, whole, buffer, None, 1.0, &[])?;
        let _ = frame.finish()?;
    }
    Ok(texture)
}

/// The first picture of a video, no wider than 1920: played at that size.
fn poster(path: &PathBuf) -> Res<Poster> {
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", "scale='min(1920,iw)':-2", "-f", "image2pipe"])
        .args(["-c:v", "png", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    let picture = image::load_from_memory(&out.stdout)?.into_rgba8();
    let (w, h) = (picture.width() as i32, picture.height() as i32);
    let probed = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-of", "default=nw=1"])
        .args(["-show_entries", "stream=avg_frame_rate"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    let rate = timing(&probed);
    Ok(Poster { w, h, pixels: Arc::new(picture.into_raw()), rate })
}

/// Pictures a second (30 when unsaid) and how many, from what ffprobe says.
fn timing(probed: &str) -> f64 {
    let value = |key: &str| probed.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    value("avg_frame_rate")
        .and_then(|r| r.split_once('/'))
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
        .filter(|r| r.is_finite() && (1.0..=240.0).contains(r))
        .unwrap_or(30.0)
}

/// Plays the video at its own pace, handing each picture to `show`, until
/// it ends, `show` says no more, or `stop`. It begins as a dissolve out of
/// `from`, the picture that was there. Played once, it rests on its
/// last picture: it ends at full speed, with no slowing a person sees step.
fn run(
    path: &PathBuf,
    poster: &Poster,
    mut from: Option<Arc<Vec<u8>>>,
    looped: bool,
    stop: &AtomicBool,
    mut show: impl FnMut(Vec<u8>) -> bool,
) -> Res<()> {
    let mut command = Command::new("ffmpeg");
    // Decoded on the processor: GPU decoding (`-hwaccel auto`) hangs on
    // some drivers, beyond even being stopped. Paced here, not by `-re`,
    // which waits out the gap a loop's timestamps jump over; passthrough,
    // so ffmpeg fills that gap with no copies of a picture either.
    command.args(["-nostdin", "-loglevel", "error"]);
    if looped {
        command.args(["-stream_loop", "-1"]);
    }
    let scale = format!("scale={}:{}", poster.w, poster.h);
    let mut child = command
        .arg("-i")
        .arg(path)
        .args(["-an", "-vf", &scale, "-fps_mode", "passthrough"])
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = child.stdout.take().ok_or("no picture from ffmpeg")?;
    let mut last = vec![0; poster.pixels.len()];
    let frame = Duration::from_secs_f64(1.0 / poster.rate);
    let mut due = Instant::now();
    let mut shown = 0;
    let finished = loop {
        // Reading waits for ffmpeg, which decodes only a picture ahead.
        if out.read_exact(&mut last).is_err() {
            break shown > 0;
        }
        let mut picture = last.clone();
        if let Some(there) = &from {
            match loopwall::begins(shown, poster.rate) {
                Some(over) => loopwall::dissolve(there, &mut picture, over),
                None => from = None,
            }
        }
        // cost: one wake per picture of the video while it plays, as the
        // reading above; it stops with the play.
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if stop.load(Ordering::Relaxed) || !show(picture) {
            break false;
        }
        shown = shown.saturating_add(1);
        // Late pictures are not hurried after: it goes on from now.
        due = due.max(Instant::now()) + frame;
    };
    debug!(finished, "the wallpaper's ffmpeg is done");
    let _ = child.kill();
    let _ = child.wait();
    debug!("the wallpaper's ffmpeg has ended");
    Ok(())
}

pub fn start(jelly: &mut Jelly) -> Res<()> {
    // Few at once: a play waits for its pictures to be drawn.
    let (sender, msgs) = sync_channel(2);
    jelly.wall.sender = Some(sender);
    let added = jelly.handle.insert_source(msgs, |event, _, jelly| {
        if let Event::Msg(msg) = event {
            let frame = matches!(msg, Msg::Frame(..));
            jelly.wall.take(msg);
            // Not where a fullscreen window covers it, and a video's
            // pictures not behind tiles either: it stands still there.
            let shows: Vec<_> = (jelly.screens.iter().map(|s| s.id))
                .filter(|id| !jelly.hides_panels(*id))
                .filter(|id| !frame || jelly.wall.shows.contains(id))
                .collect();
            jelly.queue_redraw_where(|id| shows.contains(&id));
        }
    });
    added.map_err(|error| error.error)?;
    Ok(())
}

impl Jelly {
    /// Looks whether the wallpaper can be seen, and where it lies bare: a
    /// video plays as it comes into sight. Called whenever that may change.
    pub fn watch_wall(&mut self) {
        // Behind windows it would play for nobody: only where it lies bare.
        let shows = |screen: &crate::state::Screen| {
            let on: Vec<_> = self.placements.iter().filter(|p| p.output == screen.id).collect();
            jelly_core::desktop::shows_wall(crate::state::rect(screen.area()), &on)
        };
        let shows: Vec<_> = self.screens.iter().filter(|s| shows(s)).map(|s| s.id).collect();
        let dark = self.dark || self.away();
        let seen = !dark && self.lock.is_none() && !shows.is_empty();
        let bare: Vec<_> = self
            .screens
            .iter()
            .map(|screen| screen.id)
            .filter(|id| !self.placements.iter().any(|p| p.output == *id))
            .collect();
        debug!(seen, ?bare, "the wallpaper");
        let wall = &mut self.wall;
        let again = (seen && !wall.seen) || bare.iter().any(|id| !wall.bare.contains(id));
        wall.bare = bare;
        wall.shows = shows;
        wall.see(seen, again, dark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bake_stands_still_unseen_and_ends_when_dropped() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let state = |wanted: &[char]| {
            let stat = format!("/proc/{}/stat", child.id());
            (0..200).any(|_| {
                std::thread::sleep(Duration::from_millis(10)); // cost: a test
                let stat = std::fs::read_to_string(&stat).unwrap();
                let is = stat.rsplit(") ").next().and_then(|s| s.chars().next());
                is.is_some_and(|is| wanted.contains(&is))
            })
        };
        let baking = Baking(Arc::default());
        // Held before its ffmpeg is there: it stands still from the start.
        baking.hold(true);
        locked(&baking.0).started(child.id() as i32);
        assert!(state(&['T']), "held");
        baking.hold(false);
        assert!(state(&['S']), "goes on");
        baking.hold(true);
        assert!(state(&['T']), "held again");
        drop(baking);
        assert!(!child.wait().unwrap().success(), "ended, though it stood still");
    }

    #[test]
    fn a_play_knows_its_pace_and_slows_into_its_end() {
        assert_eq!(timing("avg_frame_rate=30000/1001\n"), 30000.0 / 1001.0);
        assert_eq!(timing("avg_frame_rate=25/1\n"), 25.0);
        assert_eq!(timing("avg_frame_rate=0/0\n"), 30.0);
        assert_eq!(timing(""), 30.0);
    }
}
