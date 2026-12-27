//! The island's parts on screen: pieces cut from the picture the shell drew,
//! moved by `jelly_core::parts`. At rest the picture shows as it is.

use jelly_core::{
    geom::Rect,
    parts::{Drawn, Parts, Place},
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, Offscreen, Renderer,
            element::{Element, RenderElement},
            gles::{GlesError, GlesRenderer, GlesTexture},
            utils::{Buffer, with_renderer_surface_state},
        },
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Physical, Point, Rectangle, Size, Transform},
};
use tracing::warn;

use crate::{paint::Still, regions};

/// A picture of the pill: its pieces, from its own corner, and how wide it
/// is in layout pixels.
#[derive(Clone, Default)]
struct Picture {
    stills: Vec<Still>,
    wide: f32,
    scale: f64,
}

#[derive(Default)]
pub struct PillParts {
    moves: Parts,
    pill: Option<WlSurface>,
    /// As last drawn.
    shown: Picture,
    /// The last picture's memory, so that the shell does not draw over it
    /// before what leaves with it is copied.
    held: Option<Buffer>,
    /// A picture to copy before the next one is drawn, and its name.
    copy: Option<u32>,
    /// Copies of pictures that parts leave with.
    kept: Vec<(u32, Picture)>,
}

/// Where the pill's surface is on the monitor: the middle of its top edge,
/// in pixels.
#[derive(Clone, Copy)]
pub struct Spot {
    pub top: [f64; 2],
    pub scale: f64,
}

/// How wide the picture on `surface` is now, in layout pixels.
pub fn width(surface: &WlSurface) -> Option<i32> {
    with_renderer_surface_state(surface, |state| state.surface_size().map(|size| size.w)).flatten()
}

impl PillParts {
    /// The shell is about to show another picture on `surface`.
    pub fn hold(&mut self, surface: &WlSurface) {
        if self.pill.as_ref() != Some(surface) || self.moves.is_empty() || self.held.is_some() {
            return;
        }
        self.held = with_renderer_surface_state(surface, |state| state.buffer().cloned()).flatten();
    }

    /// Follows what the shell last drew on `surface`. `glass` counts from
    /// the middle of the pill's top edge. `still`: nothing moves, as with
    /// the Minimal look.
    pub fn follow(&mut self, surface: &WlSurface, glass: Rect, still: bool) {
        // The last change is not on screen yet, nor its picture kept.
        if self.copy.is_some() && !still {
            return;
        }
        let Some(wide) = width(surface) else { return };
        let middle = wide as f32 / 2.0;
        let count = |part: Place| {
            let rect = Rect { x: part.rect.x - middle, ..part.rect };
            Place { rect, ..part }
        };
        let places = regions::parts(surface).into_iter().map(count).collect();
        self.pill = Some(surface.clone());
        self.copy = self.moves.set(places, glass);
        if still {
            self.rest();
        } else if self.copy.is_none() {
            self.held = None;
        }
    }

    /// All in its place at once.
    pub fn rest(&mut self) {
        self.moves.settle();
        (self.copy, self.held) = (None, None);
        self.kept.clear();
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let moving = self.moves.step(dt);
        self.kept.retain(|(name, _)| self.moves.uses(*name));
        moving
    }

    /// The shell names the parts of its pill.
    pub fn known(&self) -> bool {
        !self.moves.is_empty()
    }

    /// Copies the picture that parts leave with, before the shell's next one
    /// takes its memory.
    pub fn keep(&mut self, renderer: &mut GlesRenderer) {
        if let Some(name) = self.copy.take() {
            match self.shown.copied(renderer) {
                Ok(Some(copy)) => self.kept.push((name, copy)),
                // They go at once.
                Ok(None) => {}
                Err(error) => warn!("could not keep the island's last picture: {error}"),
            }
        }
        self.held = None;
    }

    /// Takes the picture drawn now, and returns the pieces to draw in its
    /// place, the front one first; none while it shows as it is.
    pub fn pieces(
        &mut self,
        stills: Vec<Still>,
        wide: f32,
        glass: Rect,
        spot: Spot,
        alpha: f32,
    ) -> Option<Vec<Still>> {
        self.shown = Picture { stills, wide, scale: spot.scale };
        if !self.known() || self.moves.rests() && self.moves.fits(glass) {
            return None;
        }
        let mut pieces = Vec::new();
        for part in self.moves.drawn(glass) {
            let picture = match part.kept {
                None => Some(&self.shown),
                Some(name) => self.kept.iter().find(|(kept, _)| *kept == name).map(|(_, p)| p),
            };
            if let Some(picture) = picture {
                pieces.extend(picture.piece(&part, glass, spot, alpha));
            }
        }
        pieces.reverse();
        Some(pieces)
    }
}

/// `rect`, `by` times as large, with its zero at `from`.
fn pixels(rect: Rect, from: [f64; 2], by: f64) -> Rectangle<f64, Physical> {
    let [x, y, w, h] = [rect.x, rect.y, rect.w, rect.h].map(|v| f64::from(v) * by);
    Rectangle::new(Point::from((from[0] + x, from[1] + y)), Size::from((w, h)))
}

impl Picture {
    fn piece<'a>(
        &'a self,
        part: &Drawn,
        glass: Rect,
        spot: Spot,
        alpha: f32,
    ) -> impl Iterator<Item = Still> + 'a {
        let from = pixels(part.from, [f64::from(self.wide) / 2.0 * self.scale, 0.0], self.scale);
        let to = pixels(part.at, spot.top, spot.scale);
        let room = pixels(glass, spot.top, spot.scale);
        let alpha = part.alpha * alpha;
        self.stills.iter().filter_map(move |still| still.piece(from, to, room, alpha))
    }

    /// The same picture in memory of its own.
    fn copied(&self, renderer: &mut GlesRenderer) -> Result<Option<Picture>, GlesError> {
        let whole = self.stills.iter().map(|still| still.geometry(1.0.into()));
        let Some(whole) = whole.reduce(|a, b| a.merge(b)) else { return Ok(None) };
        let size =
            Size::<i32, Physical>::from((whole.loc.x + whole.size.w, whole.loc.y + whole.size.h));
        if size.w <= 0 || size.h <= 0 {
            return Ok(None);
        }
        let area = Rectangle::from_size(size);
        let mut texture: GlesTexture =
            renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())?;
        {
            let mut target = renderer.bind(&mut texture)?;
            let mut frame = renderer.render(&mut target, size, Transform::Normal)?;
            frame.clear(Color32F::TRANSPARENT, &[area])?;
            for still in &self.stills {
                let at = still.geometry(1.0.into());
                let damage = [Rectangle::from_size(at.size)];
                still.draw(&mut frame, still.src(), at, &damage, &[], None)?;
            }
            let _ = frame.finish()?;
        }
        let id = smithay::backend::renderer::element::Id::new();
        let still = Still::new(id, texture, area.to_f64(), false);
        Ok(Some(Picture { stills: vec![still], ..*self }))
    }
}
