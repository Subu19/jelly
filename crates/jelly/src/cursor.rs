//! Pointer images from the system's cursor theme, and Jelly's own pointer:
//! a drop of glass whose tip is the hotspot, drawn by pointer.frag over a
//! lens. All of it hangs below and right of what is aimed at.

use std::{collections::HashMap, time::Instant};

use jelly_core::{
    blob::GlassShape,
    config::Pointer,
    spring::{Spring, Tuning},
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::element::{Id, memory::MemoryRenderBuffer},
    },
    input::pointer::{CursorIcon, CursorImageStatus},
    utils::{Logical, Point, Transform},
};
use xcursor::{CursorTheme, parser::parse_xcursor};

use crate::state::Jelly;

pub type CursorImage = (MemoryRenderBuffer, Point<i32, Logical>);

pub struct Cursors {
    theme: CursorTheme,
    size: u32,
    loaded: HashMap<CursorIcon, CursorImage>,
    pub droplet: Droplet,
}

impl Cursors {
    pub fn new() -> Cursors {
        let theme = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE").ok().and_then(|size| size.parse().ok());
        Cursors {
            theme: CursorTheme::load(&theme),
            size: size.unwrap_or(24),
            loaded: HashMap::new(),
            droplet: Droplet::new(),
        }
    }

    /// The system's pointer size, in pixels (24 by default).
    pub fn size(&self) -> u32 {
        self.size
    }

    // ponytail: shows the first picture of moving cursors, animate them if
    // anyone misses it.
    pub fn get(&mut self, icon: CursorIcon) -> CursorImage {
        if let Some(image) = self.loaded.get(&icon) {
            return image.clone();
        }
        let names = std::iter::once(icon.name()).chain(icon.alt_names().iter().copied());
        let image = names
            .chain(["default", "left_ptr"])
            .find_map(|name| self.load(name))
            .unwrap_or_else(fallback);
        self.loaded.insert(icon, image.clone());
        image
    }

    fn load(&self, name: &str) -> Option<CursorImage> {
        let images = parse_xcursor(&std::fs::read(self.theme.load_icon(name)?).ok()?)?;
        let image = images.iter().min_by_key(|image| image.size.abs_diff(self.size))?;
        let size = (image.width as i32, image.height as i32);
        // The parser swaps the bytes for us: these are R, G, B, A in memory.
        let pixels = &image.pixels_rgba;
        let hotspot = (image.xhot as i32, image.yhot as i32);
        Some((buffer(pixels, size), hotspot.into()))
    }
}

fn buffer(pixels: &[u8], size: (i32, i32)) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(pixels, Fourcc::Abgr8888, size, 1, Transform::Normal, None)
}

/// A plain arrow for systems without any cursor theme.
fn fallback() -> CursorImage {
    const SIZE: i32 = 16;
    let mut pixels = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let edge = x == 0 || y == SIZE - 1 || x == y || x == y - 1;
            let color = match (x <= y, edge) {
                (false, _) => [0; 4],
                (true, true) => [0, 0, 0, 255],
                (true, false) => [255; 4],
            };
            pixels.extend(color);
        }
    }
    (buffer(&pixels, (SIZE, SIZE)), (0, 0).into())
}

/// The belly swinging after the tip: a short lag and a jelly's bounce. The
/// tip never trails: it is on the hotspot every frame.
const FOLLOW: Tuning = Tuning { response: 0.13, damping: 0.5 };
/// One kind into the next: quick, read as the new one halfway.
const MORPH: Tuning = Tuning { response: 0.15, damping: 0.9 };
/// The belly filling or draining: quick, with a little jelly.
const FILL: Tuning = Tuning { response: 0.14, damping: 0.6 };
const PRESS: Tuning = Tuning { response: 0.1, damping: 0.5 };
/// Layout pixels to one of the units below and in pointer.frag.
pub const UNIT: f32 = 0.85;
/// The middle of the tip's rounding, and of the belly at rest, from the
/// hotspot; and their radii.
const TIP: [f32; 2] = [0.6, 1.0];
const BELLY: [f32; 2] = [8.2, 13.4];
const TIP_ROUND: f32 = 0.9;
const ROUND: f32 = 6.2;
/// The belly over a link.
const FULL: f32 = 7.4;
/// The farthest the belly swings from where it hangs.
const MOST_SWING: f32 = 5.0;
/// How much shorter the drop is pressed.
const SQUASH: f32 = 0.28;
/// Farther than this from the hotspot it was put there (a warp, another
/// monitor), not moved: it is there at once.
const JUMP: f32 = 300.0;

