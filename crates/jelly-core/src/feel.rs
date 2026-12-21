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
    pull: [Spring; 2],
}

/// What a pressed button looks like this frame, as changes to its rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressFrame {
    /// How much wider and taller it is: [w, h] in pixels.
    pub grow: [f32; 2],
    /// How far its centre moves after the pointer.
    pub shift: [f32; 2],
    /// 0 to 1: how pressed. Its light and shadow follow this.
    pub amount: f32,
    /// Leans the light after a sideways pull.
    pub bend: f32,
    pub moving: bool,
}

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
        let lim = (size[1] * 0.42).clamp(8.0, 18.0);
        let pull = match held && !still {
            true => pulled.map(|d| rubber_band(d, lim)),
            false => [0.0; 2],
        };
        let goal = match (held, inside) {
            (false, _) => 0.0,
            (true, true) => 1.0,
            // Dragged off it: half pressed, as if it may still be let go on.
            (true, false) => 0.55,
        };
        let tuning = match held {
            true => Tuning { response: 0.24, damping: 0.78 },
            false => Tuning { response: 0.40, damping: 0.80 },
        };
        let pulling = Tuning { response: if held { 0.16 } else { 0.42 }, damping: 0.62 };
        let mut moving = self.press.step(goal, tuning, dt);
        for (spring, to) in self.pull.iter_mut().zip(pull) {
            moving |= spring.step(to, pulling, dt);
        }
        if still {
            return PressFrame {
                grow: [0.0; 2],
                shift: [0.0; 2],
                amount: self.press.value.clamp(0.0, 1.0),
                bend: 0.0,
                moving,
            };
        }
        let grow = (size[1] * 0.16).min(7.0) * self.press.value;
        let [px, py] = self.pull.map(|s| s.value);
        PressFrame {
            grow: [
                grow + px.abs() * 0.55 - py.abs() * 0.22,
                grow + py.abs() * 0.55 - px.abs() * 0.22,
            ],
            shift: [px * 0.5, py * 0.5],
            amount: self.press.value,
            bend: px * 0.018,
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
    fn a_press_swells_leans_after_the_pointer_and_springs_back() {
        let mut press = Press::default();
        let size = [80.0, 36.0];
        let held: Vec<_> = (0..60).map(|_| press.step(true, true, [40.0, 0.0], size, DT)).collect();
        let f = held.last().unwrap();
        assert!(f.grow[0] > f.grow[1] && f.grow[1] > 0.0, "swells, wider: {f:?}");
        assert!(f.shift[0] > 0.0 && f.shift[0] < 10.0, "leans, held back: {f:?}");
        let gone: Vec<_> =
            (0..240).map(|_| press.step(false, true, [40.0, 0.0], size, DT)).collect();
        let end = gone.last().unwrap();
        assert_eq!((end.grow, end.shift, end.moving), ([0.0; 2], [0.0; 2], false));
    }
}
