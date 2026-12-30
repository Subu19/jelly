use super::*;

#[test]
fn lenses_go_out_while_controls_move_and_clear_once_they_settle() {
    let push = |id, lens| LIVE.with_borrow_mut(|live| live.push((id, lens)));
    // A new window clears whatever an earlier one left.
    assert_eq!(lenses_to_send(7), (Some(vec![]), true));
    assert_eq!(lenses_to_send(7).0, None, "nothing moves: nothing to say");
    push(7, [10.0, 20.0, 40.0, 26.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    push(8, [1.0; 11]);
    assert_eq!(
        lenses_to_send(7).0,
        Some(vec![[10.0, 20.0, 40.0, 26.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]]),
        "only its own"
    );
    push(7, [10.2, 20.0, 40.0, 26.0, 0.999, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(lenses_to_send(7).0, None, "a creep under half a pixel");
    assert_eq!(lenses_to_send(7).0, Some(vec![]), "settled: cleared");
}

#[test]
fn a_lens_goes_out_under_a_tooltip_and_not_beside_it() {
    let tip = [100.0, 50.0, 80.0, 28.0];
    assert!(meet([150.0, 40.0, 40.0, 40.0], tip));
    assert!(!meet([150.0, 0.0, 40.0, 40.0], tip), "above it");
    assert!(!meet([180.0, 50.0, 40.0, 40.0], tip), "touching its end");
}

#[test]
fn a_covered_window_sends_no_lens() {
    let push = || LIVE.with_borrow_mut(|live| live.push((9, [1.0; 11])));
    lenses_to_send(9);
    push();
    assert_eq!(lenses_to_send(9).0, Some(vec![[1.0; 11]]));
    set_cover(9, true);
    push();
    assert_eq!(lenses_to_send(9).0, Some(vec![]), "cleared");
    set_cover(9, false);
    push();
    assert_eq!(lenses_to_send(9).0, Some(vec![[1.0; 11]]), "back");
}

#[test]
fn a_thumb_is_glass_only_while_held_or_in_the_air_and_white_again_at_once() {
    const REST: [f32; 2] = [22.0, 22.0];
    const LIFTED: [f32; 2] = [40.0, 28.0];
    let dt = 1.0 / 120.0;
    let mut thumb = Thumb::new(0.0);
    let run = |thumb: &mut Thumb, held: bool, target: f32, frames: usize| -> Vec<bool> {
        (0..frames)
            .map(|_| afloat(&thumb.step(target, feel::HOME, held, REST, LIFTED, dt), held))
            .collect()
    };
    let held = run(&mut thumb, true, 0.0, 60);
    assert!(held.iter().skip(20).all(|&a| a), "glass all the while it is held");
    // Let go: white within a quarter of a second, once, never strobing.
    let gone = run(&mut thumb, false, 0.0, 240);
    let flips = gone.windows(2).filter(|w| w[0] != w[1]).count();
    let white = gone.iter().position(|&a| !a).unwrap();
    assert!(white < 30, "white again within 250 ms of letting go: frame {white}");
    assert_eq!(flips, 1, "glass to white once, through all its wobble");
    // A tap that moves it: in the air for the trip, and landed white.
    thumb.hop();
    let trip = run(&mut thumb, false, 200.0, 360);
    assert!(trip[..10].iter().all(|&a| a) && !trip.last().unwrap(), "up, then down");
    assert_eq!(trip.windows(2).filter(|w| w[0] != w[1]).count(), 1, "one landing");
}

#[test]
fn a_tooltip_lies_under_its_control_and_above_it_near_the_bottom() {
    let (tip, window) = ([80.0, 28.0], [960.0, 600.0]);
    // Under, centred.
    let at = tip_origin([100.0, 100.0, 40.0, 40.0], tip, window);
    assert_eq!(at, [80.0, 100.0 + 40.0 + TIP_GAP]);
    // Near the bottom edge: above, never over the control.
    let at = tip_origin([100.0, 540.0, 40.0, 40.0], tip, window);
    assert_eq!(at[1], 540.0 - TIP_GAP - 28.0);
    assert!(at[1] + 28.0 <= 540.0, "clear of the control");
    // Never past the sides.
    assert_eq!(tip_origin([0.0, 100.0, 40.0, 40.0], tip, window)[0], TIP_EDGE);
    assert_eq!(tip_origin([930.0, 100.0, 40.0, 40.0], tip, window)[0], 960.0 - 80.0 - TIP_EDGE);
    // No room either way: under it, cut by the window, not over it.
    let at = tip_origin([10.0, 10.0, 40.0, 60.0], tip, [200.0, 90.0]);
    assert_eq!(at[1], 10.0 + 60.0 + TIP_GAP);
}

#[test]
fn a_tooltip_waits_half_a_second_and_then_fades_in_without_growing() {
    assert_eq!(TIP_AFTER, Duration::from_millis(500));
    assert_eq!(tip_alpha(Duration::ZERO), 0.0);
    assert!((tip_alpha(TIP_FADE / 2) - 0.5).abs() < 1e-6);
    assert_eq!(tip_alpha(TIP_FADE * 3), 1.0);
}

#[test]
fn a_caret_blinks_every_half_second_and_says_when_it_next_turns() {
    let ms = std::time::Duration::from_millis;
    assert_eq!(caret_on(ms(0)), (true, ms(530)), "lit as soon as typed");
    assert_eq!(caret_on(ms(529)), (true, ms(1)));
    assert_eq!(caret_on(ms(530)), (false, ms(530)));
    assert_eq!(caret_on(ms(1100)), (true, ms(490)));
}

#[test]
fn keys_in_a_popover_step_over_lines_that_cannot_be_chosen_and_go_round() {
    let on = [true, false, true, true];
    assert_eq!(step(&on, None, true), Some(0), "down from nothing: the first");
    assert_eq!(step(&on, None, false), Some(3), "up from nothing: the last");
    assert_eq!(step(&on, Some(0), true), Some(2), "over the one off");
    assert_eq!(step(&on, Some(2), false), Some(0));
    assert_eq!(step(&on, Some(3), true), Some(0), "round the end");
    assert_eq!(step(&on, Some(0), false), Some(3), "round the start");
    assert_eq!(step(&[false, false], None, true), None, "nothing to light");
    assert_eq!(step(&[], None, true), None);
}

#[test]
fn a_lens_scrolled_out_of_sight_goes() {
    let seen = [0.0, 100.0, 300.0, 200.0];
    assert_eq!(clip([10.0, 120.0, 40.0, 26.0], seen), Some([10.0, 120.0, 40.0, 26.0]));
    assert_eq!(clip([10.0, 90.0, 40.0, 26.0], seen), Some([10.0, 100.0, 40.0, 16.0]));
    assert_eq!(clip([10.0, 60.0, 40.0, 26.0], seen), None);
}

fn bounds() -> Bounds<Pixels> {
    Bounds::new(point(px(100.0), px(0.0)), gpui::size(px(222.0), px(222.0)))
}

#[test]
fn a_popovers_button_is_told_from_others_by_window_and_place() {
    let at = |x: f32| Bounds::new(point(px(x), px(10.0)), gpui::size(px(40.0), px(40.0)));
    let (one, two) = (gpui::WindowId::from(1), gpui::WindowId::from(2));
    assert!(same_button(Some((one, at(100.0))), Some((one, at(101.5)))));
    assert!(!same_button(Some((one, at(100.0))), Some((one, at(148.0)))), "beside it");
    assert!(!same_button(Some((one, at(100.0))), Some((two, at(100.0)))), "another window");
    assert!(!same_button(None, None), "at the pointer: never a switch");
}

#[test]
fn each_window_of_ours_has_its_own_room() {
    let window = |app: &str, pid, room| jelly_core::ipc::WindowName {
        id: 0,
        app_id: app.into(),
        title: String::new(),
        pid: Some(pid),
        shown: None,
        room,
    };
    let all = [
        window("jelly-settings", 7, Some([0.0, 500.0])),
        window("jelly-files", 7, Some([400.0, 10.0])),
        window("jelly-reel", 8, Some([1.0, 1.0])),
        window("other", 7, None),
    ];
    let rooms = rooms(&all, 7);
    assert_eq!(rooms.len(), 2);
    assert_eq!(rooms["jelly-settings"], [0.0, 500.0]);
    assert_eq!(rooms["jelly-files"], [400.0, 10.0]);
}

#[test]
fn a_slider_reads_the_pointer_inside_its_bead_room() {
    let b = bounds();
    assert_eq!(across(b, point(px(100.0), px(5.0))), 0.0);
    assert_eq!(across(b, point(px(111.0), px(5.0))), 0.0);
    assert_eq!(across(b, point(px(211.0), px(5.0))), 0.5);
    assert_eq!(across(b, point(px(400.0), px(5.0))), 1.0);
}

#[test]
fn a_clear_jelly_is_only_its_tint_and_a_filled_one_stays_solid() {
    let clear = gpui::transparent_black();
    assert_eq!(lit_over(clear, 0.0, 0.0).a, 0.0, "nothing at rest");
    assert!((lit_over(clear, 1.0, 0.0).a - lit().a).abs() < 1e-4, "lit as a row is");
    let solid = gpui::white();
    assert!((lit_over(solid, 1.0, 1.0).a - 1.0).abs() < 1e-4);
}

#[test]
fn only_the_innermost_under_the_pointer_takes_it() {
    use gpui::DispatchPhase::{Bubble, Capture};
    // A button in a row: both see the event begin, the button first.
    claim(Capture, true);
    claim(Capture, true);
    assert!(claim(Bubble, true), "the button");
    assert!(!claim(Bubble, true), "not the row too");
    // The next event starts over; the pointer beside the button.
    claim(Capture, false);
    assert!(!claim(Bubble, false));
    assert!(claim(Bubble, true), "the row");
}

#[test]
fn a_dial_reads_the_angle_and_its_gap_goes_to_the_nearer_end() {
    let b = bounds();
    let c = b.center();
    let at = |dx: f32, dy: f32| round_dial(b, point(c.x + px(dx), c.y + px(dy)));
    // Straight up is half way round the 270°.
    assert!((at(0.0, -50.0) - 0.5).abs() < 1e-3);
    // Left is a third of the way, right two thirds.
    assert!((at(-50.0, 0.0) - 1.0 / 6.0).abs() < 1e-3);
    assert!((at(50.0, 0.0) - 5.0 / 6.0).abs() < 1e-3);
    // In the gap: just right of the bottom is the end, just left the start.
    assert_eq!(at(5.0, 50.0), 1.0);
    assert_eq!(at(-5.0, 50.0), 0.0);
}

#[test]
fn a_password_shows_only_how_long_it_is() {
    assert_eq!(dots("hé llo"), "••••••");
    assert_eq!(dots(""), "");
}

#[test]
fn a_button_brings_glass_only_where_there_is_none() {
    let icon = || Button::icon("a", icons::PLUS, "Add");
    assert!(icon().look() == Look::Glass);
    assert!(icon().on_glass().look() == Look::Bare);
    let word = || Button::new("b", "Later");
    assert!(word().look() == Look::Glass, "the same glass, whatever is on it");
    assert!(matches!(word().on_glass().look(), Look::Fill(_)));
    assert!(matches!(word().size(Size::Small).look(), Look::Fill(_)));
    assert!(Button::primary("c", "Save").look() == Look::Accent);
    assert!(Button::danger("d", "Forget").look() == Look::Glass, "never a red fill");
}
