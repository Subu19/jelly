//! The master on an empty workspace: it comes down from the pill to the
//! middle of the screen, breathes, and little drops orbit it, now and then
//! touching it and pulling away. It falls asleep when nobody does anything,
//! so an idle desktop draws nothing.

use std::f32::consts::TAU;

use crate::{
    blob::{Blob, GlassShape},
    geom::Rect,
};

/// Seconds it keeps moving after the last thing the user did.
pub const AWAKE: f32 = 12.0;
const DROPS: usize = 4;
const DROP_RADIUS: f32 = 17.0;
/// How far the drops reach to fuse with the master.
const DROP_FUSE: f32 = 30.0;

pub struct Centre {
    master: Blob,
    /// Where it rests; `None` while it goes back up.
    place: Option<Rect>,
    /// Up in the pill: where it comes from and goes back to.
    home: Rect,
    /// How far out the drops are, 0 to 1.
    out: f32,
    /// Its own clock, which stops while it sleeps.
    time: f32,
    awake: f32,
    /// How much it moves, 0 asleep to 1 awake.
    life: f32,
    shown: bool,
    /// What plays now: bass to treble, 0 to 1.
    beat: [f32; 4],
}

impl Centre {
    pub fn new() -> Self {
        let none = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        Centre {
            master: Blob::new(none, 0.5, 1.0),
            place: None,
            home: none,
            out: 0.0,
            time: 0.0,
            awake: AWAKE,
            life: 1.0,
            shown: false,
            beat: [0.0; 4],
        }
    }

    /// Shows it at `place` (a square), coming from `home`, or sends it back
    /// into `home` with `None`.
    pub fn set(&mut self, place: Option<Rect>, home: Rect, jelly: f32) {
        self.home = home;
        match place {
            Some(place) if !self.shown => {
                self.master = Blob::new(home, home.h / 2.0, jelly);
                self.master.retarget(place, place.w / 2.0);
                (self.shown, self.out) = (true, 0.0);
                self.poke();
            }
            Some(place) if self.place != Some(place) => self.master.retarget(place, place.w / 2.0),
            None if self.place.is_some() => {
                self.master.retarget(home, home.h / 2.0);
                self.poke();
            }
            _ => {}
        }
        self.place = place;
    }

    /// Something happened: it wakes up. True if it was asleep, so it needs
    /// a frame to start moving again.
    pub fn poke(&mut self) -> bool {
        let slept = self.shown && self.awake == 0.0;
        self.awake = AWAKE;
        slept
    }

    /// The music, as four bands from bass to treble. True if it was asleep
    /// and needs a frame to start again.
    pub fn hear(&mut self, beat: [f32; 4]) -> bool {
        self.beat = beat.map(|b| b.clamp(0.0, 1.0));
        let loud = self.beat.iter().any(|b| *b > 0.03);
        loud && self.poke()
    }

    fn playing(&self) -> bool {
        self.beat.iter().any(|b| *b > 0.03)
    }

    /// Something is pulled out of it toward `toward`.
    pub fn tug(&mut self, toward: [f32; 2]) {
        if self.shown {
            self.master.tug(toward);
            self.poke();
        }
    }

    /// True if it changed.
    pub fn press(&mut self, down: bool) -> bool {
        self.shown && self.master.press(down)
    }

    /// Where it should be, at once and still: for when nothing animates.
    pub fn settle(&mut self) {
        if !self.shown {
            return;
        }
        self.master.settle();
        (self.out, self.life, self.awake) = (1.0, 0.0, 0.0);
        if self.place.is_none() {
            self.shown = false;
        }
    }

