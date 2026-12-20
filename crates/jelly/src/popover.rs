//! Glass behind the menus and popovers of the shell's own windows (Files,
//! Settings): Panel glass that grows out of what opened it, the way those
//! windows grow out of the island, with what is on it coming once the glass
//! holds it. Other apps' popups are drawn as they are.

use jelly_core::{config::Look, desktop::OutputId, geom::Rect, theme::POPOVER_RADIUS};
use jelly_glass::{GlassElement, Rung};
use smithay::{
    desktop::{PopupKind, PopupManager},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Size},
};

use crate::{
    handlers::has_picture,
    paint::{Shaders, Still},
    pane::{Material, Pane, Skin},
    state::{Jelly, area},
};

pub struct Popover {
    pub surface: WlSurface,
    pub output: OutputId,
    pub pane: Pane,
    /// What it opened from, which it goes back into.
    anchor: Rect,
    /// Where its content was last drawn and what that was, to fade on its
    /// glass as it goes back.
    pub last: Option<(Point<i32, Physical>, Vec<Still>)>,
    /// Its popup is gone; only its glass is still on its way back.
    pub gone: bool,
}

/// Where a popup is and what it opened from, on the desktop: `top` is the
/// corner of its own geometry there, `loc` that corner from its parent's, and
/// `anchor` the positioner's anchor, from its parent's too.
fn places(
    top: Point<i32, Logical>,
    size: Size<i32, Logical>,
    loc: Point<i32, Logical>,
    anchor: (Point<i32, Logical>, Size<i32, Logical>),
) -> (Rect, Rect) {
    let rect = |at: Point<i32, Logical>, size: Size<i32, Logical>| Rect {
        x: at.x as f32,
        y: at.y as f32,
        w: size.w.max(1) as f32,
        h: size.h.max(1) as f32,
    };
    (rect(top, size), rect(top - loc + anchor.0, anchor.1))
}

/// A drop as round as what it opened from can be; a button or a capsule
/// stays fully round.
fn anchor_radius(anchor: Rect) -> f32 {
    let half = anchor.w.min(anchor.h) / 2.0;
    if half <= ROUND_UP_TO { half } else { POPOVER_RADIUS }
}

/// Half the height of the tallest control that is round at its ends.
const ROUND_UP_TO: f32 = 22.0;

/// A menu that opens over its control is that control grown: a right-click's
/// point is no control, and a menu beside its control leaves it be.
fn grows_from(from: Rect, to: Rect) -> bool {
    // A pixel of slack: the positioner rounds.
    from.w >= 8.0
        && from.x >= to.x - 1.0
        && from.y >= to.y - 1.0
        && from.x + from.w <= to.x + to.w + 1.0
        && from.y + from.h <= to.y + to.h + 1.0
}

/// How far glass of size `now` is from the control (0) to the menu (1).
fn grown(now: (f32, f32), from: Rect, to: Rect) -> f32 {
    let along = |now: f32, a: f32, b: f32| ((now - a) / (b - a).max(1.0)).clamp(0.0, 1.0);
    (along(now.0, from.w, to.w) + along(now.1, from.h, to.h)) / 2.0
}

impl Popover {
    /// Its glass: a menu grown from a control starts as clear as that
    /// control's and thickens into Panel glass, and clears again going back.
    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Skin,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
    ) -> Option<GlassElement> {
        if !grows_from(self.anchor, self.pane.place()) {
            return self.pane.glass(shaders, look, rung, corner, scale);
        }
        let [w, h] = self.pane.size();
        let t = grown((w, h), self.anchor, self.pane.place());
        self.pane.glass_between(shaders, look, rung, corner, scale, Material::Control, t)
    }
}