/// The kinds pointer.frag draws, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Arrow,
    Hand,
    Text,
    Move,
    Resize,
    Cross,
    No,
    Wait,
    Progress,
    Help,
    ZoomIn,
    ZoomOut,
    Copy,
    Alias,
    Menu,
    Grab,
    Grabbing,
}

/// The kind for a cursor, and its angle in degrees, clockwise from along x.
pub fn kind(icon: CursorIcon) -> (Kind, f32) {
    use CursorIcon as I;
    match icon {
        I::Default => (Kind::Arrow, 0.0),
        I::ContextMenu => (Kind::Menu, 0.0),
        I::Help => (Kind::Help, 0.0),
        I::Pointer => (Kind::Hand, 0.0),
        I::Progress => (Kind::Progress, 0.0),
        I::Wait => (Kind::Wait, 0.0),
        I::Cell | I::Crosshair => (Kind::Cross, 0.0),
        I::Text => (Kind::Text, 0.0),
        I::VerticalText => (Kind::Text, 90.0),
        I::Alias => (Kind::Alias, 0.0),
        I::Copy => (Kind::Copy, 0.0),
        I::Move | I::AllScroll => (Kind::Move, 0.0),
        I::NoDrop | I::NotAllowed => (Kind::No, 0.0),
        I::Grab => (Kind::Grab, 0.0),
        I::Grabbing => (Kind::Grabbing, 0.0),
        I::EResize | I::WResize | I::EwResize | I::ColResize => (Kind::Resize, 0.0),
        I::NResize | I::SResize | I::NsResize | I::RowResize => (Kind::Resize, 90.0),
        I::NeResize | I::SwResize | I::NeswResize => (Kind::Resize, -45.0),
        I::NwResize | I::SeResize | I::NwseResize => (Kind::Resize, 45.0),
        I::ZoomIn => (Kind::ZoomIn, 0.0),
        I::ZoomOut => (Kind::ZoomOut, 0.0),
        _ => (Kind::Arrow, 0.0),
    }
}

/// Whether a kind is the drop, with or without a badge, and not a bare
/// glyph around the hotspot. As `glassy` in pointer.frag.
fn is_drop(kind: Kind) -> bool {
    use Kind as K;
    matches!(kind, K::Hand | K::Arrow | K::Progress | K::Help | K::Copy | K::Alias | K::Menu)
}

/// Jelly's pointer: a drop of glass, its tip on the hotspot and its belly
/// swinging after it on a spring. It fills with the accent over a link,
/// squashes under a press, and melts into the glyph of any other kind.
pub struct Droplet {
    pub glass: Id,
    pub id: Id,
    at: [Spring; 2],
    round: Spring,
    accent: Spring,
    press: Spring,
    pressed: bool,
    from: Kind,
    to: Kind,
    morph: Spring,
    angle: Spring,
    /// The angle of the kind it comes from, in degrees.
    from_angle: f32,
    born: Instant,
}

/// What the pointer looks like now: the lens under the drop (layout pixels,
/// empty without a drop) and how much accent it takes; `u_shape`, `u_move`
/// and the belly's radius for pointer.frag, and the angle of the glyph it
/// comes from, in radians.
#[derive(Clone, Debug, PartialEq)]
pub struct DropShape {
    pub lens: Vec<GlassShape>,
    pub accent: f32,
    pub shape: [f32; 4],
    pub motion: [f32; 4],
    pub round: f32,
    pub from_angle: f32,
}

impl Droplet {
    fn new() -> Droplet {
        let at = [Spring::new(f32::MAX), Spring::new(f32::MAX)];
        let (press, morph, angle) = (Spring::new(0.0), Spring::new(1.0), Spring::new(0.0));
        let (from, to, born) = (Kind::Arrow, Kind::Arrow, Instant::now());
        let from_angle = 0.0;
        Droplet {
            glass: Id::new(),
            id: Id::new(),
            at,
            round: Spring::new(ROUND),
            accent: Spring::new(0.0),
            press,
            pressed: false,
            from,
            to,
            morph,
            angle,
            from_angle,
            born,
        }
    }

