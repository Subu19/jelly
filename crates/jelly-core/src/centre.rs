//! The master on an empty workspace. The island itself comes down from the
//! bar to the middle of the screen (one glass, see `Island` in the
//! compositor); this is what it does there: it breathes, dances to music and
//! little drops orbit it, now and then touching it and pulling away. It
//! falls asleep when nobody does anything, so an idle desktop draws nothing.

use std::f32::consts::TAU;

use crate::{
    blob::GlassShape,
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
const BASS_SWELL: f32 = 0.14;
const MID_SLOSH: f32 = 0.12;
const TREBLE_RIPPLE: f32 = 2.0;
/// Seconds without a beat after which the music counts as stopped. The shell
/// sends one about every 33 ms, so this is long enough to miss none.
const SILENT: f32 = 0.35;
/// Lobes of the same glass inside the master, which the music pushes out
/// through its outline so the body stops being a circle. Their size and how
/// far they melt into it are shares of its radius; at rest a lobe sits in
/// its middle, where the union is the master exactly.
const LOBES: usize = 3;
const LOBE_SIZE: f32 = 0.58;
const LOBE_FUSE: f32 = 0.4;
/// A lobe at full drive reaches this share past the master's outline.
const LOBE_REACH: f32 = 0.75;
/// How much of a lobe's push is its own band, and how much slow wander with
/// the loudness of the whole song: quiet passages breathe, loud ones dance.
const LIFT: f32 = 1.0;
const ROAM: f32 = 0.5;
/// Automatic gain: the bands are read against the loudest of late, which
/// sinks back over this many seconds, and never below the floor, so near
/// silence is not blown up into music.
const GAIN_FALL: f32 = 8.0;
const GAIN_FLOOR: f32 = 0.18;
/// Seconds over which the song's loudness and the bass bed are taken.
const ENERGY: f32 = 1.5;
const BED: f32 = 0.3;
/// A kick is bass this far above its bed; one per this many seconds at most.
const ONSET: f32 = 0.15;
const REFRACTORY: f32 = 0.15;
/// A kick throws the punch spring outward at this speed, in shares of the
/// radius per second: it swells past, recoils a little and settles.
const KICK: f32 = 5.0;
const PUNCH: Tuning = Tuning { response: 0.3, damping: 0.45 };
/// How far a punch flings the drops, per share of swell, in radii.
const FLING: f32 = 2.4;
/// A kick stretches the master along its lean by this much per share of
/// swell, and the recoil squashes it the other way.
const SQUASH: f32 = 0.6;
/// How fast the lobes turn at rest and with the mids, radians a second.
const SPIN: f32 = 0.15;
const SPIN_MID: f32 = 0.8;
/// Room it keeps from the pill.
const ROOM: f32 = 16.0;

pub struct Centre {
    /// Where the island rests in the middle; `None` while it is on the bar.
    place: Option<Rect>,
    /// The pill on the bar: nothing reaches up into it.
    home: Rect,
    /// How far out the drops are, 0 to 1.
    out: f32,
    /// Its own clock, which stops while it sleeps.
    time: f32,
    awake: f32,
    /// How much it moves, 0 asleep to 1 awake.
    life: f32,
    /// A panel or a window came out of it and lies over it: its drops go
    /// in and its clock fades, as into the glass that covers it.
    held: bool,
    /// The drop that flew up to be a notice: it is not drawn here meanwhile.
    lent: Option<usize>,
    /// What the shell last said plays: bass to treble, 0 to 1.
    beat: [f32; 4],
    /// What the shapes dance to: `beat` followed on springs, never in steps.
    level: [Spring; 4],
    /// Seconds since the last beat arrived.
    quiet: f32,
    /// How much it moves to music: 0 not at all, 1 lively.
    live: f32,
    /// The loudest band of late, for the gain.
    peak: f32,
    /// The bass of late, for telling a kick from a held note.
    bed: f32,
    /// Seconds since the last kick.
    since: f32,
    /// The swell of a kick, in shares of the radius.
    punch: Spring,
    /// How loud the song is, over a second or two.
    energy: f32,
    /// Which way the lobes and the slosh point.
    spin: f32,
}

impl Centre {
    pub fn new() -> Self {
        let none = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        Centre {
            place: None,
            home: none,
            out: 0.0,
            time: 0.0,
            awake: AWAKE,
            life: 1.0,
            held: false,
            lent: None,
            beat: [0.0; 4],
            level: [Spring::default(); 4],
            quiet: 0.0,
            live: 1.0,
            peak: GAIN_FLOOR,
            bed: 0.0,
            since: REFRACTORY,
            punch: Spring::default(),
            energy: 0.0,
            spin: 0.0,
        }
    }

    /// How much it moves to music: 0 not at all, 1 lively.
    pub fn liven(&mut self, live: f32) {
        self.live = if live.is_finite() { live.clamp(0.0, 1.0) } else { 1.0 };
    }

    /// The island rests at `place` (a square) in the middle, or (`None`)
    /// on the bar at `home`. Its glass moves itself; this only says what it
    /// does where it is.
    pub fn set(&mut self, place: Option<Rect>, home: Rect) {
        self.home = home;
        if place.is_some() && self.place.is_none() {
            (self.out, self.lent) = (0.0, None);
            self.poke();
        }
        if place.is_none() && self.place.is_some() {
            self.held = false;
            self.poke();
        }
        self.place = place;
    }

    /// Something happened: it wakes up. True if it was asleep, so it needs
    /// a frame to start moving again.
    pub fn poke(&mut self) -> bool {
        let slept = self.place.is_some() && self.awake == 0.0;
        self.awake = AWAKE;
        slept
    }

    /// The music, as four bands from bass to treble. True if it was asleep
    /// and needs a frame to start again.
    pub fn hear(&mut self, beat: [f32; 4]) -> bool {
        // A number that is none is silence, not a level that sticks.
        let beat = beat.map(|b| if b.is_finite() { b.clamp(0.0, 1.0) * self.live } else { 0.0 });
        self.peak = beat.into_iter().fold(self.peak, f32::max);
        let bass = beat[0] / self.peak;
        // Only a rise is a kick: a held note sent again is none.
        let kick = if beat[0] > self.beat[0] { onset(bass, self.bed) } else { 0.0 };
        if kick > 0.0 && self.since >= REFRACTORY {
            // Set, not added: kicks in a row never wind it up.
            self.punch.velocity = self.punch.velocity.max(kick * KICK);
            self.since = 0.0;
        }
        self.beat = beat;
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
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.since += dt;
        self.peak = (self.peak * (-dt / GAIN_FALL).exp()).max(GAIN_FLOOR);
        let goal = self.beat.map(|b| (b / self.peak).min(1.0));
        self.bed += (goal[0] - self.bed) * (1.0 - (-dt / BED).exp());
        let loud = goal.iter().sum::<f32>() / 4.0;
        self.energy += (loud - self.energy) * (1.0 - (-dt / ENERGY).exp());
        let mid = (self.level[1].value + self.level[2].value).clamp(0.0, 2.0) / 2.0;
        self.spin = (self.spin + dt * (SPIN + SPIN_MID * mid)) % TAU;
        let mut moving = self.punch.step(0.0, PUNCH, dt);
        for (level, goal) in self.level.iter_mut().zip(goal) {
            // `|`, not `||`: every spring has to take its step.
            moving |= level.step(goal, FOLLOW, dt);
        }
        moving
    }

    /// Where it should be, at once and still: for when nothing animates.
    pub fn settle(&mut self) {
        self.out = if self.place.is_some() && !self.held { 1.0 } else { 0.0 };
        (self.life, self.awake) = (0.0, 0.0);
    }

    /// Where it rests in the middle, when it is down.
    pub fn place(&self) -> Option<Rect> {
        self.place
    }

    /// The island is down in the middle, or on its way there.
    pub fn down(&self) -> bool {
        self.place.is_some()
    }

    /// Something that came out of it lies over it, or no longer does.
    pub fn cover(&mut self, held: bool) {
        if held != self.held {
            self.held = held && self.place.is_some();
            self.poke();
        }
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// True while it still moves. `travels`: the island's glass is still on
    /// its way, so the drops wait until it has landed.
    pub fn step(&mut self, dt: f32, travels: bool) -> bool {
        let heard = self.listen(dt);
        // The drops come out once it has landed, and go in before it leaves
        // or while something lies over it.
        let goal = if self.place.is_some() && !travels && !self.held { 1.0 } else { 0.0 };
        let was = self.out;
        self.out = approach(self.out, goal, dt * 2.2);
        let mut moving = self.out != was;
        if self.place.is_none() {
            return moving;
        }
        if self.held {
            self.time += dt * self.life;
            return moving;
        }
        if self.playing() {
            self.awake = AWAKE;
        }
        self.awake = (self.awake - dt).max(0.0);
        let life = if self.awake > 0.0 { 1.0 } else { 0.0 };
        let was = self.life;
        self.life = approach(self.life, life, dt * 0.8);
        self.time += dt * self.life;
        moving |= self.life != was;
        moving || self.life > 0.0 && self.out > 0.0 || heard || self.playing()
    }

    /// The island's glass `body` as the master: breathing, with the lobes
    /// the music pushes out of it and its drops. Just `body` on the bar.
    /// Never more than eight.
    pub fn shapes(&self, body: GlassShape) -> Vec<GlassShape> {
        let mut shapes = self.every_shape(body);
        if let Some(at) = self.lent.filter(|_| shapes.len() >= DROPS) {
            shapes.remove(shapes.len() - DROPS + at);
        }
        shapes
    }

    /// Lends the drop nearest the top, to fly up and be a notice while the
    /// master stays: where it is now. None if one is out already.
    pub fn lend(&mut self, body: GlassShape) -> Option<GlassShape> {
        let all = self.every_shape(body);
        let drops = all.get(all.len().checked_sub(DROPS)?..).filter(|_| self.lent.is_none())?;
        let at = (0..DROPS).min_by(|a, b| drops[*a].center[1].total_cmp(&drops[*b].center[1]))?;
        self.lent = Some(at);
        Some(drops[at])
    }

    /// Where the lent drop would be now: what comes back flies to it.
    pub fn lent(&self, body: GlassShape) -> Option<GlassShape> {
        let all = self.every_shape(body);
        let drops = all.get(all.len().checked_sub(DROPS)?..)?;
        self.lent.map(|at| drops[at])
    }

    /// The lent drop is back among the others.
    pub fn returned(&mut self) {
        self.lent = None;
    }

    fn every_shape(&self, body: GlassShape) -> Vec<GlassShape> {
        if self.out == 0.0 && self.punch.value == 0.0 {
            return vec![body];
        }
        let mut master = body;
        let t = self.time;
        // It is the music's picture itself, as liquid: a kick punches it out
        // and lets it recoil, the bass swells it, the mids push lobes out of
        // it that melt into one body and turn it, the treble ripples its
        // outline, and each drop dances to its own band. All of it on
        // springs, and as far out as the drops are.
        let [bass, low, high, treble] = self.level.map(|l| l.value.clamp(0.0, 1.0));
        let punch = self.punch.value.clamp(-0.05, 0.2) * self.out;
        // The song's loudness only counts while a band still sounds, so the
        // body is its idle self the moment the levels are down.
        let roam = self.energy.clamp(0.0, 1.0) * bass.max(low).max(high).max(treble) * self.out;
        let breath = 1.0 + (0.035 * (t * 1.3).sin() + BASS_SWELL * bass) * self.out + punch;
        master.half = master.half.map(|h| h * breath);
        master.radius *= breath;
        let slosh = MID_SLOSH * (low + high) / 2.0 * self.out + SQUASH * punch;
        master.stretch[0] += self.spin.cos() * slosh;
        master.stretch[1] += self.spin.sin() * slosh;
        master.wobble += TREBLE_RIPPLE * treble * self.out;
        let r = master.half[0].min(master.half[1]);
        let [x, y] = master.center;
        // Nothing reaches up into the pill.
        let room = (y - self.home.y - self.home.h - ROOM).min(2.8 * r).max(r);
        let mut shapes = Vec::with_capacity(1 + LOBES + DROPS);
        shapes.push(master);
        let drives: [f32; LOBES] = std::array::from_fn(|i| {
            let wander = 0.5 + 0.5 * (t * [0.47, 0.71, 1.07][i] + i as f32 * 2.4).sin();
            let drive = LIFT * [bass, low, high][i] + ROAM * roam * wander + punch.max(0.0);
            drive.clamp(0.0, 1.0) * self.out
        });
        // At rest they would only add shapes to draw that show nothing.
        if drives.iter().any(|d| *d > 0.0) {
            let fuse = LOBE_FUSE * r;
            for (i, drive) in drives.into_iter().enumerate() {
                let i = i as f32;
                let size = LOBE_SIZE * r * (1.0 + 0.08 * roam * (t * 0.9 + i * 1.7).sin());
                let reach = (drive * (r * (1.0 + LOBE_REACH) - size)).min(room - size);
                let angle = self.spin + i * TAU / LOBES as f32 + 0.5 * roam * (t * 0.37 + i).sin();
                shapes.push(GlassShape {
                    center: [x + angle.cos() * reach, y + angle.sin() * reach],
                    half: [size, size],
                    radius: size,
                    stretch: [0.0, 0.0],
                    wobble: 0.0,
                    fuse,
                });
            }
        }
        let ease = self.out * self.out * (3.0 - 2.0 * self.out);
        if self.out == 0.0 {
            return shapes;
        }
        for i in 0..DROPS {
            let i = i as f32;
            let angle = t * 0.32 + i * TAU / DROPS as f32;
            // Now and then a drop dips in to touch the master.
            let reach = r + DROP_RADIUS + 22.0 + 20.0 * (t * 0.7 + i * 1.9).sin();
            // Each drop dances to its own band, and a kick flings them all.
            let band = self.level[i as usize % 4].value.clamp(0.0, 1.0);
            let fling = FLING * r * punch.max(0.0);
            let size =
                DROP_RADIUS * (0.4 + 0.6 * ease) * (1.0 + 0.12 * (t * 2.1 + i).sin() + 0.35 * band);
            let reach = ((reach + 30.0 * band) * ease + fling).min(room - size);
            shapes.push(GlassShape {
                center: [x + angle.cos() * reach, y + angle.sin() * reach],
                half: [size, size],
                radius: size,
                stretch: [0.0, 0.0],
                wobble: 0.0,
                fuse: DROP_FUSE,
            });
        }
        shapes
    }

    /// How much the music lights it, 0 to 1: the treble and the song's
    /// loudness, for a glow in the accent's colour.
    pub fn glow(&self) -> f32 {
        let treble = self.level[3].value.clamp(0.0, 1.0);
        let loud = self.level.iter().map(|l| l.value.clamp(0.0, 1.0)).sum::<f32>() / 4.0;
        (0.6 * loud + 0.4 * treble) * self.out
    }

    /// How much the clock on it shows, on the island's glass `body`.
    pub fn text(&self, body: GlassShape) -> f32 {
        let Some(place) = self.place else { return 0.0 };
        let [w, _] = body.half;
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

/// How hard a kick is, 0 to 1: how far the bass, against the gain, stands
/// above the bass of late. A held note has its bed under it and is none.
fn onset(bass: f32, bed: f32) -> f32 {
    ((bass - bed - ONSET) / (1.0 - ONSET)).clamp(0.0, 1.0)
}

fn approach(value: f32, goal: f32, by: f32) -> f32 {
    if value < goal { (value + by).min(goal) } else { (value - by).max(goal) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob::Blob;

    const PILL: Rect = Rect { x: 1220.0, y: 6.0, w: 120.0, h: 34.0 };
    const MIDDLE: Rect = Rect { x: 1155.0, y: 595.0, w: 250.0, h: 250.0 };
    const DT: f32 = 1.0 / 165.0;
    const MS: f32 = 0.001;

    /// The master with the island's glass it rides on, as the compositor
    /// moves it: from the pill to the middle and back.
    struct Master {
        centre: Centre,
        body: Blob,
    }

    impl std::ops::Deref for Master {
        type Target = Centre;
        fn deref(&self) -> &Centre {
            &self.centre
        }
    }

    impl std::ops::DerefMut for Master {
        fn deref_mut(&mut self) -> &mut Centre {
            &mut self.centre
        }
    }

    impl Master {
        fn new() -> Self {
            Master { centre: Centre::new(), body: Blob::new(PILL, PILL.h / 2.0, 1.0) }
        }

        fn set(&mut self, place: Option<Rect>, home: Rect, _jelly: f32) {
            match place {
                Some(place) => self.body.retarget(place, place.w / 2.0),
                None => self.body.retarget(home, home.h / 2.0),
            }
            self.centre.set(place, home);
        }

        fn step(&mut self, dt: f32) -> bool {
            let travels = self.body.step(dt);
            self.centre.step(dt, travels) | travels
        }

        fn shapes(&self) -> Vec<GlassShape> {
            self.centre.shapes(self.body.shape())
        }

        fn text(&self) -> f32 {
            self.centre.text(self.body.shape())
        }

        fn lend(&mut self) -> Option<GlassShape> {
            let body = self.body.shape();
            self.centre.lend(body)
        }

        fn lent(&self) -> Option<GlassShape> {
            self.centre.lent(self.body.shape())
        }

        fn hold(&mut self) {
            self.centre.cover(true);
        }
    }

    fn run(centre: &mut Master, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            centre.step(DT);
        }
    }

    #[test]
    fn comes_down_from_the_pill() {
        let mut centre = Master::new();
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
    fn it_lends_its_top_drop_to_a_notice_and_takes_it_back() {
        let mut centre = Master::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        let all = centre.shapes();
        let drop = centre.lend().expect("a drop to lend");
        let top = all[all.len() - DROPS..].iter().map(|d| d.center[1]).fold(f32::MAX, f32::min);
        assert_eq!(drop.center[1], top, "the one nearest the pill");
        assert_eq!(centre.shapes().len(), all.len() - 1, "not drawn while it is away");
        assert!(centre.lend().is_none(), "one at a time");
        run(&mut centre, 1.0);
        assert!(centre.lent().is_some_and(|now| now.center != drop.center), "it goes on moving");
        assert_eq!(centre.text(), 1.0, "the master stays, clock and all");
        centre.returned();
        assert_eq!(centre.shapes().len(), all.len());
    }

    #[test]
    fn one_long_step_lands_it() {
        let mut centre = Master::new();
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
        let mut centre = Master::new();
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
        let mut centre = Master::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        centre.set(None, PILL, 1.0);
        assert_eq!(centre.text(), 0.0, "the clock goes at once");
        run(&mut centre, 3.0);
        assert!(!centre.down());
        assert_eq!(centre.shapes(), vec![centre.body.shape()], "only the pill's glass, at home");
        assert!(!centre.step(DT));
    }

    #[test]
    fn a_drop_sometimes_touches_the_master() {
        let mut centre = Master::new();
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
    fn music_makes_it_swell_and_keeps_it_awake() {
        let mut centre = Master::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 30.0);
        assert!(!centre.step(DT), "asleep");
        let still = centre.shapes();
        assert!(centre.hear([1.0, 0.8, 0.6, 0.4]), "the music wakes it");
        run(&mut centre, 0.3);
        assert!(centre.step(DT));
        let loud = centre.shapes();
        assert!(loud[0].half[0] > still[0].half[0] * 1.05, "the master swells");
        let dist = |s: &[GlassShape]| {
            let [x, y] = s[s.len() - DROPS].center;
            let [cx, cy] = s[0].center;
            ((x - cx).powi(2) + (y - cy).powi(2)).sqrt()
        };
        assert!(dist(&loud) > dist(&still), "the drops are thrown out");
        assert_eq!(loud.len(), 1 + LOBES + DROPS, "and lobes push out of it");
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
    fn asleep() -> Master {
        let mut centre = Master::new();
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
            assert!(a[0].half[0] <= b[0].half[0] + MIDDLE.w / 2.0 * (BASS_SWELL + 0.2) + 0.01);
            let stretch = a[0].stretch[0].hypot(a[0].stretch[1]);
            assert!(
                stretch <= MID_SLOSH + SQUASH * 0.2 + 0.01 && a[0].wobble <= TREBLE_RIPPLE + 0.01
            );
            moved = moved.max((a[0].half[0] - b[0].half[0]).abs()).max(stretch);
            for drop in &a[a.len() - DROPS..] {
                let [x, y] = drop.center;
                let [cx, cy] = a[0].center;
                assert!((x - cx).hypot(y - cy) < 380.0 && drop.half[0] < 2.0 * DROP_RADIUS);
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
        assert_eq!(centre.shapes(), vec![centre.body.shape()], "only its glass, under the panel");
        assert!(!centre.step(DT), "and nothing to draw");
    }

    /// What comes out of it lies over it: the drops go in and the clock
    /// fades, into the glass that covers it; let go, they come back out.
    #[test]
    fn covered_its_drops_go_in_and_come_back() {
        let mut centre = Master::new();
        centre.set(Some(MIDDLE), PILL, 1.0);
        run(&mut centre, 3.0);
        assert_eq!(centre.shapes().len(), 1 + DROPS);
        centre.hold();
        run(&mut centre, 1.0);
        assert_eq!(centre.shapes().len(), 1, "only its glass");
        assert_eq!(centre.text(), 0.0);
        centre.cover(false);
        run(&mut centre, 1.0);
        assert_eq!(centre.shapes().len(), 1 + DROPS, "back out");
        assert_eq!(centre.text(), 1.0);
        centre.set(None, PILL, 1.0);
        centre.cover(true);
        assert!(!centre.held(), "on the bar nothing covers it");
    }

    #[test]
    fn a_beat_does_not_make_the_shape_jump() {
        // The same centre awake without music tells the swell from the breathing.
        let (mut loud, mut calm) = (asleep(), asleep());
        loud.hear([1.0; 4]);
        calm.poke();
        let swell =
            |loud: &Master, calm: &Master| loud.shapes()[0].half[0] - calm.shapes()[0].half[0];
        // A kick starts it moving at once, but from where it was.
        loud.step(MS);
        calm.step(MS);
        let first = swell(&loud, &calm);
        let mut full = 0f32;
        for _ in 0..(0.3 / MS) as usize {
            loud.step(MS);
            calm.step(MS);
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

    /// What the shell sends at `at` seconds of a song: a kick at 120 bpm
    /// that jumps up and falls slowly, a sweep through the mids and hats on
    /// the eighths, all at `volume`.
    fn song(at: f32, volume: f32) -> [f32; 4] {
        let kick = (-(at % 0.5) / 0.12).exp();
        let hat = 0.6 * (-(at % 0.25) / 0.05).exp();
        let sweep = 0.5 + 0.5 * (at * TAU / 4.0).sin();
        [0.25 + 0.75 * kick, 0.2 + 0.6 * sweep, 0.2 + 0.6 * (1.0 - sweep), hat].map(|b| b * volume)
    }

    /// Plays `beats(at)` to it at 30 a second for `seconds`, in steps of
    /// `dt`, looking at every frame.
    fn play(
        centre: &mut Master,
        seconds: f32,
        dt: f32,
        beats: impl Fn(f32) -> [f32; 4],
        mut look: impl FnMut(&Master),
    ) {
        // As many steps as `run` takes, so the two can be compared.
        let mut next = 0.0;
        for step in 0..(seconds / dt) as usize {
            let at = step as f32 * dt;
            if at >= next {
                centre.hear(beats(at));
                next += 1.0 / 30.0;
            }
            centre.step(dt);
            look(centre);
        }
    }

    /// How many kicks it felt.
    fn kicks(beats: impl Fn(f32) -> [f32; 4], seconds: f32) -> usize {
        let mut centre = asleep();
        let mut count = 0;
        play(&mut centre, seconds, DT, beats, |c| count += usize::from(c.since == DT));
        count
    }

    #[test]
    fn it_feels_the_kicks_and_not_a_held_note() {
        assert_eq!(onset(0.2, 0.2), 0.0);
        assert_eq!(onset(1.0, 0.0), 1.0);
        assert!(onset(0.9, 0.5) > 0.0 && onset(0.9, 0.5) < 1.0);
        // 120 bpm for 4 s: one kick every half second.
        let felt = kicks(|at| song(at, 1.0), 4.0);
        assert!((7..=8).contains(&felt), "{felt} kicks");
        assert_eq!(kicks(|_| [0.8, 0.3, 0.3, 0.1], 4.0), 1, "a held note starts once");
        assert_eq!(kicks(|_| [0.0; 4], 4.0), 0);
        // The same song very quiet still kicks: the gain finds it.
        let quiet = kicks(|at| song(at, 0.25), 4.0);
        assert!(quiet >= 6, "{quiet} kicks when quiet");
    }

    #[test]
    fn the_gain_finds_quiet_music_and_does_not_pump() {
        let level = |volume: f32| {
            let mut centre = asleep();
            let (mut low, mut high) = (f32::MAX, 0f32);
            let mut frame = 0;
            play(
                &mut centre,
                8.0,
                DT,
                |at| song(at, volume),
                |c| {
                    frame += 1;
                    if frame as f32 * DT > 4.0 {
                        (low, high) = (low.min(c.peak), high.max(c.peak));
                    }
                },
            );
            let mut most = 0f32;
            play(
                &mut centre,
                2.0,
                DT,
                |at| song(at, volume),
                |c| most = most.max(c.level[0].value),
            );
            (low, high, most)
        };
        let (low, high, loud) = level(1.0);
        // The kicks heard 30 times a second peak anywhere from 0.82 to 1:
        // the gain does not swing more than they do.
        assert!(high / low < 1.2, "the gain pumps: {low} to {high}");
        let (_, _, quiet) = level(0.3);
        assert!(quiet > 0.9 * loud, "quiet music moves it as much: {quiet} against {loud}");
        let (_, _, faint) = level(0.05);
        assert!(faint < 0.35, "near silence is not blown up: {faint}");
        // From a loud song to a quiet one the gain follows, in seconds.
        let mut centre = asleep();
        play(&mut centre, 4.0, DT, |at| song(at, 1.0), |_| {});
        play(&mut centre, 20.0, DT, |at| song(at, 0.3), |_| {});
        assert!(centre.peak < 0.35, "the gain came down: {}", centre.peak);
    }

    /// Feeds it anything at all and checks every frame.
    fn within_bounds(beats: impl Fn(f32) -> [f32; 4]) {
        let mut centre = asleep();
        let r = MIDDLE.w / 2.0;
        let [cx, cy] = MIDDLE.center();
        play(&mut centre, 6.0, DT, beats, |c| {
            let shapes = c.shapes();
            assert!(shapes.len() <= 8, "{} shapes", shapes.len());
            for s in &shapes {
                let [x, y] = s.center;
                let far = (x - cx).hypot(y - cy) + s.half[0].max(s.half[1]);
                assert!(far.is_finite() && far < 3.1 * r, "reaches {far}");
                assert!(y - s.half[1] > PILL.y + PILL.h, "covers the pill: {s:?}");
            }
            // The clock sits on the middle, which always stays glass.
            let master = shapes[0];
            assert_eq!(master.center, [cx, cy]);
            let squeeze = 1.0 + master.stretch[0].hypot(master.stretch[1]);
            assert!(master.half[0] / squeeze > 0.8 * r, "{master:?}");
            for i in 0..16 {
                let a = i as f32 * TAU / 16.0;
                let p = [cx + a.cos() * 0.8 * r, cy + a.sin() * 0.8 * r];
                assert!(crate::goo::field(&shapes, p) < 0.0, "the clock shows through at {p:?}");
            }
        });
    }

    #[test]
    fn any_music_stays_within_bounds() {
        within_bounds(|_| [1.0; 4]);
        within_bounds(|at| song(at, 1.0));
        // Kicks at the punch's own swing must not wind it up.
        let swing = PUNCH.response;
        within_bounds(|at| if at % swing < swing / 2.0 { [1.0; 4] } else { [0.0; 4] });
        within_bounds(|at| {
            // Anything at all, from a fixed seed.
            let mut x = (at * 30.0) as u32 ^ 0x9e37_79b9;
            std::array::from_fn(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f32 / (1 << 24) as f32 * 3.0 - 1.0
            })
        });
    }

    #[test]
    fn its_outline_never_jumps() {
        // Each millisecond the outline moves a little, whatever starts or
        // stops, as seen at points around it. At the hardest kick a lobe
        // swells at about 4 px a millisecond: fast, but never a jump.
        let probe = |shapes: &[GlassShape]| -> Vec<f32> {
            let [cx, cy] = MIDDLE.center();
            let mut d = Vec::new();
            for ring in [0.9, 1.1, 1.3, 1.6, 2.0] {
                for i in 0..32 {
                    let a = i as f32 * TAU / 32.0;
                    let r = ring * MIDDLE.w / 2.0;
                    d.push(crate::goo::field(shapes, [cx + a.cos() * r, cy + a.sin() * r]));
                }
            }
            d
        };
        for beats in [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            [1.0; 4],
        ] {
            let mut centre = asleep();
            let mut last = probe(&centre.shapes());
            let mut most = 0f32;
            // On for a second, then off.
            play(
                &mut centre,
                2.0,
                MS,
                |at| if at < 1.0 { beats } else { [0.0; 4] },
                |c| {
                    let now = probe(&c.shapes());
                    for (a, b) in last.iter().zip(&now) {
                        most = most.max((a - b).abs());
                    }
                    last = now;
                },
            );
            assert!(most < 4.5, "{beats:?}: the outline moved {most} px in a millisecond");
        }
    }

    #[test]
    fn the_same_music_makes_the_same_shapes() {
        let (mut a, mut b) = (asleep(), asleep());
        let mut frames = Vec::new();
        play(&mut a, 3.0, DT, |at| song(at, 0.7), |c| frames.push(c.shapes()));
        let mut at = 0;
        play(
            &mut b,
            3.0,
            DT,
            |at| song(at, 0.7),
            |c| {
                assert_eq!(c.shapes(), frames[at]);
                at += 1;
            },
        );
    }

    #[test]
    fn after_a_song_it_is_its_idle_self_and_rests() {
        let (mut loud, mut calm) = (asleep(), asleep());
        calm.poke();
        play(&mut loud, 5.0, DT, |at| song(at, 1.0), |_| {});
        run(&mut calm, 5.0);
        assert!(loud.shapes().len() > 1 + DROPS, "the lobes are out");
        run(&mut loud, 1.0);
        run(&mut calm, 1.0);
        assert_eq!(loud.shapes(), calm.shapes(), "silent, it is its idle self again");
        assert_eq!(loud.shapes().len(), 1 + DROPS, "no lobes left to draw");
        run(&mut loud, AWAKE + 1.0);
        assert!(!loud.step(DT), "and it rests");
    }

    #[test]
    fn nothing_moves_it_to_music_before_its_drops_are_out() {
        // On its way down from the pill.
        let (mut loud, mut calm) = (Master::new(), Master::new());
        loud.set(Some(MIDDLE), PILL, 1.0);
        calm.set(Some(MIDDLE), PILL, 1.0);
        for _ in 0..20 {
            loud.hear([1.0; 4]);
            loud.step(DT);
            calm.step(DT);
            assert_eq!(loud.shapes()[0], calm.shapes()[0]);
            assert_eq!(loud.glow(), 0.0);
        }
    }

    #[test]
    fn turned_off_it_does_not_hear() {
        let (mut off, mut calm) = (asleep(), asleep());
        off.liven(0.0);
        assert!(!off.hear([1.0; 4]), "nothing wakes it");
        off.poke();
        calm.poke();
        play(&mut off, 1.0, DT, |at| song(at, 1.0), |_| {});
        run(&mut calm, 1.0);
        assert_eq!(off.shapes(), calm.shapes());
    }
}
