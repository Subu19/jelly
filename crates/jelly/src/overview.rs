//! All workspaces at once, and what pointer and fingers do with windows.

use jelly_core::{
    config::Look,
    desktop::{Action, OutputId, Placement, Role},
    dwindle::{Direction, WindowId},
    geom::{IRect, Rect},
    stage::{Swipe, rubber, unrubber},
};
use smithay::{
    backend::input::ButtonState,
    utils::{Logical, Point},
};

use crate::state::Jelly;

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
/// The pointer moves this far before a press becomes a drag.
const SLOP: f64 = 6.0;
/// A dragged tile gets this much smaller, to see where it goes.
const CARRIED: f32 = 0.55;
/// Touchpad distance for a whole workspace, and for opening the overview.
const SIDEWAYS: f64 = 480.0;
const ZOOM: f64 = 300.0;
/// How fast the fingers go is told by the reports of this many
/// microseconds before they lift.
const RECENT: u64 = 100_000;
/// Letting go, the fingers count as this many seconds further on, at their
/// speed, and the move is done if that is past half way. A slow drag decides
/// by where it is; a flick of a fifth of a workspace in 50 ms goes.
const COAST: f64 = 0.2;
/// How far, in workspaces or in the way to the overview, fingers can pull
/// past where there is anything to go to.
const GIVE: f32 = 0.3;
const ZOOM_GIVE: f32 = 0.08;

/// What the pointer does with a window.
pub struct Drag {
    window: WindowId,
    from: Point<f64, Logical>,
    /// Where the window was on screen.
    rect: Rect,
    kind: Kind,
    started: bool,
    /// The pointer moved since the last frame.
    moved: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Float,
    Tile,
    /// With the edges that move.
    Resize([Option<(Direction, i32)>; 2], IRect),
}

/// Three fingers on the touchpad.
#[derive(Default)]
pub struct Fingers {
    /// From where the picture was when they started, in touchpad units.
    moved: Point<f64, Logical>,
    /// The last reports: when, in microseconds, and how far.
    recent: Vec<(u64, Point<f64, Logical>)>,
    sideways: Option<bool>,
}

impl Fingers {
    /// When they last moved, in microseconds.
    pub fn time(&self) -> u64 {
        self.recent.last().map_or(0, |(time, _)| *time)
    }

    /// How fast they went at `now`, in touchpad units per second. Still for
    /// a while before lifting, they did not go anywhere.
    fn speed(&self, now: u64) -> Point<f64, Logical> {
        let recent: Vec<_> =
            self.recent.iter().filter(|(time, _)| now.saturating_sub(*time) <= RECENT).collect();
        let span = match (recent.first(), recent.last()) {
            (Some(first), Some(last)) => last.0.saturating_sub(first.0) as f64 / 1e6,
            _ => 0.0,
        };
        if span <= 0.0 {
            return Point::default();
        }
        // Each report is the way since the one before it.
        let way = recent[1..].iter().fold(Point::default(), |way, (_, by)| way + *by);
        (way.x / span, way.y / span).into()
    }
}

fn contains(rect: IRect, at: Point<f64, Logical>) -> bool {
    let (x, y) = (at.x as i32, at.y as i32);
    x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom()
}

fn float(rect: IRect) -> Rect {
    Rect { x: rect.x as f32, y: rect.y as f32, w: rect.w as f32, h: rect.h as f32 }
}

impl Jelly {
    pub fn set_overview(&mut self, on: bool) {
        if on {
            self.desktop.apply(&Action::Dismiss);
            self.resizing = false;
        }
        self.drag = None;
        self.stage.hold(None);
        self.stage.set_overview(on);
        self.refresh();
    }

    /// Every window that can be seen: in the overview also those of other
    /// workspaces.
    pub fn seen_places(&self) -> Vec<Placement> {
        if !self.stage.overview() {
            return self.placements.clone();
        }
        let on = |output: OutputId| {
            let numbers = self.desktop.numbers(output).into_iter();
            numbers.flat_map(move |number| self.desktop.placements_on(output, number))
        };
        self.screens.iter().flat_map(|screen| on(screen.id)).collect()
    }

