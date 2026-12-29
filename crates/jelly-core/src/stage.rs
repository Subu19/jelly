//! Where every window is drawn at this moment.
//!
//! The [`Desktop`] says where windows belong. The stage follows it on springs
//! and is only for the eye: focus, keys and clicks use the desktop.
//!
//! Every workspace has a *view*, the place on its monitor that shows its whole
//! area: all of the monitor for the active one, beside it for the others, a
//! cell of the grid in the overview.

use std::collections::{HashMap, HashSet};

use crate::{
    blob::{Blob, GlassShape},
    desktop::{Desktop, OutputId, Placement, Role, card_behind},
    dwindle::WindowId,
    geom::{IRect, Rect},
    spring::{Spring, SpringRect, Tuning},
    theme::PANEL_RADIUS,
};

/// Between the cells of the overview, and between workspaces that slide.
const CELL_GAP: f32 = 48.0;
/// Windows open from and close to this part of their size.
const SMALL: f32 = 0.86;
/// Kept free below the overview, for the line of hints.
const HINTS: i32 = 56;

const CENTER: Tuning = Tuning { response: 0.30, damping: 0.92 };
const SIZE: Tuning = Tuning { response: 0.32, damping: 0.90 };
/// Cards in the deck: where they go and their size on the same spring, with
/// no overshoot. Every card then stays on the line from the front of the deck
/// to its back, and two that pass each other are one picture as they swap.
const DECK: Tuning = Tuning { response: 0.34, damping: 1.0 };
/// The deck opens from just under the bar, and closes there.
const DECK_SMALL: f32 = 0.9;
const VIEW: Tuning = Tuning { response: 0.34, damping: 0.97 };
/// A window under the pointer trails it a little.
const HELD: Tuning = Tuning { response: 0.09, damping: 1.0 };
const FADE: Tuning = Tuning { response: 0.20, damping: 1.0 };
/// The springs stop within 0.002 of their target, which is too rough for
/// values between 0 and 1.
const FADE_UNIT: f32 = 0.1;
/// The shell's own windows grow out of the island like its panels, and
/// shrink back into it (`docs/design.md` §2 and §3).
const SPROUT_OPEN: Tuning = Tuning { response: 0.34, damping: 0.78 };
/// Slower than a panel going back (0.22): a window is several times its
/// size, and at a panel's pace it is gone before it is seen to flow in.
const SPROUT_CLOSE: f32 = 0.3;

/// Where a window lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    Workspace(u8),
    /// Over all workspaces.
    Deck,
}

/// A value between 0 and 1 that fades.
#[derive(Clone, Copy, Debug)]
pub struct Fade {
    spring: Spring,
    pub target: f32,
}

impl Fade {
    pub fn new(value: f32, target: f32) -> Fade {
        Fade { spring: Spring::new(value / FADE_UNIT), target }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        self.spring.step(self.target / FADE_UNIT, FADE, dt)
    }

    pub fn snap(&mut self) {
        *self = Fade::new(self.target, self.target);
    }

    /// Sets how fast it changes, per second.
    fn fling(&mut self, rate: f32) {
        self.spring.velocity = rate / FADE_UNIT;
    }

