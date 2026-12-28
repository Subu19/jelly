//! A swipe or a turn of the wheel, as whole steps from page to page.

use std::time::Duration;

/// Fingers go this far, in pixels as told by the toolkit, for one page.
const FAR: f32 = 90.0;
/// No word of the fingers for this long: they were lifted, as nothing tells
/// of that.
const LIFTED: Duration = Duration::from_millis(130);

/// What came of the scrolling so far.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swipe {
    sum: [f32; 2],
    last: Option<Duration>,
    /// This move of the fingers has turned its page, or goes sideways.
    spent: bool,
}

impl Swipe {
    fn begins(&mut self, at: Duration) {
        if self.last.is_none_or(|last| at.saturating_sub(last) > LIFTED) {
            *self = Swipe::default();
        }
        self.last = Some(at);
    }

    /// Fingers moved the content by `[x, y]` at a time `at`: 1 for the next
    /// page, -1 for the one before, else 0. One swipe turns one page however
    /// long it is, and one that goes sideways none.
    pub fn fingers(&mut self, by: [f32; 2], at: Duration) -> i32 {
        self.begins(at);
        self.sum = [self.sum[0] + by[0], self.sum[1] + by[1]];
        let [x, y] = self.sum.map(f32::abs);
        if self.spent || x.max(y) < FAR {
            return 0;
        }
        self.spent = true;
        if y > x { -self.sum[1].signum() as i32 } else { 0 }
    }

    /// The wheel turned by so many notches, or parts of one: each whole one
    /// is a page.
    pub fn wheel(&mut self, by: f32, at: Duration) -> i32 {
        self.begins(at);
        self.sum[1] += by;
        let whole = self.sum[1].trunc();
        self.sum[1] -= whole;
        -whole as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn one_swipe_turns_one_page_however_long_it_is() {
        let mut swipe = Swipe::default();
        let turns = |swipe: &mut Swipe, from: u64, by: [f32; 2]| -> i32 {
            (0..30).map(|n| swipe.fingers(by, ms(from + n * 8))).sum()
        };
        assert_eq!(turns(&mut swipe, 0, [2.0, -20.0]), 1, "content goes up: the next page");
        assert_eq!(turns(&mut swipe, 1000, [0.0, 20.0]), -1);
        assert_eq!(turns(&mut swipe, 2000, [-20.0, 6.0]), 0, "sideways is for the cards");
        assert_eq!(turns(&mut swipe, 3000, [0.0, -2.0]), 0, "a touch is no swipe");
    }

    #[test]
    fn each_notch_of_the_wheel_is_a_page() {
        let mut swipe = Swipe::default();
        assert_eq!(swipe.wheel(-1.0, ms(0)), 1);
        assert_eq!(swipe.wheel(1.0, ms(500)), -1);
        // A fine wheel tells of parts of a notch.
        let parts: i32 = (0..4).map(|n| swipe.wheel(-0.25, ms(1000 + n * 10))).sum();
        assert_eq!(parts, 1);
        assert_eq!((swipe.wheel(-0.5, ms(2000)), swipe.wheel(-0.5, ms(3000))), (0, 0));
    }
}
