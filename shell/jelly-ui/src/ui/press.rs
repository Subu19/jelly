//! The one press: lit, squashed and stretched like jelly.

use super::*;

/// Use for: anything pressed that is not one of the parts above (the bar's
/// items, a toolbar's glyphs, a tile, a menu's lines): `el`, `.relative()`
/// with an id and before its content, answers the pointer as one jelly in
/// `look`, a capsule or `radius` corners. Floating, it swells under the
/// pointer and leans after it when pressed and pulled, as the buttons do;
/// every other look ([`Look::Bare`], [`Look::Fill`], [`Look::Flush`]) keeps
/// its shape and only fades lit and pressed. Only the fill moves, never the
/// words or the icon. A jelly inside another (a button in a row) is the only one lit
/// or pressed under the pointer.
pub fn jelly(mut el: Stateful<Div>, look: Look, radius: Option<f32>) -> Stateful<Div> {
    let id = el.interactivity().element_id.clone().unwrap_or_else(|| "jelly".into());
    el.child(Jelly { id: part(&id, "jelly"), look, radius })
}

/// A pressed thing's fill as a drop of jelly. Neither swell nor lean with
/// reduced motion: `feel::Press` says so.
#[derive(IntoElement)]
pub(super) struct Jelly {
    pub(super) id: ElementId,
    pub(super) look: Look,
    pub(super) radius: Option<f32>,
}

/// What a [`jelly`] is filled with.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A round button's glass.
    Round,
    /// The same, as a real lens the compositor lays on it at rest.
    Lens,
    /// A capsule's glass, and the accent.
    Capsule,
    Accent,
    /// Nothing at rest; lit under the pointer, more under a press: a bare
    /// glyph, a segment, the bar's items.
    Bare,
    /// Its own fill, lit and pressed over: a tile, a notice's word.
    Fill(Hsla),
    /// Flush in a card or list (a row, a menu's line): never moves, only
    /// fades lit and pressed.
    Flush,
}

/// Where a jelly is and whether it is held, kept between frames.
#[derive(Clone, Copy, Default)]
pub(super) struct Touch {
    bounds: Bounds<Pixels>,
    held: bool,
    /// Under the pointer, and no jelly inside it is.
    over: bool,
    /// Where the press went down, and how far it is pulled since.
    from: gpui::Point<Pixels>,
    pull: [f32; 2],
}

