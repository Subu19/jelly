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
    desktop::{Desktop, OutputId, Placement, Role},
    dwindle::WindowId,
    geom::{IRect, Rect},
    spring::{Spring, SpringRect, Tuning},
};

/// Between the cells of the overview, and between workspaces that slide.
const CELL_GAP: f32 = 48.0;
/// Windows open from and close to this part of their size.
const SMALL: f32 = 0.86;
/// Kept free below the overview, for the line of hints.
const HINTS: i32 = 56;

const CENTER: Tuning = Tuning { response: 0.30, damping: 0.92 };
const SIZE: Tuning = Tuning { response: 0.32, damping: 0.90 };
const VIEW: Tuning = Tuning { response: 0.34, damping: 0.97 };
/// A window under the pointer trails it a little.
const HELD: Tuning = Tuning { response: 0.09, damping: 1.0 };
const FADE: Tuning = Tuning { response: 0.20, damping: 1.0 };
/// The springs stop within 0.002 of their target, which is too rough for
/// values between 0 and 1.
const FADE_UNIT: f32 = 0.1;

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
    /// 1: its content, 0: its title strip.
    content: Fade,
    /// 1 while it has the keys.
    focus: Fade,
    /// Its window is gone and it only fades out.
    closing: bool,
    /// On its way out of the bar: how far it had to go.
    launch: Option<f32>,
    /// A card going to the back: how far it had to go. It stays in front
    /// for the first half.
    lift: Option<f32>,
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
    pub focus: f32,
    /// Neither the window nor what it stands on moves.
    pub at_rest: bool,
    /// From 0, just out of the bar, to 1, at its place.
    pub landing: f32,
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
    /// The window the pointer drags, and where on screen.
    held: Option<(WindowId, Rect)>,
    /// How far the overview has come.
    over: Fade,
    /// Where the bar is on each monitor.
    sources: HashMap<OutputId, Rect>,
    style: Style,
    moving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// 0 is calm, 1 is full jelly.
    pub jelly: f32,
    /// No animation at all.
    pub still: bool,
    /// Corners of windows, in layout pixels.
    pub radius: f32,
    /// New windows and cards come out of the bar.
    pub from_bar: bool,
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

/// How far apart two rectangles are, in place and size.
fn distance(a: Rect, b: Rect) -> f32 {
    let [ax, ay] = a.center();
    let [bx, by] = b.center();
    (ax - bx).hypot(ay - by) + (a.w - b.w).abs() + (a.h - b.h).abs()
}

