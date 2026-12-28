//! The switch.

use super::*;

/// Use for: on or off, at the end of a row or in a tile's corner. The knob
/// is a drop of jelly: it stretches as it slides and settles at the end.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Switch {
    Switch { id: id.into(), on, name: None, focused: false, toggle: None, pose: None }
}

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    name: Option<SharedString>,
    focused: bool,
    toggle: Option<Handler<bool>>,
    pose: Option<(f32, f32)>,
}

impl Switch {
    /// What it switches, for screen readers.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Told the new state on a click.
    pub fn on_toggle(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.toggle = Some(Rc::new(f));
        self
    }

    /// Drawn still, part way (0 off, 1 on) and stretched so much (0 to 1):
    /// for pictures of it moving.
    pub fn pose(mut self, at: f32, stretch: f32) -> Self {
        self.pose = Some((at, stretch));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The knob's centre runs from 19 to 27 px; pressed, it swells out
        // of the track, and lands back in it with a wobble.
        let (from, to) = (2.0 + KNOB_REST[0] / 2.0, 46.0 - 2.0 - KNOB_REST[0] / 2.0);
        let target = if self.on { to } else { from };
        // Held between press and let-go: measured, never acted on here.
        let hold: Handler<f32> = Rc::new(|_, _, _| {});
        let el = div().id(self.id.clone());
        let (el, drag) = draggable(part(&self.id, "hold"), el, across, Some(hold), window, cx);
        let held = drag.held;
        let mut pull = [0.0; 2];
        let (at, [w, h], g) = match self.pose {
            Some((at, stretch)) => {
                let (w, h) = jelly_core::spring::stretched(34.0, 24.0, stretch, 6.0);
                (from + at * (to - from), [w, h], f32::from(u8::from(stretch > 0.05)))
            }
            None => {
                let id = part(&self.id, "knob");
                let f = thumb(id, target, feel::HOME, held, KNOB_REST, KNOB_LIFTED, window, cx);
                let middle =
                    (f32::from(drag.bounds.left()) + f.at, f32::from(drag.bounds.top()) + 14.0);
                let on = grabbed(&drag, middle, KNOB_REST);
                let grab = latched(part(&self.id, "grab"), held, on, window, cx);
                pull = drawn_out(&self.id, from_middle(&drag, middle), grab, 36.0, window, cx);
                let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
                (f.at, f.size, glassy(&self.id, active, window, cx))
            }
        };
        let left = at - w / 2.0;
        let off = theme::switch_off();
        let knob = div()
            .absolute()
            .left(px(left))
            .top(px((28.0 - h) / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        // At rest a white knob; on the move it turns to glass, a real lens
        // where the compositor lays one on it.
        let knob = turning(knob, g, 1.0, theme::knob_moving(), theme::knob_shadows(), pull, window);
        let on = self.on;
        let at = ((at - from) / (to - from)).clamp(0.0, 1.0);
        let el = match self.toggle {
            Some(_) => keys::stop(el, &self.id, 14.0, window, cx),
            None => el,
        };
        el.relative()
            .flex_none()
            .w(px(46.0))
            .h(px(28.0))
            .rounded_full()
            .bg(off)
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .when_some(self.name, |el, name| el.aria_label(name))
            .child(div().absolute().size_full().rounded_full().bg(theme::accent()).opacity(at))
            .child(knob)
            .when_some(self.toggle, |el, toggle| {
                el.cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(move |_, window, cx| toggle(&!on, window, cx))
            })
            .when(self.focused, |el| el.child(ring(14.0)))
    }
}

/// A switch's knob at rest, and swollen under a press.
pub(super) const KNOB_REST: [f32; 2] = [34.0, 24.0];

pub(super) const KNOB_LIFTED: [f32; 2] = [46.0, 34.0];
