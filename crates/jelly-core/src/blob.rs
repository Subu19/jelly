//! The jelly motion of one piece of glass.

use crate::geom::Rect;
use crate::spring::{Spring, SpringRect, Tuning};

/// What the glass shader draws. `stretch` is a direction times an amount:
/// the shape grows by `1 + s` along it and by `1 / (1 + s)` across it, which
/// keeps its area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlassShape {
    pub center: [f32; 2],
    pub half: [f32; 2],
    pub radius: f32,
    pub stretch: [f32; 2],
    /// Height of the ripple in the outline, in pixels.
    pub wobble: f32,
    /// How far it reaches to merge with the shapes before it, in pixels:
    /// the width of the neck between drops. 0 uses the element's own.
    pub fuse: f32,
}

/// How text and icons on the glass move with it. They never ripple, so they
/// stay readable.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContentTransform {
    pub center: [f32; 2],
    pub stretch: [f32; 2],
}

const MAX_STRETCH: f32 = 0.06;
/// The most it ever stretches, as when something is pulled out of it.
const MOST_STRETCH: f32 = 0.18;
const MAX_WOBBLE: f32 = 2.0;
/// Speed in pixels per second at which the stretch reaches its limit.
const FULL_STRETCH_SPEED: f32 = 4000.0;
/// Ripple speed gained per unit of speed lost while slowing down.
const WOBBLE_KICK: f32 = 0.12;
const WOBBLE: Tuning = Tuning { response: 0.28, damping: 0.5 };
/// The springs stop within 0.002 of their target. These units make that an
/// invisible error: stretch in percent, ripple in steps of 20 pixels.
const STRETCH_UNIT: f32 = 0.01;
const WOBBLE_UNIT: f32 = 20.0;
/// How hard something pulled out of it stretches it, and tearing off
/// shakes it.
const TUG: f32 = 3.4;
const JOLT: f32 = 3.0;
/// The most a press takes off each side, in pixels.
const DENT: f32 = 6.0;

/// A pane of glass held by a hand `pull` pixels from where it lies, as a
/// finger holds a drop of jelly: the glass stays, a second, a little smaller
/// drop of it follows the hand, and the two are fused into one with a neck.
/// The neck grows as the pull does, so a pull of nothing is the glass as it
/// was, and no more than a short side's reach is ever drawn.
pub fn pulled(shape: GlassShape, pull: [f32; 2]) -> Vec<GlassShape> {
    let length = pull[0].hypot(pull[1]);
    let short = shape.half[0].min(shape.half[1]);
    if !length.is_finite() || length < 0.5 {
        return vec![shape];
    }
    // 0 to 1 over the first half of a short side: the neck is there at once
    // once it is a pull, but never swells the glass at a touch.
    let ease = (length / (short * 0.5)).min(1.0);
    let ease = ease * ease * (3.0 - 2.0 * ease);
    // The head goes no further than two short sides: a rubber band's end.
    let reach = length.min(short * 4.0) / length;
    let head_size = 0.86;
    let head = GlassShape {
        center: [shape.center[0] + pull[0] * reach, shape.center[1] + pull[1] * reach],
        half: shape.half.map(|h| (h * head_size).max(0.5)),
        radius: (shape.radius * head_size).min(short * head_size),
        fuse: short * 1.1 * ease,
        ..shape
    };
    // The body gives a little, across the pull, as it is drawn out.
    let across = 1.0 - 0.1 * ease;
    let (dx, dy) = (pull[0] / length, pull[1] / length);
    let body = GlassShape {
        half: [
            shape.half[0] * (1.0 - (1.0 - across) * dy.abs()),
            shape.half[1] * (1.0 - (1.0 - across) * dx.abs()),
        ],
        ..shape
    };
    vec![body, head]
}

