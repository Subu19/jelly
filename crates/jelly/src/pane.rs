//! Glass that the compositor draws itself: the list of keys and hints.

use jelly_core::{
    blob::{Blob, GlassShape},
    config::Look,
    geom::Rect,
    stage::Fade,
};
use jelly_glass::{GlassElement, GlassStyle, Rung};
use smithay::{
    backend::renderer::element::Id,
    utils::{Logical, Point},
};

use crate::paint::{Shaders, fingerprint};

pub struct Pane {
    id: Id,
    blob: Blob,
    show: Fade,
    place: Rect,
}

/// Glass dark enough for white text, whatever is behind it.
pub fn style(look: Look, scale: f32) -> GlassStyle {
    let style = match look {
        Look::Liquid => GlassStyle {
            tint: [0.020, 0.045, 0.060, 0.34],
            blur: 3.0,
            range: (0.03, 0.66),
            ..GlassStyle::liquid()
        },
        Look::Solid => GlassStyle { tint: [0.055, 0.085, 0.105, 1.0], ..GlassStyle::solid() },
        Look::Minimal => {
            GlassStyle { tint: [0.055, 0.085, 0.105, 1.0], shadow: 0.0, ..GlassStyle::solid() }
        }
    };
    style.scaled(scale)
}

/// Layout pixels to pixels of the output whose corner is `corner`.
pub fn on_output(shape: GlassShape, corner: Point<i32, Logical>, scale: f32) -> GlassShape {
    let [x, y] = shape.center;
    GlassShape {
        center: [(x - corner.x as f32) * scale, (y - corner.y as f32) * scale],
        half: shape.half.map(|h| h * scale),
        radius: shape.radius * scale,
        stretch: shape.stretch,
        wobble: shape.wobble * scale,
    }
}

impl Pane {
    pub fn new() -> Pane {
        let nothing = Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        Pane {
            id: Id::new(),
            blob: Blob::new(nothing, 0.0, 0.0),
            show: Fade::new(0.0, 0.0),
            place: nothing,
        }
    }

    /// Opens out of `from`, like a drop that splits off.
    pub fn start_from(&mut self, from: Rect, radius: f32, jelly: f32) {
        self.blob = Blob::new(from, radius, jelly);
        self.place = from;
        self.show = Fade::new(1.0, 1.0);
    }

    /// Opens at `place`, moves there, or goes away.
    pub fn set(&mut self, place: Option<Rect>, radius: f32, jelly: f32) {
        if let Some(place) = place {
            if self.show.get() == 0.0 {
                // Swells from a drop in its middle.
                let ([x, y], w, h) = (place.center(), place.w * 0.55, place.h * 0.4);
                let drop = Rect { x: x - w / 2.0, y: y - h / 2.0, w, h };
                self.blob = Blob::new(drop, radius.min(h / 2.0), jelly);
            }
            self.blob.retarget(place, radius);
            self.place = place;
        }
        self.show.target = f32::from(u8::from(place.is_some()));
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if self.show.target == 0.0 && self.show.get() == 0.0 {
            return false;
        }
        self.blob.step(dt) | self.show.step(dt)
    }

    pub fn settle(&mut self) {
        self.blob.settle();
        self.show.snap();
    }

    pub fn shown(&self) -> bool {
        self.show.get() > 0.004
    }

    pub fn place(&self) -> Rect {
        self.place
    }

    /// Text shows once the glass is nearly open.
    pub fn text(&self) -> f32 {
        let GlassShape { half: [w, h], .. } = self.blob.shape();
        let off = |now: f32, then: f32| (now * 2.0 / then - 1.0).abs();
        let off = off(w, self.place.w).max(off(h, self.place.h));
        self.show.get() * (1.0 - (off - 0.04) / 0.2).clamp(0.0, 1.0)
    }

    pub fn shape(&self) -> GlassShape {
        self.blob.shape()
    }

    pub fn opacity(&self) -> f32 {
        self.show.get()
    }

    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Look,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
    ) -> Option<GlassElement> {
        if !self.shown() {
            return None;
        }
        let shape = on_output(self.blob.shape(), corner, scale);
        let style = GlassStyle { opacity: self.show.get(), ..style(look, scale) };
        Some(glass(shaders, self.id.clone(), vec![shape], 0.0, style, rung))
    }
}

/// Glass that counts as changed whenever it would look different.
pub fn glass(
    shaders: &Shaders,
    id: Id,
    shapes: Vec<GlassShape>,
    fuse: f32,
    style: GlassStyle,
    rung: Rung,
) -> GlassElement {
    let numbers = |s: &GlassShape| {
        let GlassShape { center: [x, y], half: [w, h], radius, stretch: [a, b], wobble } = *s;
        [x, y, w, h, radius, a, b, wobble]
    };
    let tint = style.tint;
    let values = shapes.iter().flat_map(numbers).chain(tint);
    let commit = fingerprint(values.chain([fuse, style.opacity, style.shadow]));
    GlassElement::new(shaders.glass.clone(), id, commit, shapes, fuse, style, rung)
}