    pub fn get(&self) -> f32 {
        (self.spring.value * FADE_UNIT).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
struct Actor {
    window: WindowId,
    output: OutputId,
    home: Home,
    role: Role,
    rect: SpringRect,
    target: Rect,
    radius: Spring,
    alpha: Fade,
    /// 1: its content, 0: its title strip. Cards in the deck are always
    /// whole.
    content: Fade,
    /// 1 while it has the keys.
    focus: Fade,
    /// Its window is gone and it only fades out.
    closing: bool,
    /// Taken out of the deck: it lies over the cards until it is in place.
    lifted: bool,
    /// The island it grows out of or goes back into, and its corners:
    /// only the shell's own windows, and only while on the way.
    sprout: Option<(Rect, f32)>,
    /// Its size when it began to close.
    was: Rect,
    /// Its glass on the way back into the island: the same jelly as a
    /// panel's, so both go in alike. `rect` follows it.
    glass: Option<Blob>,
}

/// What a window is to the deck, in [`Stage::picture`].
#[derive(Clone, Copy, PartialEq)]
enum Deck {
    Card,
    Lifted,
    Over,
}

#[derive(Clone, Debug)]
struct View {
    rect: SpringRect,
    target: Rect,
    /// Not on screen when at rest.
    beside: bool,
}

/// One window in the picture. Rectangles are in layout pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub window: WindowId,
    pub home: Home,
    pub role: Role,
    pub rect: Rect,
    /// How much smaller its workspace is drawn.
    pub zoom: f32,
    pub radius: f32,
    /// How large it is in the layout, before any zoom or motion.
    pub size: (f32, f32),
    pub alpha: f32,
    pub content: f32,
    /// A card behind the one in front is drawn only above this line, where
    /// it shows.
    pub above: Option<f32>,
    pub focus: f32,
    /// Neither the window nor what it stands on moves.
    pub at_rest: bool,
    /// Growing out of the island or going back: how much of its content
    /// shows, which comes once the glass is mostly there. `None` for the
    /// rest, which show all of it.
    pub sprout: Option<f32>,
}

#[derive(Debug)]
pub struct Stage {
    /// Bottom to top.
    actors: Vec<Actor>,
    views: HashMap<(OutputId, u8), View>,
    overview: bool,
    /// Fingers on the touchpad: how far the workspaces are pushed aside, in
    /// screens, or how far the overview is open.
    swipe: Option<Swipe>,
    /// How fast the fingers went when they let go, per second. The next
    /// [`Stage::sync`] gives it to the springs.
    fling: Option<Swipe>,
    /// The window the pointer drags, and where on screen.
    held: Option<(WindowId, Rect)>,
    /// How far the overview has come.
    over: Fade,
    /// How far the deck is open, and on which monitor it is or was last.
    deck: Fade,
    deck_on: Option<OutputId>,
    style: Style,
    moving: bool,
    /// The monitors something moves on, as of the last step.
    moving_on: HashSet<OutputId>,
    /// Those where more changes than the shade of focus.
    shifting_on: HashSet<OutputId>,
    /// Something moves on all of them, like the overview opening.
    moving_everywhere: bool,
    /// The shell's windows about to open, and the island each grows from.
    sprouts: HashMap<WindowId, (Rect, f32)>,
    /// The monitors whose island a window went back into since asked.
    landed: Vec<OutputId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// 0 is calm, 1 is full jelly.
    pub jelly: f32,
    /// No animation at all.
    pub still: bool,
    /// Corners of windows, in layout pixels.
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swipe {
    /// Positive goes to the next workspace.
    Sideways(OutputId, f32),
    /// 0 is the normal picture, 1 the overview.
    Zoom(f32),
}

fn real(r: IRect) -> Rect {
    Rect { x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32 }
}

/// `rect` with another size around the same center.
fn scaled(rect: Rect, by: f32) -> Rect {
    let ([x, y], w, h) = (rect.center(), rect.w * by, rect.h * by);
    Rect { x: x - w / 2.0, y: y - h / 2.0, w, h }
}

/// `rect`, smaller by `by`, its top just under the bar.
fn under_bar(desktop: &Desktop, output: OutputId, rect: Rect, by: f32) -> Rect {
    let top = desktop.areas(output).map_or(rect.y, |(_, usable)| usable.y as f32);
    Rect { y: top, ..scaled(rect, by) }
}

/// How much of a window going back into the island still shows: gone early,
/// as a panel's words, so only its glass is seen to flow in.
fn leaving(now: Rect, was: Rect) -> f32 {
    let left = (now.w / was.w.max(1.0)).min(now.h / was.h.max(1.0));
    let t = ((left - 0.8) / 0.18).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of a window growing out of the island shows, by how far its
/// glass has come: nothing until the shape is mostly there, all of it near
/// the end, as a panel's words come.
fn sprouted(now: Rect, target: Rect) -> f32 {
    let far = (now.w / target.w.max(1.0)).min(now.h / target.h.max(1.0));
    ((far - 0.7) / 0.28).clamp(0.0, 1.0)
}

/// Every side of `a` within `by` of `b`'s.
fn near(a: Rect, b: Rect, by: f32) -> bool {
    let sides = |r: Rect| [r.x, r.y, r.x + r.w, r.y + r.h];
    sides(a).into_iter().zip(sides(b)).all(|(a, b)| (a - b).abs() <= by)
}

fn between(a: Rect, b: Rect, t: f32) -> Rect {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Rect { x: mix(a.x, b.x), y: mix(a.y, b.y), w: mix(a.w, b.w), h: mix(a.h, b.h) }
}

/// How hard a rubber band pulls back: 0.55 is what feels like a touchscreen.
const STIFF: f32 = 0.55;

/// Where a swipe at `x` shows when it may only go from `lo` to `hi`: past
/// them it gives less and less the further it goes, never more than `d`.
pub fn rubber(x: f32, lo: f32, hi: f32, d: f32) -> f32 {
    let r = |over: f32| (1.0 - 1.0 / (over * STIFF / d + 1.0)) * d;
    if x > hi {
        hi + r(x - hi)
    } else if x < lo {
        lo - r(lo - x)
    } else {
        x
    }
}

/// The swipe that [`rubber`] shows at `y`.
pub fn unrubber(y: f32, lo: f32, hi: f32, d: f32) -> f32 {
    let r = |over: f32| d / STIFF * (1.0 / (1.0 - (over / d).min(0.99)) - 1.0);
    if y > hi {
        hi + r(y - hi)
    } else if y < lo {
        lo - r(lo - y)
    } else {
        y
    }
}

/// From the area of a monitor to where a view shows it.
fn through(view: Rect, area: Rect, rect: Rect) -> Rect {
    let zoom = view.w / area.w;
    Rect {
        x: view.x + (rect.x - area.x) * zoom,
        y: view.y + (rect.y - area.y) * zoom,
        w: rect.w * zoom,
        h: rect.h * zoom,
    }
}

fn back_through(view: Rect, area: Rect, rect: Rect) -> Rect {
    let zoom = view.w / area.w;
    Rect {
        x: area.x + (rect.x - view.x) / zoom,
        y: area.y + (rect.y - view.y) / zoom,
        w: rect.w / zoom,
        h: rect.h / zoom,
    }
}

/// Cells for `count` workspaces, as large as possible, in rows.
/// Each has the shape of `screen`.
pub fn grid(area: IRect, screen: IRect, count: usize) -> Vec<IRect> {
    let (area, shape) = (real(area), screen.h as f32 / screen.w.max(1) as f32);
    let count = count.max(1);
    let best = (1..=count).map(|columns| {
        let rows = count.div_ceil(columns);
        let across = (area.w - CELL_GAP * (columns as f32 + 1.0)) / columns as f32;
        let down = (area.h - CELL_GAP * (rows as f32 + 1.0)) / rows as f32;
        (across.min(down / shape.max(0.01)).max(8.0), columns, rows)
    });
    let (w, columns, rows) = best.max_by(|a, b| a.0.total_cmp(&b.0)).expect("at least one");
    let h = w * shape;
    let top = area.y + (area.h - rows as f32 * h - (rows as f32 - 1.0) * CELL_GAP) / 2.0;
    let cell = |at: usize| {
        let (column, row) = (at % columns, at / columns);
        let in_row = if row + 1 == rows { count - row * columns } else { columns } as f32;
        let left = area.x + (area.w - in_row * w - (in_row - 1.0) * CELL_GAP) / 2.0;
        IRect {
            x: (left + column as f32 * (w + CELL_GAP)) as i32,
            y: (top + row as f32 * (h + CELL_GAP)) as i32,
            w: w as i32,
            h: h as i32,
        }
    };
    (0..count).map(cell).collect()
}

impl Stage {
    pub fn new(style: Style) -> Stage {
        Stage {
            actors: Vec::new(),
            views: HashMap::new(),
            overview: false,
            swipe: None,
            fling: None,
            held: None,
            over: Fade::new(0.0, 0.0),
            deck: Fade::new(0.0, 0.0),
            deck_on: None,
            style,
            moving: false,
            moving_on: HashSet::new(),
            landed: Vec::new(),
            shifting_on: HashSet::new(),
            moving_everywhere: false,
            sprouts: HashMap::new(),
        }
    }

    /// The window about to open is the shell's own: it grows out of the
    /// island at `from`, whose corners are `radius`. Call before the
    /// [`Stage::sync`] that brings it.
    pub fn grow_from(&mut self, window: WindowId, from: Rect, radius: f32) {
        self.sprouts.insert(window, (from, radius));
    }

    pub fn set_style(&mut self, style: Style) {
        self.style = style;
        self.moving = true;
        self.moving_everywhere = true;
        if style.still {
            self.settle();
        }
    }

    pub fn set_overview(&mut self, on: bool) {
        self.overview = on;
    }

    pub fn overview(&self) -> bool {
        self.overview
    }

    /// Follows fingers, or (`None`) lets go. Call [`Stage::sync`] after it.
    pub fn set_swipe(&mut self, swipe: Option<Swipe>) {
        self.swipe = swipe;
    }

    /// The fingers let go at this speed, in the units of [`Swipe`] per
    /// second: what they moved goes on from there. Call [`Stage::sync`]
    /// after it.
    pub fn fling(&mut self, rate: Swipe) {
        self.fling = Some(rate);
    }

    /// Where fingers would have to be for the picture as it is now, though
    /// it may still be on its way: how far the active workspace of `output`
    /// is pushed aside, or (not `sideways`) how far the overview is open.
    pub fn swipe_now(&self, desktop: &Desktop, output: OutputId, sideways: bool) -> f32 {
        let (Some((area, _)), Some(active)) =
            (desktop.areas(output), desktop.active_workspace(output))
        else {
            return 0.0;
        };
        let (area, over) = (real(area), self.over.get());
        let Some(view) = self.view_of(output, active) else {
            return if sideways { 0.0 } else { over };
        };
        if sideways {
            // Pushed aside only while at full size.
            return if (view.w - area.w).abs() < 1.0 {
                (area.x - view.x) / (area.w + CELL_GAP)
            } else {
                0.0
            };
        }
        let cells = self.cells(desktop, output);
        let cell = cells.iter().find(|(n, _)| *n == active).map(|(_, cell)| cell.w as f32);
        // The size of the view, as `over` runs on another spring.
        cell.map_or(over, |w| (area.w - view.w) / (area.w - w).max(1.0))
    }

    /// The workspaces in the overview of a monitor: those with windows, and
    /// an empty one to start fresh.
    pub fn cells(&self, desktop: &Desktop, output: OutputId) -> Vec<(u8, IRect)> {
        let Some((screen, usable)) = desktop.areas(output) else { return Vec::new() };
        let mut numbers = desktop.numbers(output);
        let empty = |n: &u8| desktop.placements_on(output, *n).is_empty();
        if !numbers.iter().any(empty)
            && let Some(free) = (1..=99).find(|n| !numbers.contains(n))
        {
            numbers.push(free);
            numbers.sort_unstable();
        }
        let free = IRect { h: (usable.h - HINTS).max(1), ..usable };
        let cells = grid(free, screen, numbers.len());
        numbers.into_iter().zip(cells).collect()
    }

    /// Takes over where everything belongs now.
    pub fn sync(&mut self, desktop: &Desktop, outputs: &[OutputId]) {
        self.sync_views(desktop, outputs);
        let mut wanted: Vec<(Placement, Home)> = Vec::new();
        for output in outputs {
            for number in desktop.numbers(*output) {
                let places = desktop.placements_on(*output, number);
                wanted.extend(places.into_iter().map(|p| (p, Home::Workspace(number))));
            }
        }
        let known: HashSet<WindowId> = wanted.iter().map(|(p, _)| p.window).collect();
        let deck = desktop.placements().into_iter().filter(|p| !known.contains(&p.window));
        wanted.extend(deck.map(|p| (p, Home::Deck)));
        if let Some((place, _)) = wanted.iter().find(|(_, home)| *home == Home::Deck) {
            self.deck_on = Some(place.output);
        }

        let focused = desktop.focused();
        let mut old = std::mem::take(&mut self.actors);
        let order: Vec<WindowId> = old.iter().map(|actor| actor.window).collect();
        // While the deck stays open, cards come and go one place further
        // down than shows.
        let open = old.iter().any(|a| a.home == Home::Deck && a.alpha.target > 0.0);
        let front = wanted.iter().find(|(p, _)| p.role == Role::DeckCard);
        let back = front.filter(|_| open).map(|(p, _)| card_behind(real(p.rect), 3.0));
        for (place, home) in wanted {
            let found = old.iter().position(|a| a.window == place.window && !a.closing);
            let mut actor = match found {
                Some(at) => old.remove(at),
                None => {
                    let behind = matches!(place.role, Role::DeckEdge { .. });
                    let sprout = self.sprouts.remove(&place.window);
                    self.enter(desktop, &place, home, back.filter(|_| behind), sprout)
                }
            };
            if (actor.output, actor.home) != (place.output, home) {
                actor.lifted = actor.home == Home::Deck && home != Home::Deck;
                self.rehome(desktop, &mut actor, place.output, home);
            }
            actor.role = place.role;
            actor.target = real(place.rect);
            actor.alpha.target = 1.0;
            let whole = place.drawn_in_full() || home == Home::Deck;
            actor.content.target = f32::from(u8::from(whole));
            actor.focus.target = f32::from(u8::from(focused == Some(place.window)));
            self.actors.push(actor);
        }
        // The rest is hidden or gone. It stays in front of what it was in
        // front of until it has faded.
        for mut actor in old {
            if !outputs.contains(&actor.output) {
                continue;
            }
            let leaves = actor.alpha.target > 0.0;
            actor.alpha.target = 0.0;
            actor.focus.target = 0.0;
            let deeper = back.filter(|_| desktop.deck().contains(actor.window));
            // One fading out to the back of a deck that now closes goes up
            // with the others, or they would pass it apart.
            let under =
                desktop.areas(actor.output).is_none_or(|(_, u)| actor.target.y == u.y as f32);
            let behind = !leaves && deeper.is_none() && !under;
            if !(leaves || behind) || actor.home != Home::Deck || actor.closing {
                // Fades where it is.
            } else if let Some(back) = deeper {
                // Further down than shows: it fades out on its way to where
                // the next card would be.
                actor.target = back;
            } else {
                // Back up under the bar, where the deck lives.
                actor.target = under_bar(desktop, actor.output, actor.target, DECK_SMALL);
            }
            if leaves && actor.home != Home::Deck && desktop.deck().contains(actor.window) {
                // Put into the deck: it goes the way the deck does.
                actor.target = under_bar(desktop, actor.output, actor.target, 0.6);
            }
            let was = order.iter().position(|w| *w == actor.window).unwrap_or(0);
            let below = order[..was]
                .iter()
                .rev()
                .find_map(|w| self.actors.iter().position(|a| a.window == *w && !a.closing));
            let at = below.map_or(0, |at| at + 1);
            self.actors.insert(at, actor);
        }
        if let Some((window, rect)) = self.held
            && let Some(at) = self.actors.iter().position(|a| a.window == window && !a.closing)
        {
            let (output, home) = (self.actors[at].output, self.actors[at].home);
            if let Some((area, _)) = desktop.areas(output) {
                let area = real(area);
                self.actors[at].target = back_through(self.view(output, home, area), area, rect);
            }
            let actor = self.actors.remove(at);
            self.actors.push(actor);
        }
        self.over.target = match self.swipe {
            Some(Swipe::Zoom(zoom)) => zoom.clamp(0.0, 1.0),
            _ => f32::from(u8::from(self.overview)),
        };
        if matches!(self.swipe, Some(Swipe::Zoom(_))) {
            // The dimming goes with the fingers, like the windows.
            self.over.snap();
        }
        self.deck.target = f32::from(u8::from(desktop.deck_open()));
        if let Some(Swipe::Zoom(rate)) = self.fling.take() {
            self.over.fling(rate);
        }
        // One that never came is no reason for a later one to grow.
        self.sprouts.clear();
        // Anything may move until the next step says where.
        self.moving = true;
        self.moving_everywhere = true;
        if self.style.still {
            self.settle();
        }
    }

    /// From 0, nothing, to 1, the deck open on this monitor.
    pub fn deck_shown(&self, output: OutputId) -> f32 {
        if self.deck_on == Some(output) { self.deck.get() } else { 0.0 }
    }

    /// From 0, the normal picture, to 1, the overview.
    pub fn overview_shown(&self) -> f32 {
        self.over.get()
    }

    pub fn moving(&self) -> bool {
        self.moving
    }

    /// Something on this monitor moves, so it has to be drawn again.
    pub fn moving_on(&self, output: OutputId) -> bool {
        self.moving && (self.moving_everywhere || self.moving_on.contains(&output))
    }

    /// Like [`Stage::moving_on`], but focus going from one window to another
    /// does not count: it only fades their shade, and glass must not lose
    /// quality for that.
    pub fn shifting_on(&self, output: OutputId) -> bool {
        self.moving && (self.moving_everywhere || self.shifting_on.contains(&output))
    }

    fn sync_views(&mut self, desktop: &Desktop, outputs: &[OutputId]) {
        let mut seen = HashSet::new();
        for output in outputs {
            let Some((area, _)) = desktop.areas(*output).map(|(a, u)| (real(a), u)) else {
                continue;
            };
            let active = desktop.active_workspace(*output).unwrap_or(1);
            let beside = |by: f32| Rect { x: area.x + by * (area.w + CELL_GAP), ..area };
            let cells = self.cells(desktop, *output);
            let mut numbers = desktop.numbers(*output);
            let zoom = match self.swipe {
                Some(Swipe::Zoom(zoom)) => zoom,
                _ => f32::from(u8::from(self.overview)),
            };
            // Below 0 the fingers pull a little past the normal picture.
            if zoom != 0.0 {
                numbers = cells.iter().map(|(n, _)| *n).collect();
            }
            let rank = |number| numbers.iter().position(|n| *n == number);
            for number in &numbers {
                let mut side = (*number as i32 - active as i32).signum() as f32;
                if let Some(Swipe::Sideways(on, _)) = self.swipe
                    && on == *output
                    && let (Some(a), Some(b)) = (rank(*number), rank(active))
                {
                    side = a as f32 - b as f32;
                }
                let cell = cells.iter().find(|(n, _)| n == number).map(|(_, cell)| real(*cell));
                let place = |by: f32, zoom: f32| {
                    let target = Rect { x: beside(side).x - by * (area.w + CELL_GAP), ..area };
                    match cell {
                        Some(cell) if zoom != 0.0 => between(target, cell, zoom),
                        _ => target,
                    }
                };
                let by = match self.swipe {
                    Some(Swipe::Sideways(on, by)) if on == *output => by,
                    _ => 0.0,
                };
                let target = place(by, zoom);
                let hidden = side != 0.0 && zoom == 0.0 && self.swipe.is_none();
                let key = (*output, *number);
                seen.insert(key);
                // One that only the overview has comes in from the side.
                let from = if self.over.get() < 1.0 { beside(side) } else { target };
                let new = || View { rect: SpringRect::new(from), target, beside: hidden };
                let view = self.views.entry(key).or_insert_with(new);
                // Under the fingers it follows at once, with no speed of its
                // own. From one side to the other it would cross the screen
                // for nothing.
                if self.swipe.is_some() || hidden && view.beside && view.target != target {
                    view.rect = SpringRect::new(target);
                }
                // Let go, it moves on as fast as the fingers did: by how much
                // one more unit of the swipe would move it.
                let rate = match self.fling {
                    Some(Swipe::Sideways(on, rate)) if on == *output => {
                        Some((place(by + 1.0, zoom), rate))
                    }
                    Some(Swipe::Zoom(rate)) => Some((place(by, zoom + 1.0), rate)),
                    _ => None,
                };
                if let Some((further, rate)) = rate {
                    let ([x, y], [fx, fy]) = (target.center(), further.center());
                    let size = [(further.w - target.w) * rate, (further.h - target.h) * rate];
                    view.rect.set_velocity([(fx - x) * rate, (fy - y) * rate], size);
                }
                view.target = target;
                view.beside = hidden;
            }
        }
        // Emptied workspaces slide away as well.
        self.views.retain(|key, view| {
            seen.contains(key) || {
                let gone = !outputs.contains(&key.0) || view.beside;
                if !gone
                    && !view.target_is_aside(desktop, key.0)
                    && let Some((area, _)) = desktop.areas(key.0)
                {
                    let active = desktop.active_workspace(key.0).unwrap_or(1);
                    let side = if key.1 < active { -1.0 } else { 1.0 };
                    let area = real(area);
                    view.target = Rect { x: area.x + side * (area.w + CELL_GAP), ..area };
                }
                !gone
            }
        });
    }

    /// `behind`: where a card that was further down comes from.
    fn enter(
        &self,
        desktop: &Desktop,
        place: &Placement,
        home: Home,
        behind: Option<Rect>,
        sprout: Option<(Rect, f32)>,
    ) -> Actor {
        let target = real(place.rect);
        // Fullscreen from the start, like a screenshot tool's frozen screen:
        // it is there at once, or the whole screen seems to come in again.
        let at_once = place.role == Role::Fullscreen;
        let sprout = sprout.filter(|_| !at_once && home != Home::Deck);
        let from = match (home, behind) {
            _ if at_once => target,
            _ if sprout.is_some() => sprout.map_or(target, |(from, _)| from),
            (_, Some(behind)) => behind,
            (Home::Workspace(_), _) => scaled(target, SMALL),
            (Home::Deck, None) => under_bar(desktop, place.output, target, DECK_SMALL),
        };
        Actor {
            window: place.window,
            output: place.output,
            home,
            role: place.role,
            rect: SpringRect::new(from),
            target,
            radius: Spring::new(match sprout {
                _ if at_once => 0.0,
                Some((_, radius)) => radius,
                None => self.style.radius,
            }),
            // Out of the island it is glass at once; its content comes later.
            alpha: if at_once || sprout.is_some() {
                Fade::new(1.0, 1.0)
            } else {
                Fade::new(0.0, 1.0)
            },
            content: Fade::new(1.0, 1.0),
            focus: Fade::new(0.0, 0.0),
            closing: false,
            lifted: false,
            sprout,
            was: target,
            glass: None,
        }
    }

    /// Moves a window to another workspace without moving it on screen.
    fn rehome(&self, desktop: &Desktop, actor: &mut Actor, output: OutputId, home: Home) {
        let area = |id| desktop.areas(id).map(|(area, _)| real(area));
        let (from, to) = (area(actor.output), area(output));
        if let (Some(from), Some(to)) = (from, to)
            && actor.output == output
        {
            let on_screen =
                through(self.view(actor.output, actor.home, from), from, actor.rect.rect());
            let rect = back_through(self.view(output, home, to), to, on_screen);
            actor.rect = SpringRect::new(rect);
        } else {
            // ponytail: no flight between monitors, it appears on the other.
            actor.rect = SpringRect::new(scaled(actor.target, SMALL));
            actor.alpha = Fade::new(0.0, 1.0);
        }
        (actor.output, actor.home) = (output, home);
    }

    fn view(&self, output: OutputId, home: Home, area: Rect) -> Rect {
        let Home::Workspace(number) = home else { return area };
        self.views.get(&(output, number)).map_or(area, |view| view.rect.rect())
    }

    /// Where a workspace is drawn now, for what is drawn around it.
    pub fn view_of(&self, output: OutputId, number: u8) -> Option<Rect> {
        self.views.get(&(output, number)).map(|view| view.rect.rect())
    }

    /// The glass of the windows on `output` growing out of the island or
    /// going back into it, as drawn now, on the screen. One going back
    /// goes on to where the island is now, `body`, even as that moves.
    /// `area` is the output's: a workspace sliding or zoomed out carries
    /// its windows' glass with it, as it carries their pictures.
    pub fn sprouting(
        &mut self,
        output: OutputId,
        area: Rect,
        body: Option<(Rect, f32)>,
    ) -> Vec<GlassShape> {
        let views: Vec<_> = self.actors.iter().map(|a| self.view(output, a.home, area)).collect();
        let mut shapes = Vec::new();
        let jelly = self.style.jelly;
        for (actor, view) in self.actors.iter_mut().zip(views) {
            let Some(into) = actor.sprout.filter(|_| actor.output == output) else { continue };
            if actor.closing {
                // The island is on the screen; the window on its workspace.
                let into = body.map_or(into, |(rect, radius)| {
                    let zoom = view.w / area.w;
                    (back_through(view, area, rect), radius / zoom)
                });
                (actor.sprout, actor.target) = (Some(into), into.0);
            }
            if actor.alpha.get() <= 0.004 {
                continue;
            }
            let zoom = view.w / area.w;
            let Rect { x, y, w, h } = through(view, area, actor.rect.rect());
            if let Some(glass) = &actor.glass {
                let shape = glass.shape();
                shapes.push(GlassShape {
                    center: [x + w / 2.0, y + h / 2.0],
                    half: shape.half.map(|half| half * zoom),
                    radius: shape.radius * zoom,
                    wobble: shape.wobble * zoom,
                    ..shape
                });
                continue;
            }
            let radius = (actor.radius.value * zoom).min(w / 2.0).min(h / 2.0).max(0.0);
            let shape = GlassShape {
                center: [x + w / 2.0, y + h / 2.0],
                half: [w / 2.0, h / 2.0],
                radius,
                // It leans into its motion, as a panel's blob does.
                stretch: crate::blob::lean(actor.rect.velocity(), jelly),
                ..GlassShape::default()
            };
            shapes.push(shape);
        }
        shapes
    }

    /// The window is gone; what was drawn last fades out, or, with `into`,
    /// shrinks back into the island there. Returns `false` if there is
    /// nothing to draw.
    pub fn close(&mut self, window: WindowId, into: Option<(Rect, f32)>) -> bool {
        let Some(at) = self.actors.iter().position(|a| a.window == window) else { return false };
        if self.style.still || self.actors[at].alpha.get() == 0.0 {
            self.actors.remove(at);
            return false;
        }
        let actor = &mut self.actors[at];
        actor.closing = true;
        actor.was = actor.rect.rect();
        actor.sprout = into.filter(|_| actor.home != Home::Deck && actor.role != Role::Fullscreen);
        actor.target = match actor.sprout {
            Some((into, _)) => into,
            // With reduced motion it fades where it is.
            None if crate::spring::reduced() => actor.rect.rect(),
            None => scaled(actor.rect.rect(), SMALL),
        };
        let (rect, radius, jelly) = (actor.rect, actor.radius.value, self.style.jelly);
        actor.glass = actor.sprout.map(|_| Blob::going_on(rect, radius, jelly, SPROUT_CLOSE));
        true
    }

    /// Keeps a window where the pointer holds it, on top of everything, or
    /// (`None`) lets it go. Call [`Stage::sync`] after it.
    pub fn hold(&mut self, held: Option<(WindowId, Rect)>) {
        self.held = held;
    }

    /// The monitors whose island a window went back into since last asked:
    /// it takes the drop in as it takes a panel, with a wobble.
    pub fn landed(&mut self) -> Vec<OutputId> {
        std::mem::take(&mut self.landed)
    }

    pub fn held(&self) -> Option<WindowId> {
        self.held.map(|(window, _)| window)
    }

    /// Moves everything by `dt` seconds. Returns `true` while anything moves.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving {
            return false;
        }
        self.moving_on.clear();
        self.shifting_on.clear();
        self.moving_everywhere = self.over.step(dt);
        let mut moving = self.moving_everywhere;
        let rest = self.style.radius;
        let (center, size) =
            (CENTER.with_jelly(self.style.jelly), SIZE.with_jelly(self.style.jelly));
        for ((output, _), view) in &mut self.views {
            let tuning = VIEW.with_jelly(self.style.jelly);
            if view.rect.step(view.target, tuning, tuning, dt) {
                self.moving_on.insert(*output);
                self.shifting_on.insert(*output);
            }
        }
        for actor in &mut self.actors {
            let radius = match actor.sprout {
                _ if actor.role == Role::Fullscreen => 0.0,
                Some((_, radius)) if actor.closing => radius,
                _ => rest,
            };
            let held = self.held.is_some_and(|(window, _)| window == actor.window);
            let (center, size) = match actor.home {
                _ if held => (HELD, size),
                _ if actor.sprout.is_some() => {
                    let open = SPROUT_OPEN.with_jelly(self.style.jelly);
                    (open, open)
                }
                Home::Deck => (DECK, DECK),
                Home::Workspace(_) => (center, size),
            };
            // Going back into the island it stays glass until it is there.
            if actor.closing && actor.sprout.is_some() {
                let there = leaving(actor.rect.rect(), actor.was) == 0.0
                    && near(actor.rect.rect(), actor.target, 4.0);
                // Once there it is gone, even if the island moves on and
                // it falls behind again.
                let gone = actor.alpha.target == 0.0 && actor.alpha.get() < 1.0;
                if there && actor.alpha.target == 1.0 {
                    self.landed.push(actor.output);
                }
                actor.alpha.target = f32::from(u8::from(!(there || gone)));
            }
            let fades = actor.alpha.step(dt);
            let moves = match &mut actor.glass {
                Some(glass) => {
                    // Round as a panel all the way: its corners end as the
                    // island's, being no more than half its height.
                    glass.retarget(actor.target, radius.max(PANEL_RADIUS));
                    let moves = glass.step(dt);
                    actor.rect = glass.body();
                    moves
                }
                None => actor.rect.step(actor.target, center, size, dt),
            };
            actor.lifted &= moves;
            let shifts =
                moves | actor.radius.step(radius, FADE, dt) | fades | actor.content.step(dt);
            let shades = actor.focus.step(dt);
            // Grown: from now on it moves like any window.
            if !actor.closing && actor.rect.is_at(actor.target) {
                actor.sprout = None;
            }
            if shifts {
                self.shifting_on.insert(actor.output);
            }
            if shifts || shades {
                self.moving_on.insert(actor.output);
            }
        }
        if self.deck.step(dt)
            && let Some(output) = self.deck_on
        {
            self.moving_on.insert(output);
        }
        moving |= !self.moving_on.is_empty();
        self.drop_faded();
        self.moving = moving;
        moving
    }

