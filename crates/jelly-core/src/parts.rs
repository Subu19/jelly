//! The named parts of what the island shows, and how each moves when the
//! island changes: see docs/island.md. A part that stays springs from where
//! it is to its new place; one that comes grows out of the nearest edge of
//! the glass; one that goes shrinks toward the middle and fades; one that
//! shows something else is lifted away as the new one rises under it. When
//! the island turns to another of its pages, what comes and what goes slide
//! the way it turned.
//!
//! Every place counts from the middle of the island's top edge, so it means
//! the same however wide the picture is.

use crate::{
    geom::Rect,
    spring::{Spring, SpringRect, Tuning, reduced},
};

/// A part as the shell drew it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    /// What it shows, where that can change in place: a digit, a cover.
    pub face: String,
    pub rect: Rect,
}

/// A piece of a picture, and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn<'a> {
    pub name: &'a str,
    pub face: &'a str,
    /// The kept picture it is a piece of; none: the one that shows now.
    pub kept: Option<u32>,
    /// Where on that picture.
    pub from: Rect,
    pub at: Rect,
    pub alpha: f32,
}

#[derive(Clone, Debug)]
struct Part {
    place: Place,
    kept: Option<u32>,
    at: SpringRect,
    to: Rect,
    /// In hundredths, so that it does not rest a visible step short.
    show: Spring,
    goal: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Parts {
    /// In the order drawn, the ones leaving before those that show.
    leaving: Vec<Part>,
    here: Vec<Part>,
    grows: bool,
    kept: u32,
}

/// Growing and going back, as the glass does in [`crate::blob`], but without
/// its bounce: words never wobble.
const GROW: Tuning = Tuning { response: 0.34, damping: 1.0 };
const SHRINK: Tuning = Tuning { response: 0.22, damping: 1.0 };
const SHOW: f32 = 100.0;
/// The least a part counts as across, where the glass has room for it.
const DOT: f32 = 32.0;
/// How large a part is as it comes, and once it is gone.
const SMALL: f32 = 0.6;
/// The part that marks which page shows, on a column of dots. Where it moves
/// further than [`TURN`], another page came: a dot more or less in the column
/// moves it by half of what lies between two.
pub const PAGE: &str = "page";
const TURN: f32 = 10.0;
/// How far a page slides as it comes or goes, of the island's height.
const SLIDE: f32 = 0.5;
/// How far, in its own height, a part is lifted as another takes its place.
const LIFT: f32 = 0.5;

fn scaled(rect: Rect, by: f32) -> Rect {
    let ([x, y], w, h) = (rect.center(), rect.w * by, rect.h * by);
    Rect { x: x - w / 2.0, y: y - h / 2.0, w, h }
}

fn moved(rect: Rect, x: f32, y: f32) -> Rect {
    Rect { x: rect.x + x, y: rect.y + y, ..rect }
}

/// `rect`, moved only as far as it needs to lie within `room`.
fn within(rect: Rect, room: Rect) -> Rect {
    let fit = |at: f32, long: f32, from: f32, size: f32| {
        if long >= size { from + (size - long) / 2.0 } else { at.clamp(from, from + size - long) }
    };
    Rect { x: fit(rect.x, rect.w, room.x, room.w), y: fit(rect.y, rect.h, room.y, room.h), ..rect }
}

/// How much of `rect` lies in `room`, on its barer side, 0 to 1.
fn covered(rect: Rect, room: Rect) -> f32 {
    let side = |at: f32, long: f32, from: f32, size: f32| {
        (((at + long).min(from + size) - at.max(from)) / long.max(1.0)).clamp(0.0, 1.0)
    };
    side(rect.x, rect.w, room.x, room.w).min(side(rect.y, rect.h, room.y, room.h))
}

impl Parts {
    /// The shell drew these. `glass` is the island's glass as it lies now.
    /// Returns the name the last picture must be kept under, for the parts
    /// that leave with it.
    pub fn set(&mut self, places: Vec<Place>, glass: Rect) -> Option<u32> {
        if self.here.iter().map(|part| &part.place).eq(&places) {
            return None;
        }
        let bounds = |rects: &mut dyn Iterator<Item = Rect>| {
            rects.fold((0.0f32, 0.0f32), |(w, h), r| {
                (w.max(r.x.abs().max(r.x + r.w)), h.max(r.y + r.h))
            })
        };
        let (was, is) = (
            bounds(&mut self.here.iter().map(|part| part.place.rect)),
            bounds(&mut places.iter().map(|place| place.rect)),
        );
        self.grows = is.0 * is.1 >= was.0 * was.1;
        let marked = |place: &Place| (place.name == PAGE).then(|| place.rect.center()[1]);
        let was_at = self.here.iter().find_map(|part| marked(&part.place));
        let turned = was_at.zip(places.iter().find_map(marked)).map(|(was, is)| is - was);
        // Down the column: the next page comes up from below.
        let turned = turned.filter(|by| by.abs() > TURN);
        let slide = turned.map(|by| by.signum() * is.1 * SLIDE);
        let first = self.here.is_empty() && self.leaving.is_empty();
        let mut old = std::mem::take(&mut self.here);
        let kept = self.kept.wrapping_add(1);
        let mut keeps = false;
        for place in places {
            let to = place.rect;
            let hidden = Spring::new(0.0);
            // On its way out: it turns round where it is.
            let back = |part: &Part| part.place.name == place.name && part.place.face == place.face;
            let back = self.leaving.iter().rposition(back).map(|at| self.leaving.remove(at));
            let known = old.iter().position(|part| part.place.name == place.name);
            let (at, show) = match (known.map(|at| old.remove(at)), back) {
                (Some(part), _) if part.place.face == place.face => {
                    // The same place, counted from a picture an odd pixel
                    // wider: nothing a person should see move.
                    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
                    let was = part.to;
                    let same = near(was.x, to.x) && near(was.y, to.y);
                    let same = same && near(was.w, to.w) && near(was.h, to.h);
                    let rests = same && part.at.is_at(was);
                    (if rests { SpringRect::new(to) } else { part.at }, part.show)
                }
                (Some(part), back) => {
                    // Something else in its place: from where that is now.
                    let now = part.at.rect();
                    let ([x, y], [nx, ny]) = (to.center(), now.center());
                    let rises = moved(to, nx - x, ny - y + to.h * LIFT);
                    let lifted = moved(now, x - nx, y - ny - now.h * LIFT);
                    keeps |= part.kept.is_none();
                    let kept = part.kept.or(Some(kept));
                    self.leaving.push(Part { kept, to: lifted, goal: 0.0, ..part });
                    back.map_or((SpringRect::new(rises), hidden), |back| (back.at, back.show))
                }
                (None, Some(back)) => (back.at, back.show),
                (None, None) if first => (SpringRect::new(to), Spring::new(SHOW)),
                (None, None) => {
                    let from = match slide {
                        Some(_) if place.name.starts_with(PAGE) => scaled(to, SMALL),
                        Some(slide) => moved(to, 0.0, slide),
                        None => within(scaled(to, SMALL), glass),
                    };
                    (SpringRect::new(from), hidden)
                }
            };
            let part = Part { place, kept: None, at, to, show, goal: 1.0 };
            self.here.push(part);
        }
        for part in old {
            keeps |= part.kept.is_none();
            let now = part.at.rect();
            let small = scaled(now, SMALL);
            let [x, y] = small.center();
            let to = match slide {
                // The dots stay in their column.
                Some(_) if part.place.name.starts_with(PAGE) => small,
                Some(slide) => moved(now, 0.0, -slide),
                // Toward the middle of what the island is going to hold.
                None => moved(small, -x * (1.0 - SMALL), (is.1 / 2.0 - y) * (1.0 - SMALL)),
            };
            let kept = part.kept.or(Some(kept));
            self.leaving.push(Part { kept, to, goal: 0.0, ..part });
        }
        if !keeps {
            return None;
        }
        self.kept = kept;
        Some(kept)
    }

