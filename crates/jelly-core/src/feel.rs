//! How controls move under a hand: a thumb (a switch's knob, a slider's
//! bead, the pill of a choice) and a press (every button). The motion of
//! rust-glass (MIT/Apache-2.0), in Jelly's springs: a thumb lifts and swells
//! while held, stretches with its speed through a spring that lags behind
//! it, and settles with a wobble; a pressed button swells and is pulled
//! after the pointer, rubber-banded. No graphics: the shell draws what this
//! says. Reduced motion: no swell, stretch or pull, only the travel.

use crate::spring::{Spring, Tuning, reduced, rubber_band};

/// A thumb's springs, kept from frame to frame. Positions are in pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Thumb {
    pub pos: Spring,
    pub lift: Spring,
    /// Chases the travel's speed: its lag is what stretches the thumb.
    chase: Spring,
}

/// What a thumb looks like this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbFrame {
    /// Its centre along the track, in pixels.
    pub at: f32,
    /// Its size: between rest and lifted, stretched along its travel.
    pub size: [f32; 2],
    /// 0 at rest to 1 lifted (a little over while it wobbles).
    pub lift: f32,
    /// Leans the light as it moves: -0.35 to 0.35.
    pub bend: f32,
    /// Still on its way: ask for another frame.
    pub moving: bool,
}

/// Follows the pointer under a finger: tight, no bounce.
pub const DRAGGED: Tuning = Tuning { response: 0.13, damping: 0.9 };
/// Travels home after a tap or a let-go, with a little bounce.
pub const HOME: Tuning = Tuning { response: 0.32, damping: 0.8 };
const LIFT: Tuning = Tuning { response: 0.27, damping: 0.72 };
const SETTLE: Tuning = Tuning { response: 0.36, damping: 0.76 };
const CHASE: Tuning = Tuning { response: 0.628, damping: 0.5 };
const STRETCH: f32 = 0.159;
const STRETCH_AT: f32 = 2.4;

impl Thumb {
    pub fn new(at: f32) -> Self {
        Self { pos: Spring::new(at), ..Self::default() }
    }

    /// A tap that moves it: it hops into the air for the trip, and lands.
    pub fn hop(&mut self) {
        if self.lift.value < 0.3 {
            self.lift.value = 0.31;
        }
    }

    /// One frame towards `target`, raised while `held`, sized between `rest`
    /// and `lifted` ([w, h]).
    pub fn step(
        &mut self,
        target: f32,
        follow: Tuning,
        held: bool,
        rest: [f32; 2],
        lifted: [f32; 2],
        dt: f32,
    ) -> ThumbFrame {
        if reduced() {
            *self = Self::new(target);
            return ThumbFrame { at: target, size: rest, lift: 0.0, bend: 0.0, moving: false };
        }
        let mut moving = self.pos.step(target, follow, dt);
        // Lifted while held, or still far from home after a hop.
        let far = (self.pos.value - target).abs() > rest[0] * 0.18;
        let up = held || (far && self.lift.value > 0.3);
        moving |= self.lift.step(f32::from(u8::from(up)), if up { LIFT } else { SETTLE }, dt);
        let chasing = self.chase.step(self.pos.velocity, CHASE, dt);
        // In pixels a second: what is left once it is this slow and this
        // near stretches by under a thousandth, which no one sees.
        let near = (self.chase.value - self.pos.velocity).abs() < 1.0;
        if near && self.chase.velocity.abs() < 5.0 {
            self.chase = Spring::new(self.pos.velocity);
        } else {
            moving |= chasing;
        }
        let lift = self.lift.value.max(0.0);
        let base = [0, 1].map(|i| rest[i] + (lifted[i] - rest[i]) * lift);
        // Stretched along its travel by how far its speed's chaser lags.
        let s = STRETCH * (self.chase.velocity / 1000.0 / STRETCH_AT).tanh();
        let w = 1.0 + s * (0.2 + 0.8 * lift.min(1.0));
        ThumbFrame {
            at: self.pos.value,
            size: [base[0] * w, base[1] / w],
            lift,
            bend: (self.pos.velocity / 1800.0).clamp(-0.35, 0.35),
            moving,
        }
    }
}

