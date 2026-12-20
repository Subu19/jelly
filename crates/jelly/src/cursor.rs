//! Pointer images from the system's cursor theme, and Jelly's own pointer:
//! a glass lens, and a glyph on the hotspot drawn by pointer.frag.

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

/// The lens trailing the hotspot: a short lag with a little bounce. The
/// glyph never trails: it is drawn on the hotspot every frame.
const FOLLOW: Tuning = Tuning { response: 0.09, damping: 0.72 };
/// One glyph into the next: quick, read as the new one halfway.
const MORPH: Tuning = Tuning { response: 0.1, damping: 0.9 };
/// The lens taking a kind's shape: quick, with a little jelly.
const LENS: Tuning = Tuning { response: 0.14, damping: 0.68 };
const PRESS: Tuning = Tuning { response: 0.1, damping: 0.6 };
/// How much smaller the lens is pressed.
const SQUASH: f32 = 0.2;
/// The most it stretches along its way, and the speed in pixels per
/// second that takes it there.
const MOST_STRETCH: f32 = 0.6;
const FULL_SPEED: f32 = 2400.0;
/// The most the lens trails, in pointer pixels: the dot never leaves it.
const MOST_TRAIL: f32 = 9.0;
/// The glyph's size, to the shapes in pointer.frag.
pub const GLYPH: f32 = 0.65;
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

/// The lens a kind shows, in pointer pixels: half its size, its corner,
/// how much it stretches along the kind's angle, how much of the accent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lens {
    half: [f32; 2],
    radius: f32,
    stretch: f32,
    accent: f32,
}

fn lens(kind: Kind, angle: f32) -> Lens {
    let round = |r: f32| Lens { half: [r; 2], radius: r, stretch: 0.0, accent: 0.0 };
    match kind {
        // A glass I-beam, upright or on its side.
        Kind::Text if angle != 0.0 => Lens { half: [11.0, 3.0], ..round(3.0) },
        Kind::Text => Lens { half: [3.0, 11.0], ..round(3.0) },
        Kind::Hand => Lens { accent: 1.0, ..round(15.0) },
        Kind::Grabbing => Lens { accent: 1.0, ..round(10.5) },
        Kind::Resize => Lens { stretch: 0.7, ..round(11.0) },
        Kind::Grab | Kind::Move | Kind::ZoomIn | Kind::ZoomOut => round(14.0),
        Kind::Wait | Kind::Progress | Kind::No => round(13.0),
        Kind::Cross => round(9.0),
        _ => round(12.0),
    }
}

/// The glyph pointer.frag draws on the hotspot for a kind: the plain dot
/// for the arrow and the link, whose lenses tell them apart.
fn glyph(kind: Kind) -> f32 {
    const DOT: f32 = 17.0;
    match kind {
        Kind::Arrow | Kind::Hand => DOT,
        _ => kind as u8 as f32,
    }
}

/// Jelly's pointer: a glass lens trailing the hotspot on a spring, taking
/// each kind's shape, and a glyph right on the hotspot. It stretches along
/// its way and squashes under a press.
pub struct Droplet {
    pub glass: Id,
    pub id: Id,
    at: [Spring; 2],
    half: [Spring; 2],
    radius: Spring,
    stretch: Spring,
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

/// What the pointer looks like now: the lens (layout pixels) and how much
/// accent it takes; the glyph's `u_shape` and `u_move` for pointer.frag,
/// and the angle of the glyph it comes from, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShape {
    pub lens: GlassShape,
    pub accent: f32,
    pub shape: [f32; 4],
    pub motion: [f32; 4],
    pub from_angle: f32,
}

