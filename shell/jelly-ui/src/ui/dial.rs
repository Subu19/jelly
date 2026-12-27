//! The dial.

use super::*;

/// Use for: an amount as an arc, the volume on the Sound page: 270° of
/// track, the accent up to `value`, a slider's bead at its end, and a big
/// value inside. Drag round it to change it.
pub fn dial(id: impl Into<ElementId>, value: f32, caption: impl Into<SharedString>) -> Dial {
    Dial { id: id.into(), value, caption: caption.into(), size: 220.0, change: None }
}

#[derive(IntoElement)]
pub struct Dial {
    id: ElementId,
    value: f32,
    caption: SharedString,
    size: f32,
    change: Option<Handler<f32>>,
}

impl Dial {
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Rc::new(f));
        self
    }
}

/// The arc starts at the bottom left and turns 270° clockwise.
pub(super) const ARC_FROM: f32 = 135.0;

pub(super) const ARC_SPAN: f32 = 270.0;

pub(super) fn round_dial(bounds: Bounds<Pixels>, at: gpui::Point<Pixels>) -> f32 {
    let c = bounds.center();
    let (dx, dy) = (f32::from(at.x - c.x), f32::from(at.y - c.y));
    let turned = (dy.atan2(dx).to_degrees() - ARC_FROM).rem_euclid(360.0);
    // Past the end, in the gap at the bottom: the nearer end.
    if turned > ARC_SPAN {
        if turned > ARC_SPAN + 45.0 { 0.0 } else { 1.0 }
    } else {
        turned / ARC_SPAN
    }
}

impl RenderOnce for Dial {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self.value.clamp(0.0, 1.0);
        let size = self.size;
        let stroke = (size / 18.0).round();
        let (track, fill) = (well(), theme::accent());
        let percent = format!("{}", (value * 100.0).round() as i32);
        let el = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .size(px(size))
            .role(Role::Slider)
            .aria_label(self.caption.clone())
            .aria_numeric_value(f64::from(value));
        let (el, drag) = draggable(part(&self.id, "drag"), el, round_dial, self.change, window, cx);
        let held = drag.held;
        // The bead is the slider's: it swells when held, follows the finger
        // tightly, wobbles into place and turns to glass as it moves. Its
        // place is an angle, so it runs round the arc.
        let (bead_rest, bead_lifted) = (stroke + 10.0, stroke + 22.0);
        let (rest, lifted) = ([bead_rest; 2], [bead_lifted; 2]);
        let follow = if held { feel::DRAGGED } else { feel::HOME };
        let f =
            thumb(part(&self.id, "bead"), value * ARC_SPAN, follow, held, rest, lifted, window, cx);
        // Swells evenly: a stretch along the way would point the wrong way
        // round most of the arc.
        let across = (f.size[0] + f.size[1]) / 2.0;
        let (w, h) = (across, across);
        let (middle, turn) = (size / 2.0, (ARC_FROM + f.at).to_radians());
        let reach = size / 2.0 - stroke;
        let centre = (
            f32::from(drag.bounds.left()) + middle + reach * turn.cos(),
            f32::from(drag.bounds.top()) + middle + reach * turn.sin(),
        );
        let on = grabbed(&drag, centre, rest);
        let grab = latched(part(&self.id, "grab"), held, on, window, cx);
        let pull = drawn_out(&self.id, from_middle(&drag, centre), grab, 36.0, window, cx);
        let active = afloat(&f, held) || pull.iter().any(|p| p.abs() > 0.4);
        let g = glassy(&self.id, active, window, cx);
        let bead = div()
            .absolute()
            .left(px(middle + reach * turn.cos() - w / 2.0))
            .top(px(middle + reach * turn.sin() - h / 2.0))
            .w(px(w))
            .h(px(h))
            .rounded_full();
        let bead = turning(bead, g, 1.0, theme::bead_moving(), theme::bead_shadows(), pull, window);
        el.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let c = bounds.center();
                    let r = f32::from(bounds.size.width) / 2.0 - stroke;
                    let at = |turn: f32| {
                        let a = (ARC_FROM + ARC_SPAN * turn).to_radians();
                        point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
                    };
                    let arc = |to: f32| {
                        let mut path = PathBuilder::stroke(px(stroke));
                        path.move_to(at(0.0));
                        let steps = (to * 90.0).ceil().max(1.0) as usize;
                        for step in 1..=steps {
                            path.line_to(at(to * step as f32 / steps as f32));
                        }
                        path.build().ok()
                    };
                    // Round ends, drawn as dots.
                    let dot = |window: &mut Window, turn: f32, d: f32, colour: Hsla| {
                        let p = at(turn);
                        let bounds = Bounds::new(
                            point(p.x - px(d / 2.0), p.y - px(d / 2.0)),
                            gpui::size(px(d), px(d)),
                        );
                        window.paint_quad(gpui::fill(bounds, colour).corner_radii(px(d / 2.0)));
                    };
                    if let Some(path) = arc(1.0) {
                        window.paint_path(path, track);
                    }
                    dot(window, 0.0, stroke, track);
                    dot(window, 1.0, stroke, track);
                    if value > 0.0
                        && let Some(path) = arc(value)
                    {
                        window.paint_path(path, fill);
                    }
                    dot(window, 0.0, stroke, if value > 0.0 { fill } else { track });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(bead)
        .child(
            div()
                .absolute()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(big_value(percent, "%", (size * 0.29).round()))
                .child(div().text_size(tx(LABEL)).text_color(quiet()).child(self.caption)),
        )
    }
}
