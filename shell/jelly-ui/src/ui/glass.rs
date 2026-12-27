//! Glass drawn here, floats, and what covers them.

use super::*;

/// Use for: the shell's own imitation of glass on a control or sidebar, a
/// lit rim on top, a fainter one below and a soft light inside, with a
/// shadow under it. Never on something that already sits on glass twice.
pub fn glass<E: Styled>(el: E) -> E {
    el.bg(theme::glass_fill()).shadow(theme::glass_shadows())
}

/// Which glass a [`float`] is made of.
#[derive(Clone, Copy, PartialEq)]
pub enum Material {
    Control,
    Panel,
}

/// Use for: anything that floats (decision 2 of `docs/glass-system.md`): real
/// glass where this window has lenses and the compositor draws floats; the
/// flat shape elsewhere. `radius` `None` is a capsule. `el` must be
/// `.relative()`. It sets the hover style: GPUI panics on a second one.
pub fn float<E: Styled + ParentElement + InteractiveElement + FluentBuilder>(
    el: E,
    radius: Option<f32>,
    material: Material,
    window: &Window,
) -> E {
    let el = match radius {
        Some(r) => el.rounded(px(r)),
        None => el.rounded_full(),
    };
    if covered(window.window_handle().window_id().as_u64()) || !liquid() {
        el.bg(theme::glass_fill()).shadow(Vec::new())
    } else if floats_drawn() && lenses_here(window) {
        let el = el.bg(theme::lens_fill(0.0)).shadow(Vec::new());
        // A pane does not light as a whole under the pointer.
        let el =
            el.when(material == Material::Control, |el| el.hover(|s| s.bg(theme::lens_fill(0.06))));
        el.child(lens_spot(1.0, radius, material))
    } else {
        glass(el)
    }
}

/// Use for: once, at a window's root before it builds its children: while
/// something is drawn over its floats, they are flat and no lens is sent, as
/// a lens lies above all the window draws.
pub fn cover(window: &Window, covered: bool) {
    let id = window.window_handle().window_id().as_u64();
    set_cover(id, covered);
}

pub(super) fn set_cover(id: u64, covered: bool) {
    COVERED.with_borrow_mut(|set| match covered {
        true => set.insert(id),
        false => set.remove(&id),
    });
}

pub(super) fn covered(id: u64) -> bool {
    COVERED.with_borrow(|set| set.contains(&id))
}

/// Use for: the Liquid look's pill in a little picture of the desktop.
pub fn sketch_pill(wide: f32, tall: f32, fill: Hsla) -> Div {
    glass(div().w(px(wide)).h(px(tall)).rounded_full()).bg(fill)
}