    /// Moves on by `dt` towards the hotspot `to`, showing `icon`. `calm`:
    /// no motion (reduced, Minimal, or not drawn), all is where it goes at
    /// once. True while it moves.
    pub fn step(&mut self, to: [f32; 2], icon: CursorIcon, calm: bool, dt: f32) -> bool {
        let (kind, angle) = kind(icon);
        if kind != self.to {
            // Back to the one it came from, it turns round where it is. Past
            // halfway it is the one it went to, and goes on from there, that
            // one as large as it had got.
            let back = kind == self.from;
            if back || self.morph.value >= 0.5 {
                self.from = self.to;
                self.from_angle = self.angle.value;
                let velocity = if back { -self.morph.velocity } else { 0.0 };
                self.morph = Spring::new((1.0 - self.morph.value).clamp(0.0, 1.0));
                self.morph.velocity = velocity;
            }
            self.to = kind;
            // A new kind is turned as it should be; the same turns there.
            self.angle = Spring::new(angle);
        }
        // Half a turn round, a double arrow is the same: the short way.
        let turn = (angle - self.angle.value + 90.0).rem_euclid(180.0) - 90.0;
        let angle = self.angle.value + turn;
        let round = if kind == Kind::Hand { FULL } else { ROUND };
        let accent = if matches!(kind, Kind::Hand | Kind::Grabbing) { 1.0 } else { 0.0 };
        let far = (to[0] - self.at[0].value).hypot(to[1] - self.at[1].value) > JUMP;
        let [x, y] = &mut self.at;
        let springs = [
            (x, to[0], FOLLOW, calm || far),
            (y, to[1], FOLLOW, calm || far),
            (&mut self.round, round, FILL, calm),
            (&mut self.accent, accent, FILL, calm),
            (&mut self.press, if self.pressed { 1.0 } else { 0.0 }, PRESS, calm),
            (&mut self.morph, 1.0, MORPH, calm),
            (&mut self.angle, angle, MORPH, calm),
        ];
        let mut moving = false;
        for (spring, target, tuning, snap) in springs {
            match snap {
                true => *spring = Spring::new(target),
                false => moving |= spring.step(target, tuning, dt),
            }
        }
        moving
    }

    pub fn press(&mut self, down: bool) {
        self.pressed = down;
    }

    /// Whether it shows a spinner, which turns every frame: going to one,
    /// or still melting out of one.
    pub fn spins(&self) -> bool {
        let spinner = |kind: Kind| matches!(kind, Kind::Wait | Kind::Progress);
        spinner(self.to) || spinner(self.from) && self.morph.value < 1.0
    }

    /// Its shape with the hotspot at `hotspot`, `size` pointer pixels to
    /// one of the system's (24 is 1).
    pub fn shape(&self, hotspot: [f32; 2], size: f32) -> DropShape {
        let unit = size * UNIT;
        // It swings freely at first, and ever less towards its limit.
        let trail = [0, 1].map(|at| self.at[at].value - hotspot[at]);
        // Put there and not stepped yet, as at the very start: it just hangs.
        let far = trail[0].hypot(trail[1]) > JUMP;
        let trail = trail.map(|t| if far { 0.0 } else { t / unit });
        let long = trail[0].hypot(trail[1]);
        let swing = if long > 0.0 { MOST_SWING * (long / MOST_SWING).tanh() / long } else { 0.0 };
        let press = self.press.value;
        let way =
            [0, 1].map(|at| (BELLY[at] - TIP[at]) * (1.0 - SQUASH * press) + trail[at] * swing);
        let length = way[0].hypot(way[1]);
        // The same jelly in it: longer is thinner, shorter is fatter.
        let rest = (BELLY[0] - TIP[0]).hypot(BELLY[1] - TIP[1]);
        let round = self.round.value * (rest / length.max(1.0)).sqrt().clamp(0.85, 1.15);
        // The tip always sticks out of the belly.
        let out = (round + 2.0).max(length) / length.max(1e-3);
        let belly = [0, 1].map(|at| TIP[at] + way[at] * out);
        let morph = self.morph.value.clamp(0.0, 1.0);
        // Turning into a glyph the drop is drawn up into its tip, and out of
        // it coming back: `sizes` in pointer.frag.
        let grown = match (is_drop(self.from), is_drop(self.to)) {
            (true, true) => 1.0,
            (true, false) => (1.0 - morph).sqrt(),
            (false, true) => morph.sqrt(),
            (false, false) => 0.0,
        };
        // Beads from the belly to the tip, each as wide as the drop is there.
        let bead = |t: f32| {
            let r = ((TIP_ROUND + (round - TIP_ROUND) * t) * unit * grown).max(0.5);
            GlassShape {
                center: [0, 1]
                    .map(|at| hotspot[at] + (TIP[at] + (belly[at] - TIP[at]) * t) * unit * grown),
                half: [r; 2],
                radius: r,
                ..GlassShape::default()
            }
        };
        let lens = match grown > 0.3 {
            true => [1.0, 0.75, 0.55, 0.38].map(bead).to_vec(),
            false => Vec::new(),
        };
        let angle = self.angle.value.to_radians();
        let shape = [self.from as u8 as f32, self.to as u8 as f32, morph, angle];
        // Only a spinner tells the time: anything else stays the same picture.
        let seconds = match self.spins() {
            true => self.born.elapsed().as_secs_f32() % 3600.0,
            false => 0.0,
        };
        let motion = [belly[0], belly[1], press.clamp(0.0, 1.2), seconds];
        let accent = self.accent.value.clamp(0.0, 1.0);
        DropShape { lens, accent, shape, motion, round, from_angle: self.from_angle.to_radians() }
    }
}

