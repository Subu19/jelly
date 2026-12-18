//! The master blob and the drops that come out of it. A drop starts as a
//! bud inside the master, bulges out on a neck of glass, and the neck snaps
//! once it is pulled far enough, which shakes both. Closed, it flows back,
//! the neck reaches out again, and the master swallows it.

use serde::Deserialize;

use crate::blob::GlassShape;
use crate::geom::Rect;
use crate::spring::{Spring, SpringRect, Tuning};

/// The feel of it, all in one place so it can be tuned live.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GooTuning {
    /// Seconds a drop takes to get there, about.
    pub response: f32,
    /// 1 never overshoots, lower wobbles more.
    pub damping: f32,
    /// How far the neck reaches, in pixels.
    pub neck: f32,
    /// The neck snaps when the gap is this many necks wide.
    pub snap: f32,
    /// Seconds between drops that leave together.
    pub stagger: f32,
    /// How much a snap shakes, in pixels.
    pub shake: f32,
}

impl Default for GooTuning {
    fn default() -> Self {
        GooTuning {
            response: 0.38,
            damping: 0.72,
            neck: 36.0,
            snap: 0.9,
            stagger: 0.035,
            shake: 3.0,
        }
    }
}

impl GooTuning {
    /// Within what still looks like goo, so a slip in the settings cannot
    /// keep the screen drawing for ever.
    pub fn clamped(self) -> Self {
        let d = Self::default();
        let within = |value: f32, most: f32, default: f32| {
            if value.is_nan() { default } else { value.clamp(0.0, most) }
        };
        GooTuning {
            response: within(self.response, 2.0, d.response).max(0.05),
            damping: within(self.damping, 1.0, d.damping).max(0.05),
            neck: within(self.neck, 200.0, d.neck),
            snap: within(self.snap, 4.0, d.snap),
            stagger: within(self.stagger, 0.5, d.stagger),
            shake: within(self.shake, 20.0, d.shake),
        }
    }
}

/// What a point on screen is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Master,
    Drop(u32),
}

pub struct Goo {
    tuning: GooTuning,
    master: Body,
    drops: Vec<Drop>,
}

impl Goo {
    pub fn new(master: Rect, radius: f32, tuning: GooTuning) -> Goo {
        Goo { tuning, master: Body::new(master, radius), drops: Vec::new() }
    }

    pub fn set_tuning(&mut self, tuning: GooTuning) {
        self.tuning = tuning;
    }

    /// Sends the master somewhere else, or changes its size.
    pub fn set_master(&mut self, rect: Rect, radius: f32) {
        (self.master.target, self.master.radius) = (rect, radius);
    }

    /// Takes a drop out to `rect`, or moves one that is out already.
    pub fn open(&mut self, id: u32, rect: Rect, radius: f32) {
        if let Some(drop) = self.drops.iter_mut().find(|d| d.id == id) {
            (drop.body.target, drop.body.radius, drop.leaving) = (rect, radius, false);
            return;
        }
        let leaving = self.drops.iter().filter(|d| !d.snapped && !d.leaving).count();
        let bud = self.bud(rect);
        let mut body = Body::new(bud, radius);
        body.target = rect;
        self.drops.push(Drop {
            id,
            body,
            neck: Spring::new(self.tuning.neck),
            snapped: false,
            leaving: false,
            wait: self.tuning.stagger * leaving as f32,
        });
    }

    /// Where a drop of this size waits inside the master.
    fn bud(&self, rect: Rect) -> Rect {
        let master = self.master.rect.rect();
        let w = rect.w.min(master.w) * BUD;
        let h = rect.h.min(master.h) * BUD;
        let [x, y] = master.center();
        Rect { x: x - w / 2.0, y: y - h / 2.0, w, h }
    }

    /// Lets a drop flow back in.
    pub fn close(&mut self, id: u32) {
        let Some(at) = self.drops.iter().position(|d| d.id == id) else { return };
        let bud = self.bud(self.drops[at].body.target);
        let drop = &mut self.drops[at];
        (drop.body.target, drop.leaving) = (bud, true);
    }

    /// Nothing is out, nor on its way back.
    pub fn is_empty(&self) -> bool {
        self.drops.is_empty()
    }

    pub fn is_open(&self, id: u32) -> bool {
        self.drops.iter().any(|d| d.id == id && !d.leaving)
    }

