//! Dialogs.

use super::*;

/// Use for: a dialog's card. Where it pours, the compositor's glass is its
/// body; elsewhere it is a solid card.
pub fn dialog_card() -> Div {
    let el = card();
    match popover_glass() {
        // The compositor's glass behind a popup has a popover's corners.
        true => el.rounded(px(jelly_core::theme::POPOVER_RADIUS)).bg(gpui::transparent_black()),
        false => {
            el.rounded(px(jelly_core::theme::PANEL_RADIUS)).bg(theme::float_fill()).shadow_lg()
        }
    }
}

/// A dialog poured out into a popup of its own, until [`Poured::close`].
pub struct Poured {
    pub width: f32,
    open: Rc<(std::cell::Cell<Option<gpui::AnyWindowHandle>>, std::cell::Cell<bool>)>,
}

impl Poured {
    /// As wide as `width` now; as tall as its card, as always.
    pub fn resize(&mut self, width: f32, cx: &mut App) {
        self.width = width;
        let Some(popup) = self.open.0.get() else { return };
        let _ = popup.update(cx, |_, window, _| {
            let tall = window.viewport_size().height;
            window.resize(gpui::size(px(width), tall));
        });
    }

    pub fn close(&self, cx: &mut App) {
        self.open.1.set(true);
        if let Some(window) = self.open.0.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// Use for: a dialog of `owner`'s window, `width` wide, that pours out of
/// `from` and comes to lie with its corner at `to` (both in the window).
/// `card` draws it, with `owner`'s listeners. The popup takes no keys: they
/// stay with the window.
pub fn pour<V: 'static>(
    owner: gpui::Entity<V>,
    from: Bounds<Pixels>,
    to: gpui::Point<Pixels>,
    width: f32,
    card: fn(&mut V, &mut Window, &mut Context<V>) -> Option<gpui::AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Poured {
    use gpui::popup::{PopupAnchor, PopupConstraintAdjustment as Fit, PopupGravity, PopupOptions};
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            gpui::size(px(width), px(160.0)),
        ))),
        titlebar: None,
        focus: false,
        kind: gpui::WindowKind::AnchoredPopup(PopupOptions {
            parent: window.window_handle(),
            anchor_rect: from,
            anchor: PopupAnchor::TopLeft,
            gravity: PopupGravity::BottomRight,
            constraint_adjustment: Fit::SLIDE_X | Fit::SLIDE_Y | Fit::RESIZE_Y,
            offset: to - from.origin,
            grab: false,
        }),
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let poured = Poured { width, open: Default::default() };
    let open = poured.open.clone();
    // Not while the owner's window is drawing.
    window.defer(cx, move |_, cx| {
        if open.1.get() {
            return;
        }
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|cx| {
                cx.observe(&owner, |_, _, cx| cx.notify()).detach();
                let card: CardOf = Box::new(move |window, cx| {
                    owner.update(cx, |owner, cx| card(owner, window, cx))
                });
                Dialog { card }
            })
        });
        cx.spawn(async move |cx| match opened.await {
            Ok(pop) if open.1.get() => {
                let _ = pop.update(cx, |_, window, _| window.remove_window());
            }
            Ok(pop) => open.0.set(Some(pop.into())),
            Err(error) => log::warn!("could not open a dialog: {error}"),
        })
        .detach();
    });
    poured
}

pub(super) type CardOf = Box<dyn Fn(&mut Window, &mut App) -> Option<gpui::AnyElement>>;

pub(super) struct Dialog {
    card: CardOf,
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The popup is as tall as the card turns out to be.
        let measure = canvas(
            |bounds, window, cx| {
                let size = bounds.size;
                if (size.height - window.viewport_size().height).abs() > px(1.0) {
                    window.defer(cx, move |window, _| window.resize(size));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .font_family(theme::font())
            .text_size(tx(BODY))
            .text_color(ink())
            .child(poured_from(None))
            .child(div().relative().flex_none().children((self.card)(window, cx)).child(measure))
    }
}
