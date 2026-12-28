//! The slider.

use super::*;

/// Use for: an amount, under a row's title or across a card. Its bead is
/// white at rest and swells to glass while dragged. Say what the
/// ends mean beside it, never a bare number.
pub fn slider(id: impl Into<ElementId>, value: f32) -> Slider {
    Slider {
        id: id.into(),
        value,
        colour: None,
        name: None,
        focused: false,
        change: None,
        held: None,
    }
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    colour: Option<Hsla>,
    name: Option<SharedString>,
    focused: bool,
    change: Option<Handler<f32>>,
    held: Option<bool>,
}

impl Slider {
    /// The fill, if not the accent: honey for brightness, say.
    pub fn colour(mut self, colour: Hsla) -> Self {
        self.colour = Some(colour);
        self
    }

    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }

    /// Told each new value, 0 to 1, as it is pressed and dragged.
    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }

    /// Drawn as if held: for pictures of it being dragged.
    pub fn pose(mut self, held: bool) -> Self {
        self.held = Some(held);
        self
    }
}

/// The bead's half width: the track keeps clear of it at both ends.
pub(super) const BEAD: f32 = 11.0;

/// What one press of an arrow moves a slider the keys are on.
const KEY_STEP: f32 = 0.05;

/// The bead at rest, and swollen to glass while held.
pub(super) const BEAD_REST: [f32; 2] = [22.0, 22.0];

pub(super) const BEAD_LIFTED: [f32; 2] = [40.0, 28.0];

pub(super) fn across(bounds: Bounds<Pixels>, at: gpui::Point<Pixels>) -> f32 {
    let (x, w) = (f32::from(bounds.origin.x) + BEAD, f32::from(bounds.size.width) - 2.0 * BEAD);
    ((f32::from(at.x) - x) / w.max(1.0)).clamp(0.0, 1.0)
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self.value.clamp(0.0, 1.0);
        let el = div()
            .id(self.id.clone())
            .relative()
            .h(px(28.0))
            .min_w(px(120.0))
            .flex_1()
            .role(Role::Slider)
            .aria_numeric_value(f64::from(value))
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(1.0)
            .when_some(self.name, |el, name| el.aria_label(name));
        let el = match self.change.clone() {
            Some(change) => {
                keys::stop(el, &self.id, 14.0, window, cx).on_key_down(move |event, window, cx| {
                    let step = match event.keystroke.key.as_str() {
                        "left" => -KEY_STEP,
                        "right" => KEY_STEP,
                        _ => return,
                    };
                    if ringed(window, cx) && !event.keystroke.modifiers.modified() {
                        change(&(value + step).clamp(0.0, 1.0), window, cx);
                        cx.stop_propagation();
                    }
                })
            }
            None => el,
        };
        let (el, drag) = draggable(part(&self.id, "drag"), el, across, self.change, window, cx);
        let held = self.held.unwrap_or(drag.held);
        // The track between the bead's two ends, in pixels; before it is
        // first drawn, a share of whatever it turns out to be.
        let long = (f32::from(drag.bounds.size.width) - 2.0 * BEAD).max(0.0);
        let mut pull = [0.0; 2];
        let (at, [w, h], g, dx) = match (self.held, long > 0.0) {
            (Some(_), _) | (None, false) => {
                let k = f32::from(u8::from(held));
                let size = [0, 1].map(|i| BEAD_REST[i] + (BEAD_LIFTED[i] - BEAD_REST[i]) * k);
                (value, size, k, 0.0)
            }
            (None, true) => {
                // Tight under the finger, with a little bounce when let go.
                let follow = if held { feel::DRAGGED } else { feel::HOME };
                let id = part(&self.id, "bead");
                let f = thumb(id, value * long, follow, held, BEAD_REST, BEAD_LIFTED, window, cx);
                let middle = (
                    f32::from(drag.bounds.left()) + BEAD + f.at.clamp(0.0, long),
                    f32::from(drag.bounds.top()) + 14.0,
                );
                let on = grabbed(&drag, middle, BEAD_REST);
                let grab = latched(part(&self.id, "grab"), held, on, window, cx);
                pull = drawn_out(&self.id, from_middle(&drag, middle), grab, 34.0, window, cx);
                let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
                let g = glassy(&self.id, active, window, cx);
                ((f.at / long).clamp(0.0, 1.0), f.size, g, 0.0)
            }
        };
        let track = theme::slider_track();
        let bead = div()
            .absolute()
            .left(relative(at))
            .ml(px(dx - w / 2.0))
            .top(px((28.0 - h) / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        let bead = turning(bead, g, 1.0, theme::bead_moving(), theme::bead_shadows(), pull, window);
        el.cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .child(
                div()
                    .absolute()
                    .left(px(BEAD))
                    .right(px(BEAD))
                    .top(px(10.0))
                    .h(px(8.0))
                    .rounded(px(theme::BAR_RADIUS))
                    .bg(track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(at))
                            .rounded(px(theme::BAR_RADIUS))
                            .bg(self.colour.unwrap_or_else(theme::accent)),
                    ),
            )
            .child(div().absolute().left(px(BEAD)).right(px(BEAD)).h_full().child(bead))
            .when(self.focused, |el| el.child(ring(14.0)))
    }
}