    /// The workspace at a point of the overview.
    fn cell_at(&self, at: Point<f64, Logical>) -> Option<(OutputId, u8, IRect)> {
        let screen = self.screen_at(at)?;
        let cells = self.stage.cells(&self.desktop, screen.id);
        cells
            .into_iter()
            .find(|(_, cell)| contains(*cell, at))
            .map(|(n, cell)| (screen.id, n, cell))
    }

    /// The window at a point of the overview.
    fn window_in_overview(&self, at: Point<f64, Logical>) -> Option<WindowId> {
        let (output, number, cell) = self.cell_at(at)?;
        let (area, _) = self.desktop.areas(output)?;
        let zoom = f64::from(area.w) / f64::from(cell.w.max(1));
        let at = Point::from((
            f64::from(area.x) + (at.x - f64::from(cell.x)) * zoom,
            f64::from(area.y) + (at.y - f64::from(cell.y)) * zoom,
        ));
        let places = self.desktop.placements_on(output, number);
        places.iter().rev().find(|p| contains(p.rect, at)).map(|p| p.window)
    }

    /// In the overview the workspace under the pointer is the chosen one,
    /// as arrow keys choose it, so leaving goes there without a guess.
    pub fn hover_in_overview(&mut self, at: Point<f64, Logical>) {
        // Not while a button is held: a drag would choose cells on its way.
        if !self.stage.overview() || self.drag.is_some() {
            return;
        }
        let Some((output, number, _)) = self.cell_at(at) else { return };
        let current = self.desktop.current_output();
        if current == Some(output) && self.desktop.active_workspace(output) == Some(number) {
            return;
        }
        self.desktop.focus_output(output);
        self.desktop.apply(&Action::Workspace(number));
        self.refresh();
    }

    /// The cell a dragged window would land in.
    pub fn drop_cell(&self) -> Option<(OutputId, u8)> {
        self.drag.as_ref().filter(|drag| drag.started && self.stage.overview())?;
        let (output, number, _) = self.cell_at(self.pointer.current_location())?;
        Some((output, number))
    }

    /// Keys in the overview. `true` if the action is done.
    pub fn act_in_overview(&mut self, action: &Action) -> bool {
        let Some(output) = self.desktop.current_output() else { return false };
        match action {
            Action::Focus(dir) | Action::Move(dir) => {
                if let Some(next) = self.next_cell(output, *dir) {
                    if matches!(action, Action::Move(_)) {
                        self.desktop.apply(&Action::SendToWorkspace(next));
                    }
                    self.desktop.apply(&Action::Workspace(next));
                }
                self.refresh();
                true
            }
            Action::Workspace(_) | Action::Deck => {
                self.set_overview(false);
                false
            }
            _ => false,
        }
    }

    /// The closest cell in a direction.
    fn next_cell(&self, output: OutputId, dir: Direction) -> Option<u8> {
        let active = self.desktop.active_workspace(output)?;
        let cells = self.stage.cells(&self.desktop, output);
        let middle = |cell: &IRect| (cell.x + cell.w / 2, cell.y + cell.h / 2);
        let (x, y) = cells.iter().find(|(n, _)| *n == active).map(|(_, cell)| middle(cell))?;
        let others = cells.iter().filter_map(|(number, cell)| {
            let (dx, dy) = (middle(cell).0 - x, middle(cell).1 - y);
            let (along, across) = match dir {
                Direction::Left => (-dx, dy),
                Direction::Right => (dx, dy),
                Direction::Up => (-dy, dx),
                Direction::Down => (dy, dx),
            };
            (along > 0).then_some((along.abs() + 2 * across.abs(), *number))
        });
        others.min().map(|(_, number)| number)
    }

    // Pointer