fn between(a: Rect, b: Rect, t: f32) -> Rect {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Rect { x: mix(a.x, b.x), y: mix(a.y, b.y), w: mix(a.w, b.w), h: mix(a.h, b.h) }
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
            held: None,
            over: Fade::new(0.0, 0.0),
            sources: HashMap::new(),
            style,
            moving: false,
        }
    }

    pub fn set_style(&mut self, style: Style) {
        self.style = style;
        self.moving = true;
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

        let focused = desktop.focused();
        let mut old = std::mem::take(&mut self.actors);
        let order: Vec<WindowId> = old.iter().map(|actor| actor.window).collect();
        for (place, home) in wanted {
            let found = old.iter().position(|a| a.window == place.window && !a.closing);
            let mut actor = match found {
                Some(at) => old.remove(at),
                None => self.enter(desktop, &place, home),
            };
            if (actor.output, actor.home) != (place.output, home) {
                self.rehome(desktop, &mut actor, place.output, home);
            }
            if actor.role == Role::DeckCard && matches!(place.role, Role::DeckEdge { .. }) {
                actor.lift = Some(distance(actor.rect.rect(), real(place.rect)));
            }
            actor.role = place.role;
            actor.target = real(place.rect);
            actor.alpha.target = 1.0;
            actor.content.target = f32::from(u8::from(place.drawn_in_full()));
            actor.focus.target = f32::from(u8::from(focused == Some(place.window)));
            self.actors.push(actor);
        }
        // The rest is hidden or gone. It stays in front of what it was in
        // front of until it has faded.
        for mut actor in old {
            if !outputs.contains(&actor.output) {
                continue;
            }
            actor.alpha.target = 0.0;
            actor.focus.target = 0.0;
            if actor.home == Home::Deck && !actor.closing {
                // Back into the bar, where the deck lives.
                actor.target = match self.source(actor.output) {
                    Some(source) => source,
                    None => {
                        let area = desktop.areas(actor.output);
                        let area = area.map_or(actor.target, |(area, _)| real(area));
                        let (w, h) = (actor.target.w * 0.5, actor.target.h * 0.5);
                        Rect { x: area.center()[0] - w / 2.0, y: area.y - h, w, h }
                    }
                };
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
        self.moving = true;
        if self.style.still {
            self.settle();
        }
    }

    /// From 0, the normal picture, to 1, the overview.
    pub fn overview_shown(&self) -> f32 {
        self.over.get()
    }

    pub fn moving(&self) -> bool {
        self.moving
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
            if zoom > 0.0 {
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
                let mut target = beside(side);
                if let Some(Swipe::Sideways(on, by)) = self.swipe
                    && on == *output
                {
                    target.x -= by * (area.w + CELL_GAP);
                }
                if zoom > 0.0
                    && let Some((_, cell)) = cells.iter().find(|(n, _)| n == number)
                {
                    target = between(target, real(*cell), zoom);
                }
                let hidden = side != 0.0 && zoom == 0.0 && self.swipe.is_none();
                let key = (*output, *number);
                seen.insert(key);
                // One that only the overview has comes in from the side.
                let from = if self.over.get() < 1.0 { beside(side) } else { target };
                let new = || View { rect: SpringRect::new(from), target, beside: hidden };
                let view = self.views.entry(key).or_insert_with(new);
                // Under the fingers it follows at once. From one side to the
                // other it would cross the screen for nothing.
                let held = self.swipe.is_some();
                if held || hidden && view.beside && view.target != target {
                    view.rect.follow(target, held);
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

    fn enter(&self, desktop: &Desktop, place: &Placement, home: Home) -> Actor {
        let target = real(place.rect);
        let source = self.source(place.output);
        let from = match home {
            _ if source.is_some() => source.unwrap_or(target),
            Home::Workspace(_) => scaled(target, SMALL),
            Home::Deck => {
                let top = desktop.areas(place.output).map_or(target.y, |(a, _)| a.y as f32);
                let small = scaled(target, 0.5);
                Rect { y: top - small.h, ..small }
            }
        };
        Actor {
            window: place.window,
            output: place.output,
            home,
            role: place.role,
            rect: SpringRect::new(from),
            target,
            radius: Spring::new(self.style.radius),
            alpha: Fade::new(0.0, 1.0),
            content: Fade::new(1.0, 1.0),
            focus: Fade::new(0.0, 0.0),
            closing: false,
            launch: source.map(|from| distance(from, target)),
            lift: None,
        }
    }

    /// Where windows come from on a monitor: the bar, if there is one.
    pub fn set_source(&mut self, output: OutputId, rect: Rect) {
        self.sources.insert(output, rect);
    }

    fn source(&self, output: OutputId) -> Option<Rect> {
        self.sources.get(&output).copied().filter(|_| self.style.from_bar && !self.style.still)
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

    /// The window is gone; what was drawn last fades out. Returns `false` if
    /// there is nothing to fade.
    pub fn close(&mut self, window: WindowId) -> bool {
        let Some(at) = self.actors.iter().position(|a| a.window == window) else { return false };
        if self.style.still || self.actors[at].alpha.get() == 0.0 {
            self.actors.remove(at);
            return false;
        }
        let actor = &mut self.actors[at];
        actor.closing = true;
        actor.target = scaled(actor.rect.rect(), SMALL);
        true
    }

    /// Keeps a window where the pointer holds it, on top of everything, or
    /// (`None`) lets it go. Call [`Stage::sync`] after it.
    pub fn hold(&mut self, held: Option<(WindowId, Rect)>) {
        self.held = held;
    }

    pub fn held(&self) -> Option<WindowId> {
        self.held.map(|(window, _)| window)
    }

    /// Moves everything by `dt` seconds. Returns `true` while anything moves.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving {
            return false;
        }
        let mut moving = self.over.step(dt);
        let rest = self.style.radius;
        let (center, size) =
            (CENTER.with_jelly(self.style.jelly), SIZE.with_jelly(self.style.jelly));
        for view in self.views.values_mut() {
            let tuning = VIEW.with_jelly(self.style.jelly);
            moving |= view.rect.step(view.target, tuning, tuning, dt);
        }
        for actor in &mut self.actors {
            let radius = if actor.role == Role::Fullscreen { 0.0 } else { rest };
            let held = self.held.is_some_and(|(window, _)| window == actor.window);
            let center = if held { HELD } else { center };
            if let Some(trip) = actor.lift {
                // Whole while in front, a strip once behind.
                let left = distance(actor.rect.rect(), actor.target) / trip.max(1.0);
                actor.content.target = if left > 0.5 { 1.0 } else { 0.0 };
            }
            let moves = actor.rect.step(actor.target, center, size, dt);
            if !moves {
                (actor.launch, actor.lift) = (None, None);
            }
            moving |= moves
                | actor.radius.step(radius, FADE, dt)
                | actor.alpha.step(dt)
                | actor.content.step(dt)
                | actor.focus.step(dt);
        }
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
        for view in self.views.values_mut() {
            view.rect = SpringRect::new(view.target);
        }
        for actor in &mut self.actors {
            let radius = if actor.role == Role::Fullscreen { 0.0 } else { self.style.radius };
            actor.rect = SpringRect::new(actor.target);
            actor.radius = Spring::new(radius);
            actor.alpha.snap();
            actor.content.snap();
            (actor.launch, actor.lift) = (None, None);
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
        let mut shown: Vec<Shown> = here
            .filter_map(|actor| {
                let view = self.view(output, actor.home, area);
                let zoom = view.w / area.w;
                let rect = through(view, area, actor.rect.rect());
                let visible = rect.x < area.x + area.w
                    && rect.x + rect.w > area.x
                    && rect.y < area.y + area.h
                    && rect.y + rect.h > area.y;
                let alpha = actor.alpha.get();
                let now = actor.rect.rect();
                let left = |trip: f32| (distance(now, actor.target) / trip.max(1.0)).min(1.0);
                let landing =
                    actor.launch.filter(|_| !actor.closing).map_or(1.0, |t| 1.0 - left(t));
                // A drop out of the bar is shown before its window.
                (visible && (alpha > 0.004 || landing < 1.0)).then(|| Shown {
                    window: actor.window,
                    home: actor.home,
                    role: actor.role,
                    rect,
                    zoom,
                    radius: actor.radius.value.max(0.0) * zoom,
                    size: (actor.target.w, actor.target.h),
                    alpha,
                    content: actor.content.get(),
                    focus: actor.focus.get(),
                    at_rest: !self.moving,
                    landing,
                })
            })
            .collect();
        // The deck lies over everything, also cards that are leaving.
        let held = self.held();
        let lifting = |window: WindowId| {
            let actor = self.actors.iter().find(|a| a.window == window && !a.closing);
            actor
                .and_then(|a| a.lift.map(|trip| distance(a.rect.rect(), a.target) / trip.max(1.0)))
                .is_some_and(|left| left > 0.5)
        };
        shown.sort_by_key(|s| (s.home == Home::Deck, lifting(s.window), held == Some(s.window)));
        shown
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
    const STYLE: Style = Style { jelly: 1.0, still: false, radius: 14.0, from_bar: true };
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
            self.stage.close(WindowId(id));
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

    const PILL: Rect = Rect { x: 1100.0, y: 8.0, w: 360.0, h: 44.0 };

    fn inside(rect: Rect, of: Rect) -> bool {
        let of = Rect { x: of.x - 2.0, y: of.y - 2.0, w: of.w + 4.0, h: of.h + 4.0 };
        rect.x >= of.x
            && rect.y >= of.y
            && rect.x + rect.w <= of.x + of.w
            && rect.y + rect.h <= of.y + of.h
    }

    #[test]
    fn new_windows_come_from_the_bar() {
        let mut play = Play::new(1);
        play.stage.set_source(A, PILL);
        play.open(2);
        let first = play.find(2).expect("shown at once, as a drop");
        assert!(inside(first.rect, PILL), "{:?}", first.rect);
        assert!(first.landing < 0.1, "{}", first.landing);
        let mut y = first.rect.center()[1];
        while play.stage.step(DT) {
            let now = play.find(2).unwrap();
            assert!(now.rect.center()[1] >= y - 0.5, "it only goes down");
            y = now.rect.center()[1];
        }
        assert_eq!(play.find(2).unwrap().landing, 1.0);
        play.check();
    }

    #[test]
    fn calm_styles_do_not_come_from_the_bar() {
        let mut play = Play::new(1);
        play.stage.set_style(Style { from_bar: false, ..STYLE });
        play.stage.set_source(A, PILL);
        play.open(2);
        play.stage.step(DT);
        let first = play.find(2).unwrap();
        assert!(!inside(first.rect, PILL));
        assert_eq!(first.landing, 1.0);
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
    fn the_deck_comes_from_above_and_returns() {
        let mut play = Play::new(3);
        play.act(Action::DeckMove);
        play.rest();
        assert!(play.find(3).is_none());
        play.act(Action::Deck);
        play.stage.step(DT);
        let card = play.shown().last().copied();
        assert!(card.is_none_or(|c| c.rect.y < 0.0), "{card:?}");
        play.rest();
        play.check();
        assert_eq!(play.shown().last().unwrap().window, WindowId(3));
        play.act(Action::Dismiss);
        play.rest();
        play.check();
    }

    #[test]
    fn the_deck_comes_from_the_bar_and_returns_to_it() {
        let mut play = Play::new(3);
        play.stage.set_source(A, PILL);
        play.act(Action::DeckMove);
        play.rest();
        play.act(Action::Deck);
        let card = play.find(3).unwrap();
        assert!(inside(card.rect, PILL), "{:?}", card.rect);
        play.rest();
        play.check();
        play.act(Action::Dismiss);
        let mut last = None;
        while play.stage.step(DT) {
            last = play.find(3).map(|s| s.rect).or(last);
        }
        let last = last.expect("it leaves, not vanishes");
        assert!(last.h < 200.0 && last.y < 200.0, "into the bar: {last:?}");
    }

    #[test]
    fn a_card_going_back_stays_in_front_for_a_while() {
        let mut play = Play::new(3);
        for _ in 0..3 {
            play.act(Action::DeckMove);
        }
        play.act(Action::Deck);
        play.rest();
        let top = play.shown().last().unwrap().window;
        play.act(Action::Deck);
        play.stage.step(DT * 4.0);
        let front = *play.shown().last().unwrap();
        assert_eq!(front.window, top, "still in front");
        assert!(front.content > 0.9, "and whole, not yet a strip: {}", front.content);
        play.rest();
        assert_ne!(play.shown().last().unwrap().window, top);
        play.check();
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
        play.stage.set_source(A, PILL);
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
