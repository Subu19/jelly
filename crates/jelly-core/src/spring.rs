//! Springs. Everything that moves runs on one, so any motion can be
//! interrupted or retargeted without a jump.
//!
//! Derived from rust-glass (see NOTICE).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::geom::Rect;

/// How a spring moves. `response` is the period of the undamped spring in
/// seconds. `damping` is the damping ratio: 1 arrives without overshoot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub response: f32,
    pub damping: f32,
}

impl Tuning {
    pub const SNAP: Tuning = Tuning { response: 0.22, damping: 1.0 };
    pub const SMOOTH: Tuning = Tuning { response: 0.38, damping: 0.86 };
    pub const PRESS: Tuning = Tuning { response: 0.36, damping: 0.62 };
    /// A capsule button pressed and let go: the 0.12 s of a press.
    pub const TAP: Tuning = Tuning { response: 0.12, damping: 0.7 };
    pub const BOUNCY: Tuning = Tuning { response: 0.48, damping: 0.68 };

    /// Scales the bounce: 1 keeps this tuning, 0 removes all overshoot.
    pub fn with_jelly(self, jelly: f32) -> Tuning {
        let calm = 1.0 - jelly.clamp(0.0, 1.0);
        Tuning { damping: self.damping + (1.0 - self.damping) * calm, ..self }
    }
}

/// The user's motion: how much quicker every spring is than designed, as
/// `f32` bits, and whether places jump while only fades play. One for the
/// whole program, so the compositor and the shell each set it from the
/// config and every spring follows.
static SPEED: AtomicU32 = AtomicU32::new(0x3f80_0000);
static REDUCED: AtomicBool = AtomicBool::new(false);

/// Sets the user's motion: `speed` 1 is as designed, `reduce` makes shapes
/// jump to where they go (see [`SpringRect::step`]).
pub fn set_motion(speed: f32, reduce: bool) {
    let speed = if speed.is_finite() { speed.clamp(0.25, 4.0) } else { 1.0 };
    SPEED.store(speed.to_bits(), Ordering::Relaxed);
    REDUCED.store(reduce, Ordering::Relaxed);
}

/// Places and sizes jump instead of moving; fades still play.
pub fn reduced() -> bool {
    REDUCED.load(Ordering::Relaxed)
}

/// The period of a spring tuned to `response` at the user's `speed`.
fn quicker(response: f32, speed: f32) -> f32 {
    response / speed
}

/// A value that follows its target like a damped spring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    /// The spring stops once the rest of its motion stays this close to the
    /// target.
    const PRECISION: f32 = 0.002;

    pub fn new(value: f32) -> Self {
        Self { value, velocity: 0.0 }
    }

    /// Moves towards `target` by `dt` seconds. Returns `true` while moving.
    ///
    /// Uses the exact solution of the damped oscillator, so the result does
    /// not depend on the frame rate and a long frame cannot make it unstable.
    pub fn step(&mut self, target: f32, tuning: Tuning, dt: f32) -> bool {
        // A clock that jumps back must not leave the spring broken for good.
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        // Nor may a number that is none: it would stay, and never come to rest.
        if !target.is_finite() {
            return false;
        }
        if !(self.value.is_finite() && self.velocity.is_finite()) {
            *self = Self::new(target);
            return false;
        }
        let speed = f32::from_bits(SPEED.load(Ordering::Relaxed));
        let w = std::f32::consts::TAU / quicker(tuning.response, speed).max(0.01);
        let z = if tuning.damping.is_nan() { 1.0 } else { tuning.damping.clamp(0.05, 1.0) };
        let x0 = self.value - target;
        let v0 = self.velocity;
        // `reach` bounds how far the value can still get from the target.
        let (x, v, reach) = if z > 0.999 {
            let c = v0 + w * x0;
            let e = (-w * dt).exp();
            let (x, v) = ((x0 + c * dt) * e, (v0 - w * c * dt) * e);
            (x, v, x.abs() + (v + w * x).abs() / (std::f32::consts::E * w))
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            let (x, v) = (e * (x0 * c + b * s), e * (v0 * c - (z * w * b + wd * x0) * s));
            (x, v, x.hypot((v + z * w * x) / wd))
        };
        // Far from zero the steps of an f32 are too coarse to get that close.
        if reach < Self::PRECISION.max(target.abs() * 4e-6) {
            *self = Self::new(target);
            return false;
        }
        *self = Self { value: target + x, velocity: v };
        true
    }
}

