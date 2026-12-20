//! The wallpaper: our own, or a picture or a video from the config.
//!
//! A video rests on its first picture, which costs nothing. It plays when
//! the wallpaper comes into sight (once), or while it is seen (loop), by an
//! `ffmpeg` that runs only while it plays. Without `ffmpeg` it is our own:
//! a decoder in its own process, so a bad file never takes the session.

use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use jelly_core::{
    config::{WallpaperPlays, is_video},
    desktop::OutputId,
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
    pixels: Vec<u8>,
    /// Pictures a second, and how many it has, when the file says.
    rate: f64,
    frames: Option<f64>,
}

enum Msg {
    Picture(Loaded),
    Poster(PathBuf, Arc<Poster>),
    /// A picture of the play numbered so; older plays' are let go.
    Frame(u64, Vec<u8>),
    Ended(u64),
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
    pending: Option<Vec<u8>>,
    player: Option<Player>,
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
}

impl Wall {
    pub fn set_path(&mut self, path: Option<PathBuf>, plays: WallpaperPlays) {
        if self.path != path {
            let version = self.version + 1;
            let (seen, bare) = (self.seen, std::mem::take(&mut self.bare));
            // Plays are never numbered the same, so an old one's last
            // pictures are never taken for the new one's.
            let live = Live { plays: self.live.plays, ..Live::default() };
            let sender = self.sender.take();
            *self = Wall { path, sender, version, seen, bare, live, ..Wall::default() };
            // A new one shows itself, as it does when the session starts.
            self.play();
        }
        if self.plays.replace(plays) != Some(plays) {
            if self.live.player.take().is_some() {
                self.live.pending = self.live.poster.as_ref().map(|p| p.pixels.clone());
            }
            self.see(self.seen, plays == WallpaperPlays::Loop);
        }
    }

    fn video(&self) -> Option<&PathBuf> {
        self.path.as_ref().filter(|path| is_video(path))
    }