/// The outline of a pane of glass held by a hand, as `n` points round it,
/// from the pane's middle: what [`pulled`] draws, for a fill drawn in the
/// shell (a button's body) and not by the compositor. The two drops are
/// joined with a polynomial smooth minimum as far as `fuse` reaches.
pub fn pulled_outline(shape: GlassShape, pull: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    let drops = pulled(shape, pull);
    let box_at = |p: [f32; 2], s: &GlassShape| {
        let r = s.radius.min(s.half[0]).min(s.half[1]);
        let q = [
            (p[0] - s.center[0]).abs() - (s.half[0] - r),
            (p[1] - s.center[1]).abs() - (s.half[1] - r),
        ];
        q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0) - r
    };
    let dist = |p: [f32; 2]| {
        drops.iter().fold(f32::MAX, |d, s| {
            let b = box_at(p, s);
            if d == f32::MAX || s.fuse <= 0.0 {
                return d.min(b);
            }
            let h = (s.fuse - (d - b).abs()).max(0.0) / s.fuse;
            d.min(b) - h * h * s.fuse * 0.25
        })
    };
    let reach = drops
        .iter()
        .map(|s| s.center[0].abs().max(s.center[1].abs()) + s.half[0].max(s.half[1]))
        .fold(0.0, f32::max);
    let from = shape.center;
    (0..n.max(3))
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n.max(3) as f32;
            let u = [a.cos(), a.sin()];
            let (mut near, mut far) = (0.0, reach + 2.0 + from[0].abs().max(from[1].abs()));
            for _ in 0..18 {
                let t = (near + far) / 2.0;
                match dist([from[0] + u[0] * t, from[1] + u[1] * t]) <= 0.0 {
                    true => near = t,
                    false => far = t,
                }
            }
            [u[0] * near, u[1] * near]
        })
        .collect()
}

/// How far glass moving at `velocity` (pixels per second) leans into its
/// motion: what a blob's stretch settles on. For glass that moves on other
/// springs, as a window going back into the island, to move like a blob.
pub fn lean(velocity: [f32; 2], jelly: f32) -> [f32; 2] {
    let pull = MAX_STRETCH / FULL_STRETCH_SPEED * jelly.clamp(0.0, 1.0);
    let fast = velocity[0].hypot(velocity[1]) * pull;
    let calm = (MAX_STRETCH / fast.max(MAX_STRETCH)).min(1.0);
    velocity.map(|v| v * pull * calm)
}

#[derive(Clone, Copy, Debug)]
pub struct Blob {
    rect: SpringRect,
    target: Rect,
    radius: Spring,
    target_radius: f32,
    stretch: [Spring; 2],
    wobble: Spring,
    /// 1 while a finger or button holds it down.
    dent: Spring,
    pressed: bool,
    jelly: f32,
}

impl Blob {
    /// `jelly` runs from 0 (no stretch, ripple or overshoot) to 1.
    pub fn new(rect: Rect, radius: f32, jelly: f32) -> Self {
        Self {
            rect: SpringRect::new(rect),
            target: rect,
            radius: Spring::new(radius),
            target_radius: radius,
            stretch: Default::default(),
            wobble: Spring::default(),
            dent: Spring::default(),
            pressed: false,
            jelly: jelly.clamp(0.0, 1.0),
        }
    }

    /// Is where it should be, at once.
    pub fn settle(&mut self) {
        *self = Blob::new(self.target, self.target_radius, self.jelly);
    }

    /// Held down, it gives a little; let go, it springs back.
    /// True if it changed.
    pub fn press(&mut self, down: bool) -> bool {
        std::mem::replace(&mut self.pressed, down) != down
    }

    /// Something is pulled out of it toward `toward` (a direction): it
    /// stretches that way, then springs back.
    pub fn tug(&mut self, toward: [f32; 2]) {
        let length = toward[0].hypot(toward[1]);
        if length < 1e-3 {
            return;
        }
        for (spring, d) in self.stretch.iter_mut().zip(toward) {
            spring.velocity += d / length * TUG * self.jelly / STRETCH_UNIT;
        }
    }

    /// Something tore off it: it wobbles.
    pub fn jolt(&mut self) {
        self.wobble.velocity += JOLT * self.jelly;
    }

    pub fn retarget(&mut self, rect: Rect, radius: f32) {
        self.target = rect;
        self.target_radius = radius;
    }

    /// Moves by `dt` seconds. Returns `true` while anything still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let speed = |v: [f32; 2]| v[0].hypot(v[1]);
        // Like the island of a phone: it moves with a soft settle, and its
        // size never dips below what it holds.
        // Opening is a quick spring with a little overshoot; closing is a
        // shorter ease that never dips below what it holds.
        let now = self.rect.rect();
        let grows = self.target.w * self.target.h > now.w * now.h;
        let (center, size) = if grows {
            let open = Tuning { response: 0.34, damping: 0.78 }.with_jelly(self.jelly);
            (open, open)
        } else {
            (Tuning { response: 0.22, damping: 1.0 }, Tuning { response: 0.22, damping: 1.0 })
        };

        let before = speed(self.rect.velocity());
        let mut moving = self.rect.step(self.target, center, size, dt);
        moving |= self.radius.step(self.target_radius, center, dt);

