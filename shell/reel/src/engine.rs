//! Reel's engine: alhazen-core's `Player`, and the small pure rules the
//! window needs (when the engine runs, how often to look for a picture, the
//! clock's text, seeking, speeds, where a film starts again, which
//! subtitles go with it) kept apart so each has a test.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};

use alhazen_core::{
    Player, PlayerConfig, PlayerEvent, PlayerStats, Source, Transfer, VideoFrame,
    backend::Registry,
    demux::{self, StreamKind},
};
use futures::channel::mpsc::UnboundedReceiver;
use gpui::RenderImage;

/// How far the arrow keys skip.
pub const STEP: Duration = Duration::from_secs(5);

/// The films Reel offers and plays.
pub const VIDEOS: [&str; 9] = ["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "ogv", "mpg"];
/// The music Reel plays too.
pub const MUSIC: [&str; 8] = ["mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "mka"];

/// Whether Reel plays this file, by its name.
pub fn playable(path: &Path) -> bool {
    let kind = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    VIDEOS.contains(&kind.as_str()) || MUSIC.contains(&kind.as_str())
}

/// Whether a file is music, by its name, until its header says.
pub fn music(path: &Path) -> bool {
    let kind = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    MUSIC.contains(&kind.as_str())
}

/// A subtitle's words as shown: its markup ("<i>", "{\\an8}") left out.
pub fn cue_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut skip: Option<char> = None;
    for c in raw.chars() {
        match (skip, c) {
            (None, '<') => skip = Some('>'),
            (None, '{') => skip = Some('}'),
            (Some(end), c) if c == end => skip = None,
            (None, c) => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// Whether the engine runs at all. A film runs only while it plays where it
/// can be seen, or to make one picture (after opening or a seek while
/// paused: it plays muted until the picture comes, since a paused engine
/// shows no frame past its clock); then it is closed, its threads and sound
/// stream ended. Hidden, covered, locked or with the screens off, `seen` is
/// false. Music (`heard_only`: no picture) is heard, not seen: it plays on
/// while hidden, and never runs for a picture.
pub fn wanted(playing: bool, seen: bool, needs_picture: bool, heard_only: bool) -> bool {
    match heard_only {
        true => playing,
        false => seen && (playing || needs_picture),
    }
}

/// Whether the screens are kept on: only while a film plays where it is
/// watched. Music lets them sleep.
pub fn holds(playing: bool, seen: bool, heard_only: bool) -> bool {
    playing && seen && !heard_only
}

/// How often music's clock is read while its window is seen: no picture to
/// wait for, only the seconds.
pub const MUSIC_TICK: Duration = Duration::from_millis(250);

/// How long to wait before looking for the next picture: half the gap
/// between the last two, so none is shown more than half a frame late.
/// Unknown yet: as for 30 frames a second.
pub fn tick(gap: Option<Duration>) -> Duration {
    let half = gap.map(|gap| gap / 2).unwrap_or(Duration::from_micros(16_667));
    half.clamp(Duration::from_millis(4), Duration::from_millis(50))
}

/// An engine just opened, with its events from before any seek of its
/// own left out.
pub struct Opened {
    pub player: Arc<Player>,
    pub events: UnboundedReceiver<PlayerEvent>,
}

/// Opens a file at `start`, with frames no bigger than `largest`. Reads the
/// file's header, so it runs off the UI thread. A file with no picture
/// plays as music.
pub fn open(path: &Path, largest: (u32, u32), start: Duration) -> Result<Opened, String> {
    let config = PlayerConfig { autoplay: false, ..PlayerConfig::default() };
    let player =
        Player::open(Source::File(path.to_path_buf()), config).map_err(|e| e.to_string())?;
    if !player.has_video() && !player.has_audio() {
        return Err("it has neither picture nor sound".into());
    }
    player.set_max_output_size(Some(largest));
    let events = player.events();
    if !start.is_zero() {
        // What the start at 0 said is not about `start`.
        events.try_iter().for_each(drop);
        player.seek(start);
    }
    Ok(Opened { player: Arc::new(player), events: listen(events) })
}

/// Ends a player off the UI thread: dropping one waits for its threads
/// (up to half a second) and joins the sound's.
pub fn close(player: Arc<Player>) {
    let spawned = std::thread::Builder::new().name("reel-close".into()).spawn(move || drop(player));
    if let Err(error) = spawned {
        log::warn!("reel: cannot close the film on a thread of its own: {error}");
    }
}

/// The engine's events as a stream the window can wait on. A thread blocks
/// on the player's channel and ends when the player's threads have ended.
fn listen(
    events: impl IntoIterator<Item = PlayerEvent> + Send + 'static,
) -> UnboundedReceiver<PlayerEvent> {
    let (tell, heard) = futures::channel::mpsc::unbounded();
    // cost: one thread per open engine, blocked on the engine's own channel:
    // no timer. It ends with the engine.
    let spawned = std::thread::Builder::new().name("reel-events".into()).spawn(move || {
        for event in events {
            if tell.unbounded_send(event).is_err() {
                break;
            }
        }
    });
    if let Err(error) = spawned {
        log::warn!("reel: cannot listen to the film: {error}");
    }
    heard
}

/// The frame due now as a picture, unless it is the one at `after`. Copies
/// the frame, so it runs off the UI thread. A closed engine gives nothing.
pub fn grab(
    player: &Weak<Player>,
    after: Option<Duration>,
) -> Option<(Duration, Arc<RenderImage>)> {
    let player = player.upgrade()?;
    let Some(VideoFrame::Bgra { width, height, bgra, pts }) = player.current_frame() else {
        return None;
    };
    if after == Some(pts) {
        return None;
    }
    let buffer = image::RgbaImage::from_raw(width, height, bgra.to_vec())?;
    // GPUI's pictures are blue first, as the engine's frames are.
    Some((pts, Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))))
}

/// What a file's header says, read without opening an engine: for the
/// playlist, before the film plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probed {
    pub title: Option<String>,
    pub length: Option<Duration>,
}

/// Reads a file's header with the built-in demuxers only: no decoder, no
/// helper process, no sound stream. Waits on the disk, so off the UI
/// thread. A file they cannot read says nothing; its length comes when it
/// plays.
pub fn probe(path: &Path) -> Probed {
    let read = || -> alhazen_core::Result<Probed> {
        let source = Source::File(path.to_path_buf());
        let mut bytes = source.open()?;
        let format =
            demux::probe(bytes.as_mut())?.ok_or(alhazen_core::Error::UnsupportedContainer)?;
        let demuxer = Registry::empty_with_native().open_demuxer(&source, format, bytes, None)?;
        let streams = demuxer.streams();
        let of = |kind| streams.iter().find(|s| s.kind == kind).and_then(|s| s.duration);
        let length = of(StreamKind::Video).or_else(|| of(StreamKind::Audio));
        let title = demuxer.metadata().and_then(|tags| tags.title.clone());
        Ok(Probed { title: title.filter(|title| !title.trim().is_empty()), length })
    };
    read().unwrap_or_default()
}

/// The speeds offered, slowest first.
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// The next speed up or down from `now`, which need not be one offered;
/// it stays at either end.
pub fn speed_step(now: f64, faster: bool) -> f64 {
    let found = match faster {
        true => SPEEDS.iter().find(|speed| **speed > now + 1e-6),
        false => SPEEDS.iter().rev().find(|speed| **speed < now - 1e-6),
    };
    found.copied().unwrap_or(now)
}

/// A speed as words: "1×", "1.25×".
pub fn speed_text(speed: f64) -> String {
    let text = format!("{speed:.2}");
    format!("{}×", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Closer than this to either end, a film starts from the beginning.
pub const RESUME_EDGE: Duration = Duration::from_secs(30);

/// Where a film left at `left` opens again: there, unless that is within
/// [`RESUME_EDGE`] of its start or its end (known or not).
pub fn resume_at(left: Duration, total: Option<Duration>) -> Option<Duration> {
    let far_from_end = total.is_none_or(|total| total.saturating_sub(left) > RESUME_EDGE);
    (left > RESUME_EDGE && far_from_end).then_some(left)
}

/// The subtitles that go with a film, of the names in its folder: its own
/// name with `.srt` ("Sea.srt" for "Sea.mkv"), else its name and a language
/// ("Sea.en.srt"). Case does not matter for the `.srt`.
pub fn subtitles_beside<'a>(
    film: &Path,
    names: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let stem = film.file_stem()?.to_string_lossy().into_owned();
    let mut found: Option<String> = None;
    for name in names {
        let Some((base, ext)) = name.rsplit_once('.') else { continue };
        if !ext.eq_ignore_ascii_case("srt") {
            continue;
        }
        if base == stem {
            return Some(name.to_string());
        }
        let tagged = base.strip_prefix(&stem).is_some_and(|rest| rest.starts_with('.'));
        if tagged && found.as_ref().is_none_or(|old| name < old.as_str()) {
            found = Some(name.to_string());
        }
    }
    found
}

/// The playable files among a folder's names, hidden ones left out,
/// sorted as Files sorts by name.
pub fn playable_names(mut names: Vec<String>) -> Vec<String> {
    names.retain(|name| playable(Path::new(name)) && !name.starts_with('.'));
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// The playable files before and after `film` among the names in its
/// folder, sorted as Files sorts by name: for Next and Previous when one
/// film plays alone.
pub fn neighbours(film: &Path, names: Vec<String>) -> (Option<PathBuf>, Option<PathBuf>) {
    let (Some(dir), Some(own)) = (film.parent(), film.file_name()) else { return (None, None) };
    let names = playable_names(names);
    let own = own.to_string_lossy();
    let Some(at) = names.iter().position(|name| *name == own) else { return (None, None) };
    let before = at.checked_sub(1).map(|at| dir.join(&names[at]));
    let after = names.get(at + 1).map(|name| dir.join(name));
    (before, after)
}

/// The info popover's lines: what each is, and its value.
pub fn info(
    size: Option<(u32, u32)>,
    stats: Option<&PlayerStats>,
    bytes: Option<u64>,
) -> Vec<(&'static str, String)> {
    let mut lines = Vec::new();
    if let Some((w, h)) = size {
        lines.push(("Resolution", format!("{w} × {h}")));
    }
    if let Some(stats) = stats {
        if let Some(backend) = stats.video_backend {
            lines.push(("Decoder", backend.to_string()));
        }
        let conversion = match stats.conversion {
            "gpu" => "Graphics card",
            "cpu" => "Processor",
            "cpu (fallback)" => "Processor (fallback)",
            "none" => "Not yet",
            other => other,
        };
        lines.push(("Conversion", conversion.to_string()));
        let hdr = match stats.hdr {
            Transfer::Sdr => "No",
            Transfer::Pq => "HDR10 (PQ)",
            Transfer::Hlg => "HLG",
        };
        lines.push(("HDR", hdr.to_string()));
        lines.push(("Dropped frames", stats.frames_dropped.to_string()));
    }
    if let Some(bytes) = bytes {
        lines.push(("File size", jelly_ui::files::size_text(bytes)));
    }
    lines
}

/// Where a snapshot of `film` taken at `stamp` goes, in `pictures`.
pub fn snapshot_path(pictures: &Path, film: &Path, stamp: &str) -> PathBuf {
    let name = film.file_stem().unwrap_or_default().to_string_lossy();
    pictures.join("Screenshots").join(format!("{name} {stamp}.png"))
}

/// Saves a picture on screen (blue first, as GPUI keeps them) as a PNG.
/// Writes the disk, so off the UI thread.
pub fn save_snapshot(picture: &RenderImage, to: &Path) -> Result<(), String> {
    let image = rgba(picture)?;
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    image.save(to).map_err(|e| e.to_string())
}

/// A picture on screen as RGBA: GPUI keeps them blue first.
fn rgba(picture: &RenderImage) -> Result<image::RgbaImage, String> {
    let bytes = picture.as_bytes(0).ok_or("no picture")?;
    let size = picture.size(0);
    let mut rgba = bytes.to_vec();
    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, rgba)
        .ok_or_else(|| "a picture of the wrong size".to_string())
}

/// How large the picture a film was left on is kept: a card's, sharp on a
/// screen of twice the pixels.
pub const LEFT_ON: (u32, u32) = (640, 360);

/// Keeps the picture a film was left on, small, as a JPEG. Writes the
/// disk, so off the UI thread.
pub fn save_left_on(picture: &RenderImage, to: &Path) -> Result<(), String> {
    let small = image::DynamicImage::ImageRgba8(rgba(picture)?).thumbnail(LEFT_ON.0, LEFT_ON.1);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    small.to_rgb8().save(to).map_err(|e| e.to_string())
}

/// The picture a film was left on, ready to show (blue first); none when
/// it was never kept. Reads the disk, so off the UI thread.
pub fn load_left_on(from: &Path) -> Option<Arc<RenderImage>> {
    let mut picture = image::open(from).ok()?.to_rgba8();
    picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

/// `m:ss`, or `h:mm:ss` from an hour up.
pub fn clock(at: Duration) -> String {
    let total = at.as_secs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// Where the bar's fraction (0 to 1) of a film of `total` is.
pub fn at_fraction(fraction: f32, total: Duration) -> Duration {
    total.mul_f32(fraction.clamp(0.0, 1.0))
}

/// The bar's fraction for a position in a film of `total`; 0 when unknown.
pub fn fraction(at: Duration, total: Option<Duration>) -> f32 {
    match total {
        Some(total) if !total.is_zero() => (at.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0),
        _ => 0.0,
    }
}

/// `at` moved by `step`, forward or back, kept inside the film.
pub fn skip(at: Duration, step: Duration, forward: bool, total: Option<Duration>) -> Duration {
    let moved = if forward { at.saturating_add(step) } else { at.saturating_sub(step) };
    match total {
        Some(total) => moved.min(total),
        None => moved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_runs_only_to_play_where_seen_or_to_make_one_picture() {
        // Playing, seen: it runs.
        assert!(wanted(true, true, false, false));
        // Hidden, covered, another workspace, locked or the screens off.
        assert!(!wanted(true, false, false, false));
        assert!(!wanted(false, false, true, false), "no picture is made unseen");
        // Paused with its picture on screen: closed.
        assert!(!wanted(false, true, false, false));
        // Paused after opening or a seek: open until the picture comes.
        assert!(wanted(false, true, true, false));
    }

    #[test]
    fn music_is_heard_not_seen() {
        assert!(wanted(true, false, false, true), "it plays on while hidden");
        assert!(wanted(true, true, false, true));
        assert!(!wanted(false, true, true, true), "paused, it never runs for a picture");
        assert!(!wanted(false, false, false, true));
        // The screens stay on only for a film watched.
        assert!(holds(true, true, false));
        assert!(!holds(true, true, true), "music lets them sleep");
        assert!(!holds(true, false, false), "hidden");
        assert!(!holds(false, true, false), "paused");
    }

    #[test]
    fn speeds_step_through_the_ones_offered() {
        assert_eq!(speed_step(1.0, true), 1.25);
        assert_eq!(speed_step(1.0, false), 0.75);
        assert_eq!(speed_step(2.0, true), 2.0, "it stays at the top");
        assert_eq!(speed_step(0.5, false), 0.5, "and at the bottom");
        assert_eq!(speed_step(1.1, true), 1.25, "from one not offered");
        assert_eq!(speed_step(1.1, false), 1.0);
        assert_eq!(speed_text(1.0), "1×");
        assert_eq!(speed_text(1.25), "1.25×");
        assert_eq!(speed_text(0.5), "0.5×");
    }

    #[test]
    fn a_film_opens_where_it_was_left_unless_near_an_end() {
        let s = Duration::from_secs;
        assert_eq!(resume_at(s(600), Some(s(3600))), Some(s(600)));
        assert_eq!(resume_at(s(20), Some(s(3600))), None, "near the start");
        assert_eq!(resume_at(s(30), Some(s(3600))), None, "30 s is still near");
        assert_eq!(resume_at(s(3580), Some(s(3600))), None, "near the end");
        assert_eq!(resume_at(s(3569), Some(s(3600))), Some(s(3569)));
        assert_eq!(resume_at(s(600), None), Some(s(600)), "length unknown");
        assert_eq!(resume_at(s(50), Some(s(70))), None, "a short film never resumes");
    }

    #[test]
    fn subtitles_are_the_films_own_name() {
        let film = Path::new("/films/Sea.mkv");
        let names = ["Sea.mkv", "Sea.SRT", "Sea.en.srt", "Sky.srt"];
        assert_eq!(subtitles_beside(film, names), Some("Sea.SRT".into()));
        let names = ["Sea.mkv", "Sea.fr.srt", "Sea.en.srt", "Seaside.srt"];
        assert_eq!(subtitles_beside(film, names), Some("Sea.en.srt".into()), "a language");
        assert_eq!(subtitles_beside(film, ["Seaside.srt", "Sea.txt", "Sea"]), None);
    }

    #[test]
    fn neighbours_are_the_playable_files_beside_it_by_name() {
        let film = Path::new("/films/b.mkv");
        let names = ["c.MP4", "a.mkv", "b.mkv", "notes.txt", ".d.mkv", "B.srt"];
        let names = names.iter().map(|n| n.to_string()).collect();
        assert_eq!(
            neighbours(film, names),
            (Some("/films/a.mkv".into()), Some("/films/c.MP4".into()))
        );
        let alone = vec!["b.mkv".to_string(), "x.txt".to_string()];
        assert_eq!(neighbours(film, alone), (None, None));
        assert_eq!(neighbours(film, vec![]), (None, None), "it is gone");
    }

    #[test]
    fn subtitles_lose_their_markup() {
        assert_eq!(cue_text("<i>Hello</i> there"), "Hello there");
        assert_eq!(cue_text("{\\an8}Up top\nsecond"), "Up top\nsecond");
        assert_eq!(cue_text("a < b"), "a", "an unclosed tag hides the rest");
    }

    #[test]
    fn music_and_films_are_playable_by_name() {
        assert!(music(Path::new("/a/song.Mp3")));
        assert!(!music(Path::new("/a/film.mkv")));
        assert!(playable(Path::new("/a/song.FLAC")));
        assert!(playable(Path::new("/a/film.mkv")));
        assert!(!playable(Path::new("/a/notes.txt")));
        assert!(!playable(Path::new("/a/noname")));
    }

    #[test]
    fn info_names_what_is_known() {
        let stats = PlayerStats {
            video_backend: Some("native"),
            frames_dropped: 3,
            conversion: "gpu",
            hdr: Transfer::Pq,
        };
        let lines = info(Some((1920, 1080)), Some(&stats), Some(2048));
        let names: Vec<_> = lines.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            ["Resolution", "Decoder", "Conversion", "HDR", "Dropped frames", "File size"]
        );
        assert_eq!(lines[0].1, "1920 × 1080");
        assert_eq!(lines[2].1, "Graphics card");
        assert!(info(None, None, None).is_empty(), "nothing known, nothing said");
    }

    #[test]
    fn a_snapshot_is_named_after_the_film() {
        let path =
            snapshot_path(Path::new("/home/a/Pictures"), Path::new("/f/Sea.mkv"), "12.30.05");
        assert_eq!(path, Path::new("/home/a/Pictures/Screenshots/Sea 12.30.05.png"));
    }

    #[test]
    fn it_looks_for_pictures_twice_a_frame_within_bounds() {
        assert_eq!(tick(Some(Duration::from_millis(40))), Duration::from_millis(20));
        assert_eq!(tick(Some(Duration::from_millis(2))), Duration::from_millis(4));
        assert_eq!(tick(Some(Duration::from_secs(1))), Duration::from_millis(50));
        assert_eq!(tick(None), Duration::from_micros(16_667));
    }

    #[test]
    fn clock_reads_minutes_then_hours() {
        assert_eq!(clock(Duration::from_secs(0)), "0:00");
        assert_eq!(clock(Duration::from_secs(65)), "1:05");
        assert_eq!(clock(Duration::from_secs(3599)), "59:59");
        assert_eq!(clock(Duration::from_secs(3600)), "1:00:00");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn fraction_is_clamped_and_zero_without_a_length() {
        let total = Some(Duration::from_secs(100));
        assert_eq!(fraction(Duration::from_secs(25), total), 0.25);
        assert_eq!(fraction(Duration::from_secs(150), total), 1.0);
        assert_eq!(fraction(Duration::from_secs(5), None), 0.0);
        assert_eq!(fraction(Duration::from_secs(5), Some(Duration::ZERO)), 0.0);
    }

    #[test]
    fn a_bar_position_becomes_a_time_inside_the_film() {
        let total = Duration::from_secs(200);
        assert_eq!(at_fraction(0.5, total), Duration::from_secs(100));
        assert_eq!(at_fraction(-1.0, total), Duration::ZERO);
        assert_eq!(at_fraction(3.0, total), total);
    }

    #[test]
    fn skips_stop_at_both_ends() {
        let total = Some(Duration::from_secs(12));
        let step = Duration::from_secs(5);
        assert_eq!(skip(Duration::from_secs(1), step, false, total), Duration::ZERO);
        assert_eq!(skip(Duration::from_secs(10), step, true, total), Duration::from_secs(12));
        assert_eq!(skip(Duration::from_secs(3), step, true, None), Duration::from_secs(8));
    }
}
