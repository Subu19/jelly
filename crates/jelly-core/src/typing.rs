//! Jelly's own "off while typing" for touchpads, like libinput's, without
//! its pairing. libinput only quiets a touchpad for the keyboard it thinks
//! is built in, and a remapper like keyd hides that one behind a virtual
//! keyboard, so libinput never hears the typing. Here every key from every
//! keyboard counts, whichever came first.
//!
//! The timing is libinput's: quiet 200 ms after a first key, 500 ms after
//! each key that follows. Times are in microseconds, as devices stamp them.

/// Quiet this long after the first key, and after each further one.
pub const FIRST: u64 = 200_000;
pub const MORE: u64 = 500_000;
/// A tap clicks when the finger lifts, up to libinput's tap timeout after it
/// touched. A tap that touched while quiet comes this late.
const TAP: u64 = 180_000;
/// shortcut: the compositor never sees a finger lift, so a pause this long
/// in a touchpad's motion counts as one. A finger held perfectly still for
/// longer and then moved again counts as new.
const LIFT: u64 = 150_000;
/// A key held down keeps it quiet, but never longer than this, so a lost
/// release can't leave the touchpad dead.
const HOLD: u64 = 2_000_000;
/// The pointer moving this long and far before a key is on purpose, so the
/// key quiets nothing (libinput: 500 ms and 20 mm, here in its 1/1000 inch).
const STEADY: u64 = 500_000;
const FAR: f64 = 787.0;

/// What a touchpad sends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pad {
    /// The pointer moved this far, before acceleration.
    Motion(f64),
    Scroll,
    Button {
        code: u32,
        pressed: bool,
    },
    /// Fingers held still (`hold`), or a swipe or pinch, begins.
    GestureBegin {
        hold: bool,
    },
    Gesture,
    GestureEnd,
}

#[derive(Default)]
pub struct Typing {
    /// Quiet until then.
    until: u64,
    /// When the last key that counted came.
    last_key: u64,
    /// Modifiers held down: a key with them is a shortcut, not typing.
    modifiers: Vec<u32>,
    /// Keys held down, since when.
    held: Vec<(u32, u64)>,
    /// Buttons on the touchpad whose press went through, so their release
    /// does too.
    buttons: Vec<u32>,
    motion: Stream,
    scroll: Stream,
    /// A gesture going on: whether it goes through, and whether it is a hold.
    gesture: Option<(bool, bool)>,
}

/// One finger's moves, from touching to lifting.
#[derive(Default)]
struct Stream {
    since: u64,
    last: u64,
    far: f64,
    /// It began while typing: ignored until it lifts, like libinput.
    began_quiet: bool,
    on: bool,
}

impl Stream {
    fn active(&self, now: u64) -> bool {
        self.on && now.saturating_sub(self.last) <= LIFT
    }

    /// Whether this move goes through. Nothing moves while it is quiet, and
    /// a finger that touched while typing stays ignored until it lifts,
    /// unless no key came after it touched: like libinput, that one moves
    /// once the quiet is over.
    fn feed(&mut self, now: u64, far: f64, quiet: bool, last_key: u64) -> bool {
        if !self.active(now) {
            *self = Stream { since: now, began_quiet: quiet, on: true, ..Stream::default() };
        }
        self.last = now;
        self.far += far;
        !quiet && !(self.began_quiet && self.since <= last_key)
    }
}

/// libinput's: these never count as typing.
fn ignored(code: u32) -> bool {
    const ESC: u32 = 1;
    const KP_ASTERISK: u32 = 55;
    const F1: u32 = 59;
    !modifier(code) && (code == ESC || code == KP_ASTERISK || code >= F1)
}

/// libinput's: ctrl, alt, shift, fn, caps lock, tab, compose and super.
fn modifier(code: u32) -> bool {
    matches!(code, 29 | 97 | 56 | 100 | 42 | 54 | 464 | 58 | 15 | 127 | 125 | 126)
}

fn shift(code: u32) -> bool {
    matches!(code, 42 | 54)
}

impl Typing {
    /// Whether a touchpad is ignored now.
    pub fn quiet(&self, now: u64) -> bool {
        now < self.until || self.held.iter().any(|&(_, since)| now < since + HOLD)
    }

    /// A key from any keyboard, by its evdev code. `on`: whether to quiet the
    /// touchpad at all.
    pub fn key(&mut self, code: u32, pressed: bool, now: u64, on: bool) {
        if !pressed {
            self.modifiers.retain(|&c| c != code);
            self.held.retain(|&(c, _)| c != code);
            return;
        }
        if !on || ignored(code) {
            return;
        }
        // Shift alone is typing a capital, the others are shortcuts.
        if modifier(code) {
            if !shift(code) && !self.modifiers.contains(&code) {
                self.modifiers.push(code);
            }
            return;
        }
        if self.quiet(now) {
            self.until = now + MORE;
        } else if self.modifiers.is_empty() && !self.busy(now) {
            self.until = now + FIRST;
        } else {
            return;
        }
        self.last_key = now;
        self.held.retain(|&(c, _)| c != code);
        self.held.push((code, now));
    }

