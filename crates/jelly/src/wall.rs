//! The wallpaper: our own, or a picture or a video from the config.
//!
//! A video rests on its first picture, which costs nothing. It plays when
//! the wallpaper comes into sight (once), or while it is seen (loop), by an
//! `ffmpeg` that runs only while it plays. Without `ffmpeg` it is our own.

use std::{
    collections::HashMap,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use jelly_core::{
    config::{WallpaperPlays, is_video},
    desktop::{OutputId, Role},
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

/// A video's first picture, at the size it is played at.
struct Poster {
    w: i32,
    h: i32,
    pixels: Vec<u8>,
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
    Ok(Poster { w, h, pixels: picture.into_raw() })
}

/// Plays the video at its own pace, handing each picture to `show`, until
/// it ends, `show` says no more, or `stop`. Played once, it then eases back
/// to its first picture, so it rests as it began.
fn run(
    path: &PathBuf,
    poster: &Poster,
    looped: bool,
    stop: &AtomicBool,
    mut show: impl FnMut(Vec<u8>) -> bool,
) -> Res<()> {
    let mut command = Command::new("ffmpeg");
    // Decoded on the processor: GPU decoding (`-hwaccel auto`) hangs on
    // some drivers, beyond even being stopped.
    command.args(["-nostdin", "-loglevel", "error", "-re"]);
    if looped {
        command.args(["-stream_loop", "-1"]);
    }
    let scale = format!("scale={}:{}", poster.w, poster.h);
    let mut child = command
        .arg("-i")
        .arg(path)
        .args(["-an", "-vf", &scale, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = child.stdout.take().ok_or("no picture from ffmpeg")?;
    let mut last = vec![0; poster.pixels.len()];
    let mut played = false;
    let finished = loop {
        // Reading waits for ffmpeg, which goes at the video's own pace.
        if out.read_exact(&mut last).is_err() {
            break played;
        }
        played = true;
        if stop.load(Ordering::Relaxed) || !show(last.clone()) {
            break false;
        }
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
        let full = |id: OutputId| {
            self.placements.iter().any(|p| p.output == id && p.role == Role::Fullscreen)
        };
        let seen = !self.dark
            && !self.away()
            && self.lock.is_none()
            && self.screens.iter().any(|s| !full(s.id));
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