thread_local! {
    /// The pointer's event has been taken by a jelly (or a switch, a
    /// slider) inside the ones that hear it next: those are not under it.
    /// The innermost hears it first, as events bubble.
    pub(super) static CLAIMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the jelly told `phase` of an event under it is the innermost:
/// every event starts unclaimed, and the first under it takes it.
pub(super) fn claim(phase: gpui::DispatchPhase, under: bool) -> bool {
    match phase {
        gpui::DispatchPhase::Capture => {
            CLAIMED.set(false);
            false
        }
        gpui::DispatchPhase::Bubble => under && !CLAIMED.replace(true),
    }
}

impl RenderOnce for Jelly {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let touch = window.use_keyed_state(part(&self.id, "touch"), cx, |_, _| Touch::default());
        let Touch { bounds, held, over, pull, .. } = *touch.read(cx);
        let size = [f32::from(bounds.size.width), f32::from(bounds.size.height)];
        let step = |press: &mut Press, dt| {
            let f = press.step(held, over, pull, size, dt);
            (f, f.moving)
        };
        let f: PressFrame = stepped(part(&self.id, "press"), Press::default, step, window, cx);
        let (shine, amount) = (f.lit, f.amount.clamp(0.0, 1.0));
        // Swells under the pointer; pressed, it swells more and stretches
        // after the pointer, held back as by a rubber band. As insets, so it
        // fits anything of any size.
        let [gx, gy] = match self.look {
            Look::Round | Look::Lens | Look::Capsule | Look::Accent => f.grow,
            Look::Bare | Look::Fill(_) | Look::Flush => [0.0; 2],
        };
        // A glass button's own body is drawn out after the pointer: the side
        // toward it reaches out, the far side stays, and it thins a little
        // across, as one smooth shape.
        let [px_, py_] = match self.look {
            Look::Round | Look::Lens | Look::Capsule | Look::Accent => f.drawn,
            _ => [0.0; 2],
        };
        // The swell alone: the pull is the reach below, not a widening.
        let (gx, gy) = match (px_, py_) == (0.0, 0.0) {
            true => (gx, gy),
            false => {
                (gx - px_.abs() * 0.55 + py_.abs() * 0.22, gy - py_.abs() * 0.55 + px_.abs() * 0.22)
            }
        };
        let (out_x, out_y) = (gx / 2.0 - py_.abs() * 0.07, gy / 2.0 - px_.abs() * 0.07);
        let glass = theme::glass_fill().blend(theme::glass_lit().opacity(shine));
        let (fill, shadows) = match self.look {
            Look::Accent => {
                let accent = theme::accent();
                let [rest, down] =
                    [false, true].map(|held| theme::accent_fill(accent, held, shine));
                (mix(rest, down, amount), theme::accent_shadows(accent))
            }
            Look::Round | Look::Lens | Look::Capsule => {
                (mix(glass, pressed(), amount), theme::glass_shadows())
            }
            Look::Fill(own) => (lit_over(own, shine, amount), Vec::new()),
            Look::Bare | Look::Flush => {
                (lit_over(gpui::transparent_black(), shine, amount), Vec::new())
            }
        };
        // Under a real lens only a faint fill, lit by the pointer: the lens
        // has its own rim and shadow.
        let lens = self.look == Look::Lens && lenses_here(window);
        let (fill, shadows) = match lens {
            true => (theme::lens_fill(0.08 * shine + (0.14 - 0.08 * shine) * amount), Vec::new()),
            false => (fill, shadows),
        };
        let glass = div()
            .absolute()
            .left(px(-out_x + px_.min(0.0)))
            .right(px(-out_x - px_.max(0.0)))
            .top(px(-out_y + py_.min(0.0)))
            .bottom(px(-out_y - py_.max(0.0)))
            .bg(fill)
            .shadow(shadows);
        let glass = match self.radius {
            Some(r) => glass.rounded(px(r)),
            None => glass.rounded_full(),
        };
        // Inside the fill, so the lens swells with it.
        let press = [amount, f.bend];
        let glass = glass.when(lens, |glass| {
            glass.child(pressed_spot(1.0, None, Material::Control, press, [0.0; 2]))
        });
        let (keep, track) = (touch.clone(), touch);
        // Its whole shape, measured to tell hover and press, as GPUI's own
        // `.hover` does: what lies over it in the window covers it.
        // Pinned to the corner: unpinned, it starts inside its parent's padding.
        div().absolute().top_0().left_0().size_full().child(glass).child(
            canvas(
                move |bounds, window, cx| {
                    keep.update(cx, |touch, _| touch.bounds = bounds);
                    window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal)
                },
                move |_, hitbox, window, _| {
                    let (moved, down, gone, hit) =
                        (track.clone(), track.clone(), track.clone(), hitbox.clone());
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        let over = claim(phase, hit.is_hovered(window));
                        if phase == gpui::DispatchPhase::Capture {
                            return;
                        }
                        let now = *moved.read(cx);
                        // The release may have gone to a popover that grabbed
                        // the pointer: no button down now is no press.
                        let held = now.held && event.pressed_button.is_some();
                        let d = event.position - now.from;
                        let pull = if held { [f32::from(d.x), f32::from(d.y)] } else { now.pull };
                        if (over, pull, held) != (now.over, now.pull, now.held) {
                            moved.update(cx, |touch, cx| {
                                (touch.over, touch.pull, touch.held) = (over, pull, held);
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        let under = event.button == MouseButton::Left && hitbox.is_hovered(window);
                        if claim(phase, under) {
                            let at = event.position;
                            down.update(cx, |touch, cx| {
                                (touch.held, touch.over, touch.from) = (true, true, at);
                                touch.pull = [0.0; 2];
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseExitEvent, _, _, cx| {
                        if gone.read(cx).over {
                            gone.update(cx, |touch, cx| {
                                touch.over = false;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        if track.read(cx).held {
                            track.update(cx, |touch, cx| {
                                touch.held = false;
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

/// The chosen thing's raised pill: white in the light, glass in the dark;
/// the others only light up under the pointer. Laid on what has its
/// content already; [`lifted`] is the same laid before it.
pub fn raised(el: Stateful<Div>, chosen: bool) -> Stateful<Div> {
    match chosen {
        true => lifted(el, true),
        false => el.hover(|s| s.bg(lit())).active(|s| s.bg(pressed())),
    }
}

/// Use for: [`raised`] on a line (`.relative()`, rounded as a row's
/// highlight) before its content: the others are flush jellies.
pub fn lifted(el: Stateful<Div>, chosen: bool) -> Stateful<Div> {
    match (chosen, light()) {
        (true, true) => el.bg(theme::pure_white()).shadow(theme::raised_shadows()),
        (true, false) => el.bg(theme::raised_glass()),
        (false, _) => jelly(el, Look::Flush, Some(ROW_HIGHLIGHT_RADIUS)),
    }
}
