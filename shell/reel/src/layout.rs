//! The rules of Reel's controls that need no window: which of them fit
//! the room there is, and when they go away. Pure, so each is tested.

use std::time::Duration;

use jelly_ui::theme::{CONTROL, S1, S2, S4};

/// The volume slider's width.
pub(super) const LEVEL: f32 = 120.0;
/// The speed button's width, for "1.25×".
pub(super) const SPEED: f32 = 76.0;
/// How long the pointer and the keys must rest for the controls to go.
pub(super) const STILL: Duration = Duration::from_secs(2);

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
