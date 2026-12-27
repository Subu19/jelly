//! Pictures of numbers: big values, meters, progress.

use super::*;

/// Use for: a number that is the point of a card, "84 %" or "62 %":
/// [`DISPLAY`] (38) in tiles, [`theme::HUGE`] (64) in a dial. Tabular, so
/// it does not shake as it counts.
pub fn big_value(text: impl Into<SharedString>, unit: impl Into<SharedString>, size: f32) -> Div {
    let size = theme::text_size(size);
    div()
        .flex()
        .items_baseline()
        .gap(px(size * 0.04))
        .font_features(tabular())
        .text_color(ink())
        .child(
            div()
                .text_size(px(size))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(size * 1.1))
                .child(text.into()),
        )
        .child(div().text_size(px(size * 0.5)).font_weight(FontWeight::MEDIUM).child(unit.into()))
}

/// Use for: music playing, beside what plays: bars that dance, one per
/// band, low to high, centred. Never a level the user sets; see [`meter`].
pub fn music_meter(levels: [f32; 8], colour: Hsla, tall: f32) -> Div {
    let mut row = div().flex().items_center().gap(px(tall / 9.0)).h(px(tall));
    for level in levels {
        let height = (tall * (0.18 + 0.82 * level)).max(2.0);
        row = row.child(div().w(px(tall / 6.0)).h(px(height)).rounded(px(tall / 12.0)).bg(colour));
    }
    row
}

/// Use for: a live level, the microphone's: bars that rise and fall,
/// quiet bands as dots. In [`theme::live`] green, never decoration.
pub fn meter(levels: &[f32], colour: Hsla, tall: f32) -> Div {
    let mut bars = div().flex().items_end().gap(px(4.0)).h(px(tall));
    for &level in levels {
        let level = level.clamp(0.0, 1.0);
        bars = bars.child(if level < 0.08 {
            div().size(px(6.0)).mb(px(0.0)).rounded_full().bg(theme::faint())
        } else {
            div().w(px(6.0)).h(px((tall * level).max(8.0))).rounded_full().bg(colour)
        });
    }
    bars
}

thread_local! {
    /// When each window's turning ring next moves, so one wake-up is due.
    pub(super) static TURNS: std::cell::RefCell<std::collections::HashMap<u64, Instant>> =
        std::cell::RefCell::default();
}

/// How often a ring whose end is not known moves on: a slow tick, not
/// every frame, for a few seconds of looking or waiting for a password.
pub(super) const TURN: std::time::Duration = std::time::Duration::from_millis(125);

/// Use for: work under way, as an icon: a ring `size` across that fills
/// clockwise from the top to `done` (0 to 1) in `colour`, or, while how far
/// is not known, a short arc that turns. Only a turning ring wakes its
/// window, eight times a second and only while it is drawn.
pub fn progress_ring(done: Option<f32>, size: f32, colour: Hsla) -> impl IntoElement {
    let stroke = (size / 8.0).max(2.0);
    let ring = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let c = bounds.center();
            let r = f32::from(bounds.size.width) / 2.0 - stroke / 2.0;
            let at = |turn: f32| {
                let a = (turn * 360.0 - 90.0).to_radians();
                point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
            };
            let arc = |from: f32, to: f32| {
                let mut path = PathBuilder::stroke(px(stroke));
                path.move_to(at(from));
                let steps = ((to - from) * 48.0).ceil().max(1.0) as usize;
                for step in 1..=steps {
                    path.line_to(at(from + (to - from) * step as f32 / steps as f32));
                }
                path.build().ok()
            };
            let dot = |window: &mut Window, turn: f32| {
                let p = at(turn);
                let d = px(stroke);
                let bounds = Bounds::new(point(p.x - d / 2.0, p.y - d / 2.0), gpui::size(d, d));
                window.paint_quad(gpui::fill(bounds, colour).corner_radii(d / 2.0));
            };
            if let Some(path) = arc(0.0, 1.0) {
                window.paint_path(path, well());
            }
            let still = std::env::var_os("JELLY_TEST").is_some();
            let (from, to) = match done {
                Some(done) => (0.0, done.clamp(0.0, 1.0)),
                None => {
                    let now = Instant::now();
                    let ticks = now.duration_since(*EPOCH).as_millis() / TURN.as_millis();
                    let from = if still { 0.0 } else { (ticks % 16) as f32 / 16.0 };
                    // Locked or dark: drawn again when seen, not turned meanwhile.
                    if !still && !theme::unseen() {
                        turn_again(window, cx, now + TURN);
                    }
                    (from, from + 0.3)
                }
            };
            if to > from {
                if let Some(path) = arc(from, to) {
                    window.paint_path(path, colour);
                }
                dot(window, from);
                dot(window, to);
            }
        },
    );
    div().flex_none().size(px(size)).child(ring.size_full())
}

pub(super) static EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// One wake-up per window for the ring's next tick, not one per paint.
pub(super) fn turn_again(window: &mut Window, cx: &mut App, due: Instant) {
    let id = window.window_handle().window_id().as_u64();
    let now = Instant::now();
    let new = TURNS.with_borrow_mut(|turns| {
        forget_closed(turns);
        let pending = turns.get(&id).is_some_and(|at| *at > now && *at <= due);
        (!pending).then(|| turns.insert(id, due))
    });
    if new.is_some() {
        window
            .spawn(cx, async move |cx| {
                // Only while a ring of unknown progress is drawn: seconds.
                // cost: 8 wake-ups a second, for looking or the password.
                cx.background_executor().timer(due - now).await;
                cx.update(|window, _| window.refresh()).ok();
            })
            .detach();
    }
}