/// A button's springs, kept from frame to frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Press {
    press: Spring,
    hover: Spring,
    pull: [Spring; 2],
    /// Seconds a press still counts after a quick tap lets go, so a tap
    /// plays a whole pulse.
    tap: f32,
    was: bool,
}

/// What a button looks like this frame, as changes to its rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressFrame {
    /// How much wider and taller it is: [w, h] in pixels.
    pub grow: [f32; 2],
    /// How far its centre moves after the pointer. With `grow`, the edge
    /// pulled goes with the pointer and the far one nearly stays.
    pub shift: [f32; 2],
    /// 0 to 1: how pressed. Its light and shadow follow this.
    pub amount: f32,
    /// 0 to 1: how lit by the pointer over it.
    pub lit: f32,
    /// Leans the light after a sideways pull.
    pub bend: f32,
    pub moving: bool,
}

/// How long a tap counts as held: most of the swell's way up.
const TAP_HOLD: f32 = 0.1;
/// How much of a pull the far edge gives: it nearly stays.
const FAR: f32 = 0.12;

impl Press {
    /// One frame of a button `size` big: `held` since a press, the pointer
    /// `pulled` this far from where it went down, `inside` it or not.
    pub fn step(
        &mut self,
        held: bool,
        inside: bool,
        pulled: [f32; 2],
        size: [f32; 2],
        dt: f32,
    ) -> PressFrame {
        let still = reduced();
        if held && !self.was {
            self.tap = TAP_HOLD;
        }
        self.was = held;
        self.tap = (self.tap - dt).max(0.0);
        let down = held || self.tap > 0.0;
        let short = size[0].min(size[1]);
        // Follows the hand one to one at first, then holds back: never
        // further than a little over its own short side.
        let lim = (short * 1.2).clamp(20.0, 72.0);
        let pull = match held && !still {
            true => pulled.map(|d| rubber_band(d / 0.55, lim)),
            false => [0.0; 2],
        };
        let goal = match (down, held && !inside) {
            (false, _) => 0.0,
            // Dragged off it: half pressed, as if it may still be let go on.
            (true, true) => 0.55,
            (true, false) => 1.0,
        };
        let tuning = match down {
            true => Tuning { response: 0.24, damping: 0.78 },
            false => Tuning { response: 0.40, damping: 0.80 },
        };
        // Tight under the hand; let go, it snaps back and wobbles.
        let pulling = match held {
            true => Tuning { response: 0.14, damping: 0.8 },
            false => Tuning { response: 0.38, damping: 0.42 },
        };
        let mut moving = self.press.step(goal, tuning, dt) | (self.tap > 0.0);
        let over = f32::from(u8::from(inside || held));
        moving |= self.hover.step(over, Tuning { response: 0.18, damping: 0.6 }, dt);
        for (spring, to) in self.pull.iter_mut().zip(pull) {
            moving |= spring.step(to, pulling, dt);
        }
        let (amount, lit) = (self.press.value, self.hover.value.clamp(0.0, 1.0));
        if still {
            let amount = amount.clamp(0.0, 1.0);
            return PressFrame { grow: [0.0; 2], shift: [0.0; 2], amount, lit, bend: 0.0, moving };
        }
        let swell = (short * 0.06).clamp(2.0, 4.0) * self.hover.value;
        let grow = swell * (1.0 - amount.clamp(0.0, 1.0)) + (short * 0.16).min(7.0) * amount;
        let [px, py] = self.pull.map(|s| s.value);
        // Thinner across a pull, at most 3 px a side.
        let thin = |across: f32| (across.abs() * 0.15).min(6.0);
        PressFrame {
            grow: [
                grow + px.abs() * (1.0 - FAR) - thin(py),
                grow + py.abs() * (1.0 - FAR) - thin(px),
            ],
            shift: [px, py].map(|p| p * (1.0 + FAR) / 2.0),
            amount,
            lit,
            bend: (px * 0.012).clamp(-0.35, 0.35),
            moving,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 120.0;
    const REST: [f32; 2] = [36.0, 24.0];
    const LIFTED: [f32; 2] = [52.0, 35.0];

    fn run(thumb: &mut Thumb, target: f32, held: bool, frames: usize) -> Vec<ThumbFrame> {
        (0..frames).map(|_| thumb.step(target, HOME, held, REST, LIFTED, DT)).collect()
    }

    #[test]
    fn a_held_thumb_swells_and_settles_back_when_let_go() {
        let mut thumb = Thumb::new(0.0);
        let held = run(&mut thumb, 0.0, true, 120);
        let top = held.last().unwrap();
        assert!(top.size[0] > 50.0 && top.size[1] > 33.0, "lifted: {top:?}");
        let gone = run(&mut thumb, 0.0, false, 240);
        let rest = gone.last().unwrap();
        assert_eq!((rest.size, rest.moving), (REST, false), "back to rest and still");
    }

    #[test]
    fn a_hop_stretches_along_the_way_and_lands_round() {
        let mut thumb = Thumb::new(0.0);
        thumb.hop();
        let trip = run(&mut thumb, 200.0, false, 300);
        let widest = trip.iter().map(|f| f.size[0] / f.size[1]).fold(0.0, f32::max);
        assert!(widest > REST[0] / REST[1] * 1.15, "stretched on the way: {widest}");
        assert!(trip.iter().any(|f| f.lift > 0.5), "in the air on the way");
        let end = trip.last().unwrap();
        assert_eq!((end.at, end.size, end.moving), (200.0, REST, false));
    }

    #[test]
    fn a_pulled_press_stretches_after_the_pointer_from_a_far_edge_that_stays() {
        let mut press = Press::default();
        let size = [80.0, 36.0];
        let held: Vec<_> = (0..60).map(|_| press.step(true, true, [40.0, 0.0], size, DT)).collect();
        let f = held.last().unwrap();
        let (near, far) = (f.shift[0] + f.grow[0] / 2.0, f.shift[0] - f.grow[0] / 2.0);
        assert!(near > 18.0 && near < 40.0, "follows, held back: {f:?}");
        assert!(far.abs() < 6.0, "the far edge nearly stays: {far}");
        assert!(f.grow[1] > 0.0 && f.grow[1] < f.grow[0], "thinner across: {f:?}");
        let far_off = press.step(true, false, [4000.0, 0.0], size, DT);
        assert!(far_off.shift[0] + far_off.grow[0] / 2.0 < 60.0, "never torn away");
        let gone: Vec<_> =
            (0..360).map(|_| press.step(false, false, [40.0, 0.0], size, DT)).collect();
        assert!(gone.iter().any(|f| f.shift[0] < -0.5), "wobbles past rest");
        let end = gone.last().unwrap();
        assert_eq!((end.grow, end.shift, end.lit, end.moving), ([0.0; 2], [0.0; 2], 0.0, false));
    }

    #[test]
    fn a_tap_of_one_frame_still_plays_most_of_a_press() {
        let mut press = Press::default();
        let size = [80.0, 36.0];
        press.step(true, true, [0.0; 2], size, DT);
        let after: Vec<_> =
            (0..360).map(|_| press.step(false, false, [0.0; 2], size, DT)).collect();
        let most = after.iter().map(|f| f.amount).fold(0.0, f32::max);
        assert!(most > 0.6, "a tap shows: {most}");
        assert!(!after.last().unwrap().moving, "and rests");
    }

    #[test]
    fn the_pointer_over_it_swells_it_a_little() {
        let mut press = Press::default();
        let over: Vec<_> =
            (0..120).map(|_| press.step(false, true, [0.0; 2], [80.0, 36.0], DT)).collect();
        let f = over.last().unwrap();
        assert!(f.grow[0] > 1.5 && f.grow[0] < 5.0 && f.lit > 0.99, "{f:?}");
    }
}