    /// The touchpad is clearly in use on purpose: a button held, a gesture
    /// or scroll going, or the pointer moved a while.
    fn busy(&self, now: u64) -> bool {
        let moving = |s: &Stream| s.active(now) && !s.began_quiet;
        let steady = moving(&self.motion)
            && now.saturating_sub(self.motion.since) >= STEADY
            && self.motion.far >= FAR;
        !self.buttons.is_empty()
            || self.gesture.is_some_and(|(through, hold)| through && !hold)
            || moving(&self.scroll)
            || steady
    }

    /// Whether this from a touchpad goes through.
    pub fn pad(&mut self, input: Pad, now: u64) -> bool {
        let quiet = self.quiet(now);
        match input {
            Pad::Motion(far) => self.motion.feed(now, far, quiet, self.last_key),
            Pad::Scroll => self.scroll.feed(now, 0.0, quiet, self.last_key),
            Pad::Button { code, pressed: true } => {
                let through = !quiet && !self.quiet(now.saturating_sub(TAP));
                if through {
                    self.buttons.push(code);
                }
                through
            }
            // A release goes where its press went, so no button stays down.
            Pad::Button { code, pressed: false } => {
                let pressed = self.buttons.iter().position(|&c| c == code);
                pressed.map(|at| self.buttons.remove(at)).is_some()
            }
            Pad::GestureBegin { hold } => {
                self.gesture = Some((!quiet, hold));
                !quiet
            }
            // One whose start we missed goes through, so it ends where it began.
            Pad::Gesture => self.gesture.is_none_or(|(through, _)| through),
            Pad::GestureEnd => self.gesture.take().is_none_or(|(through, _)| through),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1000;
    const A: u32 = 30;
    const S: u32 = 31;
    const CTRL: u32 = 29;
    const SHIFT: u32 = 42;
    const LEFT: u32 = 0x110;

    fn tap(t: &mut Typing, now: u64) -> bool {
        let pressed = t.pad(Pad::Button { code: LEFT, pressed: true }, now);
        let released = t.pad(Pad::Button { code: LEFT, pressed: false }, now + 50 * MS);
        assert_eq!(pressed, released, "a release goes where its press went");
        pressed
    }

    #[test]
    fn one_key_quiets_it_for_200_ms() {
        let mut t = Typing::default();
        t.key(A, true, 0, true);
        t.key(A, false, 80 * MS, true);
        assert!(!t.pad(Pad::Motion(5.0), 100 * MS), "no motion while typing");
        assert!(!t.pad(Pad::Scroll, 120 * MS), "no scrolling");
        assert!(!tap(&mut t, 150 * MS), "no clicks");
        assert!(!t.quiet(200 * MS));
        assert!(t.pad(Pad::Scroll, 400 * MS), "a new scroll after");
        assert!(tap(&mut t, 600 * MS), "and clicks");
    }

    #[test]
    fn more_keys_quiet_it_for_500_ms() {
        let mut t = Typing::default();
        for (at, key) in [(0, A), (100, S), (200, A)] {
            t.key(key, true, at * MS, true);
            t.key(key, false, at * MS + 50 * MS, true);
        }
        assert!(t.quiet(650 * MS));
        assert!(!t.quiet(700 * MS));
    }

    #[test]
    fn a_tap_that_touched_while_typing_is_not_a_click() {
        let mut t = Typing::default();
        t.key(A, true, 0, true);
        t.key(A, false, 50 * MS, true);
        // Touched at 150, lifted at 300: the click comes after the quiet.
        assert!(!tap(&mut t, 300 * MS));
        assert!(tap(&mut t, 400 * MS));
    }

    #[test]
    fn caps_held_as_ctrl_is_a_shortcut() {
        // The filter hears the key itself, Caps Lock, before it becomes Ctrl.
        let mut t = Typing::default();
        t.key(58, true, 0, true);
        t.key(A, true, 10 * MS, true);
        assert!(!t.quiet(20 * MS), "caps+a");
        assert!(tap(&mut t, 30 * MS), "caps+click");
    }

    #[test]
    fn shortcuts_are_not_typing() {
        let mut t = Typing::default();
        t.key(CTRL, true, 0, true);
        assert!(!t.quiet(0), "a modifier alone");
        t.key(A, true, 10 * MS, true);
        assert!(!t.quiet(20 * MS), "ctrl+a");
        assert!(tap(&mut t, 30 * MS), "ctrl+click");
        t.key(A, false, 40 * MS, true);
        t.key(CTRL, false, 50 * MS, true);
        // Shift is typing a capital.
        t.key(SHIFT, true, 100 * MS, true);
        t.key(A, true, 110 * MS, true);
        assert!(t.quiet(120 * MS));
        // So are F-keys and escape not.
        let mut t = Typing::default();
        t.key(1, true, 0, true);
        t.key(59, true, 0, true);
        assert!(!t.quiet(10 * MS));
    }

    #[test]
    fn turned_off_it_never_quiets() {
        let mut t = Typing::default();
        t.key(A, true, 0, false);
        assert!(!t.quiet(10 * MS));
        assert!(tap(&mut t, 10 * MS));
    }

    #[test]
    fn a_press_from_before_gets_its_release() {
        let mut t = Typing::default();
        assert!(t.pad(Pad::Button { code: LEFT, pressed: true }, 0));
        // Holding a button is on purpose: typing does not stop the drag.
        t.key(A, true, 10 * MS, true);
        assert!(!t.quiet(20 * MS));
        assert!(t.pad(Pad::Button { code: LEFT, pressed: false }, 30 * MS));
        // A press dropped while quiet drops its release too, even later.
        t.key(A, false, 40 * MS, true);
        t.key(A, true, 50 * MS, true);
        assert!(!t.pad(Pad::Button { code: LEFT, pressed: true }, 60 * MS));
        assert!(!t.pad(Pad::Button { code: LEFT, pressed: false }, 900 * MS));
    }

    #[test]
    fn a_finger_down_while_typing_is_ignored_until_it_lifts() {
        let mut t = Typing::default();
        t.key(A, true, 0, true);
        t.key(A, false, 50 * MS, true);
        // A palm comes down, typing goes on, and the palm drags on past it.
        for at in (100..=1000).step_by(10) {
            if at == 150 {
                t.key(S, true, at * MS, true);
                t.key(S, false, at * MS + 10 * MS, true);
            }
            assert!(!t.pad(Pad::Motion(3.0), at * MS), "palm at {at} ms");
        }
        // Lifted, and touched again.
        assert!(t.pad(Pad::Motion(3.0), 1300 * MS));
    }

    #[test]
    fn a_finger_that_comes_after_the_last_key_moves_once_quiet_is_over() {
        let mut t = Typing::default();
        t.key(A, true, 0, true);
        t.key(A, false, 50 * MS, true);
        // Typing done, the hand reaches for the touchpad.
        assert!(!t.pad(Pad::Motion(3.0), 150 * MS));
        for at in (160..200).step_by(10) {
            t.pad(Pad::Motion(3.0), at * MS);
        }
        assert!(t.pad(Pad::Motion(3.0), 200 * MS));
    }

    #[test]
    fn a_key_stamped_before_the_last_move_is_fine() {
        // Devices are read one by one, so times can come out of order.
        let mut t = Typing::default();
        assert!(t.pad(Pad::Motion(3.0), 10 * MS));
        t.key(A, true, 9 * MS, true);
        assert!(t.quiet(10 * MS));
    }

    #[test]
    fn a_finger_from_before_moves_again_after() {
        let mut t = Typing::default();
        assert!(t.pad(Pad::Motion(3.0), 0));
        t.key(A, true, 10 * MS, true);
        t.key(A, false, 15 * MS, true);
        assert!(!t.pad(Pad::Motion(3.0), 20 * MS), "not while typing");
        for at in (30..=200).step_by(10) {
            t.pad(Pad::Motion(3.0), at * MS);
        }
        assert!(t.pad(Pad::Motion(3.0), 220 * MS));
    }

    #[test]
    fn steady_pointing_is_not_stopped_by_a_key() {
        let mut t = Typing::default();
        for at in (0..=600).step_by(10) {
            assert!(t.pad(Pad::Motion(20.0), at * MS));
        }
        t.key(A, true, 610 * MS, true);
        assert!(t.pad(Pad::Motion(20.0), 620 * MS));
    }

    #[test]
    fn gestures_stay_whole() {
        let mut t = Typing::default();
        // One that began before goes on and ends.
        assert!(t.pad(Pad::GestureBegin { hold: false }, 0));
        t.key(A, true, 10 * MS, true);
        assert!(t.pad(Pad::Gesture, 20 * MS));
        assert!(t.pad(Pad::GestureEnd, 30 * MS));
        t.key(A, false, 40 * MS, true);
        // One that begins while typing is dropped to its end.
        t.key(S, true, 50 * MS, true);
        assert!(!t.pad(Pad::GestureBegin { hold: false }, 60 * MS));
        assert!(!t.pad(Pad::Gesture, 900 * MS));
        assert!(!t.pad(Pad::GestureEnd, 910 * MS));
        // A resting palm's hold does not keep typing from quieting it.
        let mut t = Typing::default();
        assert!(t.pad(Pad::GestureBegin { hold: true }, 0));
        t.key(A, true, 10 * MS, true);
        assert!(t.quiet(20 * MS));
    }

    #[test]
    fn a_lost_release_does_not_leave_it_dead() {
        let mut t = Typing::default();
        t.key(A, true, 0, true);
        assert!(t.quiet(1_000 * MS), "held down");
        assert!(!t.quiet(HOLD));
    }
}
