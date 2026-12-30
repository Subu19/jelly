//! Thumbnails for pictures, films and music with a cover, made the
//! freedesktop way so every file manager shares them:
//! `~/.cache/thumbnails/{normal,large}/md5(uri).png`, holding the file's URI
//! and its change time, so a file edited since gets a new one. Made and
//! checked only off the UI thread, for what is on screen.
//!
//! A film's picture comes from alhazen's demuxer and video decoder alone:
//! no `Player`, so no sound stream is ever opened.

use std::{
    collections::HashSet,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, UNIX_EPOCH},
};

use alhazen_core::{
    backend::Registry,
    decode::DecodedFrame,
    demux::{self, StreamKind},
    output::OutputPrefs,
};
use image::RgbaImage;
use md5::{Digest, Md5};

use super::kind;

/// What a thumbnail is made from, other than a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    /// A frame of the film.
    Video,
    /// The cover inside the file; none, no thumbnail.
    Music,
}

/// Which files are films or music, by their name's type.
pub fn media(name: &str) -> Option<Media> {
    let mime = kind::guess_name(std::ffi::OsStr::new(name));
    if kind::is_video(&mime) {
        Some(Media::Video)
    } else if kind::is_audio(&mime) {
        Some(Media::Music)
    } else {
        None
    }
}

/// How long one film may take to give its picture.
const LIMIT: Duration = Duration::from_secs(5);

/// Where to look for a film's picture: a tenth in (at least a second, at
/// most halfway), then further in when that one is black.
pub fn positions(length: Option<Duration>) -> [Duration; 3] {
    let second = Duration::from_secs(1);
    match length {
        Some(length) if !length.is_zero() => {
            [(length / 10).max(second).min(length / 2), length * 3 / 10, length / 2]
        }
        _ => [second, second * 5, second * 15],
    }
}

/// Whether a picture (RGBA) is next to all black: a fade-in, a title card's
/// dark. Under 2 in 100 pixels brighter than a deep grey.
pub fn black(rgba: &[u8]) -> bool {
    let pixels = rgba.len() / 4;
    let bright = rgba.chunks_exact(4).filter(|p| p[0].max(p[1]).max(p[2]) > 40).count();
    bright * 50 < pixels.max(1)
}

/// Files that gave no thumbnail this session, with the change time they had
/// then: not tried again until they change, so a scroll does not retry them.
static FAILED: Mutex<Option<HashSet<(PathBuf, u64)>>> = Mutex::new(None);

fn failed(path: &Path, mtime: u64) -> bool {
    let failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.as_ref().is_some_and(|set| set.contains(&(path.to_path_buf(), mtime)))
}

fn remember_failed(path: &Path, mtime: u64) {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    failed.get_or_insert_default().insert((path.to_path_buf(), mtime));
}

/// The sides the spec names: normal is 128, large 256.
pub fn side(large: bool) -> u32 {
    if large { 256 } else { 128 }
}

/// Pictures bigger than this are not worth decoding just for a thumbnail.
const MOST: u64 = 80_000_000;