impl Jelly {
    /// Jelly's pointer stands in for every named cursor, unless the user
    /// chose the system's pointer. Over a fullscreen window it is the
    /// system's, which the display shows on its own plane.
    pub fn droplet_shown(&self) -> bool {
        let plain = matches!(self.cursor, CursorImageStatus::Named(_));
        let screen = self.screen_at(self.pointer.current_location());
        let covered = screen.is_none_or(|screen| self.hides_panels(screen.id));
        self.config.pointer == Pointer::Jelly && plain && self.lock.is_none() && !covered
    }

    /// A button went down or up: the pointer squashes or springs back.
    pub fn press_pointer(&mut self, down: bool) {
        self.cursors.droplet.press(down);
        if self.droplet_shown() {
            let here = self.screen_at(self.pointer.current_location()).map(|s| s.id);
            self.queue_redraw_where(|id| Some(id) == here);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 120.0;
    const AT: [f32; 2] = [100.0, 100.0];

    /// Its shape with the hotspot where the lens rests.
    fn now(drop: &Droplet) -> DropShape {
        drop.shape(drop.at.each_ref().map(|spring| spring.value), 1.0)
    }

    /// Steps until it rests; how many frames that took.
    fn settle(drop: &mut Droplet, to: [f32; 2], icon: CursorIcon) -> usize {
        let frames = (0..600).take_while(|_| drop.step(to, icon, false, FRAME)).count();
        assert!(frames < 600, "never rests: {:?}", now(drop));
        frames
    }

    /// How far the belly hangs from the hotspot, in units.
    fn hangs(shape: &DropShape) -> f32 {
        shape.motion[0].hypot(shape.motion[1])
    }

    #[test]
    fn the_belly_swings_after_the_tip_and_rests_below_and_right_of_it() {
        let mut drop = Droplet::new();
        assert!(!drop.step(AT, CursorIcon::Default, false, FRAME), "it starts where it is");
        let to = [160.0, 100.0];
        drop.step(to, CursorIcon::Default, false, FRAME);
        let shape = drop.shape(to, 1.0);
        let behind = BELLY[0] - shape.motion[0];
        assert!(behind > 0.0 && behind < MOST_SWING + 0.01, "it lags, never far: {shape:?}");
        settle(&mut drop, to, CursorIcon::Default);
        let rest = now(&drop);
        assert_eq!((rest.motion[..2].to_vec(), rest.round), (BELLY.to_vec(), ROUND));
        // Nothing of it lies on what is aimed at, up and left of the tip.
        for bead in &rest.lens {
            assert!(bead.center[0] > to[0] && bead.center[1] - bead.radius > to[1], "{bead:?}");
        }
        assert!(!drop.step(to, CursorIcon::Default, false, FRAME), "at rest it asks for nothing");
    }

    #[test]
    fn drawn_before_it_ever_moved_it_just_hangs() {
        let shape = Droplet::new().shape(AT, 1.0);
        assert_eq!(shape.motion[..2], BELLY, "{shape:?}");
    }

    #[test]
    fn the_tip_sticks_out_however_it_is_thrown_and_pressed() {
        for (x, y) in [(1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (0.4, 1.0)] {
            let mut drop = Droplet::new();
            settle(&mut drop, AT, CursorIcon::Pointer);
            drop.press(true);
            for n in 1..60 {
                let to = [AT[0] + x * 25.0 * n as f32, AT[1] + y * 25.0 * n as f32];
                drop.step(to, CursorIcon::Pointer, false, FRAME);
                let shape = drop.shape(to, 1.0);
                let away = (shape.motion[0] - TIP[0]).hypot(shape.motion[1] - TIP[1]);
                assert!(away >= shape.round + 1.9 && away < 26.0, "{shape:?}");
            }
        }
    }

    #[test]
    fn a_press_squashes_and_springs_back() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        let rest = now(&drop);
        drop.press(true);
        settle(&mut drop, AT, CursorIcon::Default);
        let down = now(&drop);
        assert!(hangs(&down) < hangs(&rest) && down.round > rest.round, "shorter and fatter");
        assert_eq!(down.motion[2], 1.0);
        drop.press(false);
        settle(&mut drop, AT, CursorIcon::Default);
        assert_eq!(now(&drop), rest);
    }

    #[test]
    fn a_link_fills_the_drop_and_a_glyph_has_no_glass() {
        let mut drop = Droplet::new();
        settle(&mut drop, AT, CursorIcon::Pointer);
        let hand = now(&drop);
        assert!(hand.round > ROUND && hand.accent == 1.0, "a link swells into the accent");
        for icon in [CursorIcon::Text, CursorIcon::NsResize, CursorIcon::Grab, CursorIcon::Wait] {
            settle(&mut drop, AT, icon);
            assert!(now(&drop).lens.is_empty(), "{icon:?} covers nothing");
        }
        settle(&mut drop, AT, CursorIcon::Copy);
        assert_eq!(now(&drop).round, ROUND, "a drop again, with its badge");
    }

    #[test]
    fn one_kind_melts_into_the_next_within_a_tenth_of_a_second() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        drop.step(AT, CursorIcon::Text, false, FRAME);
        let [from, to, morph, _] = now(&drop).shape;
        assert_eq!((from, to), (Kind::Arrow as u8 as f32, Kind::Text as u8 as f32));
        assert!(morph > 0.0 && morph < 0.5);
        (0..12).for_each(|_| _ = drop.step(AT, CursorIcon::Text, false, FRAME));
        assert!(now(&drop).shape[2] > 0.5, "it reads as text in 0.1 s");
    }

    #[test]
    fn turned_back_midway_it_goes_back_from_where_it_is() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        (0..4).for_each(|_| _ = drop.step(AT, CursorIcon::Text, false, FRAME));
        let size = |drop: &Droplet| now(drop).lens[0].radius;
        let before = size(&drop);
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!((size(&drop) - before).abs() < 1.0, "no jump: {before} to {}", size(&drop));
        settle(&mut drop, AT, CursorIcon::Default);
        assert_eq!(now(&drop).lens[0].radius, ROUND * UNIT);
    }

