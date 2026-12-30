//! `jelly_glass_v1`: the glass any app places on its own surfaces, landing
//! with the commit that carries its picture. See `proto/jelly-glass-v1.xml`.

use jelly_core::{geom::Rect, parts::Place};
use smithay::{
    backend::renderer::element::Id,
    desktop::Window,
    reexports::wayland_server::{
        Client, DataInit, DisplayHandle, New, Resource, Weak, backend::ClientId,
        protocol::wl_surface::WlSurface,
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        compositor::{Cacheable, with_states},
        seat::WaylandFocus,
    },
};

use crate::{
    ipc::MOST_LENSES,
    state::{Jelly, Lens},
};

#[allow(non_camel_case_types, non_upper_case_globals, unused, clippy::all)]
mod proto {
    use smithay::reexports::wayland_server;
    use wayland_server::protocol::*;
    pub mod __interfaces {
        use smithay::reexports::wayland_server;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("proto/jelly-glass-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_server_code!("proto/jelly-glass-v1.xml");
}
pub use proto::jelly_glass_manager_v1::JellyGlassManagerV1;
pub use proto::jelly_glass_v1::JellyGlassV1;
use proto::{
    jelly_glass_manager_v1,
    jelly_glass_region_v1::{self, JellyGlassRegionV1},
    jelly_glass_v1,
};

/// What a surface has said about its glass.
#[derive(Clone, Default)]
struct Regions {
    /// It has a glass object: a popup gets glass behind it.
    glass: Option<Weak<JellyGlassV1>>,
    /// The region of its parent a popup comes out of.
    from: Option<Source>,
    /// In the order made; those without a place yet have no size.
    lenses: Vec<Lens>,
    /// The regions that are parts of the picture, not glass.
    parts: Vec<(Id, Place)>,
}

/// The longest name of a part that is kept.
const NAME: usize = 64;

/// A region of a surface, to look up where it lies now.
#[derive(Clone, PartialEq)]
pub struct Source {
    surface: Weak<WlSurface>,
    id: Id,
}

impl Cacheable for Regions {
    fn commit(&mut self, _: &DisplayHandle) -> Self {
        self.clone()
    }
    fn merge_into(self, into: &mut Self, _: &DisplayHandle) {
        *into = self;
    }
}

/// The part of `rect` inside `room`; none when nothing is left.
fn cut([x, y, w, h]: [f32; 4], room: [f32; 4]) -> Option<[f32; 4]> {
    let (left, top) = (x.max(room[0]), y.max(room[1]));
    let (right, bottom) = ((x + w).min(room[0] + room[2]), (y + h).min(room[1] + room[3]));
    (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
}

/// The glass of the picture `window` shows now, cut to the window: its surface
/// may be larger, and nothing of that is drawn.
pub fn lenses(window: &Window) -> Vec<Lens> {
    let Some(surface) = window.wl_surface() else { return Vec::new() };
    let room = window.geometry();
    let room = [room.loc.x, room.loc.y, room.size.w, room.size.h].map(|v| v as f32);
    on_surface(&surface, room)
}

/// The glass of the picture `surface` shows now, cut to `room` on it.
pub fn on_surface(surface: &WlSurface, room: [f32; 4]) -> Vec<Lens> {
    let mut lenses = with_states(surface, |states| {
        let mut state = states.cached_state.get::<Regions>();
        state.current().lenses.iter().filter(|l| l.rect[2] > 0.0).cloned().collect::<Vec<_>>()
    });
    lenses.retain_mut(|lens| {
        let Some(rect) = cut(lens.rect, room) else { return false };
        lens.rect = rect;
        // What a hand draws out stays in it too.
        for at in 0..2 {
            let least = room[at] - rect[at];
            let most = (room[at] + room[at + 2] - rect[at] - rect[at + 2]).max(least);
            lens.pull[at] = lens.pull[at].clamp(least, most);
        }
        true
    });
    lenses
}

/// The named parts of the picture `surface` shows now, from its corner.
pub fn parts(surface: &WlSurface) -> Vec<Place> {
    with_states(surface, |states| {
        let mut state = states.cached_state.get::<Regions>();
        let placed = state.current().parts.iter().filter(|(_, part)| part.rect.w > 0.0);
        placed.map(|(_, part)| part.clone()).collect()
    })
}

/// Whether the popup `surface` asked for glass behind it, and what of its
/// parent it comes out of.
pub fn poured(surface: &WlSurface) -> (Option<Weak<JellyGlassV1>>, Option<Source>) {
    with_states(surface, |states| {
        let mut state = states.cached_state.get::<Regions>();
        let now = state.current();
        (now.glass.clone(), now.from.clone())
    })
}

impl Source {
    /// Where it lies on `window` now, from its surface's corner.
    pub fn place(&self, window: &Window) -> Option<Rect> {
        if self.surface.upgrade().ok()? != *window.wl_surface()? {
            return None;
        }
        let lens = lenses(window).into_iter().find(|lens| lens.id == self.id)?;
        let [x, y, w, h] = lens.rect;
        Some(Rect { x, y, w, h })
    }
}

fn pending(surface: &Weak<WlSurface>, change: impl FnOnce(&mut Regions)) {
    if let Ok(surface) = surface.upgrade() {
        with_states(&surface, |s| change(s.cached_state.get::<Regions>().pending()));
    }
}

impl Jelly {
    pub fn init_regions(dh: &DisplayHandle) {
        dh.create_global::<Jelly, JellyGlassManagerV1, _>(3, Manager);
    }

    /// Tells every app whether the look draws glass, once it changed.
    pub fn tell_glass_drawn(&mut self) {
        let drawn = u32::from(self.draws_glass());
        self.glass_managers.iter().for_each(|manager| manager.drawn(drawn));
    }

    fn draws_glass(&self) -> bool {
        self.config.look == jelly_core::config::Look::Liquid
    }
}

pub struct Manager;
pub struct Glass(Weak<WlSurface>);
pub struct Region(Source);

impl GlobalDispatch2<JellyGlassManagerV1, Jelly> for Manager {
    fn bind(
        &self,
        jelly: &mut Jelly,
        _: &DisplayHandle,
        _: &Client,
        resource: New<JellyGlassManagerV1>,
        data_init: &mut DataInit<'_, Jelly>,
    ) {
        let manager = data_init.init(resource, Manager);
        manager.drawn(u32::from(jelly.draws_glass()));
        jelly.glass_managers.push(manager);
    }
}

impl Dispatch2<JellyGlassManagerV1, Jelly> for Manager {
    fn request(
        &self,
        _: &mut Jelly,
        _: &Client,
        _: &JellyGlassManagerV1,
        request: jelly_glass_manager_v1::Request,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Jelly>,
    ) {
        if let jelly_glass_manager_v1::Request::GetGlass { id, surface } = request {
            let surface = surface.downgrade();
            let glass = data_init.init(id, Glass(surface.clone())).downgrade();
            pending(&surface, |regions| regions.glass = Some(glass));
        }
    }

    fn destroyed(&self, jelly: &mut Jelly, _: ClientId, manager: &JellyGlassManagerV1) {
        jelly.glass_managers.retain(|m| m != manager);
    }
}

impl Dispatch2<JellyGlassV1, Jelly> for Glass {
    fn request(
        &self,
        _: &mut Jelly,
        _: &Client,
        _: &JellyGlassV1,
        request: jelly_glass_v1::Request,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Jelly>,
    ) {
        match request {
            jelly_glass_v1::Request::CreateRegion { id } => {
                let glass = Id::new();
                pending(&self.0, |regions| {
                    if regions.lenses.len() + regions.parts.len() < MOST_LENSES {
                        regions.lenses.push(Lens::new(glass.clone()));
                    }
                });
                data_init.init(id, Region(Source { surface: self.0.clone(), id: glass }));
            }
            jelly_glass_v1::Request::PourFrom { region } => {
                let from = region.data::<Region>().map(|region| region.0.clone());
                pending(&self.0, |regions| regions.from = from);
            }
            jelly_glass_v1::Request::Destroy => {
                pending(&self.0, |regions| *regions = Regions::default());
            }
        }
    }
}

impl Dispatch2<JellyGlassRegionV1, Jelly> for Region {
    fn request(
        &self,
        _: &mut Jelly,
        _: &Client,
        resource: &JellyGlassRegionV1,
        request: jelly_glass_region_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Jelly>,
    ) {
        use jelly_glass_region_v1::Request;
        if let Request::SetPlace { width, height, .. } = &request
            && (*width <= 0.0 || *height <= 0.0)
        {
            let error = jelly_glass_region_v1::Error::InvalidSize;
            return resource.post_error(error, "a region's size is positive");
        }
        let Source { surface, id } = &self.0;
        pending(surface, |regions| {
            if let Request::Destroy = request {
                regions.parts.retain(|(part, _)| part != id);
                return regions.lenses.retain(|lens| lens.id != *id);
            }
            if let Request::SetPart { name, face } = request {
                let [name, face] = [name, face].map(|said| said.chars().take(NAME).collect());
                match regions.parts.iter_mut().find(|(part, _)| part == id) {
                    Some((_, part)) => (part.name, part.face) = (name, face),
                    None => {
                        // No longer glass.
                        let Some(at) = regions.lenses.iter().position(|lens| lens.id == *id) else {
                            return;
                        };
                        regions.lenses.remove(at);
                        let rect = Rect::default();
                        regions.parts.push((id.clone(), Place { name, face, rect }));
                    }
                }
                return;
            }
            if let Some((_, part)) = regions.parts.iter_mut().find(|(part, _)| part == id) {
                if let Request::SetPlace { x, y, width, height } = request {
                    let [x, y, w, h] = [x, y, width, height].map(|v| v as f32);
                    part.rect = Rect { x, y, w, h };
                }
                return;
            }
            let Some(lens) = regions.lenses.iter_mut().find(|lens| lens.id == *id) else { return };
            match request {
                Request::SetPlace { x, y, width, height } => {
                    lens.rect = [x, y, width, height].map(|v| v as f32);
                }
                Request::SetRadius { radius } => {
                    lens.radius = Some(radius as f32).filter(|r| *r >= 0.0);
                }
                Request::SetMaterial { material } => {
                    let panel = jelly_glass_region_v1::Material::Panel;
                    lens.panel = material.into_result().is_ok_and(|m| m == panel);
                }
                Request::SetShown { shown } => lens.shown = shown.clamp(0.0, 1.0) as f32,
                Request::SetPress { press } => lens.glow = press.clamp(0.0, 1.0) as f32,
                Request::SetTurn { angle } => lens.tilt = angle.clamp(-0.5, 0.5) as f32,
                Request::SetPull { x, y } => lens.pull = [x as f32, y as f32],
                Request::Destroy | Request::SetPart { .. } => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_is_cut_to_its_window() {
        let size = [0.0, 0.0, 100.0, 50.0];
        assert_eq!(cut([10.0, 10.0, 20.0, 20.0], size), Some([10.0, 10.0, 20.0, 20.0]));
        assert_eq!(cut([-10.0, 40.0, 200.0, 20.0], size), Some([0.0, 40.0, 100.0, 10.0]));
        assert_eq!(cut([100.0, 0.0, 20.0, 20.0], size), None, "beside it");
        let shadowed = [20.0, 20.0, 60.0, 60.0];
        assert_eq!(cut([0.0, 0.0, 100.0, 100.0], shadowed), Some(shadowed), "in its margins");
    }
}