    /// Moves by `dt` seconds. True while anything still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let tuning = if self.grows { GROW } else { SHRINK };
        let mut moving = false;
        for part in &mut self.here {
            moving |= part.at.step(part.to, tuning, tuning, dt);
            moving |= part.show.step(part.goal * SHOW, tuning, dt);
        }
        for part in &mut self.leaving {
            // What goes makes room for what comes: always the quick way.
            moving |= part.at.step(part.to, SHRINK, SHRINK, dt);
            moving |= part.show.step(0.0, SHRINK, dt);
        }
        self.leaving.retain(|part| part.show.value > 0.5);
        moving
    }

    /// All in its place at once.
    pub fn settle(&mut self) {
        self.leaving.clear();
        for part in &mut self.here {
            part.at = SpringRect::new(part.to);
            part.show = Spring::new(part.goal * SHOW);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.here.is_empty()
    }

    /// Every part is where the shell drew it: its picture shows as it is.
    pub fn rests(&self) -> bool {
        let still = |part: &Part| part.at.is_at(part.to) && part.show == Spring::new(SHOW);
        self.leaving.is_empty() && self.here.iter().all(still)
    }

    /// All of it lies on the glass.
    pub fn fits(&self, glass: Rect) -> bool {
        self.here.iter().all(|part| covered(part.to, glass) > 0.99)
    }

    /// Whether the picture kept as `name` is still drawn from.
    pub fn uses(&self, name: u32) -> bool {
        self.leaving.iter().any(|part| part.kept == Some(name))
    }

    /// The pieces to draw on the island's `glass`, the ones behind first.
    /// What comes shows no sooner than the glass has room for it.
    pub fn drawn(&self, glass: Rect) -> impl Iterator<Item = Drawn<'_>> {
        self.leaving.iter().chain(&self.here).map(move |part| {
            let at = part.at.rect();
            let show = (part.show.value / SHOW).clamp(0.0, 1.0);
            // Fully there, it is only cut to the glass, never dimmed.
            // The edge of the glass passes a dot within a frame: it counts as
            // larger, so that it does not blink.
            let ([x, y], w, h) = (at.center(), at.w.max(DOT), at.h.max(DOT));
            let room = covered(Rect { x: x - w / 2.0, y: y - h / 2.0, w, h }, glass);
            let alpha = if reduced() { show } else { show * (show + (1.0 - show) * room) };
            let Place { name, face, rect } = &part.place;
            Drawn { name, face, kept: part.kept, from: *rect, at, alpha }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob::Blob;

    fn place(name: &str, face: &str, x: f32, w: f32) -> Place {
        let rect = Rect { x, y: 8.0, w, h: 20.0 };
        Place { name: name.into(), face: face.into(), rect }
    }
    fn clock(x: f32, time: &str) -> Vec<Place> {
        let digit = |(at, c): (usize, char)| {
            let at_x = x - 20.0 + at as f32 * 8.0;
            place(&format!("clock.{}", time.len() - at), &c.to_string(), at_x, 8.0)
        };
        time.chars().enumerate().map(digit).collect()
    }
    /// What the island may hold, and how wide and high it is then.
    fn states() -> Vec<(Vec<Place>, Rect)> {
        let glass = |w: f32, h: f32| Rect { x: -w / 2.0, y: 0.0, w, h };
        let with = |clock: Vec<Place>, more: Vec<Place>| [clock, more].concat();
        let card = |name: &str, x: f32, y: f32, w: f32, h: f32| Place {
            rect: Rect { x, y, w, h },
            ..place(name, "", 0.0, 0.0)
        };
        vec![
            (clock(0.0, "14:46"), glass(120.0, 36.0)),
            (clock(0.0, "14:47"), glass(120.0, 36.0)),
            (with(clock(0.0, "14:46"), vec![place("mic", "", 24.0, 6.0)]), glass(120.0, 36.0)),
            (
                with(
                    clock(-7.0, "14:46"),
                    vec![place("cover", "a", -55.0, 20.0), place("meter", "", 21.0, 34.0)],
                ),
                glass(134.0, 36.0),
            ),
            (
                with(
                    clock(-7.0, "15:00"),
                    vec![place("cover", "b", -55.0, 20.0), place("meter", "", 21.0, 34.0)],
                ),
                glass(134.0, 36.0),
            ),
            (
                vec![
                    card("cover", -180.0, 16.0, 52.0, 52.0),
                    card("title", -116.0, 20.0, 200.0, 40.0),
                    card("meter", 140.0, 32.0, 42.0, 20.0),
                    card("buttons", -70.0, 80.0, 140.0, 36.0),
                ],
                glass(400.0, 128.0),
            ),
            (vec![card("notice.7", -200.0, 0.0, 400.0, 90.0)], glass(400.0, 90.0)),
            (
                vec![
                    card("cover", -180.0, 16.0, 52.0, 52.0),
                    card(PAGE, 174.0, 46.0, 14.0, 14.0),
                    card("page.1", 174.0, 60.0, 14.0, 14.0),
                ],
                glass(400.0, 128.0),
            ),
            (
                vec![
                    card("held", -180.0, 16.0, 340.0, 90.0),
                    card("page.0", 174.0, 46.0, 14.0, 14.0),
                    card(PAGE, 174.0, 60.0, 14.0, 14.0),
                ],
                glass(400.0, 128.0),
            ),
        ]
    }

    /// The parts by what they are, as a person tells them apart.
    fn picture(parts: &Parts, glass: Rect) -> Vec<(String, Rect, f32)> {
        let named = |d: Drawn| (format!("{}={}", d.name, d.face), d.at, d.alpha);
        parts.drawn(glass).map(named).collect()
    }

    /// Between two frames nothing jumps, appears or vanishes.
    fn smooth(was: &[(String, Rect, f32)], now: &[(String, Rect, f32)], dt: f32, what: &str) {
        // The quickest spring, over the longest way there is.
        let (far, fade) = (400.0 * 14.0 * dt, 18.0 * dt);
        for (name, at, alpha) in now {
            match was.iter().find(|(known, ..)| known == name) {
                Some((_, before, shown)) => {
                    let off = |a: f32, b: f32| (a - b).abs();
                    let [[x, y], [bx, by]] = [at.center(), before.center()];
                    assert!(off(x, bx).max(off(y, by)) < far, "{what}: {name} jumped {bx} to {x}");
                    assert!(
                        off(*alpha, *shown) < fade,
                        "{what}: {name} blinked {shown} to {alpha}"
                    );
                }
                None => assert!(*alpha < fade, "{what}: {name} was there at once, at {alpha}"),
            }
        }
        for (name, _, alpha) in was {
            let stays = now.iter().any(|(known, ..)| known == name);
            assert!(stays || *alpha < fade, "{what}: {name} vanished at {alpha}");
        }
    }

    #[test]
    fn every_change_of_the_island_is_smooth_and_can_turn_round() {
        for hertz in [60.0, 165.0] {
            let dt = 1.0 / hertz;
            for (a, (from, small)) in states().into_iter().enumerate() {
                for (b, (to, large)) in states().into_iter().enumerate() {
                    for turn in [None, Some(3), Some(9)] {
                        let mut parts = Parts::default();
                        parts.set(from.clone(), small);
                        // The glass as it really goes, bounce and all.
                        let mut glass = Blob::new(small, 18.0, 1.0);
                        let lies = |glass: &Blob| glass.body().rect();
                        let mut was = picture(&parts, small);
                        let what = format!("{a} to {b} at {hertz}, turned {turn:?}");
                        parts.set(to.clone(), small);
                        glass.retarget(large, 18.0);
                        for frame in 0.. {
                            assert!(frame < 4 * hertz as usize, "{what}: never rests");
                            let moving = parts.step(dt);
                            glass.step(dt);
                            let now = picture(&parts, lies(&glass));
                            smooth(&was, &now, dt, &what);
                            was = now;
                            if turn == Some(frame) {
                                parts.set(from.clone(), lies(&glass));
                                glass.retarget(small, 18.0);
                            } else if !moving && turn.is_none_or(|turn| frame > turn) {
                                break;
                            }
                        }
                        assert!(parts.rests(), "{what}");
                        let end = if turn.is_some() { &from } else { &to };
                        let there: Vec<Rect> = was.iter().map(|(_, at, _)| *at).collect();
                        let wanted: Vec<Rect> = end.iter().map(|place| place.rect).collect();
                        assert_eq!(there, wanted, "{what}: as the shell drew it");
                    }
                }
            }
        }
    }

    #[test]
    fn from_one_minute_to_the_next_one_digit_moves() {
        let glass = Rect { x: -60.0, y: 0.0, w: 120.0, h: 36.0 };
        let mut parts = Parts::default();
        assert_eq!(parts.set(clock(0.0, "14:46"), glass), None, "nothing left yet");
        assert!(parts.rests());
        let kept = parts.set(clock(0.0, "14:47"), glass).expect("the six leaves with its picture");
        parts.step(0.05);
        let away: Vec<_> = parts.drawn(glass).filter(|d| d.alpha < 1.0).map(|d| d.face).collect();
        assert_eq!(away, ["6", "7"]);
        assert!(parts.uses(kept));
        while parts.step(0.01) {}
        assert!(parts.rests() && !parts.uses(kept));
        assert_eq!(parts.set(clock(0.0, "14:47"), glass), None, "drawn again: nothing changed");
    }

    #[test]
    fn a_picture_an_odd_pixel_wider_moves_nothing() {
        let glass = Rect { x: -60.0, y: 0.0, w: 120.0, h: 36.0 };
        let mut parts = Parts::default();
        parts.set(clock(0.0, "14:46"), glass);
        assert_eq!(parts.set(clock(0.5, "14:46"), glass), None);
        assert!(parts.rests());
    }

    #[test]
    fn a_page_slides_the_way_it_was_turned() {
        let all = states();
        let [first, second] = [&all[7], &all[8]];
        let mut parts = Parts::default();
        for (from, to, way) in [(first, second, 1.0), (second, first, -1.0)] {
            parts.set(from.0.clone(), from.1);
            parts.settle();
            parts.set(to.0.clone(), to.1);
            let y = |parts: &Parts, name: &str| {
                let mut drawn = parts.drawn(first.1);
                drawn.find(|d| d.name == name).map(|d| d.at.y).unwrap()
            };
            let (comes, goes) = if way > 0.0 { ("held", "cover") } else { ("cover", "held") };
            assert_eq!((y(&parts, comes) - 16.0).signum(), way, "{comes} comes from there");
            parts.step(0.05);
            assert_eq!((y(&parts, goes) - 16.0).signum(), -way, "{goes} makes way for it");
        }
    }

    #[test]
    fn what_comes_starts_inside_the_glass() {
        let all = states();
        let (small, large) = (&all[0], &all[5]);
        let mut parts = Parts::default();
        parts.set(small.0.clone(), small.1);
        parts.set(large.0.clone(), small.1);
        for part in parts.drawn(small.1).filter(|d| d.kept.is_none()) {
            let ([x, y], room) = (part.at.center(), small.1);
            assert!(x.abs() <= room.w / 2.0 && (0.0..=room.h).contains(&y), "{part:?}");
        }
    }
}
