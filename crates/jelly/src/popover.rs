//! Glass behind the menus and popovers of the shell's own windows (Files,
//! Settings) and of the apps that ask for it (`regions.rs`): Panel glass that grows out of what opened it, the way those
//! windows grow out of the island, with what is on it coming once the glass
//! holds it. Other apps' popups are drawn as they are.

use jelly_core::{
    blob::GlassShape,
    config::Look,
    desktop::OutputId,
    dwindle::WindowId,
    geom::Rect,
    theme::{POPOVER_GAP, POPOVER_RADIUS},
};
use jelly_glass::{GlassElement, GlassStyle, Rung};
use smithay::{
    backend::renderer::element::Id,
    desktop::{PopupKind, PopupManager, utils::bbox_from_surface_tree},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Size},
};

use crate::{
    handlers::has_picture,
    island::FUSE,
    paint::{Shaders, Still},
    pane::{Material, Pane, Skin, glass, on_output, style},
    regions::{Source, poured as poured_from},
    state::{Jelly, area},
};

pub struct Popover {
    pub surface: WlSurface,
    pub output: OutputId,
    pub pane: Pane,
    id: Id,
    /// Glass on the button a poured menu comes out of, there while it is.
    /// The button is a live lens already: this takes its place at once,
    /// and gives it back at once, with nothing to see.
    mouth: Option<Pane>,
    /// The button is a live lens. If not, its look is drawn by its window (a
    /// bare glyph, a drawn capsule) and shows under this glass, which comes
    /// and goes with the menu: it never ends as a disc the button is not.
    lens: bool,
    /// What it opened from, which it goes back into.
    anchor: Rect,
    /// Its parent window's app id and corner on the desktop, to know where
    /// the shell says its button lies now.
    app: String,
    origin: [f32; 2],
    /// The region of its parent it was poured from, where the app said so.
    source: Option<Source>,
    /// The window it hangs from.
    window: WindowId,
    /// Where on the popup the app was told that region lies.
    told: Option<[f32; 2]>,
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

/// `region` of a window whose surface has its content at `corner`, with that
/// corner at `at` on the desktop.
fn on_desktop(region: Rect, at: Point<i32, Logical>, corner: Point<i32, Logical>) -> Rect {
    let off = (at - corner).to_f64();
    Rect { x: region.x + off.x as f32, y: region.y + off.y as f32, ..region }
}

/// A drop as round as what it opened from can be; a button or a capsule
/// stays fully round.
fn anchor_radius(anchor: Rect) -> f32 {
    let half = anchor.w.min(anchor.h) / 2.0;
    if half <= ROUND_UP_TO { half } else { POPOVER_RADIUS }
}

/// Half the height of the tallest control that is round at its ends.
const ROUND_UP_TO: f32 = 22.0;

/// A menu whose popup also covers the button that opened it, along its top
/// or its bottom, pours out of that button as a panel pours out of the bar:
/// where the menu itself lies, under the button (or above it) and
/// [`POPOVER_GAP`]. A right-click's point is no button.
fn poured(from: Rect, whole: Rect) -> Option<Rect> {
    // A pixel of slack: the positioner rounds.
    let within = from.x >= whole.x - 1.0 && from.x + from.w <= whole.x + whole.w + 1.0;
    let top = from.h + POPOVER_GAP;
    let down = (from.y - whole.y).abs() <= 1.0;
    let up = (from.y + from.h - whole.y - whole.h).abs() <= 1.0;
    let room = from.w >= 8.0 && within && whole.h > top + 8.0;
    match (room, down, up) {
        (true, true, _) => Some(Rect { y: whole.y + top, h: whole.h - top, ..whole }),
        (true, _, true) => Some(Rect { h: whole.h - top, ..whole }),
        _ => None,
    }
}

/// How far glass of size `now` is from the button (0) to the menu (1).
fn grown(now: [f32; 2], from: Rect, to: Rect) -> f32 {
    let along = |now: f32, a: f32, b: f32| ((now - a) / (b - a).max(1.0)).clamp(0.0, 1.0);
    (along(now[0], from.w, to.w) + along(now[1], from.h, to.h)) / 2.0
}

/// The neck between a button and its menu grown `t` of the way: none while
/// the menu is in the button, the bar's full neck once it is a fifth out.
/// Never 0, which the shader reads as the element's own.
fn neck(t: f32) -> f32 {
    (FUSE * (t / 0.2).clamp(0.0, 1.0)).max(0.01)
}

/// How much of a menu's glass shows, `t` of the way out of a button its window
/// draws: none in the button, all once it is a quarter out.
fn over_drawn(t: f32) -> f32 {
    let t = (t / 0.25).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of a menu's words shows on glass reaching over `glass` when the
/// menu lies at `menu`: none before the glass is under all of them, so they
/// never lie beside it.
fn words(glass: GlassShape, menu: Rect) -> f32 {
    let ([x, y], [w, h]) = (glass.center, glass.half);
    let sides = [x - w - menu.x, menu.x + menu.w - x - w, y - h - menu.y, menu.y + menu.h - y - h];
    let bare = sides.into_iter().fold(0.0, f32::max);
    let t = ((WORDS_IN - bare) / (WORDS_IN - 3.0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far in from a menu's edge its words start.
const WORDS_IN: f32 = 14.0;

impl Popover {
    /// The parts of its picture on the desktop and how much of each shows:
    /// its words, and the button's own glyph, which never leaves its glass.
    pub fn faces(&self) -> impl Iterator<Item = (Rect, f32)> {
        let menu = self.pane.place();
        let shown = words(self.pane.shape(), menu) * self.pane.opacity();
        // In the button its own glyph shows, through glass still clear: twice
        // over it would be bolder than it is at rest.
        let twin = |mouth: &Pane| mouth.opacity() * over_drawn(self.out());
        let button = self.mouth.as_ref().map(|mouth| (self.anchor, twin(mouth)));
        [(menu, shown)].into_iter().chain(button)
    }

    /// How far its menu is out of its button, 0 to 1.
    fn out(&self) -> f32 {
        if !self.pane.shown() {
            return 0.0;
        }
        let [w, h] = self.pane.shape().half;
        grown([2.0 * w, 2.0 * h], self.anchor, self.pane.place())
    }

    /// How much of the glass over its button shows.
    fn over_button(&self, mouth: &Pane) -> f32 {
        mouth.opacity() * if self.lens { 1.0 } else { over_drawn(self.out()) }
    }

    /// Its glass stands in for the live lens of `window` at `lens` (on the desktop),
    /// the button it pours out of, which is not drawn meanwhile.
    pub fn stands_for(&self, window: WindowId, lens: Rect) -> bool {
        let ([x, y], a) = (lens.center(), self.anchor);
        self.window == window
            && self.mouth.as_ref().is_some_and(Pane::shown)
            && x >= a.x
            && x <= a.x + a.w
            && y >= a.y
            && y <= a.y + a.h
    }

    /// What it came out of lies at `home` now.
    fn move_home(&mut self, home: Rect, jelly: f32) {
        self.anchor = home;
        if let Some(mouth) = &mut self.mouth {
            mouth.set(Some(home), anchor_radius(home), jelly);
        }
        if self.gone {
            self.pane.swallow(home, anchor_radius(home));
        }
    }

    /// Its glass. A poured menu is one piece with its button, joined by a
    /// neck as the bar's blobs are with their panels: clear on the button,
    /// frosting into Panel glass as the menu grows, and clear again as the
    /// menu goes back in.
    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Skin,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
    ) -> Option<GlassElement> {
        let Some(mouth) = self.mouth.as_ref() else {
            // It hangs beside its button, or from the pointer: over a button
            // it is gone before it is as small as that.
            let shown = over_drawn(self.out());
            return self.pane.glass_of(shaders, look, rung, corner, scale, shown);
        };
        let menu = Some(&self.pane).filter(|pane| pane.shown());
        let t = self.out();
        // Two shapes in one place swell by a quarter of their fuse: the menu
        // reaches for the button only as far as it has left it, so the
        // button is its own size when the menu starts and when it is back.
        let reach = |shape: GlassShape| GlassShape { fuse: neck(t), ..shape };
        let shapes = Some(mouth).filter(|mouth| mouth.shown()).map(Pane::shape).into_iter();
        let shapes = shapes.chain(menu.map(|pane| reach(pane.shape())));
        let shapes: Vec<_> = shapes.map(|shape| on_output(shape, corner, scale)).collect();
        if shapes.is_empty() {
            return None;
        }
        let opacity = self.over_button(mouth);
        // Just as the button's own lens is drawn (`Painter::lenses`): the
        // first frame and the last are the button at rest.
        let button =
            style(look, Material::Control, scale).over_words([self.anchor.w, self.anchor.h]);
        let style = button.mix(style(look, Material::Panel, scale), t);
        // The shader fades everything by `opacity` but the shadow.
        let style = GlassStyle { opacity, shadow: style.shadow * opacity, ..style };
        Some(glass(shaders, self.id.clone(), shapes, FUSE * scale, style, rung))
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
            // By field: the popovers change below.
            let Some(win) = self.windows.iter().find(|win| win.id == place.window) else {
                continue;
            };
            let at = area(place.rect).loc;
            let app = crate::ipc::names(&win.window).0;
            for (popup, offset) in PopupManager::popups_for_surface(win.surface()) {
                let PopupKind::Xdg(xdg) = &popup else { continue };
                let (asked, source) = poured_from(xdg.wl_surface());
                if !(win.ours || asked.is_some()) || !has_picture(xdg.wl_surface()) {
                    continue;
                }
                let state = xdg.with_committed_state(|state| {
                    state.map(|s| (s.geometry, s.positioner.anchor_rect))
                });
                let Some((geometry, anchor)) = state else { continue };
                // An app may say any size: no more than what it draws.
                let drawn = bbox_from_surface_tree(xdg.wl_surface(), (0, 0));
                let own = popup.geometry().intersection(drawn).unwrap_or_default().size;
                let size = if own.w > 0 && own.h > 0 { own } else { geometry.size };
                let anchor = (anchor.loc, anchor.size);
                let (whole, from) = places(at + offset, size, geometry.loc, anchor);
                let origin = [from.x - anchor.0.x as f32, from.y - anchor.0.y as f32];
                // Said to pour, it comes out of its region wherever it lies.
                let corner = win.window.geometry().loc;
                let region = source.as_ref().and_then(|source| source.place(&win.window));
                let from = region.map_or(from, |region| on_desktop(region, at, corner));
                let menu = poured(from, whole).or(region.map(|_| whole));
                let told = region.map(|_| [from.x - whole.x, from.y - whole.y]);
                let tell = |[x, y]: [f32; 2]| {
                    if let Some(Ok(glass)) = asked.as_ref().map(|glass| glass.upgrade()) {
                        glass.region_at(x.into(), y.into());
                    }
                };
                let to = menu.unwrap_or(whole);
                seen.push(xdg.wl_surface().clone());
                let known = self.popovers.iter_mut().find(|p| p.surface == *xdg.wl_surface());
                if let Some(at) = told
                    && known.as_ref().is_none_or(|known| known.told != told)
                {
                    tell(at);
                }
                match known {
                    // Moved with its parent, or shown again on its way back.
                    Some(known) if known.gone || known.pane.place() != to || known.told != told => {
                        known.told = told;
                        known.gone = false;
                        known.anchor = from;
                        known.origin = origin;
                        known.source = source;
                        known.pane.set(Some(to), POPOVER_RADIUS, jelly);
                        if let Some(mouth) = &mut known.mouth {
                            mouth.set(Some(from), anchor_radius(from), jelly);
                        }
                    }
                    Some(_) => {}
                    None => {
                        let named = self.lenses.get(&app).into_iter().flatten();
                        let laid = crate::regions::lenses(&win.window);
                        let lens = named.chain(&laid).any(|lens| {
                            let [x, y, w, h] = lens.rect;
                            let [x, y] = on_desktop(Rect { x, y, w, h }, at, corner).center();
                            !lens.panel
                                && lens.shown > 0.0
                                && (from.x..=from.x + from.w).contains(&x)
                                && (from.y..=from.y + from.h).contains(&y)
                        });
                        let mut pane = Pane::new();
                        pane.start_from(from, anchor_radius(from), jelly);
                        pane.set(Some(to), POPOVER_RADIUS, jelly);
                        let mut mouth = menu.map(|_| {
                            let mut mouth = Pane::new();
                            mouth.start_from(from, anchor_radius(from), jelly);
                            // What it pours out of stretches after it.
                            mouth.tug([0.0, if to.y < from.y { -1.0 } else { 1.0 }]);
                            mouth
                        });
                        if still {
                            pane.settle();
                            mouth.iter_mut().for_each(Pane::settle);
                        }
                        let surface = xdg.wl_surface().clone();
                        let (output, last, gone) = (place.output, None, false);
                        self.popovers.push(Popover {
                            surface,
                            output,
                            pane,
                            id: Id::new(),
                            mouth,
                            lens,
                            anchor: from,
                            app: app.clone(),
                            origin,
                            source,
                            window: place.window,
                            told,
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
        self.follow_regions();
    }

    /// Glass poured from a region follows it, and goes back into it where it
    /// lies then.
    fn follow_regions(&mut self) {
        let jelly = self.config.wobble();
        let mut popovers = std::mem::take(&mut self.popovers);
        for p in &mut popovers {
            let Some(source) = &p.source else { continue };
            let window = p.window;
            let Some(win) = self.win(window) else { continue };
            let Some(place) = self.placements.iter().find(|p| p.window == window) else {
                continue;
            };
            let (at, corner) = (area(place.rect).loc, win.window.geometry().loc);
            let Some(region) = source.place(&win.window) else { continue };
            let home = on_desktop(region, at, corner);
            if home != p.anchor {
                p.move_home(home, jelly);
            }
        }
        self.popovers = popovers;
    }

    /// The button a popover of `app`'s window came out of lies at `home`
    /// now (from the window's corner): its glass goes back into that, also
    /// when it is already on its way.
    pub fn popover_home(&mut self, app: &str, [x, y, w, h]: [f32; 4]) {
        let jelly = self.config.wobble();
        for p in self.popovers.iter_mut().filter(|p| p.app == app && p.mouth.is_some()) {
            let home =
                Rect { x: p.origin[0] + x, y: p.origin[1] + y, w: w.max(1.0), h: h.max(1.0) };
            p.move_home(home, jelly);
        }
        self.queue_redraw();
    }

    /// Moves the popovers' glass on; the monitors where it moved.
    pub fn step_popovers(&mut self, dt: f32) -> Vec<OutputId> {
        let step = |p: &mut Popover| {
            let mut moving = p.pane.step(dt);
            if let Some(mouth) = &mut p.mouth {
                // The menu is back in its button, which is its own lens again.
                if p.gone && !p.pane.shown() {
                    mouth.vanish();
                }
                moving |= mouth.step(dt);
            }
            moving.then_some(p.output)
        };
        let moved = self.popovers.iter_mut().filter_map(step).collect();
        self.popovers.retain(|p| p.pane.shown() || p.mouth.as_ref().is_some_and(Pane::shown));
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menus_words_wait_for_the_glass_under_them() {
        let menu = Rect { x: 100.0, y: 50.0, w: 200.0, h: 300.0 };
        let glass = |w: f32, h: f32| {
            let mut pane = Pane::new();
            // Held at the top right, as under a button there.
            pane.start_from(Rect { x: 300.0 - w, y: 50.0, w, h }, 18.0, 0.0);
            pane.shape()
        };
        assert_eq!(words(glass(200.0, 300.0), menu), 1.0);
        assert_eq!(words(glass(185.0, 300.0), menu), 0.0, "their left end is off the glass");
        assert_eq!(words(glass(200.0, 280.0), menu), 0.0, "the last line is off it");
        let part = words(glass(192.0, 300.0), menu);
        assert!(part > 0.0 && part < 1.0, "{part}");
    }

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
    fn a_menu_whose_popup_covers_its_button_pours_out_under_it() {
        let button = Rect { x: 560.0, y: 100.0, w: 40.0, h: 40.0 };
        let whole = Rect { x: 380.0, y: 100.0, w: 220.0, h: 346.0 };
        let menu = poured(button, whole).unwrap();
        assert_eq!(menu, Rect { y: 146.0, h: 300.0, ..whole });
        assert!(poured(button, Rect { y: 146.0, ..whole }).is_none(), "hung under it");
        // At the bottom of the screen it pours up: the button at its foot.
        let low = Rect { y: 900.0, ..button };
        let whole = Rect { y: 900.0 + 40.0 - 346.0, ..whole };
        assert_eq!(poured(low, whole), Some(Rect { h: 300.0, ..whole }));
        assert!(poured(Rect { w: 1.0, h: 1.0, ..button }, whole).is_none(), "a right-click");
        assert_eq!(anchor_radius(button), 20.0, "a circle");
        assert_eq!(grown([40.0, 40.0], button, menu), 0.0);
        assert_eq!(grown([220.0, 300.0], button, menu), 1.0);
        assert!(neck(0.0) < 0.1, "in the button it does not swell it");
        assert_eq!(neck(0.5), FUSE);
        assert_eq!((over_drawn(0.0), over_drawn(0.3)), (0.0, 1.0), "gone in a drawn button");
    }
}