impl Droplet {
    fn new() -> Droplet {
        let at = [Spring::new(f32::MAX), Spring::new(f32::MAX)];
        let (press, morph, angle) = (Spring::new(0.0), Spring::new(1.0), Spring::new(0.0));
        let (from, to, born) = (Kind::Arrow, Kind::Arrow, Instant::now());
        let from_angle = 0.0;
        let rest = lens(Kind::Arrow, 0.0);
        Droplet {
            glass: Id::new(),
            id: Id::new(),
            at,
            half: rest.half.map(Spring::new),
            radius: Spring::new(rest.radius),
            stretch: Spring::new(0.0),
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
            // Past halfway it is the one it went to: it goes on from there.
            if self.morph.value >= 0.5 {
                self.from = self.to;
                self.from_angle = self.angle.value;
                self.morph = Spring::new(0.0);
            }
            self.to = kind;
            // A new kind is turned as it should be; the same turns there.
            self.angle = Spring::new(angle);
        }
        // Half a turn round, a double arrow is the same: the short way.
        let turn = (angle - self.angle.value + 90.0).rem_euclid(180.0) - 90.0;
        let angle = self.angle.value + turn;
        let shape = lens(kind, angle);
        let far = (to[0] - self.at[0].value).hypot(to[1] - self.at[1].value) > JUMP;
        let [x, y] = &mut self.at;
        let [w, h] = &mut self.half;
        let springs = [
            (x, to[0], FOLLOW, calm || far),
            (y, to[1], FOLLOW, calm || far),
            (w, shape.half[0], LENS, calm),
            (h, shape.half[1], LENS, calm),
            (&mut self.radius, shape.radius, LENS, calm),
            (&mut self.stretch, shape.stretch, LENS, calm),
            (&mut self.accent, shape.accent, LENS, calm),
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
        let squash = (1.0 - SQUASH * self.press.value) * size;
        // Stretched along its way, and along a resize's angle.
        let velocity = self.at.each_ref().map(|spring| spring.velocity);
        let speed = velocity[0].hypot(velocity[1]);
        let amount = (speed / FULL_SPEED).min(1.0) * MOST_STRETCH;
        let along = match speed > 1.0 {
            true => velocity.map(|v| v / speed * amount),
            false => [0.0; 2],
        };
        let angle = self.angle.value.to_radians();
        let axis = [angle.cos(), angle.sin()];
        let resize = axis.map(|d| d * self.stretch.value.max(0.0));
        // A stretch has no sign: either way along the axis lengthens it.
        let along = match along[0] * axis[0] + along[1] * axis[1] < 0.0 {
            true => along.map(|a| -a),
            false => along,
        };
        let stretch = [along[0] + resize[0], along[1] + resize[1]];
        let long = stretch[0].hypot(stretch[1]);
        let most = MOST_STRETCH + 0.3;
        let stretch = stretch.map(|s| if long > most { s / long * most } else { s });
        let half = self.half.each_ref().map(|h| h.value.max(1.0) * squash);
        let trail = [0, 1].map(|at| self.at[at].value - hotspot[at]);
        let (long, most) = (trail[0].hypot(trail[1]), MOST_TRAIL * size);
        let trail = trail.map(|t| if long > most { t / long * most } else { t });
        let lens = GlassShape {
            center: [hotspot[0] + trail[0], hotspot[1] + trail[1]],
            half,
            radius: (self.radius.value * squash).clamp(0.0, half[0].min(half[1])),
            stretch,
            ..GlassShape::default()
        };
        let morph = self.morph.value.clamp(0.0, 1.0);
        let shape = [glyph(self.from), glyph(self.to), morph, angle];
        // Only a spinner tells the time: anything else stays the same picture.
        let seconds = match self.spins() {
            true => self.born.elapsed().as_secs_f32() % 3600.0,
            false => 0.0,
        };
        let motion = [0.0, 0.0, self.press.value.clamp(0.0, 1.2), seconds];
        let accent = self.accent.value.clamp(0.0, 1.0);
        DropShape { lens, accent, shape, motion, from_angle: self.from_angle.to_radians() }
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

    #[test]
    fn the_lens_trails_the_hotspot_and_rests_on_it_while_the_glyph_never_trails() {
        let mut drop = Droplet::new();
        assert!(!drop.step(AT, CursorIcon::Default, false, FRAME), "it starts where it is");
        let to = [160.0, 100.0];
        drop.step(to, CursorIcon::Default, false, FRAME);
        let shape = drop.shape(to, 1.0);
        let behind = to[0] - shape.lens.center[0];
        assert!(behind > 0.0 && behind <= MOST_TRAIL, "it lags, never far: {shape:?}");
        assert!(shape.lens.stretch[0] > 0.0 && shape.lens.stretch[1] == 0.0, "along its way");
        assert_eq!(shape.motion[..2], [0.0; 2], "the glyph is on the hotspot");
        settle(&mut drop, to, CursorIcon::Default);
        let rest = now(&drop).lens;
        assert_eq!((rest.center, rest.stretch, rest.half), (to, [0.0; 2], [12.0; 2]));
        assert!(!drop.step(to, CursorIcon::Default, false, FRAME), "at rest it asks for nothing");
    }

    #[test]
    fn a_press_squashes_and_springs_back() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        drop.press(true);
        settle(&mut drop, AT, CursorIcon::Default);
        assert!(now(&drop).lens.half[0] < 12.0);
        assert_eq!(now(&drop).motion[2], 1.0);
        drop.press(false);
        settle(&mut drop, AT, CursorIcon::Default);
        assert_eq!(now(&drop).lens.half, [12.0; 2]);
    }

    #[test]
    fn each_kind_has_its_lens() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        settle(&mut drop, AT, CursorIcon::Pointer);
        let hand = now(&drop);
        assert!(hand.lens.half[0] > 12.0 && hand.accent == 1.0, "a link swells into the accent");
        settle(&mut drop, AT, CursorIcon::Text);
        let text = now(&drop);
        assert!(text.lens.half[1] > 3.0 * text.lens.half[0], "text is a tall beam: {text:?}");
        assert_eq!(text.accent, 0.0);
        settle(&mut drop, AT, CursorIcon::VerticalText);
        let side = now(&drop).lens;
        assert!(side.half[0] > 3.0 * side.half[1], "on its side: {side:?}");
        settle(&mut drop, AT, CursorIcon::NsResize);
        let resize = now(&drop).lens;
        assert!(resize.stretch[1] > 0.5 && resize.stretch[0].abs() < 1e-3, "{resize:?}");
        settle(&mut drop, AT, CursorIcon::Grabbing);
        assert!(now(&drop).lens.half[0] < 12.0 && now(&drop).accent == 1.0);
    }

