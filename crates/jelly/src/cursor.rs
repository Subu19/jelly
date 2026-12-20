//! Pointer images from the system's cursor theme, and Jelly's own pointer:
//! a drop of glass.

use std::collections::HashMap;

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

/// The drop's radius at rest: 24 px across.
pub const RADIUS: f32 = 12.0;
/// The dot at the hotspot, across.
pub const DOT: f32 = 4.0;
/// How much bigger it gets over something to click, and smaller pressed.
const SWELL: f32 = 0.25;
const SQUASH: f32 = 0.2;
/// The most it stretches along its way, and the speed in pixels per
/// second that takes it there.
const MOST_STRETCH: f32 = 0.6;
const FULL_SPEED: f32 = 2400.0;
/// Trailing the hotspot: a short lag with a little bounce.
const FOLLOW: Tuning = Tuning { response: 0.14, damping: 0.72 };
/// Farther than this from the hotspot it was put there (a warp, another
/// monitor), not moved: it is there at once.
const JUMP: f32 = 300.0;

/// Jelly's pointer: a drop of glass trailing the hotspot on a spring. It
/// stretches along its way, squashes under a press and swells over what
/// can be clicked.
pub struct Droplet {
    pub glass: Id,
    pub dot: Id,
    at: [Spring; 2],
    press: Spring,
    swell: Spring,
    pressed: bool,
}

/// What the drop looks like now, in layout pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShape {
    pub center: [f32; 2],
    pub radius: f32,
    /// Direction times amount, as `GlassShape::stretch`.
    pub stretch: [f32; 2],
    /// 0 to 1: over something to click.
    pub swell: f32,
}

impl Droplet {
    fn new() -> Droplet {
        let at = [Spring::new(f32::MAX), Spring::new(f32::MAX)];
        let (press, swell) = (Spring::new(0.0), Spring::new(0.0));
        Droplet { glass: Id::new(), dot: Id::new(), at, press, swell, pressed: false }
    }

    /// Moves on by `dt` towards the hotspot `to`. `hand`: over something to
    /// click. `calm`: no motion (reduced, Minimal, or not drawn), it is
    /// where it goes at once. True while it moves.
    pub fn step(&mut self, to: [f32; 2], hand: bool, calm: bool, dt: f32) -> bool {
        let far = (to[0] - self.at[0].value).hypot(to[1] - self.at[1].value) > JUMP;
        let one = |on: bool| if on { 1.0 } else { 0.0 };
        let [x, y] = &mut self.at;
        let springs = [
            (x, to[0], FOLLOW, calm || far),
            (y, to[1], FOLLOW, calm || far),
            (&mut self.press, one(self.pressed), Tuning::PRESS, calm),
            (&mut self.swell, one(hand), Tuning::PRESS, calm),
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

    pub fn shape(&self) -> DropShape {
        let velocity = self.at.each_ref().map(|spring| spring.velocity);
        let speed = velocity[0].hypot(velocity[1]);
        let amount = (speed / FULL_SPEED).min(1.0) * MOST_STRETCH;
        let stretch = match speed > 1.0 {
            true => velocity.map(|v| v / speed * amount),
            false => [0.0; 2],
        };
        let swell = self.swell.value;
        let radius = RADIUS * (1.0 + SWELL * swell) * (1.0 - SQUASH * self.press.value);
        let center = self.at.each_ref().map(|spring| spring.value);
        DropShape { center, radius, stretch, swell: swell.clamp(0.0, 1.0) }
    }
}

impl Jelly {
    /// The drop stands in for the plain arrow and the hand, unless the user
    /// chose the system's pointer. Over a fullscreen window it is the
    /// system's, which the display shows on its own plane.
    pub fn droplet_shown(&self) -> bool {
        let plain = matches!(
            self.cursor,
            CursorImageStatus::Named(CursorIcon::Default | CursorIcon::Pointer)
        );
        let screen = self.screen_at(self.pointer.current_location());
        let covered = screen.is_none_or(|screen| self.hides_panels(screen.id));
        self.config.pointer == Pointer::Jelly && plain && self.lock.is_none() && !covered
    }

    /// A button went down or up: the drop squashes or springs back.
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

    /// Steps until it rests; how many frames that took.
    fn settle(drop: &mut Droplet, to: [f32; 2], hand: bool) -> usize {
        let frames = (0..600).take_while(|_| drop.step(to, hand, false, FRAME)).count();
        assert!(frames < 600, "never rests: {:?}", drop.shape());
        frames
    }

    #[test]
    fn it_trails_the_hotspot_and_comes_to_rest_on_it() {
        let mut drop = Droplet::new();
        assert!(!drop.step([100.0, 100.0], false, false, FRAME), "it starts where the pointer is");
        drop.step([160.0, 100.0], false, false, FRAME);
        let shape = drop.shape();
        assert!(shape.center[0] > 100.0 && shape.center[0] < 160.0, "it lags: {shape:?}");
        assert!(shape.stretch[0] > 0.0 && shape.stretch[1] == 0.0, "along its way: {shape:?}");
        settle(&mut drop, [160.0, 100.0], false);
        let rest = drop.shape();
        assert_eq!((rest.center, rest.stretch, rest.radius), ([160.0, 100.0], [0.0; 2], RADIUS));
        assert!(!drop.step([160.0, 100.0], false, false, FRAME), "at rest it asks for nothing");
    }

    #[test]
    fn faster_stretches_more_and_never_past_the_most() {
        let stretch = |by: f32| {
            let mut drop = Droplet::new();
            drop.step([0.0, 0.0], false, false, FRAME);
            drop.step([0.0, by], false, false, FRAME);
            drop.shape().stretch[1]
        };
        assert!(stretch(20.0) < stretch(80.0));
        assert!(stretch(290.0) <= MOST_STRETCH);
    }

    #[test]
    fn a_press_squashes_and_springs_back_and_the_hand_swells() {
        let mut drop = Droplet::new();
        drop.step([0.0, 0.0], false, false, FRAME);
        drop.press(true);
        settle(&mut drop, [0.0, 0.0], false);
        assert!(drop.shape().radius < RADIUS);
        drop.press(false);
        settle(&mut drop, [0.0, 0.0], false);
        assert_eq!(drop.shape().radius, RADIUS);
        settle(&mut drop, [0.0, 0.0], true);
        assert!(drop.shape().radius > RADIUS);
        assert_eq!(drop.shape().swell, 1.0);
    }

    #[test]
    fn calm_or_a_jump_puts_it_there_at_once() {
        let mut drop = Droplet::new();
        drop.step([0.0, 0.0], false, false, FRAME);
        assert!(!drop.step([50.0, 0.0], true, true, FRAME));
        assert_eq!(drop.shape().center, [50.0, 0.0]);
        assert_eq!(drop.shape().swell, 1.0);
        drop.step([50.0, 900.0], true, false, FRAME);
        assert_eq!(drop.shape().center, [50.0, 900.0], "another monitor is no journey");
    }
}
