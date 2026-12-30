//! The rules of Reel's looks that need no window: which controls fit the
//! room there is and when they go away, the shape a window takes for a film,
//! how large music's cover is, and how the films played before lie in rows.
//! Pure, so each is tested.

use std::time::Duration;

use jelly_ui::theme::{CONTROL, S1, S2, S3, SMALL};

/// The volume slider's width.
pub(super) const LEVEL: f32 = 120.0;
/// The widest the controls' pane is drawn.
pub(super) const PANE: f32 = 860.0;
/// A pane narrower than this gives the seek line a row of its own.
const ONE_ROW: f32 = 560.0;
/// A bare glyph in the pane, with the room after it.
const GLYPH: f32 = 32.0;
/// A time beside the seek line, and the shortest that line is drawn.
pub(super) const TIME: f32 = 48.0;
const SEEK: f32 = 120.0;
/// The speed's chip, "1.25×".
const CHIP: f32 = 56.0;
/// How long the pointer and the keys must rest for the controls to go.
pub(super) const STILL: Duration = Duration::from_secs(2);

/// How many films played before the empty window offers.
pub(super) const RECENT: usize = 10;
/// The narrowest a film played before is drawn, and the most in a row.
const CARD_LEAST: f32 = 160.0;
const CARDS_MOST: usize = 5;

/// How the films played before lie in `room`: how many to a row, and how
/// wide each is, so a row fills the room with [`S3`] between two.
pub(super) fn cards(room: f32) -> (usize, f32) {
    let fit = ((room + S3) / (CARD_LEAST + S3)).floor() as usize;
    let cols = fit.clamp(1, CARDS_MOST);
    // Less half a pixel, or rounding could push the last one to a new row.
    (cols, ((room - S3 * (cols - 1) as f32) / cols as f32 - 0.5).max(0.0))
}

/// Where the keys go among `len` films laid `cols` to a row, from `at`
/// (none yet: the first is where they start).
pub(super) fn step(at: Option<usize>, key: &str, cols: usize, len: usize) -> Option<usize> {
    let Some(at) = at else {
        return matches!(key, "left" | "right" | "up" | "down").then_some(0).filter(|_| len > 0);
    };
    let to = match key {
        "left" => at.checked_sub(1),
        "right" => Some(at + 1),
        "up" => at.checked_sub(cols.max(1)),
        "down" => Some(at + cols.max(1)),
        "home" => Some(0),
        "end" => len.checked_sub(1),
        _ => None,
    };
    Some(to.filter(|to| *to < len).unwrap_or(at))
}

/// How large music's cover is in a stage `wide` × `tall`: as large as
/// looks right, smaller in a small window, never a stamp.
pub(super) fn cover(wide: f32, tall: f32) -> f32 {
    (wide.min(tall) * 0.4).clamp(140.0, 320.0)
}

/// Which controls the pane has room for. Previous, play, next, full screen
/// and More always show, and the times with their line; the rest are also
/// in More.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Fit {
    /// The seek line has a row of its own.
    pub two: bool,
    pub captions: bool,
    pub mute: bool,
    pub playlist: bool,
    pub speed: bool,
    /// The volume slider, beside its glyph.
    pub volume: bool,
}

/// What shows in a pane `pane` wide, of what there is to show: `captions`
/// when the film has any, `speed` when it is not the usual one, `volume`
/// while the slider is asked for. Each takes its room after those more
/// important; the first that does not fit and every one after it collapse.
pub(super) fn fit(pane: f32, captions: bool, speed: bool, volume: bool) -> Fit {
    let two = pane < ONE_ROW;
    let inner = pane - 2.0 * S3;
    let line = if two { 0.0 } else { 2.0 * (TIME + S2) + SEEK };
    let mut used = 5.0 * GLYPH + line;
    let mut room_left = true;
    let mut take = |wanted: bool, wide: f32| {
        room_left = room_left && (!wanted || used + wide <= inner);
        if wanted && room_left {
            used += wide;
        }
        wanted && room_left
    };
    Fit {
        two,
        captions: take(captions, GLYPH),
        mute: take(true, GLYPH),
        playlist: take(true, GLYPH),
        speed: take(speed, CHIP),
        volume: take(volume, LEVEL + S2),
    }
}

/// How tall the pane is: one row in its padding, or two.
pub(super) fn pane_height(two: bool) -> f32 {
    let row = if two { SMALL + CONTROL + S1 } else { CONTROL };
    row + 2.0 * S1
}

/// The least a window is made wide for a film, and the most of its screen
/// it is made.
const NARROWEST: f32 = 420.0;
const OF_SCREEN: f32 = 0.9;

/// The size a floating window takes for a film `aspect` wide to 1 tall: the
/// film's shape, about as large as `usual`, within the screen.
pub(super) fn shape(aspect: f32, usual: (f32, f32), screen: (f32, f32)) -> (f32, f32) {
    let aspect = aspect.clamp(0.2, 5.0);
    let wide = (usual.0 * usual.1 * aspect).sqrt().max(NARROWEST);
    let wide = wide.min(screen.0 * OF_SCREEN).min(screen.1 * OF_SCREEN * aspect);
    (wide.round(), (wide / aspect).round())
}

/// Whether the controls take their turn to go: a film plays, its window
/// is seen and it has a picture to cover. Music keeps its controls.
pub(super) fn runs(playing: bool, seen: bool, music: bool) -> bool {
    playing && seen && !music
}

/// The controls go now: nothing moved for [`STILL`], and neither a menu,
/// the pointer on the bar nor a card holds them.
pub(super) fn goes(still: Duration, held: bool) -> bool {
    !held && still >= STILL
}

