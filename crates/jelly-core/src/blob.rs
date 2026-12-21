//! The jelly motion of one piece of glass.

use crate::geom::Rect;
use crate::spring::{Spring, SpringRect, Tuning, reduced, rubber_band};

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
/// How much of a pull the far side gives: it nearly stays. As a button's
/// in `feel::Press`.
const FAR: f32 = 0.12;
/// Tight under the hand; let go, it snaps back and wobbles.
const HELD: Tuning = Tuning { response: 0.14, damping: 0.8 };
const LET_GO: Tuning = Tuning { response: 0.38, damping: 0.42 };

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
    /// How far the hand holding it has moved since it pressed, in pixels.
    pulled: [f32; 2],
    /// Follows `pulled`, rubber-banded, in pixels.
    pull: [Spring; 2],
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
            pulled: [0.0; 2],
            pull: Default::default(),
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
        if !down {
            self.pulled = [0.0; 2];
        }
        std::mem::replace(&mut self.pressed, down) != down
    }

    /// Held down, the hand moved `by` pixels from where it pressed: the
    /// glass stretches after it, held back as by a rubber band, its far
    /// side nearly staying. Not held, nothing. True if it changed.
    pub fn pull(&mut self, by: [f32; 2]) -> bool {
        let by = if self.pressed { by } else { [0.0; 2] };
        std::mem::replace(&mut self.pulled, by) != by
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

        // Follows the hand one to one at first, then holds back: never
        // further than a little over its own short side.
        let limit = (self.target.w.min(self.target.h) * 1.2).clamp(20.0, 72.0);
        let held = self.pressed && self.jelly > 0.0 && !reduced();
        let (goal, tuning) = match held {
            true => (self.pulled.map(|d| rubber_band(d / 0.55, limit)), HELD),
            false => ([0.0; 2], LET_GO.with_jelly(self.jelly)),
        };
        for (spring, goal) in self.pull.iter_mut().zip(goal) {
            moving |= spring.step(goal, tuning, dt);
        }

        // Moving stretches it a little; a tug can pull it further.
        for (spring, lean) in self.stretch.iter_mut().zip(lean(velocity, self.jelly)) {
            moving |= spring.step(lean / STRETCH_UNIT, Tuning::PRESS, dt);
        }
        moving
    }

    pub fn shape(&self) -> GlassShape {
        self.shaped(self.pull.map(|s| s.value))
    }

    /// Its shape as if no hand pulled it: what it holds fits by this.
    pub fn unpulled(&self) -> GlassShape {
        self.shaped([0.0; 2])
    }

    fn shaped(&self, [px, py]: [f32; 2]) -> GlassShape {
        let rect = self.rect.rect();
        // A press takes a few pixels off every side, more off long ones.
        let give = |side: f32| (side * 0.5 - (side * 0.04).min(DENT) * self.dent.value).max(0.5);
        // Longer along a pull, the edge pulled going with the hand; thinner
        // across it, at most 3 pixels a side.
        let thin = |across: f32| (across.abs() * 0.075).min(3.0);
        let along = |p: f32, across: f32| p.abs() * (1.0 - FAR) / 2.0 - thin(across);
        let half =
            [(give(rect.w) + along(px, py)).max(0.5), (give(rect.h) + along(py, px)).max(0.5)];
        let [cx, cy] = rect.center();
        let center = [cx + px * (1.0 + FAR) / 2.0, cy + py * (1.0 + FAR) / 2.0];
        let short = half[0].min(half[1]);
        let most = MAX_WOBBLE.min(short * 0.2);
        GlassShape {
            center,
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

    /// Steps until it rests, never longer than two seconds.
    fn rest(blob: &mut Blob) -> Vec<GlassShape> {
        let mut frames = Vec::new();
        while blob.step(DT) {
            frames.push(blob.shape());
            assert!(frames.len() < 330, "never came to rest");
        }
        frames
    }

    #[test]
    fn held_and_pulled_it_stretches_after_the_hand_and_snaps_back_when_let_go() {
        let mut blob = Blob::new(PILL, 22.0, 1.0);
        assert!(!blob.pull([30.0, 0.0]), "not held, a pull is nothing");
        blob.press(true);
        assert!(blob.pull([0.0, 30.0]));
        let held = rest(&mut blob);
        assert!(!held.is_empty() && !blob.step(DT), "rests while held still");
        let f = blob.shape();
        let (near, far) = (f.center[1] + f.half[1], f.center[1] - f.half[1]);
        let bottom = PILL.y + PILL.h;
        assert!(near - bottom > 12.0 && near - bottom < 30.0, "follows, held back: {f:?}");
        assert!(far - PILL.y < 6.0, "the far side nearly stays: {far}");
        assert!(f.half[0] < PILL.w / 2.0, "thinner across: {f:?}");
        assert!(blob.unpulled().half[1] < PILL.h / 2.0, "unpulled, only the dent");
        // However far the hand goes, it never comes off.
        blob.pull([0.0, 4000.0]);
        let limit = PILL.h * 1.2;
        for f in rest(&mut blob) {
            assert!(f.center[1] + f.half[1] - bottom < limit, "past its limit: {f:?}");
        }
        blob.press(false);
        let gone = rest(&mut blob);
        assert!(gone.iter().any(|f| f.center[1] < PILL.center()[1] - 0.5), "wobbles past rest");
        assert_eq!(blob.shape(), Blob::new(PILL, 22.0, 1.0).shape(), "exactly at rest");
    }

    #[test]
    fn calm_jelly_is_not_pulled() {
        let mut blob = Blob::new(PILL, 22.0, 0.0);
        blob.press(true);
        blob.pull([0.0, 40.0]);
        rest(&mut blob);
        let f = blob.shape();
        assert_eq!(f.center, PILL.center(), "dented, never pulled");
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