/// The file's URI as the spec wants it, escaped like GLib does.
pub fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(&byte);
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Where the thumbnail of a URI is kept.
pub fn cache_path(cache: &Path, uri: &str, large: bool) -> PathBuf {
    let hash: String = Md5::digest(uri.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let size = if large { "large" } else { "normal" };
    cache.join("thumbnails").join(size).join(format!("{hash}.png"))
}

/// Seconds since 1970, as `Thumb::MTime` has it.
pub fn mtime(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// Whether a kept thumbnail still shows this file as it is now.
pub fn fresh(thumb: &Path, uri: &str, mtime: u64) -> bool {
    let Ok(file) = std::fs::File::open(thumb) else { return false };
    let Ok(reader) = png::Decoder::new(BufReader::new(file)).read_info() else { return false };
    let text = &reader.info().uncompressed_latin1_text;
    let get = |key: &str| text.iter().find(|t| t.keyword == key).map(|t| t.text.as_str());
    get("Thumb::URI") == Some(uri) && get("Thumb::MTime") == Some(&mtime.to_string())
}

/// Makes the thumbnail of `source` at `thumb`, through a file beside it.
pub fn make(source: &Path, thumb: &Path, uri: &str, mtime: u64, large: bool) -> Result<(), String> {
    let meta = std::fs::metadata(source).map_err(|e| e.to_string())?;
    // A named pipe would hold the thread until written to.
    if !meta.is_file() {
        return Err("not a file".into());
    }
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    let picture = match media(&name) {
        Some(Media::Video) => film_picture(source, Instant::now() + LIMIT, side(large))?,
        Some(Media::Music) => cover(source)?,
        None if meta.len() > MOST => return Err("too big to thumbnail".into()),
        None => image::ImageReader::open(source)
            .and_then(|r| r.with_guessed_format())
            .map_err(|e| e.to_string())?
            .decode()
            .map_err(|e| e.to_string())?,
    };
    let side = side(large);
    let small = picture.thumbnail(side, side).into_rgba8();
    let dir = thumb.parent().ok_or("no folder")?;
    create_private(dir).map_err(|e| e.to_string())?;
    let new = thumb.with_extension(format!("{}.new", std::process::id()));
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        let mut encoder =
            png::Encoder::new(std::io::BufWriter::new(file), small.width(), small.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.add_text_chunk("Thumb::URI".into(), uri.into())?;
        encoder.add_text_chunk("Thumb::MTime".into(), mtime.to_string())?;
        encoder.add_text_chunk("Software".into(), "Jelly".into())?;
        let mut writer = encoder.write_header()?;
        writer.write_image_data(small.as_raw())?;
        writer.finish()?;
        std::fs::rename(&new, thumb)?;
        Ok(())
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        e.to_string()
    })
}

/// The spec keeps thumbnails private to their owner.
fn create_private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// The thumbnail to show for a picture, film or song: kept, or made now.
/// Slow: only ever called off the UI thread.
pub fn get(cache: &Path, source: &Path, large: bool) -> Option<PathBuf> {
    let uri = uri(source);
    let thumb = cache_path(cache, &uri, large);
    let mtime = mtime(source)?;
    if fresh(&thumb, &uri, mtime) {
        return Some(thumb);
    }
    if failed(source, mtime) {
        return None;
    }
    match make(source, &thumb, &uri, mtime, large) {
        Ok(()) => Some(thumb),
        Err(why) => {
            log::debug!("no thumbnail for {}: {why}", source.display());
            remember_failed(source, mtime);
            None
        }
    }
}

/// `get` for a film or song, given up when its disk does not answer.
pub fn get_soon(cache: PathBuf, source: PathBuf, large: bool) -> Option<PathBuf> {
    // A little past the film's own limit, which remembers that it failed.
    within(LIMIT + Duration::from_secs(2), move || get(&cache, &source, large)).flatten()
}

/// What `work` gives, unless it takes longer than `limit`.
// shortcut: one stuck on a hung network mount keeps its thread until the mount answers, cap them if they pile up.
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send(work()));
    // cost: no repeat: one wait per film or song, over when it is made.
    told.recv_timeout(limit).ok()
}

/// The backends Reel has (hardware first, then native, then the `ffmpeg`
/// command), found once: finding VA-API and NVDEC opens the GPU.
pub(crate) fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::with_defaults)
}