    #[test]
    fn a_resize_turns_the_short_way_round() {
        let mut drop = Droplet::new();
        settle(&mut drop, AT, CursorIcon::NsResize);
        assert_eq!(now(&drop).shape[3], 90f32.to_radians());
        drop.step(AT, CursorIcon::NwseResize, false, FRAME);
        settle(&mut drop, AT, CursorIcon::NwseResize);
        assert!((now(&drop).shape[3] - 45f32.to_radians()).abs() < 1e-4);
        settle(&mut drop, AT, CursorIcon::NeswResize);
        // A quarter turn, never three.
        assert!((now(&drop).shape[3] + 45f32.to_radians()).abs() < 1e-4);
    }

    #[test]
    fn only_a_spinner_turns_by_itself() {
        let mut drop = Droplet::new();
        settle(&mut drop, AT, CursorIcon::Default);
        assert!(!drop.spins());
        assert_eq!(now(&drop).motion[3], 0.0, "a still picture");
        settle(&mut drop, AT, CursorIcon::Wait);
        assert!(drop.spins());
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!(drop.spins(), "melting out of the wait");
        settle(&mut drop, AT, CursorIcon::Default);
        assert!(!drop.spins(), "a drop again, and still");
    }

    #[test]
    fn calm_or_a_jump_puts_it_there_at_once() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!(!drop.step([150.0, 100.0], CursorIcon::Pointer, true, FRAME));
        assert_eq!(now(&drop).motion[..2], BELLY);
        assert_eq!(now(&drop).accent, 1.0);
        drop.step([150.0, 900.0], CursorIcon::Pointer, false, FRAME);
        assert_eq!(
            drop.at.each_ref().map(|s| s.value),
            [150.0, 900.0],
            "another monitor is no journey"
        );
    }
}
