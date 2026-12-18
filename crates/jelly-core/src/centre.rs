//! The master on an empty workspace: it comes down from the pill to the
//! middle of the screen, breathes, and little drops orbit it, now and then
//! touching it and pulling away. It falls asleep when nobody does anything,
//! so an idle desktop draws nothing.

use std::f32::consts::TAU;

use crate::{
    blob::{Blob, GlassShape},
    geom::Rect,
    spring::{Spring, Tuning},
};

/// Seconds it keeps moving after the last thing the user did.
pub const AWAKE: f32 = 12.0;
const DROPS: usize = 4;
const DROP_RADIUS: f32 = 17.0;
/// How far the drops reach to fuse with the master.
const DROP_FUSE: f32 = 30.0;
/// How the shapes follow the music: quick enough to feel every beat, critically
/// damped so a level never rings, and smooth at any frame rate.
const FOLLOW: Tuning = Tuning { response: 0.12, damping: 1.0 };
/// How far the music moves the master at full level: the bass swells it by
/// this share, the mids stretch it by this share, the treble ripples its
/// outline by these pixels.
const BASS_SWELL: f32 = 0.12;
const MID_SLOSH: f32 = 0.06;
const TREBLE_RIPPLE: f32 = 2.0;
/// Seconds without a beat after which the music counts as stopped. The shell
/// sends one about every 33 ms, so this is long enough to miss none.
const SILENT: f32 = 0.35;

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
    /// A panel swelled out of it and holds its glass: only its drops show,
    /// fading into the panel.
    held: bool,
    handed: Option<GlassShape>,
    /// What the shell last said plays: bass to treble, 0 to 1.
    beat: [f32; 4],
    /// What the shapes dance to: `beat` followed on springs, never in steps.
    level: [Spring; 4],
    /// Seconds since the last beat arrived.
    quiet: f32,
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
            held: false,
            handed: None,
            beat: [0.0; 4],
            level: [Spring::default(); 4],
            quiet: 0.0,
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
            // Its glass is the panel's, which flows to the pill itself.
            None if self.held => (self.shown, self.held) = (false, false),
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
        // A number that is none is silence, not a level that sticks.
        self.beat = beat.map(|b| if b.is_finite() { b.clamp(0.0, 1.0) } else { 0.0 });
        self.quiet = 0.0;
        let loud = self.beat.iter().any(|b| *b > 0.03);
        loud && self.poke()
    }

    fn playing(&self) -> bool {
        self.level.iter().any(|l| l.value > 0.03)
    }

    /// The levels follow the music; with no beat for a while it has stopped,
    /// even if the shell never said so. True while a level still moves.
    fn listen(&mut self, dt: f32) -> bool {
        self.quiet += dt;
        if self.quiet > SILENT {
            self.beat = [0.0; 4];
        }
        let mut moving = false;
        for (level, goal) in self.level.iter_mut().zip(self.beat) {
            // `|`, not `||`: every spring has to take its step.
            moving |= level.step(goal, FOLLOW, dt);
        }
        moving
    }

    /// Something is pulled out of it toward `toward`.
    pub fn tug(&mut self, toward: [f32; 2]) {
        if self.shown && !self.held {
            self.master.tug(toward);
            self.poke();
        }
    }

    /// True if it changed.
    pub fn press(&mut self, down: bool) -> bool {
        self.shown && !self.held && self.master.press(down)
    }

    /// Where it should be, at once and still: for when nothing animates.
    pub fn settle(&mut self) {
        if !self.shown {
            return;
        }
        self.master.settle();
        self.out = if self.held { 0.0 } else { 1.0 };
        (self.life, self.awake) = (0.0, 0.0);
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

    /// A panel swells out of it: the panel's glass is its glass now.
    pub fn hold(&mut self) {
        if self.shown {
            self.held = true;
            self.poke();
        }
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// The glass of the panel that held it, which has flowed back onto it or
    /// stopped standing for it: it goes on from that glass as it is, and the
    /// drops and the breathing start over from rest. True if it took it.
    pub fn take(&mut self, glass: Blob) -> bool {
        let Some(place) = self.place.filter(|_| self.held && self.shown) else {
            self.held = false;
            return false;
        };
        self.held = false;
        self.master = glass;
        self.master.retarget(place, place.w / 2.0);
        (self.out, self.time) = (0.0, 0.0);
        self.poke();
        true
    }

    /// The master as it is drawn, unless a panel holds its glass.
    pub fn master(&self) -> Option<GlassShape> {
        self.shapes().first().copied().filter(|_| !self.held)
    }

    /// Its last shape once it went home, taken once: the pill goes on from
    /// it, so there is never a moment with no master.
    pub fn handoff(&mut self) -> Option<GlassShape> {
        self.handed.take()
    }

    /// True while it still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let heard = self.listen(dt);
        if !self.shown {
            return false;
        }
        let mut moving = self.master.step(dt);
        // The drops come out once it has landed, and go in before it leaves
        // or while a panel holds its glass.
        let goal = if self.place.is_some() && !moving && !self.held { 1.0 } else { 0.0 };
        let was = self.out;
        self.out = approach(self.out, goal, dt * 2.2);
        if self.held {
            // Nothing of it is drawn but the drops, until they are in.
            self.time += dt * self.life;
            return self.out != was;
        }
        moving |= self.out != was;
        // Home is reached when it is there, not when its wobble has died
        // down: the pill takes over from it at once.
        let [x, y] = self.master.shape().center;
        let [hx, hy] = self.home.center();
        let home = (x - hx).hypot(y - hy) < 6.0;
        if self.place.is_none() && (home && self.out == 0.0 || !moving) {
            self.shown = false;
            self.handed = Some(self.master.shape());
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
        moving || self.life != was || self.life > 0.0 && self.out > 0.0 || heard || self.playing()
    }

    /// The master and its drops; only the drops while a panel holds it.
    pub fn shapes(&self) -> Vec<GlassShape> {
        if !self.shown || self.held && self.out == 0.0 {
            return Vec::new();
        }
        let mut master = self.master.shape();
        let t = self.time;
        // It is the music's picture itself, as liquid: the bass swells it,
        // the mids slosh it along the way the drops turn, the treble ripples
        // its outline, and each drop below dances to its own band. All of
        // it on the springs of `level`, and as far out as the drops are.
        let [bass, mid, _, treble] = self.level.map(|l| l.value.clamp(0.0, 1.0));
        let breath = 1.0 + (0.035 * (t * 1.3).sin() + BASS_SWELL * bass) * self.out;
        master.half = master.half.map(|h| h * breath);
        master.radius *= breath;
        let (slosh, turn) = (MID_SLOSH * mid * self.out, t * 0.32);
        master.stretch[0] += turn.cos() * slosh;
        master.stretch[1] += turn.sin() * slosh;
        master.wobble += TREBLE_RIPPLE * treble * self.out;
        let r = master.half[0].min(master.half[1]);
        let mut shapes = vec![master];
        let ease = self.out * self.out * (3.0 - 2.0 * self.out);
        for i in 0..DROPS {
            let i = i as f32;
            let angle = t * 0.32 + i * TAU / DROPS as f32;
            // Now and then a drop dips in to touch the master.
            let reach = r + DROP_RADIUS + 22.0 + 20.0 * (t * 0.7 + i * 1.9).sin();
            // Each drop dances to its own band.
            let band = self.level[i as usize % 4].value.clamp(0.0, 1.0);
            let reach = (reach + 30.0 * band) * ease;
            let size =
                DROP_RADIUS * (0.4 + 0.6 * ease) * (1.0 + 0.12 * (t * 2.1 + i).sin() + 0.35 * band);
            let [x, y] = master.center;
            shapes.push(GlassShape {
                center: [x + angle.cos() * reach, y + angle.sin() * reach],
                half: [size, size],
                radius: size,
                stretch: [0.0, 0.0],
                wobble: 0.0,
                fuse: DROP_FUSE,
            });
        }
        if self.held {
            shapes.remove(0);
        }
        shapes
    }

    /// How much the clock on it shows.
    pub fn text(&self) -> f32 {
        if !self.shown || self.place.is_none() {
            return 0.0;
        }
        let Some(place) = self.place else { return 0.0 };
        let [w, _] = self.master.shape().half;
        // It comes and goes with the drops, never at once.
        let out = self.out * self.out * (3.0 - 2.0 * self.out);
        ((w * 2.0 / place.w - 0.75) / 0.2).clamp(0.0, 1.0) * out
    }
}

impl Default for Centre {
    fn default() -> Self {
        Centre::new()
    }
}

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
    fn going_home_it_hands_itself_to_the_pill_as_soon_as_it_arrives() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        centre.set(None, PILL, 1.0);
        let mut time = 0.0;
        while centre.shown() {
            centre.step(DT);
            time += DT;
            assert!(time < 0.7, "still hanging about at home");
        }
        let last = centre.handoff().expect("the pill takes over from it");
        let [x, y] = last.center;
        let [hx, hy] = PILL.center();
        assert!((x - hx).hypot(y - hy) < 8.0, "it is at home: {x},{y}");
        assert!(centre.handoff().is_none(), "handed over once");
    }

    #[test]
    fn a_panel_holds_its_glass_and_it_starts_over_from_what_comes_back() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        let open = centre.master().expect("it is down");
        centre.hold();
        assert!(centre.master().is_none(), "the panel holds its glass");
        assert_eq!(centre.shapes().len(), DROPS, "the drops still fade into it");
        run(&mut centre, 1.0);
        assert!(centre.shapes().is_empty(), "they are in");
        assert_eq!(centre.text(), 0.0);
        assert!(!centre.step(DT), "nothing of it to draw");
        // The panel's glass comes back a little off the circle, still moving.
        let mut glass = Blob::new(Rect { x: 1150.0, ..MIDDLE }, 125.0, 1.0);
        glass.retarget(MIDDLE, 125.0);
        glass.step(DT);
        assert!(centre.take(glass));
        assert!(!centre.held());
        assert_eq!(centre.master(), Some(glass.shape()), "it goes on from it as it is");
        assert_eq!((centre.out, centre.time), (0.0, 0.0), "from rest");
        assert!(centre.step(DT), "it moves on");
        run(&mut centre, 1.5);
        assert!(centre.out > 0.0, "and grows back");
        run(&mut centre, 3.0);
        let [x, y] = centre.master().unwrap().center;
        assert!((x - open.center[0]).abs() < 1.0 && (y - open.center[1]).abs() < 1.0);
        assert_eq!(centre.text(), 1.0);
        assert!(!centre.take(glass), "taken once");
    }

    #[test]
    fn sent_home_while_a_panel_holds_it_it_leaves_no_glass() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        centre.hold();
        centre.set(None, PILL, 1.0);
        assert!(!centre.shown() && !centre.held());
        assert!(centre.shapes().is_empty());
        assert!(centre.handoff().is_none(), "the panel goes to the pill itself");
        assert!(!centre.take(Blob::new(MIDDLE, 125.0, 1.0)));
    }

    #[test]
    fn music_makes_it_swell_and_keeps_it_awake() {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 30.0);
        assert!(!centre.step(DT), "asleep");
        let still = centre.shapes();
        assert!(centre.hear([1.0, 0.8, 0.6, 0.4]), "the music wakes it");
        run(&mut centre, 0.3);
        assert!(centre.step(DT));
        let loud = centre.shapes();
        assert!(loud[0].half[0] > still[0].half[0] * 1.05, "the master swells");
        let dist = |s: &[GlassShape], i: usize| {
            let [x, y] = s[i].center;
            let [cx, cy] = s[0].center;
            ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
        };
        assert!(dist(&loud, 1) > dist(&still, 1), "the drops are thrown out");
        for _ in 0..900 {
            // The shell keeps sending while it plays.
            centre.hear([1.0, 0.8, 0.6, 0.4]);
            run(&mut centre, 1.0 / 30.0);
        }
        assert!(centre.step(DT), "it stays awake while it plays");
        centre.hear([0.0; 4]);
        run(&mut centre, 30.0);
        assert!(!centre.step(DT), "quiet again, it sleeps");
    }

    /// A centre that has landed and fallen asleep.
    fn asleep() -> Centre {
        let mut centre = Centre::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 30.0);
        centre
    }

    #[test]
    fn the_music_moves_it_within_bounds_and_silence_gives_back_its_idle_shape() {
        // The same centre without music, poked at the same moments.
        let (mut loud, mut calm) = (asleep(), asleep());
        loud.hear([1.0; 4]);
        calm.poke();
        let mut moved = 0f32;
        for _ in 0..(0.5 / DT) as usize {
            loud.hear([1.0; 4]);
            loud.step(DT);
            calm.step(DT);
            let (a, b) = (loud.shapes(), calm.shapes());
            assert!(a[0].half[0] <= b[0].half[0] + MIDDLE.w / 2.0 * BASS_SWELL + 0.01);
            let stretch = a[0].stretch[0].hypot(a[0].stretch[1]);
            assert!(stretch <= MID_SLOSH + 0.01 && a[0].wobble <= TREBLE_RIPPLE + 0.01);
            moved = moved.max((a[0].half[0] - b[0].half[0]).abs()).max(stretch);
            for drop in &a[1..] {
                let [x, y] = drop.center;
                let [cx, cy] = a[0].center;
                assert!((x - cx).hypot(y - cy) < 300.0 && drop.half[0] < 2.0 * DROP_RADIUS);
            }
        }
        assert!(moved > 5.0, "the music shows: {moved}");
        run(&mut loud, 1.0);
        run(&mut calm, 1.0);
        assert_eq!(loud.shapes(), calm.shapes(), "silent, it is its idle self again");
    }

    #[test]
    fn music_does_not_move_it_while_a_panel_holds_it() {
        let mut centre = asleep();
        centre.hold();
        run(&mut centre, 1.0);
        centre.hear([1.0; 4]);
        run(&mut centre, 0.2);
        assert!(centre.shapes().is_empty(), "nothing of it shows");
        assert!(!centre.step(DT), "and nothing to draw");
    }

    #[test]
    fn a_beat_does_not_make_the_shape_jump() {
        // The same centre awake without music tells the swell from the breathing.
        let (mut loud, mut calm) = (asleep(), asleep());
        loud.hear([1.0; 4]);
        calm.poke();
        let swell =
            |loud: &Centre, calm: &Centre| loud.shapes()[0].half[0] - calm.shapes()[0].half[0];
        loud.step(DT);
        calm.step(DT);
        let first = swell(&loud, &calm);
        let mut full = 0f32;
        for _ in 0..(0.3 / DT) as usize {
            loud.step(DT);
            calm.step(DT);
            full = full.max(swell(&loud, &calm));
        }
        assert!(full > 5.0, "it does swell: {full}");
        assert!(first < full * 0.1, "one frame moved {first} of {full}");
    }

    #[test]
    fn the_levels_do_not_depend_on_the_frame_rate() {
        let level = |hz: usize| {
            let mut centre = asleep();
            centre.hear([1.0, 0.5, 0.2, 0.0]);
            for _ in 0..hz / 20 {
                centre.step(1.0 / hz as f32);
            }
            centre.level.map(|l| l.value)
        };
        for (a, b) in level(60).into_iter().zip(level(240)) {
            assert!((a - b).abs() < 1e-3, "{a} against {b}");
        }
    }

    #[test]
    fn without_beats_it_falls_silent_and_rests() {
        let mut centre = asleep();
        centre.hear([1.0; 4]);
        run(&mut centre, 1.0);
        assert!(centre.level.iter().all(|l| l.value == 0.0), "{:?}", centre.level);
        run(&mut centre, AWAKE + 3.0);
        assert!(!centre.step(DT), "it rests again");
    }

    #[test]
    fn a_number_that_is_none_does_not_stick() {
        let mut centre = asleep();
        centre.hear([f32::NAN, f32::INFINITY, 0.5, f32::NEG_INFINITY]);
        run(&mut centre, 0.2);
        assert!(centre.level.iter().all(|l| l.value.is_finite()));
        assert!(
            centre.shapes().iter().all(|s| s.center.iter().chain(&s.half).all(|v| v.is_finite()))
        );
        run(&mut centre, 1.0);
        assert!(centre.level.iter().all(|l| l.value == 0.0));
    }
}