    /// Whether it can be seen, and whether it just came into sight. Once:
    /// it plays through when it comes into sight. Loop: while it is seen.
    /// Either way it stops when it cannot be seen.
    fn see(&mut self, seen: bool, again: bool) {
        self.seen = seen;
        if !seen {
            if self.live.player.take().is_some() {
                // Unseen, so no one sees it jump back to its first picture.
                self.live.pending = self.live.poster.as_ref().map(|p| p.pixels.clone());
            }
            self.live.wanted = false;
        } else if again || self.plays == Some(WallpaperPlays::Loop) {
            self.play();
        }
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
        self.live.plays += 1;
        info!("playing the wallpaper");
        let looped = self.plays == Some(WallpaperPlays::Loop);
        let stop = Arc::new(AtomicBool::new(false));
        let (play, stopped) = (self.live.plays, stop.clone());
        std::thread::spawn(move || {
            let ended = run(&path, &poster, looped, &stopped, |pixels| {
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
            }
            Msg::Frame(play, pixels) if play == self.live.plays && self.live.player.is_some() => {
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
        .args(["-show_entries", "stream=avg_frame_rate,nb_frames:format=duration"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    let (rate, frames) = timing(&probed);
    Ok(Poster { w, h, pixels: picture.into_raw(), rate, frames })
}

/// Pictures a second (30 when unsaid) and how many, from what ffprobe says.
fn timing(probed: &str) -> (f64, Option<f64>) {
    let value = |key: &str| probed.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    let rate = value("avg_frame_rate")
        .and_then(|r| r.split_once('/'))
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?))
        .filter(|r| r.is_finite() && (1.0..=240.0).contains(r))
        .unwrap_or(30.0);
    let frames = value("nb_frames")
        .and_then(|n| n.parse().ok())
        .or_else(|| value("duration")?.parse::<f64>().ok().map(|d| d * rate))
        .filter(|n: &f64| n.is_finite() && *n >= 1.0);
    (rate, frames)
}

/// How fast a play goes at its `shown`th picture of `frames`: full speed
/// until its last 1.5 s, then slowing to a quarter, so it comes to rest.
fn pace(shown: f64, frames: f64, rate: f64) -> f64 {
    let slow = (1.5 * rate).min(frames / 2.0);
    let left = (frames - shown).max(0.0);
    if left >= slow { 1.0 } else { 0.25 + 0.75 * left / slow }
}

/// Plays the video at its own pace, handing each picture to `show`, until
/// it ends, `show` says no more, or `stop`. Played once, it slows into its
/// end, then eases back to its first picture, so it rests as it began.
fn run(
    path: &PathBuf,
    poster: &Poster,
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
    let mut shown = 0.0;
    let finished = loop {
        // Reading waits for ffmpeg, which decodes only a picture ahead.
        if out.read_exact(&mut last).is_err() {
            break shown > 0.0;
        }
        // cost: one wake per picture of the video while it plays, as the
        // reading above; it stops with the play.
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if stop.load(Ordering::Relaxed) || !show(last.clone()) {
            break false;
        }
        shown += 1.0;
        let speed = match poster.frames {
            Some(frames) if !looped => pace(shown, frames, poster.rate),
            _ => 1.0,
        };
        // Late pictures are not hurried after: it goes on from now.
        due = due.max(Instant::now()) + frame.div_f64(speed);
    };
    debug!(finished, "the wallpaper's ffmpeg is done");
    let _ = child.kill();
    let _ = child.wait();
    debug!("the wallpaper's ffmpeg has ended");
    if finished && !looped {
        // cost: twelve pictures over 0.4 s once a play has ended, then the thread ends.
        for step in 1..=12 {
            let t = step as f32 / 12.0;
            let t = t * t * (3.0 - 2.0 * t);
            let mixed = last.iter().zip(&poster.pixels);
            let mixed = mixed.map(|(a, b)| (f32::from(*a) * (1.0 - t) + f32::from(*b) * t) as u8);
            if stop.load(Ordering::Relaxed) || !show(mixed.collect()) {
                break;
            }
            // cost: as above, one wake per picture of the ease back.
            std::thread::sleep(Duration::from_millis(33));
        }
    }
    Ok(())
}

pub fn start(jelly: &mut Jelly) -> Res<()> {
    // Few at once: a play waits for its pictures to be drawn.
    let (sender, msgs) = sync_channel(2);
    jelly.wall.sender = Some(sender);
    let added = jelly.handle.insert_source(msgs, |event, _, jelly| {
        if let Event::Msg(msg) = event {
            jelly.wall.take(msg);
            // Not where a fullscreen window covers it.
            let covered: Vec<_> =
                jelly.screens.iter().map(|s| s.id).filter(|id| jelly.hides_panels(*id)).collect();
            jelly.queue_redraw_where(|id| !covered.contains(&id));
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
        let seen =
            !self.dark && !self.away() && self.lock.is_none() && self.screens.iter().any(shows);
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
        wall.see(seen, again);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_play_knows_its_pace_and_slows_into_its_end() {
        let mp4 = "avg_frame_rate=30000/1001\nnb_frames=300\nduration=10.01\n";
        assert_eq!(timing(mp4), (30000.0 / 1001.0, Some(300.0)));
        let webm = "avg_frame_rate=25/1\nnb_frames=N/A\nduration=4.000000\n";
        assert_eq!(timing(webm), (25.0, Some(100.0)));
        assert_eq!(timing("avg_frame_rate=0/0\n"), (30.0, None));
        assert_eq!(timing(""), (30.0, None));
        // Full speed, then slower every picture, never stopping.
        let speeds: Vec<_> = (0..=300).map(|at| pace(at as f64, 300.0, 30.0)).collect();
        assert_eq!(speeds[..255], [1.0; 255]);
        assert!(speeds.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(speeds[300], 0.25);
        // A short one slows over its second half.
        assert!(pace(14.0, 30.0, 30.0) == 1.0 && pace(16.0, 30.0, 30.0) < 1.0);
    }
}
