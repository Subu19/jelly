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
        // Frosted and dark, with a rim that splits the light like a prism.
        Look::Liquid => GlassStyle {
            tint: [0.025, 0.030, 0.050, 0.40],
            blur: 18.0,
            range: (0.02, 0.58),
            saturation: 1.45,
            refraction: 34.0,
            depth: 26.0,
            dispersion: 0.30,
            rim: 0.95,
            rim_width: 1.2,
            rim_base: 0.5,
            inner_glow: 0.12,
            iris: 0.85,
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
        fuse: shape.fuse * scale,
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

    /// Text shows while the glass is large enough to hold it, and comes as
    /// the glass grows to it.
    pub fn text(&self) -> f32 {
        let GlassShape { half: [w, h], .. } = self.blob.shape();
        let fits = (w * 2.0 / self.place.w).min(h * 2.0 / self.place.h);
        let t = ((fits - 0.8) / 0.18).clamp(0.0, 1.0);
        self.show.get() * t * t * (3.0 - 2.0 * t)
    }

    pub fn shape(&self) -> GlassShape {
        self.blob.shape()
    }

    pub fn opacity(&self) -> f32 {
        self.show.get()
    }

    /// Like [`Pane::glass`], in a color, always with one sample: it is small.
    pub fn glass_tinted(
        &self,
        shaders: &Shaders,
        look: Look,
        corner: Point<i32, Logical>,
        scale: f32,
        tint: [f32; 4],
    ) -> Option<GlassElement> {
        if !self.shown() {
            return None;
        }
        let shape = on_output(self.blob.shape(), corner, scale);
        let style = GlassStyle { opacity: self.show.get(), tint, ..style(look, scale) };
        Some(glass(shaders, self.id.clone(), vec![shape], 0.0, style, Rung::Full))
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
        let GlassShape { center: [x, y], half: [w, h], radius, stretch: [a, b], wobble, fuse } = *s;
        [x, y, w, h, radius, a, b, wobble, fuse]
    };
    let tint = style.tint;
    let values = shapes.iter().flat_map(numbers).chain(tint);
    let commit = fingerprint(values.chain([fuse, style.opacity, style.shadow]));
    GlassElement::new(shaders.glass.clone(), id, commit, shapes, fuse, style, rung)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PILL: Rect = Rect { x: 1100.0, y: 8.0, w: 360.0, h: 44.0 };
    const LAUNCHER: Rect = Rect { x: 960.0, y: 8.0, w: 640.0, h: 420.0 };

    fn opened(at: Rect) -> Pane {
        let mut pane = Pane::new();
        pane.set(Some(at), 22.0, 1.0);
        pane.settle();
        pane
    }

    #[test]
    fn text_stays_while_the_glass_can_hold_it() {
        let mut pane = opened(LAUNCHER);
        pane.set(Some(PILL), 22.0, 1.0);
        while pane.step(1.0 / 165.0) {
            assert!(pane.text() > 0.99, "the pill's text went: {}", pane.text());
        }
        assert_eq!(pane.text(), 1.0);
    }

    #[test]
    fn text_comes_as_the_glass_grows_to_it() {
        let mut pane = opened(PILL);
        let wide = Rect { x: 1000.0, w: 560.0, ..PILL };
        pane.set(Some(wide), 22.0, 1.0);
        pane.step(1.0 / 165.0);
        assert!(pane.text() < 0.1, "too narrow for it yet: {}", pane.text());
        let mut last = 0.0;
        while pane.step(1.0 / 165.0) {
            assert!(pane.text() >= last - 0.01, "it only comes: {last} {}", pane.text());
            last = pane.text();
        }
        assert_eq!(pane.text(), 1.0);
    }
}
