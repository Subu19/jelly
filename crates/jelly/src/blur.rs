//! KDE's blur protocol: an app with a see-through background asks for the
//! desktop behind it to be frosted. Alacritty, Ghostty and KDE apps use it.
//! Jelly draws its own glass there instead of a plain blur.

use smithay::{
    reexports::wayland_server::{
        Client, DataInit, DisplayHandle, New, Resource, Weak, protocol::wl_surface::WlSurface,
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        compositor::{Cacheable, with_states},
    },
};
use wayland_protocols_plasma::blur::server::{
    org_kde_kwin_blur::{self, OrgKdeKwinBlur},
    org_kde_kwin_blur_manager::{self, OrgKdeKwinBlurManager},
};

use crate::state::Jelly;

/// Whether a surface wants glass behind it. Applied with the surface's commit.
// ponytail: the whole surface; a region smaller than the window is treated as all of it.
#[derive(Clone, Copy, Debug, Default)]
struct Frosted(bool);

impl Cacheable for Frosted {
    fn commit(&mut self, _: &DisplayHandle) -> Self {
        *self
    }
    fn merge_into(self, into: &mut Self, _: &DisplayHandle) {
        *into = self;
    }
}

pub fn init(dh: &DisplayHandle) {
    dh.create_global::<Jelly, OrgKdeKwinBlurManager, _>(1, Manager);
}

/// Whether the app asked for glass behind this surface.
pub fn wants_glass(surface: &WlSurface) -> bool {
    with_states(surface, |states| states.cached_state.get::<Frosted>().current().0)
}

fn set(surface: &WlSurface, on: bool) {
    with_states(surface, |states| *states.cached_state.get::<Frosted>().pending() = Frosted(on));
}

pub struct Manager;

/// One blur object, for the surface it was made for.
pub struct Blur(Weak<WlSurface>);

impl GlobalDispatch2<OrgKdeKwinBlurManager, Jelly> for Manager {
    fn bind(
        &self,
        _: &mut Jelly,
        _: &DisplayHandle,
        _: &Client,
        resource: New<OrgKdeKwinBlurManager>,
        data_init: &mut DataInit<'_, Jelly>,
    ) {
        data_init.init(resource, Manager);
    }
}

impl Dispatch2<OrgKdeKwinBlurManager, Jelly> for Manager {
    fn request(
        &self,
        _: &mut Jelly,
        _: &Client,
        _: &OrgKdeKwinBlurManager,
        request: org_kde_kwin_blur_manager::Request,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Jelly>,
    ) {
        match request {
            org_kde_kwin_blur_manager::Request::Create { id, surface } => {
                data_init.init(id, Blur(surface.downgrade()));
            }
            org_kde_kwin_blur_manager::Request::Unset { surface } => set(&surface, false),
            _ => {}
        }
    }
}

impl Dispatch2<OrgKdeKwinBlur, Jelly> for Blur {
    fn request(
        &self,
        _: &mut Jelly,
        _: &Client,
        _: &OrgKdeKwinBlur,
        request: org_kde_kwin_blur::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Jelly>,
    ) {
        if let (org_kde_kwin_blur::Request::Commit, Ok(surface)) = (request, self.0.upgrade()) {
            set(&surface, true);
        }
    }
}