/// A film's picture, from its demuxer and video decoder only: no player,
/// so no sound stream and no threads of its own. Gives up at `until`.
fn film_picture(source: &Path, until: Instant, side: u32) -> Result<image::DynamicImage, String> {
    let err = |e: alhazen_core::Error| e.to_string();
    let file = alhazen_core::Source::File(source.to_path_buf());
    let mut src = file.open().map_err(err)?;
    let format = demux::probe(src.as_mut()).map_err(err)?.ok_or("not a film")?;
    let registry = registry();
    let mut demuxer = registry.open_demuxer(&file, format, src, None).map_err(err)?;
    let stream = demuxer
        .streams()
        .iter()
        .find(|s| s.kind == StreamKind::Video)
        .cloned()
        .ok_or("no picture in it")?;
    let mut decoder =
        registry.open_video_decoder(&stream, 2, OutputPrefs::default(), None).map_err(err)?;
    for at in positions(stream.duration) {
        demuxer.seek(at).map_err(err)?;
        decoder.flush();
        let frame = loop {
            if Instant::now() > until {
                return Err("too slow".into());
            }
            match demuxer.next_packet().map_err(err)? {
                Some(packet) if packet.stream == stream.id => {
                    decoder.send_packet(&packet).map_err(err)?;
                    if let Some(frame) = decoder.receive_frame().map_err(err)? {
                        break frame;
                    }
                }
                Some(_) => {}
                None => {
                    decoder.send_eof();
                    break decoder.receive_frame().map_err(err)?.ok_or("no frame")?;
                }
            }
        };
        let picture = rgba(frame)?;
        if !black(image::imageops::thumbnail(&picture, side, side).as_raw()) {
            return Ok(picture.into());
        }
    }
    Err("only black frames".into())
}

/// A decoded frame as RGBA.
fn rgba(frame: DecodedFrame) -> Result<RgbaImage, String> {
    let (width, height, mut pixels) = match frame {
        DecodedFrame::Yuv(yuv) => {
            let mut bgra = Vec::new();
            alhazen_core::convert::frame_to_bgra(&yuv, &mut bgra).map_err(|e| e.to_string())?;
            (yuv.width, yuv.height, bgra)
        }
        DecodedFrame::Bgra { width, height, bgra, .. } => (width, height, bgra.to_vec()),
        _ => return Err("a frame kind not asked for".into()),
    };
    pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    RgbaImage::from_raw(width, height, pixels).ok_or_else(|| "a frame of the wrong size".into())
}

