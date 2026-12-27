//! Holding a control and drawing it along.

use super::*;

/// Where a press or drag falls on a control, `0..=1` across (or by angle
/// for a dial), told on every move until the button is let go.
#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) held: bool,
    /// The pointer, while held.
    pub(super) at: gpui::Point<Pixels>,
    /// Where it went down.
    pub(super) from: gpui::Point<Pixels>,
}

/// The pointer over `bounds` as a value: across, or round a dial.
pub(super) type Measure = fn(Bounds<Pixels>, gpui::Point<Pixels>) -> f32;

/// Makes `el` a drag area: it keeps its bounds, and while held reports
/// every move through `change`. Returns it, and where it was last drawn,
/// whether it is held now and where the pointer is. Under the pointer, it
/// is the control there: a jelly around it (a row) is not lit with it.
pub(super) fn draggable(
    id: ElementId,
    el: Stateful<Div>,
    measure: Measure,
    change: Option<Handler<f32>>,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, Drag) {
    let still = Drag {
        bounds: Bounds::default(),
        held: false,
        at: Default::default(),
        from: Default::default(),
    };
    let drag = window.use_keyed_state(id, cx, |_, _| still);
    let now = *drag.read(cx);
    let Some(change) = change else { return (el, Drag { held: false, ..now }) };
    let (down, keep, track) = (drag.clone(), drag.clone(), drag);
    let pressed = change.clone();
    let el = el
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let bounds = down.update(cx, |drag, cx| {
                (drag.held, drag.at, drag.from) = (true, event.position, event.position);
                cx.notify();
                drag.bounds
            });
            pressed(&measure(bounds, event.position), window, cx);
        })
        .child(
            canvas(
                move |bounds, _, cx| keep.update(cx, |drag, _| drag.bounds = bounds),
                move |bounds, _, window, cx| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                        claim(phase, bounds.contains(&event.position));
                    });
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                        claim(phase, bounds.contains(&event.position));
                    });
                    if !track.read(cx).held {
                        return;
                    }
                    let moved = track.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        if event.dragging() {
                            let bounds = moved.update(cx, |drag, cx| {
                                drag.at = event.position;
                                cx.notify();
                                drag.bounds
                            });
                            change(&measure(bounds, event.position), window, cx);
                        } else {
                            // Let go where the window did not see it.
                            moved.update(cx, |drag, cx| {
                                drag.held = false;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        track.update(cx, |drag, cx| {
                            drag.held = false;
                            cx.notify();
                        });
                    });
                },
            )
            .absolute()
            .size_full(),
        );
    (el, now)
}

/// How far a held thumb is drawn out from where it lies, `away` being the
/// pointer from its middle, in pixels: after the pointer, held back as by a
/// rubber band `reach` long; let go, it is drawn back with a wobble. The
/// compositor draws it as a second drop fused to the thumb's glass. None
/// with reduced motion.
pub(super) fn drawn_out(
    id: &ElementId,
    away: [f32; 2],
    held: bool,
    reach: f32,
    window: &mut Window,
    cx: &mut App,
) -> [f32; 2] {
    if jelly_core::spring::reduced() {
        return [0.0; 2];
    }
    let tuning = match held {
        true => Tuning { response: 0.1, damping: 0.85 },
        false => Tuning { response: 0.4, damping: 0.4 },
    };
    let to = |d: f32| if held { jelly_core::spring::rubber_band(d / 0.55, reach) } else { 0.0 };
    let x = follow(part(id, "out-x"), to(away[0]), tuning, window, cx).value;
    let y = follow(part(id, "out-y"), to(away[1]), tuning, window, cx).value;
    [x, y]
}

/// Whether a press went down on the glass itself: within `size` round its
/// middle `(x, y)` (and a finger's width more). Only then is it pulled: a
/// press beside it, on its track or its bar, takes hold of nothing.
pub(super) fn grabbed(drag: &Drag, (x, y): (f32, f32), size: [f32; 2]) -> bool {
    let (dx, dy) = (f32::from(drag.from.x) - x, f32::from(drag.from.y) - y);
    drag.held && dx.abs() <= size[0] / 2.0 + 4.0 && dy.abs() <= size[1] / 2.0 + 4.0
}

/// Latches `on` when `held` begins and keeps it until let go: where the
/// glass was when the press went down decides, not where it goes after.
pub(super) fn latched(
    id: ElementId,
    held: bool,
    on: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let state = window.use_keyed_state(id, cx, |_, _| (false, false));
    let (was, kept) = *state.read(cx);
    let now = match (held, was) {
        (true, false) => on,
        (true, true) => kept,
        (false, _) => false,
    };
    if (held, now) != (was, kept) {
        state.update(cx, |state, _| *state = (held, now));
    }
    now
}

/// The pointer from the middle `(x, y)` of a thumb, in the window.
pub(super) fn from_middle(drag: &Drag, (x, y): (f32, f32)) -> [f32; 2] {
    [f32::from(drag.at.x) - x, f32::from(drag.at.y) - y]
}