        let velocity = self.rect.velocity();
        let lost = (before - speed(velocity)).max(0.0);
        self.wobble.velocity += lost * WOBBLE_KICK * self.jelly / WOBBLE_UNIT;
        moving |= self.wobble.step(0.0, WOBBLE, dt);

        let dent = Tuning { response: 0.3, damping: 0.45 }.with_jelly(self.jelly);
        moving |= self.dent.step(f32::from(u8::from(self.pressed)), dent, dt);

        // Moving stretches it a little; a tug can pull it further.
        for (spring, lean) in self.stretch.iter_mut().zip(lean(velocity, self.jelly)) {
            moving |= spring.step(lean / STRETCH_UNIT, Tuning::PRESS, dt);
        }
        moving
    }

    pub fn shape(&self) -> GlassShape {
        let rect = self.rect.rect();
        // A press takes a few pixels off every side, more off long ones.
        let give = |side: f32| (side * 0.5 - (side * 0.04).min(DENT) * self.dent.value).max(0.5);
        let half = [give(rect.w), give(rect.h)];
        let short = half[0].min(half[1]);
        let most = MAX_WOBBLE.min(short * 0.2);
        GlassShape {
            center: rect.center(),
            half,
            radius: self.radius.value.clamp(0.0, short),
            stretch: self.stretch(),
            wobble: (self.wobble.value * WOBBLE_UNIT).clamp(-most, most),
            fuse: 0.0,
        }
    }

    pub fn content(&self) -> ContentTransform {
        ContentTransform { center: self.rect.rect().center(), stretch: self.stretch() }
    }

    fn stretch(&self) -> [f32; 2] {
        let s = self.stretch.map(|s| s.value * STRETCH_UNIT);
        let scale = (MOST_STRETCH / s[0].hypot(s[1]).max(MOST_STRETCH)).min(1.0);
        s.map(|s| s * scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_glass_leans_into_its_motion_and_never_too_far() {
        assert_eq!(lean([0.0, 0.0], 1.0), [0.0, 0.0]);
        assert_eq!(lean([900.0, -400.0], 0.0), [0.0, 0.0], "no jelly, no lean");
        let [x, y] = lean([2000.0, 0.0], 1.0);
        assert!(x > 0.0 && x < MAX_STRETCH && y == 0.0, "{x} {y}");
        let [x, y] = lean([-90000.0, 90000.0], 1.0);
        assert!(x < 0.0 && y > 0.0 && x.hypot(y) <= MAX_STRETCH + 1e-4, "{x} {y}");
    }

    const PILL: Rect = Rect { x: 1100.0, y: 8.0, w: 360.0, h: 44.0 };
    const LAUNCHER: Rect = Rect { x: 960.0, y: 8.0, w: 640.0, h: 420.0 };
    const DT: f32 = 1.0 / 165.0;

    #[test]
    fn a_press_dents_it_and_it_springs_back() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        assert!(!blob.press(false), "letting go of nothing changes nothing");
        assert!(blob.press(true));
        for _ in 0..50 {
            blob.step(DT);
        }
        let [w, h] = blob.shape().half;
        assert!(w < PILL.w / 2.0 - 1.0 && h < PILL.h / 2.0 - 1.0, "dented: {w} {h}");
        assert!(h > PILL.h / 2.0 - 4.0, "only a little: {h}");
        blob.press(false);
        let mut widest = 0f32;
        while blob.step(DT) {
            widest = widest.max(blob.shape().half[1]);
        }
        assert!(widest > PILL.h / 2.0, "it bounces back past its size");
        assert_eq!(blob.shape().half, [PILL.w / 2.0, PILL.h / 2.0]);
    }

    #[test]
    fn a_tug_stretches_it_toward_the_drop_and_it_springs_back() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        blob.tug([0.0, 1.0]);
        let mut most = 0f32;
        while blob.step(DT) {
            let [sx, sy] = blob.shape().stretch;
            assert!(sx.abs() < 1e-3, "only along the pull: {sx}");
            most = most.max(sy.abs());
        }
        assert!(most > 0.08 && most <= 0.18, "it stretches a lot, within reason: {most}");
        assert_eq!(blob.shape().stretch, [0.0, 0.0], "and rests");
        assert_eq!(blob.shape().half, [PILL.w / 2.0, PILL.h / 2.0]);
    }

    #[test]
    fn a_jolt_wobbles_it_and_calm_jelly_does_neither() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        blob.jolt();
        let mut most = 0f32;
        while blob.step(DT) {
            most = most.max(blob.shape().wobble.abs());
        }
        assert!(most > 1.0, "it wobbles: {most}");
        let mut calm = Blob::new(PILL, 22.0, 0.0);
        calm.tug([1.0, 0.0]);
        calm.jolt();
        assert!(!calm.step(DT), "no jelly, no motion");
    }

    /// Moves a blob to `to` and returns every frame until it rests.
    fn run(from: Rect, to: Rect, jelly: f32) -> (Vec<GlassShape>, Blob) {
        let mut blob = Blob::new(from, 22.0, jelly);
        blob.retarget(to, 28.0);
        let mut frames = Vec::new();
        while blob.step(DT) {
            frames.push(blob.shape());
            assert!(frames.len() < 1000, "never came to rest");
        }
        frames.push(blob.shape());
        (frames, blob)
    }

    fn length(v: [f32; 2]) -> f32 {
        v[0].hypot(v[1])
    }

    #[test]
    fn stretch_is_capped() {
        let far = Rect { x: PILL.x + 2000.0, ..PILL };
        let (frames, _) = run(PILL, far, 1.0);
        let most = frames.iter().map(|f| length(f.stretch)).fold(0.0, f32::max);
        assert!(most <= 0.06 + 1e-6, "{most}");
        assert!(most > 0.04, "a fast move should stretch visibly, got {most}");
        assert!(frames[20].stretch[0].abs() > frames[20].stretch[1].abs() * 10.0);
    }

    #[test]
    fn settles_softly() {
        let (frames, _) = run(PILL, LAUNCHER, 1.0);
        let signs: Vec<bool> =
            frames.iter().filter(|f| f.wobble.abs() > 0.05).map(|f| f.wobble > 0.0).collect();
        let flips = signs.windows(2).filter(|s| s[0] != s[1]).count();
        // At most once there and back: more looks like it will not stop.
        assert!(flips <= 2, "{flips} flips");
        let most = frames.iter().map(|f| f.wobble.abs()).fold(0.0, f32::max);
        assert!(most <= 2.0, "{most}");
    }

    #[test]
    fn comes_to_rest() {
        let far = Rect { x: PILL.x + 2000.0, ..LAUNCHER };
        for to in [LAUNCHER, far] {
            let (frames, mut blob) = run(PILL, to, 1.0);
            assert!(frames.len() as f32 * DT < 1.5, "took {} s", frames.len() as f32 * DT);
            let end = blob.shape();
            assert_eq!((end.stretch, end.wobble), ([0.0, 0.0], 0.0));
            assert_eq!((end.center, end.half), (to.center(), [to.w * 0.5, to.h * 0.5]));
            assert_eq!(end.radius, 28.0);
            assert!(!blob.step(DT), "stays at rest");
        }
    }

    #[test]
    fn jelly_zero_is_calm() {
        let (frames, _) = run(PILL, LAUNCHER, 0.0);
        assert!(frames.len() > 10);
        for f in frames {
            assert_eq!((f.stretch, f.wobble), ([0.0, 0.0], 0.0));
            assert!(f.half[0] <= 320.01 && f.half[1] <= 210.01, "overshoot: {f:?}");
        }
    }

    #[test]
    fn shrinking_never_goes_below_its_size() {
        // The launcher closes into the pill: the pill's text must always fit.
        let (frames, _) = run(LAUNCHER, PILL, 1.0);
        for f in frames {
            assert!(f.half[0] >= PILL.w / 2.0 - 0.5, "too narrow: {f:?}");
            assert!(f.half[1] >= PILL.h / 2.0 - 0.5, "too low: {f:?}");
        }
    }

    #[test]
    fn opens_with_a_spring_and_closes_smoothly() {
        let (open, _) = run(PILL, LAUNCHER, 1.0);
        let widest = open.iter().map(|f| f.half[0] * 2.0).fold(0.0, f32::max);
        let over = widest - LAUNCHER.w;
        assert!(over > 2.0 && over < LAUNCHER.w * 0.04, "a small overshoot: {over}");
        let (close, _) = run(LAUNCHER, PILL, 1.0);
        // When it looks done: within a pixel of its size.
        let done = |frames: &[GlassShape], to: Rect| {
            let near = |f: &GlassShape| (f.half[0] * 2.0 - to.w).abs() < 1.0;
            frames.iter().rposition(|f| !near(f)).map_or(0, |at| at + 1) as f32 / 165.0
        };
        let (opened, closed) = (done(&open, LAUNCHER), done(&close, PILL));
        assert!(closed < opened, "closing is quicker: {closed} {opened}");
        assert!(closed < 0.3 && opened < 0.5, "and short: {closed} {opened}");
    }

    #[test]
    fn size_stays_positive() {
        let dot = Rect { x: 1280.0, y: 8.0, w: 1.0, h: 1.0 };
        for f in run(LAUNCHER, dot, 1.0).0 {
            assert!(f.half[0] > 0.0 && f.half[1] > 0.0, "{f:?}");
            assert!(f.radius >= 0.0 && f.radius <= f.half[0].min(f.half[1]), "{f:?}");
        }
    }

    #[test]
    fn survives_suspend_mid_flight() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        blob.retarget(LAUNCHER, 28.0);
        for _ in 0..20 {
            blob.step(DT);
        }
        blob.step(3600.0);
        let f = blob.shape();
        assert!((f.center[1] - 218.0).abs() < 1.0);
        assert!(length(f.stretch) <= 0.18 && f.wobble.abs() <= 8.0, "{f:?}");
    }

    #[test]
    fn content_rides_without_the_ripple() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        blob.retarget(LAUNCHER, 28.0);
        for _ in 0..20 {
            blob.step(DT);
        }
        let (shape, content) = (blob.shape(), blob.content());
        assert_eq!((content.center, content.stretch), (shape.center, shape.stretch));
        assert!(length(content.stretch) > 0.0);
    }
}