    /// Moves by `dt` seconds. `true` while anything moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let t = self.tuning;
        let tuning = Tuning { response: t.response, damping: t.damping };
        let mut moving = self.master.step(tuning, dt);
        let master = self.master.rect.rect();
        let mut kick = 0.0;
        self.drops.retain_mut(|drop| {
            // Whatever of the step is left after its wait moves it.
            let dt = dt - drop.wait.max(0.0);
            drop.wait = (-dt).max(0.0);
            if dt <= 0.0 {
                moving = true;
                return true;
            }
            // Going back is a short ease, quicker than coming out.
            let goes = drop.body.step(if drop.leaving { BACK } else { tuning }, dt);
            let gap = gap(master, drop.body.rect.rect());
            let reach = if drop.leaving {
                if gap < t.neck { t.neck } else { REST }
            } else {
                // It lets go when pulled far enough, or once it lands close by.
                let landed = drop.body.distance() < LANDED;
                if !drop.snapped && (gap > t.neck * t.snap || landed) {
                    drop.snapped = true;
                    // Both shake as the neck lets go.
                    drop.body.wobble.velocity += t.shake * SHAKE;
                    kick += t.shake * SHAKE;
                }
                if drop.snapped { REST } else { t.neck }
            };
            let necks = drop.neck.step(reach, NECK, dt);
            moving |= goes || necks;
            // Swallowed once it is back inside.
            !(drop.leaving && drop.body.distance() < LANDED)
        });
        self.master.wobble.velocity += kick;
        moving || kick != 0.0
    }

    /// The master first, then the drops, at most eight in all.
    pub fn shapes(&self) -> Vec<GlassShape> {
        let drops = self.drops.iter().take(MOST - 1);
        let drops = drops.map(|d| d.body.shape(d.neck.value.max(REST)));
        std::iter::once(self.master.shape(0.0)).chain(drops).collect()
    }

    /// What is under a point, by the same fused outline the glass has.
    pub fn hit(&self, at: [f32; 2]) -> Option<Hit> {
        let shapes = self.shapes();
        if field(&shapes, at) >= 0.0 {
            return None;
        }
        let nearest = (0..shapes.len())
            .min_by(|a, b| rounded_box(at, &shapes[*a]).total_cmp(&rounded_box(at, &shapes[*b])))?;
        Some(if nearest == 0 { Hit::Master } else { Hit::Drop(self.drops[nearest - 1].id) })
    }
}

struct Body {
    rect: SpringRect,
    target: Rect,
    radius: f32,
    wobble: Spring,
}

struct Drop {
    id: u32,
    body: Body,
    neck: Spring,
    snapped: bool,
    leaving: bool,
    /// Seconds before it starts out.
    wait: f32,
}

/// Glass shapes the shader takes at once.
const MOST: usize = 8;
/// The neck of a drop at rest, which keeps drops in a row apart.
const REST: f32 = 4.0;
/// A waiting drop is this much of its size, inside the master.
const BUD: f32 = 0.6;
/// Shake speed per pixel of `shake`.
const SHAKE: f32 = 30.0;
/// Pixels from its place at which a drop counts as landed.
const LANDED: f32 = 6.0;
const BACK: Tuning = Tuning { response: 0.22, damping: 1.0 };
const NECK: Tuning = Tuning { response: 0.10, damping: 1.0 };
const WOBBLE: Tuning = Tuning { response: 0.28, damping: 0.5 };

impl Body {
    fn new(rect: Rect, radius: f32) -> Body {
        Body { rect: SpringRect::new(rect), target: rect, radius, wobble: Spring::new(0.0) }
    }

    fn step(&mut self, tuning: Tuning, dt: f32) -> bool {
        let moves = self.rect.step(self.target, tuning, tuning, dt);
        self.wobble.step(0.0, WOBBLE, dt) | moves
    }

    /// How far its center still has to go.
    fn distance(&self) -> f32 {
        let (now, to) = (self.rect.rect().center(), self.target.center());
        (now[0] - to[0]).hypot(now[1] - to[1])
    }

    fn shape(&self, fuse: f32) -> GlassShape {
        let rect = self.rect.rect();
        let half = [rect.w.max(1.0) * 0.5, rect.h.max(1.0) * 0.5];
        let short = half[0].min(half[1]);
        GlassShape {
            center: rect.center(),
            half,
            radius: self.radius.clamp(0.0, short),
            stretch: [0.0; 2],
            wobble: self.wobble.value.clamp(-short * 0.2, short * 0.2),
            fuse,
        }
    }
}

/// Space between two boxes, 0 when they touch or overlap.
fn gap(a: Rect, b: Rect) -> f32 {
    let (ca, cb) = (a.center(), b.center());
    let dx = ((ca[0] - cb[0]).abs() - (a.w + b.w) / 2.0).max(0.0);
    let dy = ((ca[1] - cb[1]).abs() - (a.h + b.h) / 2.0).max(0.0);
    dx.hypot(dy)
}

/// Distance from `p` to a rounded box, below 0 inside.
fn rounded_box(p: [f32; 2], shape: &GlassShape) -> f32 {
    let r = shape.radius.min(shape.half[0]).min(shape.half[1]);
    let q = [0, 1].map(|i| (p[i] - shape.center[i]).abs() - shape.half[i] + r);
    let outside = q[0].max(0.0).hypot(q[1].max(0.0));
    outside + q[0].max(q[1]).min(0.0) - r
}