impl Jelly {
    /// Brings the popovers in line with the popups of the shell's windows:
    /// a new one grows out of its anchor, a gone one goes back into it.
    /// Only Liquid draws glass behind them; the other looks give the shell's
    /// popover its own fill.
    pub fn track_popovers(&mut self) {
        if self.config.look != Look::Liquid {
            self.popovers.clear();
            return;
        }
        let (jelly, still) = (self.config.wobble(), self.config.ui.reduce_motion);
        let mut seen = Vec::new();
        for place in self.placements.iter().filter(|p| p.drawn_in_full()) {
            let Some(win) = self.win(place.window).filter(|win| win.ours) else { continue };
            let at = area(place.rect).loc;
            for (popup, offset) in PopupManager::popups_for_surface(win.surface()) {
                let PopupKind::Xdg(xdg) = &popup else { continue };
                if !has_picture(xdg.wl_surface()) {
                    continue;
                }
                let state = xdg.with_committed_state(|state| {
                    state.map(|s| (s.geometry, s.positioner.anchor_rect))
                });
                let Some((geometry, anchor)) = state else { continue };
                let own = popup.geometry().size;
                let size = if own.w > 0 && own.h > 0 { own } else { geometry.size };
                let anchor = (anchor.loc, anchor.size);
                let (to, from) = places(at + offset, size, geometry.loc, anchor);
                seen.push(xdg.wl_surface().clone());
                let known = self.popovers.iter_mut().find(|p| p.surface == *xdg.wl_surface());
                match known {
                    // Moved with its parent, or shown again on its way back.
                    Some(known) if known.gone || known.pane.place() != to => {
                        known.gone = false;
                        known.pane.set(Some(to), POPOVER_RADIUS, jelly);
                    }
                    Some(_) => {}
                    None => {
                        let mut pane = Pane::new();
                        pane.start_from(from, anchor_radius(from), jelly);
                        pane.set(Some(to), POPOVER_RADIUS, jelly);
                        if still {
                            pane.settle();
                        }
                        let surface = xdg.wl_surface().clone();
                        let (output, last, gone) = (place.output, None, false);
                        self.popovers.push(Popover {
                            surface,
                            output,
                            pane,
                            anchor: from,
                            last,
                            gone,
                        });
                    }
                }
            }
        }
        // Reduced motion: gone at once. Else back into what it opened from.
        self.popovers.retain_mut(|p| {
            if p.gone || seen.contains(&p.surface) {
                return true;
            }
            p.gone = true;
            p.pane.swallow(p.anchor, anchor_radius(p.anchor));
            !still
        });
    }

    /// Moves the popovers' glass on; the monitors where it moved.
    pub fn step_popovers(&mut self, dt: f32) -> Vec<OutputId> {
        let moved = self.popovers.iter_mut().filter_map(|p| p.pane.step(dt).then_some(p.output));
        let moved = moved.collect();
        self.popovers.retain(|p| p.pane.shown());
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popover_opens_from_its_anchor_wherever_its_parent_is() {
        // A menu 120 down and 10 right of its parent's corner, under a
        // button there; the parent is a submenu at (500, 300) on the desktop.
        let parent = Point::from((500, 300));
        let loc = Point::from((10, 120));
        let button = (Point::from((4, 90)), Size::from((80, 28)));
        let (to, from) = places(parent + loc, Size::from((200, 160)), loc, button);
        assert_eq!(to, Rect { x: 510.0, y: 420.0, w: 200.0, h: 160.0 });
        assert_eq!(from, Rect { x: 504.0, y: 390.0, w: 80.0, h: 28.0 });
        assert_eq!(anchor_radius(from), 14.0, "round as the button");
        // A context menu opens from a point: never an empty drop.
        let (_, point) = places(parent, Size::from((0, 0)), loc, (loc, Size::from((0, 0))));
        assert!(point.w >= 1.0 && point.h >= 1.0);
        assert_eq!(anchor_radius(Rect { w: 400.0, h: 300.0, ..from }), POPOVER_RADIUS);
    }

    #[test]
    fn only_a_menu_over_its_control_grows_from_it() {
        let button = Rect { x: 560.0, y: 100.0, w: 40.0, h: 40.0 };
        let over = Rect { x: 380.0, y: 100.0, w: 220.0, h: 300.0 };
        assert!(grows_from(button, over));
        assert!(!grows_from(button, Rect { y: 146.0, ..over }), "hung under it");
        assert!(!grows_from(Rect { w: 1.0, h: 1.0, ..button }, over), "a right-click");
        assert_eq!(anchor_radius(button), 20.0, "a circle");
        assert_eq!(grown((40.0, 40.0), button, over), 0.0);
        assert_eq!(grown((220.0, 300.0), button, over), 1.0);
    }
}