#[cfg(test)]
mod pulled_tests {
    use super::*;

    fn bead() -> GlassShape {
        GlassShape { center: [100.0, 50.0], half: [20.0, 14.0], radius: 14.0, ..Default::default() }
    }

    #[test]
    fn no_pull_is_the_glass_as_it_was() {
        assert_eq!(pulled(bead(), [0.0, 0.0]), vec![bead()]);
        assert_eq!(pulled(bead(), [f32::NAN, 0.0]), vec![bead()], "not a number is no pull");
    }

    #[test]
    fn a_pull_is_a_smaller_drop_after_the_hand_fused_to_the_glass_that_stays() {
        let shapes = pulled(bead(), [30.0, 0.0]);
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].center, [100.0, 50.0], "the glass stays");
        let head = shapes[1];
        assert_eq!(head.center, [130.0, 50.0], "the drop follows the hand");
        assert!(head.half[0] < 20.0 && head.fuse > 10.0, "smaller, with a neck: {head:?}");
        assert!(shapes[0].half[1] < 14.0 && shapes[0].half[0] == 20.0, "thinner across the pull");
    }

    #[test]
    fn the_neck_grows_from_nothing_so_a_touch_does_not_swell_the_glass() {
        let fuse = |d: f32| pulled(bead(), [d, 0.0]).get(1).map_or(0.0, |s| s.fuse);
        assert!(fuse(0.6) < 1.0, "{}", fuse(0.6));
        assert!(fuse(2.0) < fuse(6.0) && fuse(6.0) <= fuse(40.0));
    }

    #[test]
    fn the_drop_never_goes_past_a_rubber_bands_end() {
        let head = pulled(bead(), [900.0, 0.0])[1];
        assert!(head.center[0] - 100.0 <= 14.0 * 4.0 + 0.01, "{}", head.center[0]);
    }

    #[test]
    fn the_outline_of_no_pull_is_the_rounded_box_and_a_pull_reaches_out_after_the_hand() {
        let shape = GlassShape {
            center: [0.0, 0.0],
            half: [40.0, 18.0],
            radius: 18.0,
            ..Default::default()
        };
        let at = |o: &[[f32; 2]], a: usize, n: usize| o[a * o.len() / n];
        let rest = pulled_outline(shape, [0.0, 0.0], 72);
        assert!((at(&rest, 0, 4)[0] - 40.0).abs() < 0.5, "right end: {:?}", at(&rest, 0, 4));
        assert!((at(&rest, 1, 4)[1] - 18.0).abs() < 0.5, "bottom: {:?}", at(&rest, 1, 4));
        let drawn = pulled_outline(shape, [30.0, 0.0], 72);
        assert!(at(&drawn, 0, 4)[0] > 55.0, "reaches after the hand: {:?}", at(&drawn, 0, 4));
        assert!(at(&drawn, 2, 4)[0] > -41.0, "the far side stays: {:?}", at(&drawn, 2, 4));
    }
}