    /// Where it rests, when it does.
    pub fn place(&self) -> Option<Rect> {
        self.place.filter(|_| self.shown)
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    /// True while it still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.shown {
            return false;
        }
        let mut moving = self.master.step(dt);
        // The drops come out once it has landed, and go in before it leaves.
        let goal = if self.place.is_some() && !moving { 1.0 } else { 0.0 };
        let was = self.out;
        self.out = approach(self.out, goal, dt * 2.2);
        moving |= self.out != was;
        if self.place.is_none() && !moving {
            self.shown = false;
            return false;
        }
        if self.playing() {
            self.awake = AWAKE;
        }
        self.awake = (self.awake - dt).max(0.0);
        let life = if self.awake > 0.0 { 1.0 } else { 0.0 };
        let was = self.life;
        self.life = approach(self.life, life, dt * 0.8);
        self.time += dt * self.life;
        moving || self.life != was || self.life > 0.0 && self.out > 0.0 || self.playing()
    }

    pub fn shapes(&self) -> Vec<GlassShape> {
        if !self.shown {
            return Vec::new();
        }
        let mut master = self.master.shape();
        let t = self.time;
        // Breathing: a slow swell, and the bass pushes it out.
        let breath = 1.0 + (0.035 * (t * 1.3).sin() + 0.12 * self.beat[0]) * self.out;
        master.half = master.half.map(|h| h * breath);
        master.radius *= breath;
        let r = master.half[0].min(master.half[1]);
        let mut shapes = vec![master];
        let ease = self.out * self.out * (3.0 - 2.0 * self.out);
        // Every drop that comes close pulls a little; the pulls add up, so
        // the master leans smoothly and never snaps from one to another.
        let mut pull = [0f32; 2];
        for i in 0..DROPS {
            let i = i as f32;
            let angle = t * 0.32 + i * TAU / DROPS as f32;
            // Now and then a drop dips in to touch the master.
            let reach = r + DROP_RADIUS + 22.0 + 20.0 * (t * 0.7 + i * 1.9).sin();
            // Each drop dances to its own band.
            let band = self.beat[i as usize % 4];
            let reach = (reach + 30.0 * band) * ease;
            let size =
                DROP_RADIUS * (0.4 + 0.6 * ease) * (1.0 + 0.12 * (t * 2.1 + i).sin() + 0.35 * band);
            let [x, y] = master.center;
            // The master reaches out to a drop that comes close, like jelly.
            let near = (1.0 - (reach - r - size) / 30.0).clamp(0.0, 1.0) * ease;
            let near = near * near * (3.0 - 2.0 * near);
            pull = [pull[0] + angle.cos() * 0.07 * near, pull[1] + angle.sin() * 0.07 * near];
            shapes.push(GlassShape {
                center: [x + angle.cos() * reach, y + angle.sin() * reach],
                half: [size, size],
                radius: size,
                stretch: [0.0, 0.0],
                wobble: 0.0,
                fuse: DROP_FUSE,
            });
        }
        let [sx, sy] = [shapes[0].stretch[0] + pull[0], shapes[0].stretch[1] + pull[1]];
        let length = sx.hypot(sy);
        let cap = if length > REACH { REACH / length } else { 1.0 };
        shapes[0].stretch = [sx * cap, sy * cap];
        shapes
    }

    /// How much the clock on it shows.
    pub fn text(&self) -> f32 {
        if !self.shown || self.place.is_none() {
            return 0.0;
        }
        let Some(place) = self.place else { return 0.0 };
        let [w, _] = self.master.shape().half;
        ((w * 2.0 / place.w - 0.75) / 0.2).clamp(0.0, 1.0)
    }
}

impl Default for Centre {
    fn default() -> Self {
        Centre::new()
    }
}

/// The most the master leans toward its drops.
const REACH: f32 = 0.08;

