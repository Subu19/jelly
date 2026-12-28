//! The rules of Reel's looks that need no window: which controls fit the
//! room there is and when they go away, how large music's cover is, and how
//! the films played before lie in rows. Pure, so each is tested.

use std::time::Duration;

use jelly_ui::theme::{CONTROL, S1, S2, S3, S4};

/// The volume slider's width.
pub(super) const LEVEL: f32 = 120.0;
/// The speed button's width, for "1.25×".
pub(super) const SPEED: f32 = 76.0;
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
        return matches!(key, "left" | "right" | "up" | "down" | "tab")
            .then_some(0)
            .filter(|_| len > 0);
    };
    let to = match key {
        "left" => at.checked_sub(1),
        "right" | "tab" => Some(at + 1),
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

/// Which controls the bar has room for. Previous, play, next, full screen
/// and More always show; the rest collapse into More, the least important
/// first: the volume slider, the playlist, the speed, mute, captions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    pub captions: bool,
    pub mute: bool,
    pub speed: bool,
    pub playlist: bool,
    pub volume: bool,
}

/// What shows in a bar `room` pixels wide (inside its padding). Each one
/// takes the room it needs after those more important; the first that
/// does not fit and every one after it collapse.
pub(super) fn fit(room: f32) -> Fit {
    // The five that stay, the gaps between them and a gap between the two
    // groups.
    let mut used = 5.0 * CONTROL + 4.0 * S1 + S4;
    let mut room_left = true;
    let mut take = |wide: f32| {
        room_left = room_left && used + S1 + wide <= room;
        if room_left {
            used += S1 + wide;
        }
        room_left
    };
    Fit {
        captions: take(CONTROL),
        mute: take(CONTROL),
        speed: take(SPEED),
        playlist: take(CONTROL),
        volume: take(LEVEL + S2),
    }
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
        let all = fit(1000.0);
        assert!(all.captions && all.mute && all.speed && all.playlist && all.volume);
        let least = fit(0.0);
        assert!(!(least.captions || least.mute || least.speed || least.playlist || least.volume));
        // Slowly narrower, one at a time and in this order, never back.
        let mut gone = Vec::new();
        let mut was = all;
        for room in (0..1000).rev() {
            let now = fit(room as f32);
            for (name, then, now) in [
                ("volume", was.volume, now.volume),
                ("playlist", was.playlist, now.playlist),
                ("speed", was.speed, now.speed),
                ("mute", was.mute, now.mute),
                ("captions", was.captions, now.captions),
            ] {
                assert!(then || !now, "{name} came back at {room}");
                if then && !now {
                    gone.push(name);
                }
            }
            was = now;
        }
        assert_eq!(gone, ["volume", "playlist", "speed", "mute", "captions"]);
    }

    #[test]
    fn a_small_window_keeps_the_playlist_and_volume_in_more() {
        // 640 wide with the playlist beside the picture: about 370 left.
        let small = fit(370.0);
        assert!(small.captions && small.mute);
        assert!(!small.volume && !small.playlist);
        // 640 wide without it: everything fits but nothing is cramped.
        assert!(fit(640.0 - 8.0 - 2.0 * 12.0 - 2.0 * 8.0).volume);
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