    /// Takes a button press that is not for apps. Returns whether it did.
    pub fn press(&mut self, button: u32, state: ButtonState) -> bool {
        let at = self.pointer.current_location();
        if state == ButtonState::Released {
            let was = self.drag.is_some();
            self.drop_window();
            return was || self.stage.overview();
        }
        if self.drag.is_some() {
            return true;
        }
        let over_panel = self.under(at).layer.is_some();
        if self.stage.overview() && !over_panel {
            if let Some(id) = self.window_in_overview(at).filter(|_| button == LEFT) {
                self.desktop.focus_window(id);
                self.start_drag(id, Kind::Tile, at);
                self.refresh();
            } else if let Some((output, number, _)) = self.cell_at(at) {
                self.desktop.focus_output(output);
                self.desktop.apply(&Action::Workspace(number));
                self.set_overview(false);
            } else {
                self.set_overview(false);
            }
            return true;
        }
        let with_super = self.keyboard.modifier_state().logo && !over_panel;
        let Some(id) = self.under(at).window.filter(|_| with_super && button <= RIGHT) else {
            return false;
        };
        self.desktop.focus_window(id);
        self.refresh();
        let Some(place) = self.placements.iter().find(|p| p.window == id).copied() else {
            return true;
        };
        let kind = match (button, place.role) {
            (_, Role::Fullscreen) => return true,
            (RIGHT, role) => {
                let rect = place.rect;
                let right = at.x as i32 > rect.x + rect.w / 2;
                let down = at.y as i32 > rect.y + rect.h / 2;
                let side = if right {
                    (Direction::Right, rect.right())
                } else {
                    (Direction::Left, rect.x)
                };
                let other = if right {
                    (Direction::Left, rect.x)
                } else {
                    (Direction::Right, rect.right())
                };
                let end =
                    if down { (Direction::Down, rect.bottom()) } else { (Direction::Up, rect.y) };
                let start =
                    if down { (Direction::Up, rect.y) } else { (Direction::Down, rect.bottom()) };
                let edges = [(side, other), (end, start)].map(|(near, far)| {
                    if role != Role::Tile {
                        return Some(near);
                    }
                    // At the edge of the screen the other side moves.
                    [near, far].into_iter().find(|(dir, to)| self.desktop.pull_focused(*dir, *to))
                });
                Kind::Resize(edges, rect)
            }
            (_, Role::Tile) => Kind::Tile,
            _ => Kind::Float,
        };
        self.start_drag(id, kind, at);
        true
    }

    fn start_drag(&mut self, window: WindowId, kind: Kind, from: Point<f64, Logical>) {
        let shown = self.screens.iter().find_map(|screen| {
            let mut shown = self.stage.picture(&self.desktop, screen.id).into_iter();
            shown.find(|s| s.window == window)
        });
        let place = self.placements.iter().find(|p| p.window == window).map(|p| float(p.rect));
        // Floating windows go by the layout, which they change as they move.
        let rect = if kind == Kind::Tile { shown.map(|s| s.rect).or(place) } else { place };
        let Some(rect) = rect else { return };
        self.drag = Some(Drag { window, from, rect, kind, started: false, moved: false });
    }

    /// Notes that the pointer moved. [`Jelly::follow_pointer`] does the rest
    /// once per frame, however fast the mouse reports.
    pub fn drag_moved(&mut self) {
        if let Some(drag) = &mut self.drag {
            drag.moved = true;
        }
    }

