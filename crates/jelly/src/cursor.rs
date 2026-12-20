//! Pointer images from the system's cursor theme, and Jelly's own pointer,
//! drawn by pointer.frag.

use std::{collections::HashMap, time::Instant};

use jelly_core::{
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

/// Trailing the hotspot: the body's lag, on a short spring. The tip never
/// trails: it is drawn on the hotspot every frame.
const FOLLOW: Tuning = Tuning { response: 0.08, damping: 0.7 };
/// The most the body trails, in pointer pixels.
const MOST_TRAIL: f32 = 7.0;
/// One kind into the next: quick, read as the new one halfway.
const MORPH: Tuning = Tuning { response: 0.1, damping: 0.9 };
const PRESS: Tuning = Tuning { response: 0.1, damping: 0.6 };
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

/// Jelly's pointer: its tip on the hotspot, its body trailing a little on
/// a spring. It squashes under a press, and one kind melts into the next.
pub struct Droplet {
    pub id: Id,
    at: [Spring; 2],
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

/// What the pointer looks like now: pointer.frag's `u_shape` and `u_move`,
/// and the angle of the kind it comes from, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShape {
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
        Droplet {
            id: Id::new(),
            at,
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
        let far = (to[0] - self.at[0].value).hypot(to[1] - self.at[1].value) > JUMP;
        let [x, y] = &mut self.at;
        let springs = [
            (x, to[0], FOLLOW, calm || far),
            (y, to[1], FOLLOW, calm || far),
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
        let trail = [0, 1].map(|at| (self.at[at].value - hotspot[at]) / size);
        let long = trail[0].hypot(trail[1]);
        let trail = trail.map(|t| if long > MOST_TRAIL { t / long * MOST_TRAIL } else { t });
        let morph = self.morph.value.clamp(0.0, 1.0);
        let angle = self.angle.value.to_radians();
        let shape = [self.from as u8 as f32, self.to as u8 as f32, morph, angle];
        // Only a spinner tells the time: anything else stays the same picture.
        let seconds = match self.spins() {
            true => self.born.elapsed().as_secs_f32() % 3600.0,
            false => 0.0,
        };
        let motion = [trail[0], trail[1], self.press.value.clamp(0.0, 1.2), seconds];
        DropShape { shape, motion, from_angle: self.from_angle.to_radians() }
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

    /// Steps until it rests; how many frames that took.
    fn settle(drop: &mut Droplet, to: [f32; 2], icon: CursorIcon) -> usize {
        let frames = (0..600).take_while(|_| drop.step(to, icon, false, FRAME)).count();
        assert!(frames < 600, "never rests: {:?}", drop.shape(to, 1.0));
        frames
    }

    #[test]
    fn its_body_trails_a_little_and_comes_to_rest_on_the_hotspot() {
        let mut drop = Droplet::new();
        assert!(!drop.step(AT, CursorIcon::Default, false, FRAME), "it starts where it is");
        let to = [160.0, 100.0];
        drop.step(to, CursorIcon::Default, false, FRAME);
        let trail = drop.shape(to, 1.0).motion;
        assert!(trail[0] < 0.0 && trail[1] == 0.0, "behind it: {trail:?}");
        assert!(trail[0] >= -MOST_TRAIL, "never far: {trail:?}");
        settle(&mut drop, to, CursorIcon::Default);
        assert_eq!(drop.shape(to, 1.0).motion[..3], [0.0; 3]);
        assert!(!drop.step(to, CursorIcon::Default, false, FRAME), "at rest it asks for nothing");
    }

    #[test]
    fn a_press_squashes_and_springs_back() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        drop.press(true);
        settle(&mut drop, AT, CursorIcon::Default);
        assert_eq!(drop.shape(AT, 1.0).motion[2], 1.0);
        drop.press(false);
        settle(&mut drop, AT, CursorIcon::Default);
        assert_eq!(drop.shape(AT, 1.0).motion[2], 0.0);
    }

    #[test]
    fn one_kind_melts_into_the_next_within_a_tenth_of_a_second() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        drop.step(AT, CursorIcon::Pointer, false, FRAME);
        let [from, to, morph, _] = drop.shape(AT, 1.0).shape;
        assert_eq!((from, to), (Kind::Arrow as u8 as f32, Kind::Hand as u8 as f32));
        assert!(morph > 0.0 && morph < 0.5);
        (0..12).for_each(|_| _ = drop.step(AT, CursorIcon::Pointer, false, FRAME));
        assert!(drop.shape(AT, 1.0).shape[2] > 0.5, "it reads as a hand in 0.1 s");
        settle(&mut drop, AT, CursorIcon::Pointer);
        assert_eq!(drop.shape(AT, 1.0).shape[2], 1.0);
        // Over text at once, from the hand it became.
        drop.step(AT, CursorIcon::Text, true, FRAME);
        assert_eq!(drop.shape(AT, 1.0).shape[..3], [Kind::Hand as u8 as f32, 2.0, 1.0]);
    }

    #[test]
    fn a_resize_turns_the_short_way_round() {
        let mut drop = Droplet::new();
        settle(&mut drop, AT, CursorIcon::NsResize);
        assert_eq!(drop.shape(AT, 1.0).shape[3], 90f32.to_radians());
        drop.step(AT, CursorIcon::NwseResize, false, FRAME);
        assert_eq!(drop.shape(AT, 1.0).shape[1], Kind::Resize as u8 as f32, "the same kind");
        settle(&mut drop, AT, CursorIcon::NwseResize);
        assert!((drop.shape(AT, 1.0).shape[3] - 45f32.to_radians()).abs() < 1e-4);
        settle(&mut drop, AT, CursorIcon::NeswResize);
        // A quarter turn, never three.
        assert!((drop.shape(AT, 1.0).shape[3] + 45f32.to_radians()).abs() < 1e-4);
    }

    #[test]
    fn only_a_spinner_turns_by_itself() {
        let mut drop = Droplet::new();
        settle(&mut drop, AT, CursorIcon::Default);
        assert!(!drop.spins());
        assert_eq!(drop.shape(AT, 1.0).motion[3], 0.0, "a still picture");
        settle(&mut drop, AT, CursorIcon::Wait);
        assert!(drop.spins());
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!(drop.spins(), "melting out of the wait");
        settle(&mut drop, AT, CursorIcon::Default);
        assert!(!drop.spins(), "an arrow again, and still");
    }

    #[test]
    fn calm_or_a_jump_puts_it_there_at_once() {
        let mut drop = Droplet::new();
        drop.step(AT, CursorIcon::Default, false, FRAME);
        assert!(!drop.step([150.0, 100.0], CursorIcon::Pointer, true, FRAME));
        assert_eq!(drop.shape([150.0, 100.0], 1.0).motion[..2], [0.0; 2]);
        drop.step([150.0, 900.0], CursorIcon::Pointer, false, FRAME);
        assert_eq!(drop.shape([150.0, 900.0], 1.0).motion[..2], [0.0; 2], "no journey");
    }
}