/// The cover inside a song, read from its tags; none, no thumbnail.
fn cover(source: &Path) -> Result<image::DynamicImage, String> {
    let err = |e: alhazen_core::Error| e.to_string();
    let file = alhazen_core::Source::File(source.to_path_buf());
    let mut src = file.open().map_err(err)?;
    let format = demux::probe(src.as_mut()).map_err(err)?.ok_or("not music")?;
    let demuxer = registry().open_demuxer(&file, format, src, None).map_err(err)?;
    let cover = demuxer.metadata().and_then(|m| m.cover.as_ref()).ok_or("no cover")?;
    image::load_from_memory(&cover.data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn uris_and_cache_paths_follow_the_spec() {
        assert_eq!(uri(Path::new("/home/a/My Pic#1.png")), "file:///home/a/My%20Pic%231.png");
        // The spec's own example.
        let path = cache_path(Path::new("/c"), "file:///home/jens/photos/me.png", false);
        assert_eq!(path, Path::new("/c/thumbnails/normal/c6ee772d9e49320e97ec29a7eb5b1697.png"));
        assert!(cache_path(Path::new("/c"), "x", true).starts_with("/c/thumbnails/large"));
    }

    #[test]
    fn a_thumbnail_is_made_once_and_made_again_when_the_picture_changes() {
        let dir = scratch("thumbs");
        let source = dir.join("pic.png");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([200, 30, 30, 255]))
            .save(&source)
            .unwrap();
        let cache = dir.join("cache");
        let thumb = get(&cache, &source, false).unwrap();
        assert!(thumb.starts_with(cache.join("thumbnails/normal")));
        let small = image::open(&thumb).unwrap();
        assert_eq!((small.width(), small.height()), (128, 64), "its shape kept");
        let uri = uri(&source);
        let mtime = mtime(&source).unwrap();
        assert!(fresh(&thumb, &uri, mtime));
        assert!(!fresh(&thumb, &uri, mtime + 1), "a newer picture needs a new one");
        assert!(!fresh(&thumb, "file:///else.png", mtime));
        // Not a picture: none, and nothing left behind.
        std::fs::write(dir.join("not.png"), "hello").unwrap();
        assert!(get(&cache, &dir.join("not.png"), false).is_none());
        let left = std::fs::read_dir(cache.join("thumbnails/normal")).unwrap().count();
        assert_eq!(left, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn work_that_hangs_is_given_up() {
        assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
        let (_open, never) = std::sync::mpsc::channel::<()>();
        assert_eq!(within(Duration::from_millis(20), move || never.recv().is_ok()), None);
    }

    #[test]
    fn films_and_music_are_known_by_their_names() {
        for name in ["a.mp4", "b.MKV", "c.webm", "d.mov", "e.avi", "g.ogv", "h.mpg", "i.m4v"] {
            assert_eq!(media(name), Some(Media::Video), "{name}");
        }
        for name in ["a.mp3", "b.flac", "c.m4a", "d.ogg", "e.opus", "f.wav"] {
            assert_eq!(media(name), Some(Media::Music), "{name}");
        }
        for name in ["a.png", "b.txt", "mp4", "c"] {
            assert_eq!(media(name), None, "{name}");
        }
    }

    #[test]
    fn a_film_is_looked_at_a_tenth_in_then_further() {
        let s = Duration::from_secs;
        assert_eq!(positions(Some(s(100))), [s(10), s(30), s(50)]);
        // Short: a second in, never past half.
        assert_eq!(positions(Some(s(4)))[0], s(1));
        assert_eq!(positions(Some(Duration::from_millis(800)))[0], Duration::from_millis(400));
        assert_eq!(positions(None), [s(1), s(5), s(15)]);
        assert_eq!(positions(Some(Duration::ZERO)), [s(1), s(5), s(15)]);
    }

    #[test]
    fn a_black_frame_is_told_from_a_dark_one() {
        let dark = [5u8, 5, 5, 255].repeat(100);
        assert!(black(&dark));
        let mut credit = dark.clone();
        credit[..4].copy_from_slice(&[255, 255, 255, 255]); // one bright dot in 100
        assert!(black(&credit));
        let mut night = dark.clone();
        for p in night.chunks_exact_mut(4).take(10) {
            p[2] = 120; // a tenth lit: a night scene, kept
        }
        assert!(!black(&night));
        assert!(black(&[]));
    }

    #[test]
    fn a_film_that_gives_none_is_not_tried_again_until_it_changes() {
        let dir = scratch("thumbs-film");
        let film = dir.join("broken.mp4");
        std::fs::write(&film, "not a film at all").unwrap();
        let cache = dir.join("cache");
        assert!(get(&cache, &film, false).is_none());
        let mtime = mtime(&film).unwrap();
        assert!(failed(&film, mtime));
        assert!(!failed(&film, mtime + 1), "changed: tried again");
        // Nothing half-written left behind.
        let normal = cache.join("thumbnails/normal");
        assert!(std::fs::read_dir(&normal).map_or(true, |d| d.count() == 0));
        // A film's thumbnail lives where a picture's would.
        let uri = uri(&film);
        assert!(cache_path(&cache, &uri, true).starts_with(cache.join("thumbnails/large")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// On the build machine, with real files: `cargo test -- --ignored films_for_real`.
    #[test]
    #[ignore]
    fn films_for_real() {
        let cache = scratch("thumbs-real");
        for (file, side) in [("/tmp/reel-smoke.mp4", 256), ("/tmp/thumb-smoke.mp3", 256)] {
            let thumb = get(&cache, Path::new(file), true).expect(file);
            let small = image::open(&thumb).unwrap();
            assert_eq!(small.width().max(small.height()), side, "{file}");
            assert!(!black(small.to_rgba8().as_raw()), "{file}");
        }
        std::fs::remove_dir_all(&cache).unwrap();
    }
}