/// The smooth union the glass shader draws, on the processor.
pub fn field(shapes: &[GlassShape], p: [f32; 2]) -> f32 {
    let mut d = shapes.first().map_or(f32::MAX, |s| rounded_box(p, s));
    for shape in shapes.iter().skip(1) {
        let b = rounded_box(p, shape);
        let k = shape.fuse.max(0.001);
        let t = (0.5 + 0.5 * (b - d) / k).clamp(0.0, 1.0);
        d = b + (d - b) * t - k * t * (1.0 - t);
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 165.0;
    const MASTER: Rect = Rect { x: 100.0, y: 100.0, w: 72.0, h: 72.0 };

    fn drop_at(i: f32) -> Rect {
        Rect { x: 200.0 + i * 80.0, y: 106.0, w: 60.0, h: 60.0 }
    }

    fn midpoint(a: &GlassShape, b: &GlassShape) -> [f32; 2] {
        [(a.center[0] + b.center[0]) / 2.0, (a.center[1] + b.center[1]) / 2.0]
    }

    /// Runs until rest, giving the shapes of every frame.
    fn run(goo: &mut Goo) -> Vec<Vec<GlassShape>> {
        let mut frames = Vec::new();
        while goo.step(DT) {
            frames.push(goo.shapes());
            assert!(frames.len() < 2000, "never came to rest");
        }
        frames.push(goo.shapes());
        frames
    }

    #[test]
    fn a_drop_necks_then_snaps() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        goo.open(1, drop_at(0.0), 30.0);
        let frames = run(&mut goo);
        let joined = |f: &Vec<GlassShape>| field(f, midpoint(&f[0], &f[1])) < 0.0;
        let first = frames.iter().position(|f| !joined(f)).expect("the neck never snapped");
        assert!(first > 3, "it first bulges out joined");
        assert!(frames[first..].iter().all(|f| !joined(f)), "once snapped it stays apart");
        let end = frames.last().unwrap();
        assert_eq!(end[1].center, drop_at(0.0).center());
        assert_eq!(end[1].half, [30.0, 30.0]);
        assert!(end[1].fuse < 8.0, "at rest the neck is short: {}", end[1].fuse);
    }

    #[test]
    fn the_snap_shakes_the_master() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        goo.open(1, drop_at(0.0), 30.0);
        let frames = run(&mut goo);
        assert!(frames.iter().any(|f| f[0].wobble.abs() > 0.5), "the master never moved");
        assert_eq!(frames.last().unwrap()[0].wobble, 0.0, "and calms down");
    }

    #[test]
    fn a_closed_drop_is_swallowed() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        goo.open(1, drop_at(0.0), 30.0);
        run(&mut goo);
        goo.close(1);
        assert!(!goo.is_open(1));
        let frames = run(&mut goo);
        assert!(frames.len() > 10);
        assert_eq!(frames.last().unwrap().len(), 1, "only the master is left");
        assert_eq!(frames.last().unwrap()[0].center, MASTER.center());
    }

    #[test]
    fn closing_is_quick() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        for i in 0..4 {
            goo.open(i, drop_at(i as f32), 30.0);
        }
        run(&mut goo);
        (0..4).for_each(|i| goo.close(i));
        let frames = run(&mut goo);
        let time = frames.len() as f32 * DT;
        assert!(time < 0.6, "took {time} s");
    }

    #[test]
    fn one_long_step_lands_every_drop() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        for i in 0..4 {
            goo.open(i, drop_at(i as f32), 30.0);
        }
        goo.step(3600.0);
        let shapes = goo.shapes();
        for i in 0..4 {
            assert_eq!(shapes[i + 1].center, drop_at(i as f32).center(), "drop {i}");
        }
    }

    #[test]
    fn drops_leave_one_after_another() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        for i in 0..4 {
            goo.open(i, drop_at(i as f32), 30.0);
        }
        for _ in 0..8 {
            goo.step(DT);
        }
        let shapes = goo.shapes();
        let out = |i: usize| shapes[i].center[0] - MASTER.center()[0];
        assert!(out(1) > out(4) + 1.0, "the first is ahead: {} {}", out(1), out(4));
    }

    #[test]
    fn turning_back_does_not_jump() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        goo.open(1, drop_at(2.0), 30.0);
        for _ in 0..20 {
            goo.step(DT);
        }
        let before = goo.shapes()[1].center;
        goo.close(1);
        goo.step(DT);
        let after = goo.shapes()[1].center;
        assert!((after[0] - before[0]).abs() < 30.0, "jumped from {before:?} to {after:?}");
    }

    #[test]
    fn clicks_find_what_is_there() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        goo.open(7, drop_at(1.0), 30.0);
        run(&mut goo);
        assert_eq!(goo.hit(drop_at(1.0).center()), Some(Hit::Drop(7)));
        assert_eq!(goo.hit(MASTER.center()), Some(Hit::Master));
        assert_eq!(goo.hit([900.0, 900.0]), None);
        let gap = [(MASTER.x + MASTER.w + drop_at(1.0).x) / 2.0, MASTER.center()[1]];
        assert_eq!(goo.hit(gap), None, "the space between them is empty");
    }

    #[test]
    fn never_more_than_eight_shapes() {
        let mut goo = Goo::new(MASTER, 36.0, GooTuning::default());
        for i in 0..12 {
            goo.open(i, drop_at(i as f32), 30.0);
        }
        run(&mut goo);
        assert_eq!(goo.shapes().len(), 8);
    }
}