    fn drop_faded(&mut self) {
        let views = &mut self.views;
        self.actors.retain(|a| a.alpha.get() > 0.004 || a.alpha.target > 0.0);
        let used = |key: &(OutputId, u8)| {
            self.actors.iter().any(|a| (a.output, a.home) == (key.0, Home::Workspace(key.1)))
        };
        views.retain(|key, view| used(key) || !view.beside);
    }

    fn settle(&mut self) {
        self.over.snap();
        self.deck.snap();
        for view in self.views.values_mut() {
            view.rect = SpringRect::new(view.target);
        }
        for actor in &mut self.actors {
            let radius = if actor.role == Role::Fullscreen { 0.0 } else { self.style.radius };
            actor.rect = SpringRect::new(actor.target);
            actor.radius = Spring::new(radius);
            actor.alpha.snap();
            actor.content.snap();
            actor.lifted = false;
            actor.sprout = None;
            actor.focus.snap();
        }
        self.drop_faded();
        self.moving = false;
    }

    /// Windows that still have to be drawn though they are closed.
    pub fn closing(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.actors.iter().filter(|a| a.closing).map(|a| a.window)
    }

    /// What to draw on a monitor, bottom to top.
    pub fn picture(&self, desktop: &Desktop, output: OutputId) -> Vec<Shown> {
        let Some((area, _)) = desktop.areas(output) else { return Vec::new() };
        let area = real(area);
        let here = self.actors.iter().filter(|actor| actor.output == output);
        // How far up it lies in the deck, and how. Cards lie one behind the
        // other, the larger the further in front, so two swap as they pass,
        // where they are one picture. Over them lies a window taken out, and
        // over all what is closing and the dialogs of the card in front.
        // `None`: not in the deck.
        let depth = |a: &Actor| {
            let card = matches!(a.role, Role::DeckCard | Role::DeckEdge { .. });
            match a.home {
                _ if a.lifted => Some((f32::INFINITY, Deck::Lifted)),
                Home::Deck if card && !a.closing => Some((a.rect.rect().w, Deck::Card)),
                Home::Deck => Some((f32::INFINITY, Deck::Over)),
                Home::Workspace(_) => None,
            }
        };
        let mut shown: Vec<(Shown, Option<(f32, Deck)>)> = here
            .filter_map(|actor| {
                let view = self.view(output, actor.home, area);
                let zoom = view.w / area.w;
                let rect = through(view, area, actor.rect.rect());
                let visible = rect.x < area.x + area.w
                    && rect.x + rect.w > area.x
                    && rect.y < area.y + area.h
                    && rect.y + rect.h > area.y;
                let alpha = actor.alpha.get();
                let view_rests = match actor.home {
                    Home::Workspace(n) => {
                        self.views.get(&(output, n)).is_none_or(|v| v.rect.is_at(v.target))
                    }
                    Home::Deck => true,
                };
                let shown = Shown {
                    window: actor.window,
                    home: actor.home,
                    role: actor.role,
                    rect,
                    zoom,
                    radius: actor.radius.value.max(0.0) * zoom,
                    size: (actor.target.w, actor.target.h),
                    alpha,
                    content: actor.content.get(),
                    above: None,
                    focus: actor.focus.get(),
                    // Its own place only: a fade elsewhere, or of its shade,
                    // must not change how it is drawn.
                    at_rest: actor.rect.is_at(actor.target) && view_rests,
                    sprout: actor.sprout.map(|_| match actor.closing {
                        true => leaving(actor.rect.rect(), actor.was),
                        false => sprouted(actor.rect.rect(), actor.target),
                    }),
                };
                (visible && alpha > 0.004).then_some((shown, depth(actor)))
            })
            .collect();
        // The deck lies over everything, also cards that are leaving.
        let held = self.held();
        shown.sort_by(|(a, x), (b, y)| {
            let key = |s: &Shown, d: &Option<(f32, Deck)>| {
                (d.is_some(), d.map_or(0.0, |d| d.0), held == Some(s.window))
            };
            let ((a0, a1, a2), (b0, b1, b2)) = (key(a, x), key(b, y));
            a0.cmp(&b0).then(a1.total_cmp(&b1)).then(a2.cmp(&b2))
        });
        // Cards behind the one in front show only above it.
        let front = shown.iter().rposition(|(_, d)| d.is_some_and(|d| d.1 != Deck::Over));
        let line = front.map(|at| (at, shown[at].0.rect.y));
        shown
            .into_iter()
            .enumerate()
            .map(|(at, (mut s, d))| {
                if let Some((front, line)) = line
                    && d.is_some_and(|d| d.1 == Deck::Card)
                    && at != front
                {
                    s.above = Some(line);
                }
                s
            })
            .collect()
    }
}

impl View {
    fn target_is_aside(&self, desktop: &Desktop, output: OutputId) -> bool {
        desktop.areas(output).is_none_or(|(area, _)| {
            let area = real(area);
            self.target.x >= area.x + area.w || self.target.x + self.target.w <= area.x
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::{Action, NewWindow},
        dwindle::Direction,
    };

    const A: OutputId = OutputId(1);
    const B: OutputId = OutputId(2);
    const DT: f32 = 1.0 / 165.0;
    const STYLE: Style = Style { jelly: 1.0, still: false, radius: 14.0 };
    const SCREEN: IRect = IRect { x: 0, y: 0, w: 2560, h: 1440 };

    struct Play {
        desktop: Desktop,
        stage: Stage,
        outputs: Vec<OutputId>,
    }

    impl Play {
        fn new(windows: u64) -> Play {
            let mut desktop = Desktop::new(8);
            desktop.output_added(A, "one", SCREEN);
            let mut play = Play { desktop, stage: Stage::new(STYLE), outputs: vec![A] };
            (1..=windows).for_each(|id| play.open(id));
            play.rest();
            play
        }

        fn open(&mut self, id: u64) {
            let id = WindowId(id);
            self.desktop.open(NewWindow {
                id,
                parent: None,
                size_hint: None,
                max_size: (0, 0),
                dialog: false,
                float: false,
            });
            self.sync();
        }

        fn sync(&mut self) {
            self.stage.sync(&self.desktop, &self.outputs);
        }

        fn act(&mut self, action: Action) {
            self.desktop.apply(&action);
            self.sync();
        }

        fn close(&mut self, id: u64) {
            self.desktop.close(WindowId(id));
            self.stage.close(WindowId(id), None);
            self.sync();
        }

        fn rest(&mut self) {
            let mut steps = 0;
            while self.stage.step(DT) {
                steps += 1;
                assert!(steps < 400, "never comes to rest");
            }
        }

        fn shown(&self) -> Vec<Shown> {
            self.stage.picture(&self.desktop, A)
        }

        fn find(&self, id: u64) -> Option<Shown> {
            self.shown().into_iter().find(|s| s.window == WindowId(id))
        }

        /// At rest the picture is the layout.
        fn check(&self) {
            for output in &self.outputs {
                let places: Vec<_> = self
                    .desktop
                    .placements()
                    .into_iter()
                    .filter(|p| p.output == *output)
                    .map(|p| (p.window, real(p.rect), p.role))
                    .collect();
                let shown = self.stage.picture(&self.desktop, *output);
                assert!(shown.iter().all(|s| s.alpha == 1.0 && s.zoom == 1.0 && s.at_rest));
                let shown: Vec<_> = shown.iter().map(|s| (s.window, s.rect, s.role)).collect();
                assert_eq!(shown, places);
            }
        }
    }

    #[test]
    fn window_motion_barely_overshoots() {
        let mut play = Play::new(2);
        let before = play.find(2).unwrap().rect;
        play.act(Action::Move(Direction::Left));
        let target =
            play.desktop.placements().iter().find(|p| p.window == WindowId(2)).unwrap().rect;
        let target = real(target);
        assert!((before.x - target.x).abs() > 1000.0, "{before:?} {target:?}");
        let mut most = 0.0f32;
        while play.stage.step(DT) {
            let now = play.find(2).unwrap().rect;
            most = most.max(target.x - now.x);
        }
        assert!(most <= 30.0, "passed its place by {most} px");
    }

    #[test]
    fn motion_stays_on_its_monitor() {
        let mut play = Play::new(1);
        play.desktop.output_added(B, "two", IRect { x: SCREEN.w, ..SCREEN });
        play.outputs.push(B);
        play.desktop.focus_output(B);
        play.sync();
        play.rest();
        play.open(2);
        assert!(play.stage.step(DT));
        assert!(play.stage.moving_on(B), "the new window comes in");
        assert!(!play.stage.moving_on(A), "nothing moves here");
        assert!(play.shown().iter().all(|s| s.at_rest));
        play.rest();
        assert!(!play.stage.moving_on(B));
    }

    #[test]
    fn focus_alone_leaves_glass_alone() {
        let mut play = Play::new(2);
        play.act(Action::Focus(Direction::Left));
        let mut frames = 0;
        while play.stage.step(DT) {
            frames += 1;
            assert!(play.stage.moving_on(A), "the shade fades, so it is drawn");
            assert!(!play.stage.shifting_on(A), "but nothing else changes");
            assert!(play.shown().iter().all(|s| s.at_rest));
        }
        assert!(frames > 10, "{frames}");
    }

    #[test]
    fn only_what_moves_is_not_at_rest() {
        let mut play = Play::new(3);
        let still = play.find(1).unwrap().rect;
        play.close(3);
        assert!(play.stage.step(DT));
        assert!(play.stage.shifting_on(A));
        let (one, two) = (play.find(1).unwrap(), play.find(2).unwrap());
        assert_eq!(one.rect, still);
        assert!(one.at_rest && !two.at_rest);
        play.rest();
        play.check();
    }

    #[test]
    fn windows_grow_without_bouncing() {
        let mut play = Play::new(1);
        play.open(2);
        let target =
            play.desktop.placements().iter().find(|p| p.window == WindowId(2)).unwrap().rect;
        let target = real(target);
        let mut most = 0.0f32;
        while play.stage.step(DT) {
            most = most.max(play.find(2).unwrap().rect.w - target.w);
        }
        let travel = target.w * (1.0 - SMALL);
        assert!(most <= travel * 0.03, "grew {most} px past its size, of {travel}");
    }

    #[test]
    fn swiping_shows_only_the_neighbour() {
        let mut play = Play::new(1);
        for number in [2, 5] {
            play.act(Action::Workspace(number));
            play.open(u64::from(number));
        }
        play.act(Action::Workspace(1));
        play.rest();
        play.stage.set_swipe(Some(Swipe::Sideways(A, 0.5)));
        play.sync();
        play.rest();
        assert!(play.find(1).is_some() && play.find(2).is_some());
        assert_eq!(play.find(5), None, "it is two workspaces away");
        play.stage.set_swipe(None);
        play.sync();
        play.rest();
        play.check();
    }

    #[test]
    fn a_held_window_is_on_top_under_the_pointer() {
        for overview in [false, true] {
            let mut play = Play::new(3);
            play.stage.set_overview(overview);
            play.sync();
            play.rest();
            let to = Rect { x: 1200.0, y: 300.0, w: 320.0, h: 200.0 };
            play.stage.hold(Some((WindowId(1), to)));
            play.sync();
            play.rest();
            let last = *play.shown().last().unwrap();
            assert_eq!(last.window, WindowId(1));
            assert!((last.rect.x - to.x).abs() < 0.1 && (last.rect.w - to.w).abs() < 0.1);
            play.stage.hold(None);
            play.stage.set_overview(false);
            play.sync();
            play.rest();
            play.check();
        }
    }

    #[test]
    fn the_shells_window_grows_out_of_the_island_and_goes_back() {
        let mut play = Play::new(0);
        let island = Rect { x: 1200.0, y: 8.0, w: 160.0, h: 28.0 };
        play.stage.grow_from(WindowId(1), island, 14.0);
        play.open(1);
        let start = play.find(1).unwrap();
        assert_eq!((start.rect, start.alpha, start.sprout), (island, 1.0, Some(0.0)), "{start:?}");
        // Mostly there before its content shows.
        let mut shown = Vec::new();
        for _ in 0..40 {
            play.stage.step(DT);
            shown.push(play.find(1).unwrap().sprout.unwrap_or(1.0));
        }
        assert!(shown[3] == 0.0 && shown.windows(2).any(|w| w[1] > w[0]), "{shown:?}");
        play.rest();
        let grown = play.find(1).unwrap();
        assert_eq!(grown.sprout, None);
        play.check();
        play.desktop.close(WindowId(1));
        assert!(play.stage.close(WindowId(1), Some((island, 14.0))));
        play.sync();
        play.stage.step(DT);
        let leaving = play.find(1).unwrap();
        assert!(leaving.alpha == 1.0 && leaving.rect.h < grown.rect.h, "{leaving:?}");
        assert!(play.stage.landed().is_empty(), "not there yet");
        // Its glass is a panel's: round, and it ripples as it slows down.
        let screen = Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1440.0 };
        let (mut ripple, mut roundest) = (0f32, 0f32);
        for _ in 0..40 {
            play.stage.step(DT);
            for glass in play.stage.sprouting(A, screen, Some((island, 14.0))) {
                ripple = ripple.max(glass.wobble.abs());
                roundest = roundest.max(glass.radius);
                assert!(glass.radius <= glass.half[0].min(glass.half[1]) + 0.01, "{glass:?}");
            }
        }
        assert!(ripple > 0.5 && roundest > 20.0, "{ripple} {roundest}");
        play.rest();
        assert!(play.find(1).is_none(), "gone into the island");
        assert_eq!(play.stage.landed().len(), 1, "landed once");
    }

    #[test]
    fn rests_on_the_layout() {
        let mut play = Play::new(3);
        play.check();
        play.act(Action::Move(Direction::Left));
        assert_ne!(play.find(3).unwrap().rect, real(play.desktop.placements()[0].rect));
        play.rest();
        play.check();
        play.act(Action::Fullscreen);
        play.rest();
        play.check();
        assert_eq!(play.find(3).unwrap().radius, 0.0);
    }

    #[test]
    fn opening_grows_and_fades_in() {
        let mut play = Play::new(1);
        play.open(2);
        let target = play.desktop.placements().iter().find(|p| p.window.0 == 2).unwrap().rect;
        play.stage.step(DT);
        let start = play.find(2).unwrap();
        assert!(start.rect.w < target.w as f32 * 0.95 && start.alpha < 0.5, "{start:?}");
        play.rest();
        play.check();
    }

    #[test]
    fn a_window_opening_fullscreen_is_there_at_once() {
        // Like a screenshot tool showing the frozen screen: zooming it in
        // would look like the whole screen coming in again.
        let mut play = Play::new(1);
        play.desktop.open(NewWindow {
            id: WindowId(2),
            parent: None,
            size_hint: None,
            max_size: (0, 0),
            dialog: false,
            float: false,
        });
        play.desktop.set_fullscreen(WindowId(2), true);
        play.sync();
        play.stage.step(DT);
        let target = play.desktop.placements().iter().find(|p| p.window.0 == 2).unwrap().rect;
        let now = play.find(2).unwrap();
        assert_eq!(now.rect, real(target));
        assert_eq!(now.alpha, 1.0);
    }

    #[test]
    fn closing_fades_out_where_it_was() {
        let mut play = Play::new(2);
        let was = play.find(2).unwrap().rect;
        play.close(2);
        play.stage.step(DT);
        let now = play.find(2).unwrap();
        assert!((now.rect.center()[0] - was.center()[0]).abs() < 1.0 && now.alpha > 0.5);
        assert_eq!(play.stage.closing().count(), 1);
        play.rest();
        assert!(play.find(2).is_none());
        assert_eq!(play.stage.closing().count(), 0);
        play.check();
    }

    #[test]
    fn workspaces_slide_one_step_and_only_what_is_needed() {
        let mut play = Play::new(3);
        play.act(Action::SendToWorkspace(5));
        play.act(Action::SendToWorkspace(9));
        play.rest();
        play.act(Action::Workspace(9));
        for _ in 0..10 {
            play.stage.step(DT);
            assert!(play.find(3).is_none(), "workspace 5 stays out of the way");
        }
        let (old, new) = (play.find(1).unwrap().rect, play.find(2).unwrap().rect);
        assert!(old.x < 0.0 && new.x > 100.0, "{old:?} {new:?}");
        play.rest();
        play.check();
    }

    #[test]
    fn sending_a_window_away_starts_where_it_is() {
        let mut play = Play::new(2);
        let before = play.find(2).unwrap().rect;
        play.act(Action::SendToWorkspace(4));
        let after = play.find(2).unwrap().rect;
        assert!((after.x - before.x).abs() < 0.5 && (after.w - before.w).abs() < 0.5);
        play.rest();
        assert!(play.find(2).is_none());
    }

    #[test]
    fn the_overview_shows_every_window_small() {
        let mut play = Play::new(3);
        play.act(Action::SendToWorkspace(2));
        play.stage.set_overview(true);
        play.sync();
        play.rest();
        let shown = play.shown();
        assert_eq!(shown.len(), 3);
        assert!(shown.iter().all(|s| s.zoom < 0.6), "{shown:?}");
        let cells = play.stage.cells(&play.desktop, A);
        assert_eq!(cells.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [1, 2, 3], "one is empty");
        for s in shown {
            let Home::Workspace(number) = s.home else { panic!() };
            let cell = real(cells.iter().find(|(n, _)| *n == number).unwrap().1);
            assert!(s.rect.x >= cell.x && s.rect.x + s.rect.w <= cell.x + cell.w + 1.0);
        }
        play.stage.set_overview(false);
        play.sync();
        play.rest();
        play.check();
    }

    #[test]
    fn grid_cells_fit_and_never_overlap() {
        for count in 1..=20 {
            let cells = grid(SCREEN, SCREEN, count);
            assert_eq!(cells.len(), count);
            for (i, a) in cells.iter().enumerate() {
                assert!(a.x >= 0 && a.y >= 0 && a.right() <= SCREEN.w && a.bottom() <= SCREEN.h);
                for b in &cells[..i] {
                    let apart = a.x >= b.right()
                        || b.x >= a.right()
                        || a.y >= b.bottom()
                        || b.y >= a.bottom();
                    assert!(apart, "{count}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn cells_have_the_shape_of_the_screen() {
        // What is left beside a bar and the hints has another shape.
        let free = IRect { x: 0, y: 46, w: 2560, h: 1300 };
        for count in 1..=20 {
            for cell in grid(free, SCREEN, count) {
                let high = cell.w * SCREEN.h / SCREEN.w;
                assert!((cell.h - high).abs() <= 1, "{count}: {cell:?}");
                assert!(cell.y >= free.y && cell.bottom() <= free.bottom(), "{count}: {cell:?}");
            }
        }
    }

    #[test]
    fn fingers_move_workspaces_directly() {
        let mut play = Play::new(2);
        play.act(Action::SendToWorkspace(2));
        play.rest();
        play.stage.set_swipe(Some(Swipe::Sideways(A, 0.5)));
        play.sync();
        let one = play.find(1).unwrap().rect;
        let two = play.find(2).unwrap().rect;
        assert!((one.x - (8.0 - 1304.0)).abs() < 1.0, "{one:?}");
        assert!((two.x - (8.0 + 1304.0)).abs() < 1.0, "{two:?}");
        play.stage.set_swipe(None);
        play.act(Action::Workspace(2));
        let after = play.find(2).unwrap().rect;
        assert!((after.x - two.x).abs() < 1.0, "letting go does not jump");
        play.rest();
        play.check();
    }

    #[test]
    fn a_rubber_band_gives_ever_less_and_never_hits_a_wall() {
        let (lo, hi, d) = (-1.0, 0.0, 0.3);
        let mut last = f32::NEG_INFINITY;
        for step in -4000..4000 {
            let x = step as f32 / 500.0;
            let y = rubber(x, lo, hi, d);
            assert!(y > last, "always further at {x}");
            assert!(y < hi + d && y > lo - d, "{x}: {y}");
            assert!((unrubber(y, lo, hi, d) - x).abs() < 1e-3 * x.abs().max(1.0), "{x}");
            last = y;
        }
        for edge in [lo, hi] {
            assert!((rubber(edge + 1e-4, lo, hi, d) - rubber(edge - 1e-4, lo, hi, d)).abs() < 3e-4);
        }
    }

    #[test]
    fn letting_go_keeps_the_speed_of_the_fingers() {
        let mut play = Play::new(2);
        play.act(Action::SendToWorkspace(2));
        play.rest();
        play.stage.set_swipe(Some(Swipe::Sideways(A, 0.3)));
        play.sync();
        let view = |play: &Play| play.stage.views[&(A, 2)].rect;
        assert_eq!(view(&play).velocity(), [0.0, 0.0], "on the fingers, with no speed of its own");
        // Two screens a second towards workspace 2, which it goes to.
        play.stage.set_swipe(None);
        play.stage.fling(Swipe::Sideways(A, 2.0));
        play.act(Action::Workspace(2));
        let fingers = -2.0 * (SCREEN.w as f32 + CELL_GAP);
        let before = view(&play).rect().x;
        assert_eq!(view(&play).velocity()[0], fingers);
        play.stage.step(DT);
        let speed = (view(&play).rect().x - before) / DT;
        // The spring adds its own pull; without the fingers' speed it would
        // start from a standstill, at a quarter of this.
        assert!((0.8..1.5).contains(&(speed / fingers)), "{speed} after {fingers}");
        play.rest();
        play.check();
    }

    #[test]
    fn the_overview_dims_as_far_as_the_fingers_open_it() {
        let mut play = Play::new(2);
        play.stage.set_swipe(Some(Swipe::Zoom(0.37)));
        play.sync();
        assert!((play.stage.overview_shown() - 0.37).abs() < 1e-4);
        play.stage.set_swipe(None);
        play.stage.fling(Swipe::Zoom(3.0));
        play.stage.set_overview(true);
        play.sync();
        play.stage.step(DT);
        assert!(play.stage.overview_shown() > 0.37 + 3.0 * DT * 0.8, "it goes on at once");
        play.rest();
        assert_eq!(play.stage.overview_shown(), 1.0);
    }

    /// The deck opens from just under the bar, on screen, not through it.
    #[test]
    fn the_deck_comes_from_under_the_bar_and_returns() {
        let mut play = Play::new(3);
        let bar = 40.0;
        play.desktop.set_usable(A, IRect { y: bar as i32, h: SCREEN.h - bar as i32, ..SCREEN });
        play.act(Action::DeckMove);
        play.rest();
        assert!(play.find(3).is_none());
        play.act(Action::Deck);
        let target = front_target(&play);
        play.stage.step(DT);
        let card = play.find(3).unwrap();
        assert!(card.rect.y >= bar && card.rect.y < target.y, "{card:?} {target:?}");
        assert!((card.rect.w / target.w - DECK_SMALL).abs() < 0.02, "{card:?}");
        assert!(card.alpha < 0.5, "it fades in: {card:?}");
        play.rest();
        play.check();
        assert_eq!(play.shown().last().unwrap().window, WindowId(3));
        play.act(Action::Dismiss);
        let mut last = target.y;
        for _ in 0..20 {
            play.stage.step(DT);
            let Some(card) = play.find(3) else { break };
            assert!(card.rect.y <= last + 0.01 && card.rect.y >= bar, "{card:?}");
            last = card.rect.y;
        }
        play.rest();
        play.check();
    }

    #[test]
    // Position and size share one spring, so cards can pass each other, and
    // content does not bounce (design.md, motion).
    fn deck_cards_neither_pass_their_place_nor_grow_past_their_size() {
        let mut play = Play::new(2);
        play.act(Action::DeckMove);
        play.rest();
        play.act(Action::Deck);
        let target = front_target(&play);
        play.stage.step(DT);
        let start = play.find(2).unwrap().rect;
        let travel = target.center()[1] - start.center()[1];
        let (mut past, mut grew) = (0.0f32, 0.0f32);
        while play.stage.step(DT) {
            let now = play.find(2).unwrap().rect;
            past = past.max(now.center()[1] - target.center()[1]);
            grew = grew.max(now.w - target.w);
        }
        let past = past / travel;
        assert!(past <= 0.001, "passed its place by {past} of the way");
        assert!(grew <= 0.01, "grew {grew} px past its size");
    }

    #[test]
    fn a_window_put_into_the_deck_goes_up_towards_it() {
        let mut play = Play::new(2);
        let was = play.find(2).unwrap().rect;
        play.act(Action::DeckMove);
        for _ in 0..10 {
            play.stage.step(DT);
        }
        let now = play.find(2).unwrap();
        assert!(now.rect.center()[1] < was.center()[1] - 10.0 && now.rect.w < was.w, "{now:?}");
        play.rest();
        assert!(play.find(2).is_none());
    }

    #[test]
    fn the_deck_dims_its_monitor_in_and_out() {
        let mut play = Play::new(2);
        play.desktop.output_added(B, "two", IRect { x: SCREEN.w, ..SCREEN });
        play.outputs.push(B);
        play.act(Action::DeckMove);
        play.rest();
        play.act(Action::Deck);
        play.stage.step(DT);
        let early = play.stage.deck_shown(A);
        assert!(early > 0.0 && early < 0.5, "it fades in: {early}");
        assert!(play.stage.moving_on(A) && !play.stage.moving_on(B));
        assert_eq!(play.stage.deck_shown(B), 0.0);
        play.rest();
        assert_eq!(play.stage.deck_shown(A), 1.0);
        play.act(Action::Dismiss);
        play.stage.step(DT);
        assert!(play.stage.deck_shown(A) > 0.5, "and out");
        play.rest();
        assert_eq!(play.stage.deck_shown(A), 0.0);
        assert!(!play.stage.moving_on(A));
    }

    #[test]
    fn cards_behind_are_whole_and_show_above_the_front_one() {
        let mut play = Play::new(3);
        for _ in 0..3 {
            play.act(Action::DeckMove);
        }
        play.act(Action::Deck);
        play.rest();
        let shown = play.shown();
        let front = *shown.last().unwrap();
        assert_eq!((front.role, front.above), (Role::DeckCard, None));
        let behind: Vec<_> = shown.iter().filter(|s| s.home == Home::Deck).collect();
        assert_eq!(behind.len(), 3);
        for s in &behind[..2] {
            assert!(matches!(s.role, Role::DeckEdge { .. }));
            assert_eq!((s.content, s.above), (1.0, Some(front.rect.y)), "{s:?}");
            assert!(s.rect.y < front.rect.y);
        }
    }

    /// Steps to rest, one frame at a time. No window jumps: none moves much
    /// more in a frame than in the one before, none comes or goes unless it
    /// is all but faded, and two cards swap only where they meet: no further
    /// apart than they moved in that frame.
    fn smooth(play: &mut Play, what: &str) {
        let cards = |shown: &[Shown]| -> Vec<Shown> {
            let card = |s: &&Shown| matches!(s.role, Role::DeckCard | Role::DeckEdge { .. });
            shown.iter().filter(|s| s.home == Home::Deck).filter(card).copied().collect()
        };
        let mut last = play.shown();
        let mut moved: HashMap<WindowId, f32> = HashMap::new();
        let mut steps = 0;
        while play.stage.step(DT) {
            steps += 1;
            assert!(steps < 400, "{what}: never comes to rest");
            let now = play.shown();
            for s in &now {
                let Some(was) = last.iter().find(|l| l.window == s.window) else {
                    assert!(s.alpha < 0.1, "{what}: {s:?} appears");
                    continue;
                };
                let (a, b) = (s.rect, was.rect);
                let by = [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h].map(f32::abs);
                let by = by.into_iter().fold(0.0, f32::max);
                let before = moved.insert(s.window, by).unwrap_or(0.0);
                assert!(by <= 3.0 * before + 12.0, "{what}: {s:?} jumps {by} px after {before}");
                assert!((s.alpha - was.alpha).abs() < 0.1, "{what}: {s:?} from {was:?}");
            }
            for was in &last {
                let gone = !now.iter().any(|s| s.window == was.window);
                assert!(!gone || was.alpha < 0.1, "{what}: {was:?} vanishes");
            }
            let (before, after) = (cards(&last), cards(&now));
            let at = |list: &[Shown], w| list.iter().position(|s| s.window == w);
            for (i, a) in before.iter().enumerate() {
                for b in &before[i + 1..] {
                    let (Some(x), Some(y)) = (at(&after, a.window), at(&after, b.window)) else {
                        continue;
                    };
                    if x > y {
                        let (a, b) = (after[x].rect, after[y].rect);
                        let apart = (a.y - b.y).abs().max((a.w - b.w).abs());
                        let came = moved[&after[x].window] + moved[&after[y].window] + 1.0;
                        assert!(apart <= came, "{what}: swapped {apart} px apart: {a:?} {b:?}");
                    }
                }
            }
            last = now;
        }
        play.check();
    }

    #[test]
    fn every_motion_of_the_deck_is_smooth() {
        for cards in [2, 3, 5] {
            let mut play = deck(cards);
            play.act(Action::Deck);
            smooth(&mut play, &format!("next of {cards}"));
            // Again before the cards are there.
            play.act(Action::Deck);
            play.stage.step(DT * 20.0);
            play.act(Action::Deck);
            smooth(&mut play, &format!("next twice of {cards}"));
            play.act(Action::Dismiss);
            smooth(&mut play, &format!("closing {cards}"));
            play.act(Action::Deck);
            smooth(&mut play, &format!("opening {cards}"));
            play.act(Action::Deck);
            play.stage.step(DT * 10.0);
            play.act(Action::Dismiss);
            smooth(&mut play, &format!("closing mid-switch {cards}"));
        }
        // A card at the back, chosen, comes over the one between.
        let mut play = deck(3);
        let back = play.desktop.deck().iter().nth(2).unwrap();
        play.desktop.focus_window(back);
        play.sync();
        smooth(&mut play, "raising the back card");
        // The card in front covers the monitor, and goes back.
        play.act(Action::Fullscreen);
        smooth(&mut play, "the card in front goes fullscreen");
        play.act(Action::Fullscreen);
        smooth(&mut play, "and back");
        // The float key takes the card in front out, to be a tile.
        play.act(Action::Float);
        smooth(&mut play, "the card in front becomes a tile");
    }

    #[test]
    fn a_card_going_back_goes_there_whole_and_passes_behind() {
        for cards in [2, 3] {
            let mut play = deck(cards);
            let old = play.shown().last().unwrap().window;
            play.act(Action::Deck);
            let new = play.desktop.focused().unwrap();
            let (mut front, mut swaps) = (old, 0);
            while play.stage.step(DT) {
                let shown = play.shown();
                let s = play.find(old.0).expect("it is there all the way");
                assert_eq!((s.alpha, s.content), (1.0, 1.0), "{cards}: {s:?}");
                let last = shown.last().unwrap().window;
                swaps += usize::from(last != front);
                front = last;
            }
            assert_eq!((front, swaps), (new, 1), "{cards}: they swap once");
            assert!(play.find(old.0).unwrap().above.is_some(), "{cards}: behind now");
            play.check();
        }
    }

    #[test]
    fn cycling_the_deck_quickly_never_leaves_a_blank_card() {
        let mut play = Play::new(3);
        for _ in 0..3 {
            play.act(Action::DeckMove);
        }
        play.act(Action::Deck);
        play.rest();
        // Faster than the cards can travel: each goes round more than once.
        for _ in 0..7 {
            play.act(Action::Deck);
            play.stage.step(DT * 6.0);
        }
        play.rest();
        let front = *play.shown().last().unwrap();
        assert_eq!(front.content, 1.0, "the card in front shows its window: {front:?}");
        assert_eq!(front.alpha, 1.0, "{front:?}");
        play.check();
    }

    /// A deck of cards 1 to `cards`, open and at rest.
    fn deck(cards: u64) -> Play {
        let mut play = Play::new(cards);
        for _ in 0..cards {
            play.act(Action::DeckMove);
        }
        play.act(Action::Deck);
        play.rest();
        play
    }

    fn front_target(play: &Play) -> Rect {
        let places = play.desktop.placements();
        real(places.iter().find(|p| p.role == Role::DeckCard).unwrap().rect)
    }

    #[test]
    fn cycling_never_squashes_or_shows_a_card_through_another() {
        for cards in [2, 3, 5] {
            let mut play = deck(cards);
            play.act(Action::Deck);
            let front = front_target(&play);
            let new = play.desktop.focused().unwrap();
            let shape = front.w / front.h;
            let mut steps = 0;
            while play.stage.step(DT) {
                steps += 1;
                assert!(steps < 400, "{cards}: never comes to rest");
                for s in play.shown() {
                    let off = (s.rect.w / s.rect.h / shape - 1.0).abs();
                    assert!(off < 0.01, "{cards}: {s:?} has another shape");
                }
                let rect = play.find(new.0).unwrap().rect;
                assert!(rect.w <= front.w + 0.5 && rect.h <= front.h + 0.5, "{cards}: {rect:?}");
            }
            play.check();
        }
    }

    #[test]
    fn cards_from_further_down_fade_in_at_the_back() {
        let mut play = deck(5);
        let front = front_target(&play);
        play.act(Action::Deck);
        play.stage.step(DT);
        let behind = play.desktop.deck().iter().nth(2).unwrap();
        let s = play.find(behind.0).unwrap();
        let from = card_behind(front, 3.0);
        assert!(s.alpha < 0.2 && (s.rect.y - from.y).abs() < 6.0, "{s:?} {from:?}");
        play.rest();
        play.check();
    }

    #[test]
    fn something_else_changing_does_not_stop_a_card_going_back() {
        let mut play = deck(3);
        let old = play.shown().last().unwrap().window;
        play.act(Action::Deck);
        play.stage.step(DT * 3.0);
        let before = play.find(old.0).unwrap();
        play.sync();
        play.stage.step(DT * 3.0);
        let after = play.find(old.0).unwrap();
        assert!(after.rect.w < before.rect.w && after.rect.y < before.rect.y, "{after:?}");
    }

    #[test]
    fn a_long_pause_ends_every_motion() {
        let mut play = Play::new(4);
        play.act(Action::Workspace(2));
        play.close(1);
        play.stage.step(3600.0);
        play.stage.step(DT);
        play.check();
    }

    #[test]
    fn still_jumps() {
        let mut play = Play::new(2);
        play.stage.set_style(Style { still: true, ..STYLE });
        play.act(Action::SendToWorkspace(3));
        play.check();
        assert!(!play.stage.step(DT));
        play.close(1);
        play.check();
        assert_eq!(play.stage.closing().count(), 0);
    }

    #[test]
    fn random_actions_always_settle_on_the_layout() {
        let mut play = Play::new(0);
        let mut seed = 7u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut id, mut second) = (0, false);
        for turn in 0..4000 {
            let dir = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
            match next(16) {
                0..=2 => {
                    id += 1;
                    play.open(id);
                }
                3 | 4 => {
                    let open: Vec<_> = play.desktop.windows().collect();
                    if !open.is_empty() {
                        let gone = open[next(open.len() as u64) as usize];
                        play.close(gone.0);
                    }
                }
                5 => play.act(Action::Move(dir[next(4) as usize])),
                6 => play.act(Action::Workspace(1 + next(4) as u8)),
                7 => play.act(Action::SendToWorkspace(1 + next(4) as u8)),
                8 => play.act(Action::Deck),
                9 => play.act(Action::DeckMove),
                10 => play.act(Action::StackInto),
                11 => play.act(Action::Fullscreen),
                12 => play.act(Action::StackNext),
                13 => {
                    let on = !play.stage.overview();
                    play.stage.set_overview(on);
                    play.sync();
                }
                14 => {
                    second = !second;
                    if second {
                        let area = IRect { x: SCREEN.w, ..SCREEN };
                        play.desktop.output_added(B, "two", area);
                        play.outputs.push(B);
                    } else {
                        play.desktop.output_removed(B);
                        play.outputs.pop();
                    }
                    play.sync();
                }
                _ => play.act(Action::Float),
            }
            for _ in 0..next(6) {
                play.stage.step(DT);
                for s in play.shown() {
                    assert!(s.rect.w > 0.0 && s.rect.x.is_finite() && s.zoom > 0.0);
                }
            }
            if turn % 10 == 0 {
                play.stage.set_overview(false);
                play.sync();
                play.rest();
                play.check();
            }
        }
    }
}
