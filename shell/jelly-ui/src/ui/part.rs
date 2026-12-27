//! The parts of a picture that Jelly moves: each has a name, and one that is
//! there before and after a change travels from its old place to its new one.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, canvas,
    div,
};

use crate::door::{self, Knock};

thread_local! {
    /// The parts of the frame being drawn, by window.
    static NAMED: std::cell::RefCell<Vec<(u64, door::Part)>> = Default::default();
}

/// Use for: a piece of what the island holds, under a name that is its own.
/// Parts do not lie in one another. Needs a [`name_parts`] at the window's root.
#[derive(IntoElement)]
pub struct Part {
    name: SharedString,
    face: SharedString,
    child: AnyElement,
}

impl Part {
    pub fn new(name: impl Into<SharedString>, child: impl IntoElement) -> Part {
        Part { name: name.into(), face: SharedString::default(), child: child.into_any_element() }
    }

    /// What it shows, where that changes in place: a digit, a track's cover.
    /// The old one is lifted away as the new one rises.
    pub fn face(self, face: impl Into<SharedString>) -> Part {
        Part { face: face.into(), ..self }
    }
}

impl RenderOnce for Part {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (name, face) = (self.name, self.face);
        let says = canvas(
            move |bounds, window, _| {
                let id = window.window_handle().window_id().as_u64();
                let (at, size) = (bounds.origin, bounds.size);
                let place = [at.x, at.y, size.width, size.height].map(f32::from);
                let part = door::Part { name, face, place };
                NAMED.with_borrow_mut(|named| named.push((id, part)));
            },
            |_, _, _, _| {},
        );
        div().relative().child(self.child).child(says.absolute().top_0().left_0().size_full())
    }
}

/// Use for: once, last in the root of a window that has [`Part`]s: names
/// them to the compositor with the picture.
pub fn name_parts() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, cx| {
            let id = window.window_handle().window_id().as_u64();
            let named = NAMED.with_borrow_mut(std::mem::take);
            match door::knock(window, cx) {
                Knock::Waiting => window.request_animation_frame(),
                Knock::Open if door::moves() => {
                    let mine = named.into_iter().filter(|(of, _)| *of == id);
                    door::name(window, mine.map(|(_, part)| part).collect(), cx);
                }
                _ => {}
            }
        },
    )
    .absolute()
    .size_0()
}

/// The compositor moves the [`Part`]s: an older one does not, and what comes
/// fades in instead.
pub fn parts_move() -> bool {
    door::moves()
}
