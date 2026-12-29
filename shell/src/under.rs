//! A window's dialog, shown where the shell's own are: grown out of the
//! island. The window keeps the keys and draws the card; this is only the
//! surface it is on.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, AnyWindowHandle, App, Context, Entity, IntoElement, ParentElement, Render, Styled,
    WeakEntity, Window, div,
};

use crate::{theme, ui};

/// What draws the card, with the owner's listeners.
type Draw<V> = fn(&mut V, &mut Window, &mut Context<V>) -> Option<AnyElement>;

/// The surface, until [`Under::close`].
pub struct Under {
    pub width: f32,
    /// The window once it is there, and whether it was closed before that.
    open: Rc<(Cell<Option<AnyWindowHandle>>, Cell<bool>)>,
}

impl Under {
    pub fn close(&self, cx: &mut App) {
        self.open.1.set(true);
        if let Some(window) = self.open.0.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

struct Card<V> {
    owner: WeakEntity<V>,
    draw: Draw<V>,
}

impl<V: 'static> Render for Card<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        let card = self.owner.update(cx, |owner, cx| draw(owner, window, cx)).ok().flatten();
        ui::fit_height(div().children(card))
            .font_family(theme::font())
            .text_size(theme::tx(theme::BODY))
            .text_color(theme::ink())
    }
}

/// `owner`'s card, `width` wide, under the island.
pub fn island<V: 'static>(owner: Entity<V>, width: f32, draw: Draw<V>, cx: &mut App) -> Under {
    let under = Under { width, open: Default::default() };
    let open = under.open.clone();
    let model = crate::held::model(cx);
    // Not while the owner's window is drawing.
    cx.defer(move |cx| {
        let Some(model) = model else { return };
        if open.1.get() {
            return;
        }
        let surface = model.update(cx, |model, cx| model.under_island((width, 190.0), cx));
        let view = move |window: &mut Window, cx: &mut Context<Card<V>>| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            // Its window closed: the dialog goes with it.
            cx.observe_release_in(&owner, window, |_, _, window, _| window.remove_window())
                .detach();
            Card { owner: owner.downgrade(), draw }
        };
        crate::open(surface, cx, view, move |window, cx| match open.1.get() {
            true => drop(window.update(cx, |_, window, _| window.remove_window())),
            false => open.0.set(Some(window.into())),
        });
    });
    under
}