/// How long to wait before looking again: what is left of the rest, or a
/// whole one while something holds them.
pub(super) fn wait(still: Duration, held: bool) -> Duration {
    if held { STILL } else { STILL.saturating_sub(still) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_collapses_first_is_what_matters_least() {
        let all = fit(PANE, true, true, true);
        assert!(all.captions && all.mute && all.playlist && all.speed && all.volume && !all.two);
        // Nothing to show takes no room: no captions, the usual speed.
        let bare = fit(PANE, false, false, false);
        assert!(!bare.captions && !bare.speed && !bare.volume && bare.mute && bare.playlist);
        // Slowly narrower, within one layout: one at a time, never back.
        for (from, to) in [(860, 560), (559, 0)] {
            let mut gone = Vec::new();
            let mut was = fit(from as f32, true, true, true);
            for pane in (to..from).rev() {
                let now = fit(pane as f32, true, true, true);
                for (name, then, now) in [
                    ("volume", was.volume, now.volume),
                    ("speed", was.speed, now.speed),
                    ("playlist", was.playlist, now.playlist),
                    ("mute", was.mute, now.mute),
                    ("captions", was.captions, now.captions),
                ] {
                    assert!(then || !now, "{name} came back at {pane}");
                    if then && !now {
                        gone.push(name);
                    }
                }
                was = now;
            }
            let order = ["volume", "speed", "playlist", "mute", "captions"];
            assert_eq!(gone, order[..gone.len()], "from {from}");
        }
    }

    #[test]
    fn a_narrow_pane_gives_the_seek_line_a_row_of_its_own() {
        assert!(fit(559.0, false, false, false).two);
        assert!(!fit(560.0, false, false, false).two);
        assert!(pane_height(true) > pane_height(false));
        // A small window still has mute and the playlist in reach.
        let small = fit(396.0, false, false, false);
        assert!(small.mute && small.playlist);
    }

    #[test]
    fn a_window_takes_its_films_shape_about_as_large_as_it_was() {
        let screen = (1600.0, 900.0);
        let (w, h) = shape(16.0 / 9.0, (960.0, 600.0), screen);
        assert_eq!((w, h), (1012.0, 569.0));
        assert!((w * h - 960.0 * 600.0).abs() < 1000.0);
        // A portrait film: within the screen's height.
        let (w, h) = shape(9.0 / 16.0, (960.0, 600.0), screen);
        assert!(h <= 810.0 && (w / h - 9.0 / 16.0).abs() < 0.01, "{w} by {h}");
        // A very wide one on a small screen.
        assert!(shape(2.4, (960.0, 600.0), (800.0, 600.0)).0 <= 720.0);
    }

    #[test]
    fn films_played_before_fill_their_rows_at_any_width() {
        for room in [100.0, 352.0, 752.0, 1552.0, 4000.0] {
            let (cols, wide) = cards(room);
            assert!((1..=CARDS_MOST).contains(&cols));
            let row = cols as f32 * wide + (cols - 1) as f32 * S3;
            assert!(row <= room && row >= room - cols as f32, "{room}: a row is {row}");
            assert!(cols == 1 || wide >= CARD_LEAST, "{room}: {wide} is too narrow");
        }
        assert_eq!(cards(352.0).0, 2, "a narrow tile still has two to a row");
        assert_eq!(cards(1552.0).0, CARDS_MOST);
    }

    #[test]
    fn the_keys_move_among_the_films_and_stay_inside() {
        assert_eq!(step(None, "right", 3, 7), Some(0), "the first arrow lands on the first");
        assert_eq!(step(None, "enter", 3, 7), None);
        assert_eq!(step(None, "down", 3, 0), None, "nothing to land on");
        assert_eq!(step(Some(0), "right", 3, 7), Some(1));
        assert_eq!(step(Some(0), "left", 3, 7), Some(0), "the first stays");
        assert_eq!(step(Some(1), "down", 3, 7), Some(4));
        assert_eq!(step(Some(5), "down", 3, 7), Some(5), "no row under: it stays");
        assert_eq!(step(Some(4), "up", 3, 7), Some(1));
        assert_eq!(step(Some(2), "end", 3, 7), Some(6));
        assert_eq!(step(Some(6), "right", 3, 7), Some(6));
    }

    #[test]
    fn the_cover_grows_with_the_window_within_bounds() {
        assert_eq!(cover(404.0, 300.0), 140.0, "a small tile: never a stamp");
        assert_eq!(cover(1600.0, 900.0), 320.0);
        assert!(cover(800.0, 600.0) > cover(533.0, 600.0));
    }

    #[test]
    fn the_controls_go_after_two_still_seconds_unless_held() {
        let s = Duration::from_secs;
        assert!(!goes(s(1), false));
        assert!(goes(s(2), false));
        assert!(!goes(s(60), true), "a menu or the pointer on the bar holds them");
        assert_eq!(wait(Duration::from_millis(500), false), Duration::from_millis(1500));
        assert_eq!(wait(s(5), false), Duration::ZERO);
        assert_eq!(wait(s(5), true), STILL, "look again in a whole rest");
    }

    #[test]
    fn the_timer_runs_only_for_a_film_playing_where_it_is_seen() {
        assert!(runs(true, true, false));
        assert!(!runs(false, true, false), "paused: they stay");
        assert!(!runs(true, false, false), "hidden, covered, locked: nothing waits");
        assert!(!runs(true, true, true), "music keeps them");
    }
}