/// A rectangle whose center and size move on separate springs, which is what
/// makes a shape change look liquid.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpringRect {
    center: [Spring; 2],
    size: [Spring; 2],
}

impl SpringRect {
    pub fn new(rect: Rect) -> Self {
        Self { center: rect.center().map(Spring::new), size: [rect.w, rect.h].map(Spring::new) }
    }

    pub fn step(&mut self, target: Rect, center: Tuning, size: Tuning, dt: f32) -> bool {
        if reduced() {
            *self = Self::new(target);
            return false;
        }
        let [cx, cy] = target.center();
        // `|`, not `||`: every spring has to take its step.
        self.center[0].step(cx, center, dt)
            | self.center[1].step(cy, center, dt)
            | self.size[0].step(target.w, size, dt)
            | self.size[1].step(target.h, size, dt)
    }

    /// Sets how fast the center and the size change, per second, for
    /// something let go in motion.
    pub fn set_velocity(&mut self, center: [f32; 2], size: [f32; 2]) {
        for (spring, v) in
            self.center.iter_mut().chain(&mut self.size).zip(center.into_iter().chain(size))
        {
            spring.velocity = v;
        }
    }

    pub fn rect(&self) -> Rect {
        let (w, h) = (self.size[0].value.max(1.0), self.size[1].value.max(1.0));
        Rect { x: self.center[0].value - w * 0.5, y: self.center[1].value - h * 0.5, w, h }
    }

    /// Rests at `target`: [`SpringRect::step`] would not move it.
    pub fn is_at(&self, target: Rect) -> bool {
        let [x, y] = target.center();
        let springs = self.center.iter().chain(&self.size);
        springs.zip([x, y, target.w, target.h]).all(|(spring, value)| *spring == Spring::new(value))
    }

    /// Velocity of the center, in pixels per second.
    pub fn velocity(&self) -> [f32; 2] {
        self.center.map(|s| s.velocity)
    }
}

/// A knob `w` by `h` on the move: longer the faster it goes, up to `most`
/// longer at speed 1 and above, and as much thinner as keeps its area.
pub fn stretched(w: f32, h: f32, speed: f32, most: f32) -> (f32, f32) {
    let long = w + most * speed.abs().min(1.0);
    (long, w * h / long)
}

