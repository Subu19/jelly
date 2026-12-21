//! Reel's engine: alhazen-core's `Player`, and the small pure rules the
//! window needs (when the engine runs, how often to look for a picture, the
//! clock's text, seeking) kept apart so each has a test.

use std::{
    path::Path,
    sync::{Arc, Weak},
    time::Duration,
};

use alhazen_core::{Player, PlayerConfig, PlayerEvent, Source, VideoFrame};
use futures::channel::mpsc::UnboundedReceiver;
use gpui::RenderImage;

/// How far the arrow keys skip.
pub const STEP: Duration = Duration::from_secs(5);

/// Whether the engine runs at all. It runs only while it plays where it
/// can be seen, or to make one picture (after opening or a seek while
/// paused: it plays muted until the picture comes, since a paused engine
/// shows no frame past its clock); then it is closed, its threads and sound
/// stream ended. Hidden, covered, locked or with the screens off, `seen` is
/// false.
pub fn wanted(playing: bool, seen: bool, needs_picture: bool) -> bool {
    seen && (playing || needs_picture)
}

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
/// file's header, so it runs off the UI thread. A file with no picture is
/// refused: Reel plays videos.
pub fn open(path: &Path, largest: (u32, u32), start: Duration) -> Result<Opened, String> {
    let config = PlayerConfig { autoplay: false, ..PlayerConfig::default() };
    let player =
        Player::open(Source::File(path.to_path_buf()), config).map_err(|e| e.to_string())?;
    if !player.has_video() {
        return Err("it has no picture".into());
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
        assert!(wanted(true, true, false));
        // Hidden, covered, another workspace, locked or the screens off.
        assert!(!wanted(true, false, false));
        assert!(!wanted(false, false, true), "no picture is made unseen");
        // Paused with its picture on screen: closed.
        assert!(!wanted(false, true, false));
        // Paused after opening or a seek: open until the picture comes.
        assert!(wanted(false, true, true));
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
