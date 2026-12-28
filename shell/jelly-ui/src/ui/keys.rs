//! The keys among the controls: Tab and Shift+Tab move their ring, Enter and
//! Space press what has it. Only in a window that asked, with [`tab_keys`].

use std::{cell::RefCell, collections::HashSet};

use gpui::{FocusHandle, Keystroke, Subscription, WeakFocusHandle};

use super::*;

thread_local! {
    /// The windows that asked for [`tab_keys`].
    static KEYED: RefCell<HashSet<u64>> = Default::default();
}

/// Use for: once, a window's root, where `home` has the keys while nothing
/// else does. [`app::App`](crate::app::App) does it for you.
///
/// A click on a control, or Esc, leaves the keys where they were before the
/// ring (a screen's own focus handle, else `home`), so Space is the screen's
/// again. A control that goes away leaves them at `home`.
pub fn tab_keys(root: Div, home: &FocusHandle, window: &mut Window, cx: &mut App) -> Div {
    KEYED.with_borrow_mut(|all| all.insert(window.window_handle().window_id().as_u64()));
    let kept = window.use_keyed_state("tab-keys", cx, |window, cx: &mut Context<Kept>| {
        let home = home.clone();
        let lost = cx.on_focus_lost(window, move |_, window, cx| window.focus(&home, cx));
        Kept { before: None, _lost: lost }
    });
    if let Some(at) = window.focused(cx).filter(|at| !at.tab_stop) {
        kept.update(cx, |kept, _| kept.before = Some(at.downgrade()));
    }
    let before = kept.read(cx).before.clone();
    let home_too = home.clone();
    let back = Rc::new(move |window: &mut Window, cx: &mut App| {
        let to = before.as_ref().and_then(WeakFocusHandle::upgrade);
        window.focus(to.as_ref().unwrap_or(&home_too), cx);
    });
    let on_click = back.clone();
    root.track_focus(home)
        .on_key_down(move |event, window, cx| {
            let held = event.keystroke.modifiers;
            if held.control || held.alt || held.platform {
                return;
            }
            match event.keystroke.key.as_str() {
                "tab" if held.shift => window.focus_prev(cx),
                "tab" => window.focus_next(cx),
                "escape" if ringed(window, cx) => {
                    back(window, cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
        })
        .capture_any_mouse_down(move |_, window, cx| {
            let back = on_click.clone();
            // After the press has given the control the keys.
            window.defer(cx, move |window, cx| {
                if window.focused(cx).is_some_and(|at| at.tab_stop) {
                    back(window, cx);
                }
            });
        })
}

/// What [`tab_keys`] remembers of a window.
struct Kept {
    /// Where the keys were before the ring.
    before: Option<WeakFocusHandle>,
    _lost: Subscription,
}

/// The keys' ring is on a control now.
pub fn ringed(window: &Window, cx: &App) -> bool {
    window.last_input_was_keyboard() && window.focused(cx).is_some_and(|at| at.tab_stop)
}

/// What presses a control that has the keys.
fn presses(key: &Keystroke) -> bool {
    matches!(key.key.as_str(), "enter" | "space") && !key.modifiers.modified()
}

/// Makes a part that can be clicked one of the keys' stops, its ring `radius`
/// round. GPUI turns Enter and Space on it into its click.
pub(super) fn stop(
    el: Stateful<Div>,
    id: &ElementId,
    radius: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id_of_window = window.window_handle().window_id().as_u64();
    if !KEYED.with_borrow(|all| all.contains(&id_of_window)) {
        return el;
    }
    let kept = window.use_keyed_state(part(id, "keys"), cx, |_, cx| cx.focus_handle());
    let handle = kept.read(cx).clone().tab_stop(true);
    let here = handle.is_focused(window) && window.last_input_was_keyboard();
    // shortcut: a ringed part out of a scroller's sight is not scrolled to;
    // it needs each scroller's handle.
    el.track_focus(&handle)
        // The screen under it has its own Space and Enter: not now.
        .on_key_down(|event, _, cx| {
            if presses(&event.keystroke) {
                cx.stop_propagation();
            }
        })
        .when(here, |el| el.child(ring(radius)))
}
