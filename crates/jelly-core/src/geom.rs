/// A rectangle in whole layout pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

/// A rectangle in motion, in fractional pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(&self) -> [f32; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }
}

/// A menu keeps this far from the screen's edge.
pub const MENU_EDGE: f32 = 8.0;

/// Whether a menu of height `tall` hung from a trigger that lies from `top`
/// to `bottom` in a window (its own pixels) goes up, above the trigger, and
/// not down: when there is no room below and there is above, or more of it.
/// `above` and `below` are the room the window leaves on its screen, `high`
/// its height.
pub fn menu_goes_up(above: f32, below: f32, high: f32, [top, bottom]: [f32; 2], tall: f32) -> bool {
    // Room under the trigger's top (a menu poured out of its button covers
    // it), and over the trigger's bottom.
    let down = below + high - top - MENU_EDGE;
    let up = above + bottom - MENU_EDGE;
    down < tall && up > down
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_goes_up_where_there_is_no_room_below() {
        // A 1080 screen, a 600 high window flush with the bottom, its
        // controls on the bottom row: a 300 high menu goes up.
        assert!(menu_goes_up(480.0, 0.0, 600.0, [540.0, 580.0], 300.0));
        // The same window at the top: down.
        assert!(!menu_goes_up(0.0, 480.0, 600.0, [540.0, 580.0], 300.0));
        // A trigger at the top of a window at the top: down.
        assert!(!menu_goes_up(0.0, 480.0, 600.0, [20.0, 60.0], 300.0));
        // Too big for either side: the roomier one.
        assert!(menu_goes_up(900.0, 100.0, 80.0, [10.0, 50.0], 1200.0));
        assert!(!menu_goes_up(100.0, 900.0, 80.0, [10.0, 50.0], 1200.0));
        // Exactly enough below stays down.
        assert!(!menu_goes_up(0.0, 400.0, 600.0, [100.0, 140.0], 892.0));
    }
}