    pub fn follow_pointer(&mut self) {
        let at = self.pointer.current_location();
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.moved) else { return };
        drag.moved = false;
        let by = at - drag.from;
        drag.started |= by.x.hypot(by.y) > SLOP;
        if !drag.started {
            return;
        }
        let (window, rect, kind, from) = (drag.window, drag.rect, drag.kind, drag.from);
        if self.desktop.focused() != Some(window) {
            // It closed, or something else came up.
            self.drag = None;
            self.stage.hold(None);
            return self.refresh();
        }
        let (dx, dy) = (by.x.round() as i32, by.y.round() as i32);
        match kind {
            Kind::Float => {
                let (x, y) = (rect.x as i32 + dx, rect.y as i32 + dy);
                let to = IRect { x, y, w: rect.w as i32, h: rect.h as i32 };
                self.desktop.place_focused(to);
                // Screen edges keep it inside.
                let places = self.desktop.placements();
                let place = places.iter().find(|p| p.window == window);
                self.stage.hold(place.map(|p| (window, float(p.rect))));
            }
            Kind::Tile => {
                // Smaller, around the point where the pointer took it.
                let by = if self.stage.overview() { 0.9 } else { CARRIED };
                let part = |at: f64, start: f32| (at as f32 - start) * by;
                let to = Rect {
                    x: at.x as f32 - part(from.x, rect.x),
                    y: at.y as f32 - part(from.y, rect.y),
                    w: rect.w * by,
                    h: rect.h * by,
                };
                self.stage.hold(Some((window, to)));
            }
            Kind::Resize(edges, start) => {
                let mut rect = start;
                let tile =
                    self.placements.iter().any(|p| p.window == window && p.role == Role::Tile);
                for (dir, edge) in edges.into_iter().flatten() {
                    let to = edge
                        + if matches!(dir, Direction::Left | Direction::Right) { dx } else { dy };
                    if tile {
                        self.desktop.pull_focused(dir, to);
                        continue;
                    }
                    const LEAST: i32 = 80;
                    match dir {
                        Direction::Right => rect.w = (to - rect.x).max(LEAST),
                        Direction::Down => rect.h = (to - rect.y).max(LEAST),
                        Direction::Left => {
                            rect.x = to.min(start.right() - LEAST);
                            rect.w = start.right() - rect.x;
                        }
                        Direction::Up => {
                            rect.y = to.min(start.bottom() - LEAST);
                            rect.h = start.bottom() - rect.y;
                        }
                    }
                }
                if !tile {
                    self.desktop.place_focused(rect);
                }
            }
        }
        self.refresh();
    }

    /// A window is moved by the pointer, on the desktop itself.
    pub fn dragged_window(&self) -> Option<WindowId> {
        let moves = |drag: &Drag| drag.started && !matches!(drag.kind, Kind::Resize(..));
        let drag = self.drag.as_ref().filter(|drag| moves(drag) && !self.stage.overview());
        drag.map(|drag| drag.window)
    }

    fn drop_window(&mut self) {
        self.follow_pointer();
        let Some(drag) = self.drag.take() else { return };
        self.stage.hold(None);
        let at = self.pointer.current_location();
        let overview = self.stage.overview();
        let moves = drag.started && !overview && !matches!(drag.kind, Kind::Resize(..));
        // Let go on a workspace's number it goes there; on the island it
        // floats, or is a tile again.
        if moves && let Some((output, number)) = self.number_at(at) {
            self.desktop.send(drag.window, output, number);
            return self.refresh();
        }
        if moves && self.island_at(at) {
            self.desktop.focus_window(drag.window);
            self.desktop.apply(&Action::Float);
            return self.refresh();
        }
        if !drag.started {
            if overview {
                self.set_overview(false);
            }
            return;
        }
        if drag.kind == Kind::Tile {
            let target = if overview {
                self.cell_at(at).map(|(output, number, _)| (output, number))
            } else {
                let screen = self.screen_at(at).map(|screen| screen.id);
                screen.and_then(|id| Some((id, self.desktop.active_workspace(id)?)))
            };
            if let Some((output, number)) = target
                && !self.desktop.send(drag.window, output, number)
            {
                let on = if overview {
                    self.window_in_overview(at)
                } else {
                    let mut places = self.placements.iter().rev();
                    places.find(|p| contains(p.rect, at)).map(|p| p.window)
                };
                on.map(|on| self.desktop.swap(drag.window, on));
            }
            if !overview {
                self.desktop.focus_window(drag.window);
            }
        }
        self.refresh();
    }

    // Fingers

    /// Three fingers came down on the touchpad.
    pub fn swipe_began(&mut self) {
        self.fingers = Some(Fingers::default());
    }

    /// The fingers moved by `by` at `time`, in microseconds.
    pub fn swipe_moved(&mut self, by: Point<f64, Logical>, time: u64) {
        let Some(output) = self.desktop.current_output() else { return };
        // Gone since they came down, as for a lock: the rest is nobody's.
        let Some(fingers) = &mut self.fingers else { return };
        fingers.moved += by;
        fingers.recent.retain(|(at, _)| time.saturating_sub(*at) <= RECENT);
        fingers.recent.push((time, by));
        let moved = fingers.moved;
        if fingers.sideways.is_none() && moved.x.hypot(moved.y) > SLOP {
            let sideways = moved.x.abs() > moved.y.abs();
            if !sideways {
                self.desktop.apply(&Action::Dismiss);
            }
            // From where the picture is, though it may still be on its way.
            let (lo, hi, d) = self.swipe_range(output, sideways);
            let now = self.stage.swipe_now(&self.desktop, output, sideways);
            let from = f64::from(unrubber(now, lo, hi, d));
            let Some(fingers) = &mut self.fingers else { return };
            fingers.sideways = Some(sideways);
            if sideways {
                fingers.moved.x -= from * SIDEWAYS;
            } else {
                fingers.moved.y -= from * ZOOM;
            }
        }
        let Some(fingers) = &self.fingers else { return };
        let (sideways, moved) = (fingers.sideways, fingers.moved);
        let swipe = match sideways {
            None => return,
            Some(true) if self.stage.overview() => return,
            Some(sideways) => {
                let (lo, hi, d) = self.swipe_range(output, sideways);
                let shown = rubber(swipe_share(moved, sideways) as f32, lo, hi, d);
                if sideways { Swipe::Sideways(output, shown) } else { Swipe::Zoom(shown) }
            }
        };
        // Without animations only the result shows.
        if self.config.look != Look::Minimal {
            self.stage.set_swipe(Some(swipe));
            // Touchpads report many times a frame: refreshed once per frame.
            self.swiped = true;
            self.queue_redraw();
        }
    }

    /// Where a swipe can go without pulling against nothing: one workspace
    /// to each side that has one, or from the normal picture to the
    /// overview. And how far past that it gives.
    fn swipe_range(&self, output: OutputId, sideways: bool) -> (f32, f32, f32) {
        if !sideways {
            return (0.0, 1.0, ZOOM_GIVE);
        }
        let to = |next: bool| f32::from(u8::from(self.workspace_beside(output, next).is_some()));
        (-to(false), to(true), GIVE)
    }

    /// The fingers lifted at `time`, in microseconds, or the touchpad gave
    /// up on them (`cancelled`).
    pub fn swipe_ended(&mut self, cancelled: bool, time: u64) {
        let Some(fingers) = self.fingers.take() else { return };
        self.stage.set_swipe(None);
        let output = self.desktop.current_output().filter(|_| !cancelled);
        let (Some(sideways), Some(output)) = (fingers.sideways, output) else {
            return self.refresh();
        };
        if sideways && self.stage.overview() {
            return self.refresh();
        }
        let share = swipe_share(fingers.moved, sideways);
        let rate = swipe_share(fingers.speed(time), sideways);
        // The speed of what shows, which past the ends is less.
        let (lo, hi, d) = self.swipe_range(output, sideways);
        let shown = |share: f64| f64::from(rubber(share as f32, lo, hi, d));
        let shown_rate = ((shown(share + rate * 0.001) - shown(share)) / 0.001) as f32;
        let projected = share + rate * COAST;
        if sideways {
            if projected.abs() > 0.5
                && let Some(number) = self.workspace_beside(output, projected > 0.0)
            {
                self.desktop.apply(&Action::Workspace(number));
            }
            self.stage.fling(Swipe::Sideways(output, shown_rate));
            return self.refresh();
        }
        let on = projected > 0.5;
        self.stage.fling(Swipe::Zoom(shown_rate));
        self.set_overview(on);
    }

    /// The workspace a swipe leads to. After the last one comes an empty one.
    fn workspace_beside(&self, output: OutputId, next: bool) -> Option<u8> {
        let active = self.desktop.active_workspace(output)?;
        let numbers = self.desktop.numbers(output);
        let at = numbers.iter().position(|n| *n == active)?;
        if !next {
            return at.checked_sub(1).map(|at| numbers[at]);
        }
        let empty = self.desktop.placements_on(output, active).is_empty();
        let fresh = || (!empty && active < 99).then_some(active + 1);
        numbers.get(at + 1).copied().or_else(fresh)
    }
}

/// How far fingers moved, in workspaces towards the next one or in the way
/// to the overview: the units of [`Swipe`].
fn swipe_share(moved: Point<f64, Logical>, sideways: bool) -> f64 {
    if sideways { -moved.x / SIDEWAYS } else { -moved.y / ZOOM }
}