    #[test]
    fn one_glyph_melts_into_the_next_within_a_tenth_of_a_second() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        drop.step(AT, CursorIcon::Text, false, FRAME);
        let [from, to, morph, _] = now(&drop).shape;
        assert_eq!((from, to), (17.0, Kind::Text as u8 as f32));
        assert!(morph > 0.0 && morph < 0.5);
        (0..12).for_each(|_| _ = drop.step(AT, CursorIcon::Text, false, FRAME));
        assert!(now(&drop).shape[2] > 0.5, "it reads as text in 0.1 s");
        // The link and the arrow share the dot: the lens tells them apart.
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Pointer, true, FRAME);
        assert_eq!(now(&drop).shape[..2], [17.0; 2]);
    }

    #[test]
    fn a_resize_lens_looks_the_same_dragged_either_way() {
        let stretch = |by: f32| {
            let mut drop = Droplet::new();
            settle(&mut drop, AT, CursorIcon::NsResize);
            let to = [AT[0], AT[1] + by];
            drop.step(to, CursorIcon::NsResize, false, FRAME);
            drop.shape(to, 1.0).lens.stretch[1]
        };
        assert!((stretch(40.0) - stretch(-40.0)).abs() < 1e-4);
        assert!(stretch(40.0) > 0.7, "moving along it, longer still");
    }

    #[test]
    fn every_kind_but_the_arrow_and_the_link_has_its_own_glyph() {
        let mut drop = Droplet::new();
        for icon in [CursorIcon::Copy, CursorIcon::Help, CursorIcon::Grab, CursorIcon::Alias] {
            drop.step(AT, icon, true, FRAME);
            assert_ne!(now(&drop).shape[1], 17.0, "{icon:?}");
        }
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
        assert!(!drop.spins(), "a dot again, and still");
    }

    #[test]
    fn calm_or_a_jump_puts_it_there_at_once() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!(!drop.step([150.0, 100.0], CursorIcon::Pointer, true, FRAME));
        assert_eq!(now(&drop).lens.center, [150.0, 100.0]);
        assert_eq!(now(&drop).accent, 1.0);
        drop.step([150.0, 900.0], CursorIcon::Pointer, false, FRAME);
        assert_eq!(now(&drop).lens.center, [150.0, 900.0], "another monitor is no journey");
    }
}