fn approach(value: f32, goal: f32, by: f32) -> f32 {
    if value < goal { (value + by).min(goal) } else { (value - by).max(goal) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PILL: Rect = Rect { x: 1220.0, y: 6.0, w: 120.0, h: 34.0 };
    const MIDDLE: Rect = Rect { x: 1155.0, y: 595.0, w: 250.0, h: 250.0 };
    const DT: f32 = 1.0 / 165.0;

    fn run(centre: &mut Centre, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            centre.step(DT);
        }
    }

    #[test]
    fn comes_down_from_the_pill() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        centre.step(DT);
        let [_, y] = centre.shapes()[0].center;
        assert!(y < 100.0, "starts up in the pill: {y}");
        assert_eq!(centre.text(), 0.0, "no clock while it is small");
        run(&mut centre, 3.0);
        let [x, y] = centre.shapes()[0].center;
        assert!((x - 1280.0).abs() < 3.0 && (y - 720.0).abs() < 3.0, "lands: {x} {y}");
        assert_eq!(centre.text(), 1.0);
        assert_eq!(centre.shapes().len(), 1 + DROPS);
    }

    #[test]
    fn one_long_step_lands_it() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        centre.step(2.0);
        centre.step(DT);
        let shapes = centre.shapes();
        let [x, y] = shapes[0].center;
        let [dx, dy] = shapes[1].center;
        let r = shapes[0].half[0];
        assert!((dx - x).hypot(dy - y) > r, "the drops are out");
    }

    #[test]
    fn falls_asleep_and_wakes() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, AWAKE + 3.0);
        assert!(!centre.step(DT), "asleep: nothing to draw");
        let still = centre.shapes();
        run(&mut centre, 1.0);
        assert_eq!(centre.shapes(), still);
        centre.poke();
        assert!(centre.step(DT), "awake again");
    }

    #[test]
    fn goes_back_up_and_away() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        centre.set(None, PILL, 1.0);
        assert_eq!(centre.text(), 0.0, "the clock goes at once");
        run(&mut centre, 3.0);
        assert!(!centre.shown());
        assert!(centre.shapes().is_empty());
        assert!(!centre.step(DT));
    }

    #[test]
    fn a_drop_sometimes_touches_the_master() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 2.0);
        let (mut near, mut far) = (f32::MAX, 0f32);
        for _ in 0..(10.0 / DT) as usize {
            centre.step(DT);
            let shapes = centre.shapes();
            let [x, y] = shapes[0].center;
            let r = shapes[0].half[0];
            for drop in &shapes[1..] {
                let gap = ((drop.center[0] - x).hypot(drop.center[1] - y)) - r - drop.half[0];
                (near, far) = (near.min(gap), far.max(gap));
            }
        }
        assert!(near < DROP_FUSE * 0.5, "fuses with it: {near}");
        assert!(far > DROP_FUSE, "and lets go: {far}");
    }

    #[test]
    fn the_master_reaches_for_a_drop_that_comes_close() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        let mut most = 0f32;
        for _ in 0..2000 {
            centre.step(1.0 / 60.0);
            let shapes = centre.shapes();
            most = most.max(shapes[0].stretch[0].hypot(shapes[0].stretch[1]));
        }
        assert!(most > 0.05, "it stretches toward a drop now and then: {most}");
    }

    #[test]
    fn the_master_never_jumps_from_one_drop_to_another() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        let dt = 1.0 / 165.0;
        let mut before = centre.shapes()[0].stretch;
        let mut worst = 0f32;
        for _ in 0..(165 * 60) {
            centre.poke();
            centre.step(dt);
            let now = centre.shapes()[0].stretch;
            worst = worst.max((now[0] - before[0]).hypot(now[1] - before[1]));
            before = now;
        }
        // At 165 frames a second, a smooth reach moves only a little each.
        assert!(worst < 0.004, "the stretch jumped by {worst} in one frame");
    }

    #[test]
    fn music_makes_it_swell_and_keeps_it_awake() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 30.0);
        assert!(!centre.step(DT), "asleep");
        let still = centre.shapes();
        assert!(centre.hear([1.0, 0.8, 0.6, 0.4]), "the music wakes it");
        assert!(centre.step(DT));
        let loud = centre.shapes();
        assert!(loud[0].half[0] > still[0].half[0] * 1.05, "the master swells");
        let dist = |s: &[GlassShape], i: usize| {
            let [x, y] = s[i].center;
            let [cx, cy] = s[0].center;
            ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
        };
        assert!(dist(&loud, 1) > dist(&still, 1), "the drops are thrown out");
        run(&mut centre, 30.0);
        assert!(centre.step(DT), "it stays awake while it plays");
        centre.hear([0.0; 4]);
        run(&mut centre, 30.0);
        assert!(!centre.step(DT), "quiet again, it sleeps");
    }
}
