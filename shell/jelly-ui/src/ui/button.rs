//! Buttons.

use super::*;

/// Use for: a capsule of drawn glass `tall` high in a toolbar or on a page,
/// holding what the screen lays in it.
pub fn glass_capsule(id: impl Into<ElementId>, tall: f32) -> Stateful<Div> {
    glass(div().id(id.into())).h(px(tall)).flex().items_center().rounded_full()
}

/// Use for: a bare glyph to press, on a notice or in the music's controls:
/// a drop of jelly lights round it under the pointer and stretches after
/// a press. It takes no more room than the glyph.
pub fn bare_glyph(id: &'static str, picture: &'static [u8], size: f32) -> Stateful<Div> {
    // The jelly reaches a little past the glyph, in room it gives back.
    let el = div().id(id).relative().flex_none().p(px(4.0)).m(px(-4.0)).cursor_pointer();
    jelly(el.role(Role::Button), Look::Bare, None).child(icon(picture, size, ink()))
}

/// Use for: a small capsule for a word to press on a notice; `fill` is
/// solid for the one thing to do.
pub fn word_capsule(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    fill: Hsla,
) -> Stateful<Div> {
    let el = div()
        .id(id.into())
        .relative()
        .flex_none()
        .h(px(theme::SMALL))
        .px(px(S3))
        .flex()
        .items_center()
        .cursor_pointer()
        .role(Role::Button)
        .text_size(px(LABEL))
        .font_weight(FontWeight::SEMIBOLD);
    jelly(el, Look::Fill(fill), None).child(name.into())
}

/// Use for: an action beside others: Cancel, Forget, Add. A glass capsule;
/// pressed, it swells after the pointer and springs back.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(18.0))
        .text_color(ink())
        .aria_label(label.clone())
        .child(Jelly { id: part(&id, "jelly"), look: Look::Capsule, radius: None })
        .child(div().relative().child(label))
}

/// Use for: the one main action in view (Connect, Save): the accent.
/// Never two at once. Pressed, it swells and springs back.
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    capsule(id.clone())
        .px(px(20.0))
        .text_color(theme::on_accent())
        .aria_label(label.clone())
        .child(Jelly { id: part(&id, "jelly"), look: Look::Accent, radius: None })
        .child(div().relative().child(label))
}

pub(super) fn capsule(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .relative()
        .flex_none()
        .h(px(theme::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .text_size(tx(BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .role(Role::Button)
}

/// Use for: an action shown as an icon (+, mute, the mic). `name` is what
/// screen readers say. Pressed, it swells.
pub fn round_button(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    round(id.into(), glyph, name.into(), Look::Round)
}

/// Use for: a round button that is real glass at rest, as the blobs on the
/// bar are, where the window has [`lenses`] and nothing is ever drawn over
/// the button; elsewhere it is a [`round_button`]. A menu hung
/// [`Hang::Over`] pours out of one of these.
pub fn lens_button(
    id: impl Into<ElementId>,
    glyph: &'static [u8],
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    round(id.into(), glyph, name.into(), Look::Lens)
}

pub(super) fn round(
    id: ElementId,
    glyph: &'static [u8],
    name: SharedString,
    look: Look,
) -> Stateful<Div> {
    let button = div()
        .id(id.clone())
        .relative()
        .flex_none()
        .size(px(ROUND))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(name.clone())
        .child(Jelly { id: part(&id, "jelly"), look, radius: None })
        .child(icon(glyph, ICON, ink()));
    tipped(button, name)
}

/// A round button's size at rest.
pub(super) const ROUND: f32 = theme::CONTROL;
