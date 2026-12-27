//! How controls move: springs kept from frame to frame.

use super::*;

/// A number that springs to `target`, kept from frame to frame under `id`,
/// so a change mid-way turns round from where it is. Asks for frames
/// until it rests.
pub(super) fn follow(
    id: impl Into<ElementId>,
    target: f32,
    tuning: Tuning,
    window: &mut Window,
    cx: &mut App,
) -> Spring {
    follow_from(id, target, target, tuning, window, cx)
}

/// [`follow`], starting at `from` the first time: for a view's own motion,
/// as the screenshot tool fading in.
pub fn follow_from(
    id: impl Into<ElementId>,
    from: f32,
    target: f32,
    tuning: Tuning,
    window: &mut Window,
    cx: &mut App,
) -> Spring {
    let state = window.use_keyed_state(id, cx, |_, _| (Spring::new(from), Instant::now()));
    let (mut spring, last) = *state.read(cx);
    let now = Instant::now();
    // A long pause between frames is not motion.
    let dt = now.duration_since(last).as_secs_f32() / slow();
    // Reduced motion: it is there at once.
    if jelly_core::spring::reduced() {
        spring = Spring::new(target);
    }
    if spring.step(target, tuning, dt.min(1.0 / 30.0)) {
        window.request_animation_frame();
    }
    state.update(cx, |state, _| *state = (spring, now));
    spring
}

/// Slow motion for pictures of controls moving, frame by frame:
/// `JELLY_TEST_SLOW=10` plays their springs ten times slower.
pub(super) fn slow() -> f32 {
    static SLOW: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SLOW.get_or_init(|| {
        let slow = std::env::var("JELLY_TEST_SLOW").ok().and_then(|s| s.parse().ok());
        slow.filter(|s: &f32| s.is_finite() && *s >= 1.0).unwrap_or(1.0)
    })
}

/// A thumb is glass while held or still in the air: not for the whole of
/// its wobble, so it is back to white as soon as it lands.
pub(super) fn afloat(f: &ThumbFrame, held: bool) -> bool {
    held || f.lift > 0.3
}

/// How far a control has turned to glass, 0 drawn white to 1 glass, eased
/// without bounce: in over about 140 ms, back to white in about 100, so its
/// fill never steps and white is there the moment it lands.
pub(super) fn glassy(id: &ElementId, active: bool, window: &mut Window, cx: &mut App) -> f32 {
    let tuning = Tuning { response: if active { 0.14 } else { 0.1 }, damping: 1.0 };
    let g = follow(part(id, "glassy"), f32::from(u8::from(active)), tuning, window, cx);
    g.value.clamp(0.0, 1.0)
}

/// A chosen pill is glass at rest too where the window has real lenses, as
/// rust-glass's thumbs are: it never turns white a moment after it lands.
/// Without lenses it is drawn white at rest, and glass only on the move.
pub(super) fn rests_as_glass(g: f32, window: &Window) -> f32 {
    if lenses_here(window) { 1.0 } else { g }
}

/// `state` kept under `id`, stepped one frame on by `step` (told the time
/// since the last frame), which says whether it still moves: then another
/// frame is asked for, and none once it rests.
pub(super) fn stepped<T: Copy + 'static, F: Copy>(
    id: ElementId,
    start: impl FnOnce() -> T,
    step: impl FnOnce(&mut T, f32) -> (F, bool),
    window: &mut Window,
    cx: &mut App,
) -> F {
    let state = window.use_keyed_state(id, cx, |_, _| (start(), Instant::now()));
    let (mut kept, last) = *state.read(cx);
    let now = Instant::now();
    // A long pause between frames is not motion.
    let dt = (now.duration_since(last).as_secs_f32() / slow()).min(1.0 / 30.0);
    let (frame, moving) = step(&mut kept, dt);
    if moving {
        window.request_animation_frame();
    }
    state.update(cx, |state, _| *state = (kept, now));
    frame
}

/// A thumb under `id` one frame on towards `target` (pixels along its
/// track): it hops into the air when the target moves while not held.
#[allow(clippy::too_many_arguments)]
pub(super) fn thumb(
    id: ElementId,
    target: f32,
    follow: Tuning,
    held: bool,
    rest: [f32; 2],
    lifted: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> ThumbFrame {
    let start = || (Thumb::new(target), target);
    let step = |(thumb, was): &mut (Thumb, f32), dt| {
        if (*was - target).abs() > 0.5 && !held {
            thumb.hop();
        }
        *was = target;
        let frame = thumb.step(target, follow, held, rest, lifted, dt);
        (frame, frame.moving)
    };
    stepped(id, start, step, window, cx)
}

/// A control between its drawn white (`g` 0) and its glass (1), both looks
/// mixed so the hand-over has no step: `rest` is its white and `shadows`
/// its shadows at rest, `moving` its fill as drawn glass. While `g` is above
/// 0 in a window with [`lenses`], the compositor's lens lies on it, and its
/// fill fades to a faint one under that lens: the lens comes and goes only
/// over nearly all white, so a frame's lag between the two never shows.
pub(super) fn turning(
    el: Div,
    g: f32,
    rest: f32,
    moving: f32,
    shadows: Vec<BoxShadow>,
    pull: [f32; 2],
    window: &Window,
) -> Div {
    let live = g > 0.0 && lenses_here(window);
    let moving = match live {
        true => theme::under_lens(),
        false => moving,
    };
    let fade = |shadows: Vec<BoxShadow>, by: f32| {
        shadows.into_iter().map(move |s| BoxShadow { color: s.color.opacity(s.color.a * by), ..s })
    };
    let mut all: Vec<_> = fade(shadows, 1.0 - g).collect();
    // The lens casts its own shadow and has its own rim.
    if !live {
        all.extend(fade(theme::glass_shadows(), g));
    }
    let el = el.bg(theme::pure_white().opacity(rest + (moving - rest) * g)).shadow(all);
    match live {
        true => el.child(pressed_spot(g, None, Material::Control, [0.0; 2], pull)),
        false => el,
    }
}