/// How far an elastic edge gives when pulled `distance`: less the further,
/// never as far as `limit`. From rust-glass.
pub fn rubber_band(distance: f32, limit: f32) -> f32 {
    let a = distance.abs() * 0.55;
    distance.signum() * (1.0 - 1.0 / (a / limit + 1.0)) * limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_motion_scales_the_period_and_one_is_as_designed() {
        assert_eq!(quicker(0.38, 1.0), 0.38);
        assert_eq!(quicker(0.4, 2.0), 0.2, "snappy is twice as quick");
        assert_eq!(quicker(0.4, 0.5), 0.8, "calm takes twice as long");
    }

    const ALL: [Tuning; 4] = [Tuning::SNAP, Tuning::SMOOTH, Tuning::PRESS, Tuning::BOUNCY];

    #[test]
    fn same_result_at_60_and_240_hz() {
        let run = |dt: f32, n: usize| {
            let mut s = Spring::new(0.0);
            for _ in 0..n {
                s.step(1.0, Tuning::PRESS, dt);
            }
            s.value
        };
        assert!((run(1.0 / 60.0, 12) - run(1.0 / 240.0, 48)).abs() < 1e-3);
    }

    #[test]
    fn settles_exactly() {
        for tuning in ALL {
            let mut s = Spring::new(0.0);
            let mut steps = 0;
            while s.step(1.0, tuning, 1.0 / 165.0) {
                steps += 1;
                assert!(steps < 330, "{tuning:?} still moving after 2 s");
            }
            assert!(steps > 5, "{tuning:?} jumped instead of moving");
            assert_eq!((s.value, s.velocity), (1.0, 0.0));
        }
    }

    #[test]
    fn settles_far_from_zero() {
        for target in [2560.0, 3840.0, 11520.0] {
            for tuning in ALL {
                let mut s = Spring::new(target - 60.0);
                let steps = (0..400).take_while(|_| s.step(target, tuning, 1.0 / 165.0)).count();
                assert!(steps < 400, "{tuning:?} never reaches {target}: {s:?}");
            }
        }
    }

    #[test]
    fn ignores_broken_time_steps() {
        for dt in [-3600.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut spring = Spring::new(0.0);
            spring.step(100.0, Tuning::SMOOTH, 0.05);
            spring.step(100.0, Tuning::SMOOTH, dt);
            assert!((0.0..=110.0).contains(&spring.value), "{dt}: {}", spring.value);
            spring.step(100.0, Tuning::SMOOTH, 3600.0);
            assert_eq!(spring.value, 100.0, "never recovers from {dt}");
        }
    }

    #[test]
    fn survives_suspend() {
        for tuning in ALL {
            let mut s = Spring::new(0.0);
            s.step(100.0, tuning, 3600.0);
            assert!(s.value.is_finite() && s.velocity.is_finite());
            assert!((s.value - 100.0).abs() < 1.0, "{tuning:?} at {}", s.value);
        }
    }

    #[test]
    fn what_is_not_a_number_does_not_stay() {
        let mut s = Spring::new(2.0);
        assert!(!s.step(f32::NAN, Tuning::SMOOTH, 0.01));
        assert!(!s.step(f32::INFINITY, Tuning::SMOOTH, 0.01));
        assert_eq!(s, Spring::new(2.0));
        s.value = f32::NAN;
        assert!(!s.step(1.0, Tuning::SMOOTH, 0.01));
        assert_eq!(s, Spring::new(1.0));
        let wild = Tuning { response: f32::NAN, damping: f32::NAN };
        while s.step(5.0, wild, 0.01) {}
        assert_eq!(s, Spring::new(5.0));
    }

    #[test]
    fn retarget_keeps_velocity() {
        let mut s = Spring::new(0.0);
        for _ in 0..8 {
            s.step(1.0, Tuning::SMOOTH, 1.0 / 120.0);
        }
        let before = s.velocity;
        assert!(before > 1.0);
        s.step(-1.0, Tuning::SMOOTH, 1e-5);
        assert!((s.velocity - before).abs() < before * 0.01);
    }

    #[test]
    fn jelly_zero_never_overshoots() {
        let peak = |tuning: Tuning| {
            let mut s = Spring::new(0.0);
            let mut peak: f32 = 0.0;
            for _ in 0..400 {
                s.step(1.0, tuning, 1.0 / 165.0);
                peak = peak.max(s.value);
            }
            peak
        };
        assert!(peak(Tuning::BOUNCY.with_jelly(0.0)) <= 1.0001);
        assert!(peak(Tuning::BOUNCY.with_jelly(1.0)) > 1.02);
    }

    #[test]
    fn rect_moves_center_and_size_apart() {
        let from = Rect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
        let to = Rect { x: 200.0, y: 0.0, w: 300.0, h: 80.0 };
        let mut r = SpringRect::new(from);
        assert_eq!(r.rect(), from);
        r.step(to, Tuning::SNAP, Tuning::BOUNCY, 1.0 / 60.0);
        assert!(r.velocity()[0] > 0.0);
        while r.step(to, Tuning::SNAP, Tuning::BOUNCY, 1.0 / 60.0) {}
        assert_eq!(r.rect(), to);
        assert_eq!(r.velocity(), [0.0, 0.0]);
    }

    #[test]
    fn a_stretched_knob_keeps_its_area_rests_true_and_stops_at_its_limit() {
        for speed in [-3.0, -0.4, 0.0, 0.25, 1.0, 9.0] {
            let (w, h) = stretched(34.0, 24.0, speed, 6.0);
            assert!((w * h - 34.0 * 24.0).abs() < 1e-3, "{speed}: {w} x {h}");
            assert!((34.0..=40.0).contains(&w), "{speed}: {w}");
        }
        assert_eq!(stretched(34.0, 24.0, 0.0, 6.0), (34.0, 24.0), "still is its own size");
    }

    #[test]
    fn a_pulled_edge_gives_less_and_less_and_never_past_its_limit() {
        assert_eq!(rubber_band(0.0, 14.0), 0.0);
        let near = rubber_band(10.0, 14.0);
        let far = rubber_band(10_000.0, 14.0);
        assert!(near > 0.0 && near < far && far < 14.0, "{near} {far}");
        assert_eq!(rubber_band(-10.0, 14.0), -near);
    }
}
