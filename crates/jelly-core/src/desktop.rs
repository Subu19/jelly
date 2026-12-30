//! The whole desktop as plain data: monitors, workspaces, tiles, floating
//! windows, the deck and focus. Actions go in, window placements come out.

use std::collections::HashMap;

use crate::dwindle::{Direction, Dwindle, WindowId};
use crate::geom::{IRect, Rect};
use crate::stack::Stack;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u64);

/// Written as text in the config and in messages, for example `focus left`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Action {
    Focus(Direction),
    Move(Direction),
    Resize(Direction),
    /// Switches between tiles and floating windows.
    FocusLayer,
    /// The next window of the workspace, one after the other.
    FocusNext,
    Close,
    Workspace(u8),
    /// The next workspace with windows.
    WorkspaceNext,
    SendToWorkspace(u8),
    Fullscreen,
    Float,
    /// Turns the split the focused tile is in.
    TurnSplit,
    /// Shows the deck, or brings up its next card.
    Deck,
    /// Puts the focused window into the deck, or takes the top card out.
    DeckMove,
    StackNext,
    StackPrev,
    StackInto,
    StackOut,
    /// Puts away what is open over the tiles.
    Dismiss,
    Terminal,
    Settings,
    /// The files sheet.
    Files,
    Launcher,
    Power,
    /// Shows all workspaces at once, and back.
    Overview,
    /// Plain keys resize until Enter.
    ResizeMode,
    /// Shows the list of keys.
    Keys,
    Screenshot,
    /// Lets the user choose a part.
    ScreenshotArea,
    /// Of the window in use.
    ScreenshotWindow,
    Lock,
    /// What was copied before.
    Clipboard,
    Emoji,
    Wifi,
    Bluetooth,
    Sound,
    /// Earlier notifications.
    Notices,
    Adjust(Adjust),
    Spawn(String),
    Quit,
    /// Starts Jelly again, as the new version after an update. Open apps
    /// are asked to close first, and come back after.
    Restart,
    /// Starts the shell again, as the new version after an update, without
    /// a blink of the bar; apps go on.
    ReloadShell,
}

/// Keys for sound, light and music.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Adjust {
    Louder,
    Quieter,
    Mute,
    MicMute,
    Brighter,
    Darker,
    PlayPause,
    NextTrack,
    PreviousTrack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Tile,
    /// The title strip of a window further down in a stacked tile.
    StackEdge {
        depth: u8,
    },
    Float,
    DeckCard,
    /// A card further down in the deck, see [`card_behind`].
    DeckEdge {
        depth: u8,
    },
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub window: WindowId,
    pub output: OutputId,
    pub rect: IRect,
    pub role: Role,
}

impl Adjust {
    /// A command that does it, for when the shell is not there to do it.
    pub fn command(self) -> &'static str {
        match self {
            Adjust::Louder => "wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+",
            Adjust::Quieter => "wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-",
            Adjust::Mute => "wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle",
            Adjust::MicMute => "wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle",
            Adjust::Brighter => "brightnessctl set 5%+",
            // Never all the way to black.
            Adjust::Darker => "brightnessctl --min-value=1 set 5%-",
            Adjust::PlayPause => "playerctl play-pause",
            Adjust::NextTrack => "playerctl next",
            Adjust::PreviousTrack => "playerctl previous",
        }
    }
}

impl Placement {
    /// Not just a title strip.
    pub fn drawn_in_full(&self) -> bool {
        !matches!(self.role, Role::StackEdge { .. } | Role::DeckEdge { .. })
    }
}

/// Whether an app is told it can stop drawing: its window is not placed, only
/// its title strip shows, or nothing can be seen (locked, screens off).
pub fn suspended(place: Option<&Placement>, unseen: bool) -> bool {
    unseen || !place.is_some_and(Placement::drawn_in_full)
}

#[derive(Clone, Copy, Debug)]
pub struct NewWindow {
    pub id: WindowId,
    pub parent: Option<WindowId>,
    /// The size the app asks for, used while it floats.
    pub size_hint: Option<(i32, i32)>,
    /// The largest size the app will draw, 0 where it has no limit. One that
    /// cannot fill its monitor floats.
    pub max_size: (i32, i32),
    /// Dialogs float and stay with their parent.
    pub dialog: bool,
    /// A rule says it floats, like games.
    pub float: bool,
}

/// Height of the title strip of a stacked window.
pub const EDGE: i32 = 28;
const MAX_EDGES: i32 = 2;
/// Moving and resizing floating windows goes in steps of this many pixels.
const STEP: i32 = 40;
/// Tiles resize by this share of the split they belong to.
const TILE_STEP: f32 = 0.03;
/// Decides what fits while no monitor is connected.
const NO_SCREEN: IRect = IRect { x: 0, y: 0, w: 1920, h: 1080 };

#[derive(Clone, Debug)]
struct Window {
    parent: Option<WindowId>,
    size_hint: Option<(i32, i32)>,
    /// Dialogs know their size. Other windows get ours when they float.
    own_size: bool,
    /// Where it floats, relative to the usable area. `None`: the default.
    rect: Option<IRect>,
}

#[derive(Clone, Debug)]
struct Output {
    id: OutputId,
    name: String,
    area: IRect,
    /// `area` without bars.
    usable: IRect,
    /// Number of the workspace on screen.
    active: u8,
}

#[derive(Clone, Debug)]
struct Workspace {
    /// The monitor and number it belongs to, where it returns on replug.
    home: (String, u8),
    /// Where it is now. `None`: waiting for a monitor.
    at: Option<(OutputId, u8)>,
    layout: Dwindle,
    /// What each tile in `layout` holds. The keys are made up, not windows.
    tiles: HashMap<WindowId, Stack>,
    /// Bottom to top.
    floats: Vec<WindowId>,
    fullscreen: Option<WindowId>,
    /// Every window of this workspace, the last focused one at the end.
    history: Vec<WindowId>,
}

impl Workspace {
    fn new(home: (String, u8), at: Option<(OutputId, u8)>) -> Self {
        Workspace {
            home,
            at,
            layout: Dwindle::new(),
            tiles: HashMap::new(),
            floats: Vec::new(),
            fullscreen: None,
            history: Vec::new(),
        }
    }

    fn tile_of(&self, id: WindowId) -> Option<WindowId> {
        self.tiles.iter().find(|(_, stack)| stack.contains(id)).map(|(key, _)| *key)
    }

    /// The last focused tile.
    fn current_tile(&self) -> Option<WindowId> {
        self.history.iter().rev().find_map(|id| self.tile_of(*id))
    }

    fn remove(&mut self, id: WindowId) {
        self.history.retain(|w| *w != id);
        self.floats.retain(|w| *w != id);
        self.fullscreen = self.fullscreen.filter(|w| *w != id);
        let Some(key) = self.tile_of(id) else { return };
        let stack = self.tiles.get_mut(&key).expect("tile_of returns existing tiles");
        stack.remove(id);
        if stack.is_empty() {
            self.tiles.remove(&key);
            self.layout.remove(key);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Desktop {
    gap: i32,
    windows: HashMap<WindowId, Window>,
    outputs: Vec<Output>,
    /// The monitor with focus.
    current: Option<OutputId>,
    /// Only workspaces with windows.
    workspaces: Vec<Workspace>,
    /// The workspace last looked at, by its home.
    last: (String, u8),
    /// The workspace shown on each monitor when it was unplugged.
    remembered: HashMap<String, u8>,
    deck: Stack,
    deck_open: bool,
    /// The card that covers its monitor while it is in front of the deck.
    deck_full: Option<WindowId>,
    /// Cards and their dialogs, the last focused one at the end.
    deck_history: Vec<WindowId>,
    next_tile: u64,
}

/// Whether `id` is `root`, its dialog, a dialog of that, and so on.
fn belongs_to(windows: &HashMap<WindowId, Window>, id: WindowId, root: WindowId) -> bool {
    let mut at = Some(id);
    while let Some(w) = at {
        if w == root {
            return true;
        }
        at = windows.get(&w).and_then(|w| w.parent);
    }
    false
}

fn to_end(list: &mut Vec<WindowId>, id: WindowId) {
    list.retain(|w| *w != id);
    list.push(id);
}

fn inset(area: IRect, by: i32) -> IRect {
    IRect {
        x: area.x + by,
        y: area.y + by,
        w: (area.w - 2 * by).max(1),
        h: (area.h - 2 * by).max(1),
    }
}

/// Fits `rect`, relative to `area`, into it.
fn fit(rect: IRect, area: IRect) -> IRect {
    let (w, h) = (rect.w.clamp(1, area.w.max(1)), rect.h.clamp(1, area.h.max(1)));
    IRect {
        x: area.x + rect.x.clamp(0, (area.w - w).max(0)),
        y: area.y + rect.y.clamp(0, (area.h - h).max(0)),
        w,
        h,
    }
}

/// 16:9, a little over half the screen wide, as in a film.
fn float_size(usable: IRect) -> (i32, i32) {
    let w = usable.w * 55 / 100;
    if w * 9 / 16 <= usable.h * 8 / 10 {
        (w, w * 9 / 16)
    } else {
        let h = usable.h * 8 / 10;
        (h * 16 / 9, h)
    }
}

/// Tall and thin, as a strip of tools is and a question never.
fn is_strip((w, h): (i32, i32)) -> bool {
    w * 4 < h
}

fn centered((w, h): (i32, i32), area: IRect) -> IRect {
    let (w, h) = (w.min(area.w), h.min(area.h));
    IRect { x: (area.w - w) / 2, y: (area.h - h) / 2, w, h }
}

/// The title strips above `top`, the furthest one first.
fn edges(top: IRect, behind: Vec<WindowId>) -> impl Iterator<Item = (WindowId, IRect, u8)> {
    behind.into_iter().enumerate().rev().map(move |(at, id)| {
        let depth = at as i32 + 1;
        let w = (top.w * (20 - depth) / 20).max(1);
        let rect = IRect { x: top.x + (top.w - w) / 2, y: top.y - depth * EDGE, w, h: EDGE };
        (id, rect, depth as u8)
    })
}

/// Where the card `depth` places down in the deck lies: the card in front,
/// smaller about its centre, raised so its top shows above that card.
/// Whether a monitor's wallpaper lies bare enough to be worth playing: no
/// window on it, or only floating ones, none nearly as big as the monitor.
/// A tile, a card or a fullscreen window covers it. `places` are those on
/// the monitor of `area`.
pub fn shows_wall(area: IRect, places: &[&Placement]) -> bool {
    let size = |r: IRect| i64::from(r.w.max(0)) * i64::from(r.h.max(0));
    places.iter().all(|p| p.role == Role::Float && size(p.rect) * 5 < size(area) * 4)
}

pub fn card_behind(front: Rect, depth: f32) -> Rect {
    let by = 1.0 - 0.05 * depth;
    let (w, h) = (front.w * by, front.h * by);
    Rect { x: front.x + (front.w - w) / 2.0, y: front.y - depth * EDGE as f32, w, h }
}

impl Desktop {
    pub fn new(gap: i32) -> Self {
        Desktop {
            gap,
            windows: HashMap::new(),
            outputs: Vec::new(),
            current: None,
            workspaces: Vec::new(),
            last: (String::new(), 1),
            remembered: HashMap::new(),
            deck: Stack::default(),
            deck_open: false,
            deck_full: None,
            deck_history: Vec::new(),
            next_tile: 0,
        }
    }

    pub fn set_gap(&mut self, gap: i32) {
        self.gap = gap;
    }

    // Monitors

    pub fn output_added(&mut self, id: OutputId, name: &str, area: IRect) {
        if self.output(id).is_some() {
            return self.output_changed(id, area);
        }
        let first = self.outputs.is_empty();
        self.outputs.push(Output { id, name: name.into(), area, usable: area, active: 1 });
        for ws in self.workspaces.iter_mut().filter(|ws| ws.home.0 == name) {
            ws.at = Some((id, ws.home.1));
        }
        for at in 0..self.workspaces.len() {
            if self.workspaces[at].at.is_none() {
                self.adopt(at, id);
            }
        }
        let last = self.workspaces.iter().find(|ws| first && ws.home == self.last);
        let active = last
            .and_then(|ws| ws.at)
            .map(|(_, number)| number)
            .or_else(|| self.remembered.get(name).copied())
            .or_else(|| self.lowest(id))
            .unwrap_or(1);
        // Monitors that lost the workspace they were showing pick another.
        for at in 0..self.outputs.len() {
            let Output { id: other, active: number, .. } = self.outputs[at];
            if other == id {
                self.outputs[at].active = active;
            } else if self.find(other, number).is_none() {
                self.outputs[at].active = self.lowest(other).unwrap_or(number);
            }
        }
        self.current = self.current.or(Some(id));
    }

    /// Also makes the whole area usable again, see [`Desktop::set_usable`].
    pub fn output_changed(&mut self, id: OutputId, area: IRect) {
        if let Some(output) = self.outputs.iter_mut().find(|o| o.id == id) {
            (output.area, output.usable) = (area, area);
        }
    }

    /// Leaves out the space that bars take.
    pub fn set_usable(&mut self, id: OutputId, usable: IRect) {
        if let Some(output) = self.outputs.iter_mut().find(|o| o.id == id) {
            output.usable = usable;
        }
    }

    /// Its workspaces move to another monitor, or wait if there is none.
    pub fn output_removed(&mut self, id: OutputId) {
        let Some(at) = self.outputs.iter().position(|o| o.id == id) else { return };
        let output = self.outputs.remove(at);
        if self.current == Some(id) {
            let home = self.find(id, output.active).map(|at| self.workspaces[at].home.clone());
            self.last = home.unwrap_or((output.name.clone(), output.active));
            self.current = self.outputs.first().map(|o| o.id);
        }
        self.remembered.insert(output.name, output.active);
        for at in 0..self.workspaces.len() {
            if self.workspaces[at].at.is_some_and(|(o, _)| o == id) {
                self.workspaces[at].at = None;
                if let Some(target) = self.current {
                    self.adopt(at, target);
                }
            }
        }
    }

    /// Puts a workspace on a monitor, under its own number if that is free.
    fn adopt(&mut self, at: usize, output: OutputId) {
        let wanted = self.workspaces[at].home.1;
        let number = std::iter::once(wanted)
            .chain(1..=u8::MAX)
            .find(|n| self.find(output, *n).is_none())
            .unwrap_or(u8::MAX);
        let name = self.output(output).map(|o| o.name.clone()).unwrap_or_default();
        let ws = &mut self.workspaces[at];
        ws.at = Some((output, number));
        if ws.home.0.is_empty() {
            ws.home = (name, number);
        }
    }

    fn output(&self, id: OutputId) -> Option<&Output> {
        self.outputs.iter().find(|o| o.id == id)
    }

    fn lowest(&self, output: OutputId) -> Option<u8> {
        let on_it = self.workspaces.iter().filter_map(|ws| ws.at).filter(|(o, _)| *o == output);
        on_it.map(|(_, number)| number).min()
    }

    fn output_towards(&self, dir: Direction) -> Option<OutputId> {
        let from = self.output(self.current?)?.area;
        let distance = |to: &IRect| match dir {
            Direction::Left => from.x - to.right(),
            Direction::Right => to.x - from.right(),
            Direction::Up => from.y - to.bottom(),
            Direction::Down => to.y - from.bottom(),
        };
        let others = self.outputs.iter().filter(|o| Some(o.id) != self.current);
        others.filter(|o| distance(&o.area) >= 0).min_by_key(|o| distance(&o.area)).map(|o| o.id)
    }

    // Workspaces

    fn find(&self, output: OutputId, number: u8) -> Option<usize> {
        self.workspaces.iter().position(|ws| ws.at == Some((output, number)))
    }

    /// Finds or makes a workspace.
    fn workspace(&mut self, output: OutputId, number: u8) -> usize {
        self.find(output, number).unwrap_or_else(|| {
            let name = self.output(output).map(|o| o.name.clone()).unwrap_or_default();
            self.workspaces.push(Workspace::new((name, number), Some((output, number))));
            self.workspaces.len() - 1
        })
    }

    /// The workspace with focus, if it has windows.
    fn active(&self) -> Option<usize> {
        let output = self.output(self.current?)?;
        self.find(output.id, output.active)
    }

    /// Like [`Desktop::active`], but makes it. Without a monitor it is the
    /// last one looked at.
    fn active_or_new(&mut self) -> usize {
        if let Some(output) = self.current.and_then(|id| self.output(id)) {
            let (id, number) = (output.id, output.active);
            return self.workspace(id, number);
        }
        self.workspaces.iter().position(|ws| ws.home == self.last).unwrap_or_else(|| {
            self.workspaces.push(Workspace::new(self.last.clone(), None));
            self.workspaces.len() - 1
        })
    }

    fn usable(&self, at: usize) -> IRect {
        let output = self.workspaces[at].at.and_then(|(id, _)| self.output(id));
        output.map_or(NO_SCREEN, |o| o.usable)
    }

    fn on_screen(&self, at: usize) -> bool {
        let place = self.workspaces[at].at;
        place.is_some_and(|(id, number)| self.output(id).is_some_and(|o| o.active == number))
    }

    fn workspace_of(&self, id: WindowId) -> Option<usize> {
        self.workspaces.iter().position(|ws| ws.history.contains(&id))
    }

    // Windows

    pub fn open(&mut self, window: NewWindow) {
        let NewWindow { id, parent, size_hint, max_size, dialog, float } = window;
        if self.windows.contains_key(&id) {
            return;
        }
        let parent = parent.filter(|p| self.windows.contains_key(p));
        let size_hint = size_hint.filter(|(w, h)| *w > 0 && *h > 0);
        self.windows.insert(id, Window { parent, size_hint, own_size: false, rect: None });
        if dialog && parent.is_some_and(|p| self.deck_history.contains(&p)) {
            if let Some(window) = self.windows.get_mut(&id) {
                window.own_size = true;
            }
            self.deck_history.push(id);
            return;
        }
        let at = parent.filter(|_| dialog).and_then(|p| self.workspace_of(p));
        let at = at.unwrap_or_else(|| self.active_or_new());
        if self.workspaces[at].at.is_none() || self.on_screen(at) {
            self.deck_open = false;
        }
        let (usable, (w, h)) = (self.usable(at), max_size);
        let small = (w > 0 && w < usable.w) || (h > 0 && h < usable.h);
        let afloat = dialog || float || small;
        // One that floats from the start comes at the size it chose, like a
        // dialog. A tile set afloat later has no size of its own to go by.
        if let Some(window) = self.windows.get_mut(&id) {
            window.own_size = afloat;
        }
        self.attach(at, id, afloat);
    }

    /// Gives a strip of tools that opened before its window to that window.
    /// `of` is a window of the same app that just opened.
    pub fn give_strip(&mut self, id: WindowId, of: WindowId) {
        let (Some(strip), Some(window)) = (self.windows.get(&id), self.windows.get(&of)) else {
            return;
        };
        let tools = |w: &Window| w.own_size && w.size_hint.is_some_and(is_strip);
        // The new window has no parent of its own, so there can be no circle.
        if id != of && tools(strip) && !tools(window) && strip.parent.or(window.parent).is_none() {
            self.windows.entry(id).and_modify(|w| w.parent = Some(of));
        }
    }

    pub fn close(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else { return };
        let parent = window.parent;
        for child in self.windows.values_mut().filter(|w| w.parent == Some(id)) {
            child.parent = parent;
        }
        self.windows.remove(&id);
        self.detach(id);
        self.tidy();
    }

    /// Focuses a window wherever it is and brings it into view.
    pub fn focus_window(&mut self, id: WindowId) {
        if let Some(card) = self.card_of(id).filter(|_| self.deck_history.contains(&id)) {
            if self.deck.top() != Some(card) {
                self.deck_full = None;
            }
            self.deck.raise(card);
            to_end(&mut self.deck_history, id);
            self.deck_open = true;
            return;
        }
        let Some(at) = self.workspace_of(id) else { return };
        self.deck_open = false;
        if let Some((output, number)) = self.workspaces[at].at {
            self.current = Some(output);
            if let Some(output) = self.outputs.iter_mut().find(|o| o.id == output) {
                output.active = number;
            }
        }
        self.focus_in(at, id);
        if !self.in_front(at, id) {
            self.workspaces[at].fullscreen = None;
        }
    }

    /// For apps that ask for fullscreen themselves. Cards cannot have it.
    pub fn set_fullscreen(&mut self, id: WindowId, on: bool) {
        if let Some(card) = self.card_of(id) {
            if on {
                self.deck_full = Some(card);
            } else if self.deck_full == Some(card) {
                self.deck_full = None;
            }
            return;
        }
        let Some(at) = self.workspace_of(id) else { return };
        let ws = &mut self.workspaces[at];
        if on {
            ws.fullscreen = Some(id);
            self.focus_in(at, id);
        } else if ws.fullscreen == Some(id) {
            ws.fullscreen = None;
        }
    }

    /// The size a window has drawn itself at. It counts while the window
    /// floats and the user has not moved or resized it.
    pub fn set_size_hint(&mut self, id: WindowId, size: (i32, i32)) {
        if size.0 > 0
            && size.1 > 0
            && let Some(window) = self.windows.get_mut(&id)
        {
            window.size_hint = Some(size);
        }
    }

    /// Whether the app may choose the size, instead of being told its place's.
    pub fn picks_own_size(&self, id: WindowId) -> bool {
        let Some(window) = self.windows.get(&id) else { return false };
        let usable = match self.workspace_of(id) {
            // Full screen is the screen's size, whatever it floated at: told,
            // or a game stays its window's size in a corner of black.
            Some(at) if self.workspaces[at].fullscreen == Some(id) => return false,
            Some(at) if self.workspaces[at].floats.contains(&id) => self.usable(at),
            None if !self.deck.contains(id) => {
                let output = self.current.and_then(|o| self.output(o));
                output.map_or(NO_SCREEN, |o| o.usable)
            }
            _ => return false,
        };
        let fits = |(w, h)| w <= usable.w && h <= usable.h;
        window.own_size && window.rect.is_none() && window.size_hint.is_none_or(fits)
    }

    /// Whether it floats on screen now: a dialog, or a window set afloat by
    /// a rule or by hand. Such a window grows out of the island and goes
    /// back into it; tiles, cards and full screen ones do not.
    pub fn floating(&self, id: WindowId) -> bool {
        self.placements().iter().any(|p| p.window == id && p.role == Role::Float)
    }

    /// The window that gets the keys.
    pub fn focused(&self) -> Option<WindowId> {
        self.current?;
        if self.deck_open {
            let top = self.deck.top();
            return self.deck_history.iter().rev().copied().find(|id| self.card_of(*id) == top);
        }
        let at = self.active()?;
        self.workspaces[at].history.iter().rev().copied().find(|id| self.in_front(at, *id))
    }

    /// The monitor with focus.
    pub fn current_output(&self) -> Option<OutputId> {
        self.current
    }

    pub fn focus_output(&mut self, output: OutputId) {
        if self.output(output).is_some() {
            self.current = Some(output);
        }
    }

    /// The number of the workspace a monitor shows.
    pub fn active_workspace(&self, output: OutputId) -> Option<u8> {
        self.output(output).map(|o| o.active)
    }

    pub fn deck(&self) -> &Stack {
        &self.deck
    }

    pub fn deck_open(&self) -> bool {
        self.deck_open
    }

    pub fn windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        let tiled = self.workspaces.iter().flat_map(|ws| &ws.history);
        tiled.chain(&self.deck_history).copied()
    }

    /// Whether the window is drawn in full when its workspace is on screen.
    fn in_front(&self, at: usize, id: WindowId) -> bool {
        let ws = &self.workspaces[at];
        let floats = ws.floats.contains(&id);
        match ws.fullscreen {
            Some(full) => id == full || floats && belongs_to(&self.windows, id, full),
            None => floats || ws.tiles.values().any(|stack| stack.top() == Some(id)),
        }
    }

    fn focus_in(&mut self, at: usize, id: WindowId) {
        let ws = &mut self.workspaces[at];
        to_end(&mut ws.history, id);
        if let Some(key) = ws.tile_of(id) {
            ws.tiles.get_mut(&key).expect("tile_of returns existing tiles").raise(id);
        }
        // Its dialogs stay above it.
        let (above, mut floats): (Vec<_>, Vec<_>) =
            ws.floats.iter().partition(|w| belongs_to(&self.windows, **w, id));
        floats.extend(above);
        ws.floats = floats;
    }

    /// Adds a window to a workspace, as a tile if there is room.
    fn attach(&mut self, at: usize, id: WindowId, float: bool) {
        let area = inset(self.usable(at), self.gap);
        let ws = &mut self.workspaces[at];
        if ws.fullscreen.is_some_and(|full| !belongs_to(&self.windows, id, full)) {
            ws.fullscreen = None;
        }
        self.next_tile += 1;
        let key = WindowId(self.next_tile);
        if !float && ws.layout.insert(key, ws.current_tile(), area, self.gap) {
            ws.tiles.insert(key, Stack::of(id));
        } else {
            ws.floats.push(id);
        }
        ws.history.push(id);
    }

    fn detach(&mut self, id: WindowId) {
        if let Some(at) = self.workspace_of(id) {
            self.workspaces[at].remove(id);
        }
        self.deck.remove(id);
        self.deck_history.retain(|w| *w != id);
    }

    /// Cleans up after windows left.
    fn tidy(&mut self) {
        self.workspaces.retain(|ws| !ws.history.is_empty());
        // A dialog that outlives its card becomes a card.
        for id in self.deck_history.clone() {
            if self.card_of(id).is_none() {
                self.deck.push(id);
            }
        }
        self.deck_open &= !self.deck.is_empty();
    }

    /// The card a window is or belongs to.
    fn card_of(&self, id: WindowId) -> Option<WindowId> {
        let mut at = Some(id);
        while let Some(w) = at {
            if self.deck.contains(w) {
                return Some(w);
            }
            at = self.windows.get(&w).and_then(|w| w.parent);
        }
        None
    }

    fn take_focused(&mut self) -> Option<(Vec<WindowId>, bool)> {
        self.take(self.focused()?)
    }

    /// Takes a window out of its place. Returns it with its dialogs, and
    /// whether it floated there; a dialog takes its parent along.
    fn take(&mut self, id: WindowId) -> Option<(Vec<WindowId>, bool)> {
        let at = self.workspace_of(id);
        let group: Vec<WindowId> = if at.is_none() {
            let card = self.card_of(id)?;
            let rest = self.deck_history.iter().copied();
            let rest = rest.filter(|w| *w != card && self.card_of(*w) == Some(card));
            std::iter::once(card).chain(rest).collect()
        } else {
            let ws = &self.workspaces[at?];
            let mut root = id;
            while let Some(parent) = self.windows[&root].parent
                && ws.floats.contains(&root)
                && ws.history.contains(&parent)
            {
                root = parent;
            }
            let rest = ws.floats.iter().copied();
            let rest = rest.filter(|w| *w != root && belongs_to(&self.windows, *w, root));
            std::iter::once(root).chain(rest).collect()
        };
        let afloat = at.is_some_and(|at| self.workspaces[at].floats.contains(&group[0]));
        group.iter().for_each(|id| self.detach(*id));
        Some((group, afloat))
    }

    /// Puts a group from [`Desktop::take_focused`] on a workspace.
    fn put(&mut self, at: usize, (group, afloat): &(Vec<WindowId>, bool)) {
        for (i, id) in group.iter().enumerate() {
            self.attach(at, *id, *afloat || i > 0);
        }
        self.tidy();
    }

    /// Moves a window to a workspace, with its dialogs. What is on screen
    /// stays. Returns `false` if it is there already.
    pub fn send(&mut self, id: WindowId, output: OutputId, number: u8) -> bool {
        let here = self.workspace_of(id).and_then(|at| self.workspaces[at].at);
        if here == Some((output, number)) || number == 0 || self.output(output).is_none() {
            return false;
        }
        let Some(group) = self.take(id) else { return false };
        let at = self.workspace(output, number);
        self.put(at, &group);
        true
    }

    /// Where a window is kept: its monitor and workspace, and where it
    /// floats on screen if it does. `None` for cards and the homeless.
    pub fn home_of(&self, id: WindowId) -> Option<(OutputId, u8, Option<IRect>)> {
        let at = self.workspace_of(id)?;
        let (output, number) = self.workspaces[at].at?;
        let floats = self.workspaces[at].floats.contains(&id);
        Some((output, number, floats.then(|| self.float_rect(id, self.usable(at)))))
    }

    /// Puts a floating window where it was on screen, as before a restart.
    pub fn restore_float(&mut self, id: WindowId, rect: IRect) {
        let Some(usable) = self.workspace_of(id).map(|at| self.usable(at)) else { return };
        if let Some(window) = self.windows.get_mut(&id) {
            window.rect = Some(IRect { x: rect.x - usable.x, y: rect.y - usable.y, ..rect });
        }
    }

    /// Lets two tiles of the same workspace trade places.
    pub fn swap(&mut self, a: WindowId, b: WindowId) -> bool {
        let Some(at) = self.workspace_of(a).filter(|_| a != b) else { return false };
        let ws = &mut self.workspaces[at];
        let (Some(a), Some(b)) = (ws.tile_of(a), ws.tile_of(b)) else { return false };
        ws.fullscreen.is_none() && ws.layout.swap(a, b)
    }

    /// Puts the focused window somewhere, if it floats or is a card.
    pub fn place_focused(&mut self, rect: IRect) -> bool {
        let usable = self.current.and_then(|id| self.output(id)).map(|output| output.usable);
        let Some(usable) = usable else { return false };
        self.change_float(|_| IRect { x: rect.x - usable.x, y: rect.y - usable.y, ..rect })
    }

    /// Moves an edge of the focused tile to a pixel on screen.
    pub fn pull_focused(&mut self, dir: Direction, to: i32) -> bool {
        let (Some(at), Some(id)) = (self.active(), self.focused()) else { return false };
        let area = inset(self.usable(at), self.gap);
        let ws = &mut self.workspaces[at];
        let key = ws.tile_of(id).filter(|_| ws.fullscreen.is_none());
        key.is_some_and(|key| ws.layout.pull(key, dir, to, area, self.gap))
    }

    // Actions

    /// Returns `false` if nothing changed or the action is not about layout.
    pub fn apply(&mut self, action: &Action) -> bool {
        let Some(output) = self.current else { return false };
        match action {
            Action::Deck if self.deck.is_empty() => false,
            Action::Deck => {
                self.deck_full = None;
                match (self.deck_open, self.deck.len()) {
                    (false, _) => self.deck_open = true,
                    (true, 1) => self.deck_open = false,
                    (true, _) => self.deck.next(),
                }
                true
            }
            Action::Dismiss => std::mem::take(&mut self.deck_open),
            Action::DeckMove => self.deck_move(),
            Action::Workspace(number) => {
                let left_deck = std::mem::take(&mut self.deck_open);
                self.show(output, *number) || left_deck
            }
            Action::WorkspaceNext => {
                let left_deck = std::mem::take(&mut self.deck_open);
                self.show(output, self.next_workspace(output)) || left_deck
            }
            Action::SendToWorkspace(number) => {
                let active = self.output(output).map(|o| o.active);
                if *number == 0 || active == Some(*number) && !self.deck_open {
                    return false;
                }
                let Some(group) = self.take_focused() else { return false };
                let at = self.workspace(output, *number);
                self.put(at, &group);
                true
            }
            Action::Focus(dir) => {
                let left_deck = std::mem::take(&mut self.deck_open);
                self.focus_towards(*dir) || left_deck
            }
            Action::FocusNext => {
                let left_deck = std::mem::take(&mut self.deck_open);
                self.focus_next() || left_deck
            }
            Action::Fullscreen if self.deck_open => {
                let top = self.deck.top();
                self.deck_full = if self.deck_full == top { None } else { top };
                true
            }
            // The card in front becomes a tile, as a floating window would.
            Action::Float if self.deck_open => self.deck_move(),
            Action::Move(dir) => self.move_focused(*dir),
            Action::Resize(dir) => self.resize_focused(*dir),
            Action::StackNext | Action::StackPrev => self.flip(*action == Action::StackNext),
            Action::FocusLayer
            | Action::Fullscreen
            | Action::Float
            | Action::TurnSplit
            | Action::StackInto
            | Action::StackOut => {
                let (false, Some(at), Some(id)) = (self.deck_open, self.active(), self.focused())
                else {
                    return false;
                };
                match action {
                    Action::FocusLayer => self.focus_layer(at, id),
                    Action::Fullscreen => {
                        let ws = &mut self.workspaces[at];
                        ws.fullscreen = if ws.fullscreen.is_some() { None } else { Some(id) };
                        true
                    }
                    Action::Float => self.toggle_float(at, id),
                    Action::TurnSplit => {
                        let ws = &mut self.workspaces[at];
                        let key = ws.tile_of(id).filter(|_| ws.fullscreen.is_none());
                        key.is_some_and(|key| ws.layout.turn(key))
                    }
                    Action::StackInto => self.stack_into(at, id),
                    _ => self.stack_out(at, id),
                }
            }
            Action::Close
            | Action::Terminal
            | Action::Settings
            | Action::Files
            | Action::Launcher
            | Action::Power
            | Action::ResizeMode
            | Action::Overview
            | Action::Keys
            | Action::Screenshot
            | Action::ScreenshotArea
            | Action::ScreenshotWindow
            | Action::Lock
            | Action::Clipboard
            | Action::Emoji
            | Action::Wifi
            | Action::Bluetooth
            | Action::Sound
            | Action::Notices
            | Action::Adjust(_)
            | Action::Spawn(_)
            | Action::Quit
            | Action::Restart
            | Action::ReloadShell => false,
        }
    }

    fn show(&mut self, output: OutputId, number: u8) -> bool {
        let output = self.outputs.iter_mut().find(|o| o.id == output);
        let Some(output) = output.filter(|o| number != 0 && o.active != number) else {
            return false;
        };
        output.active = number;
        true
    }

    /// The next higher one with windows, or else the lowest.
    fn next_workspace(&self, output: OutputId) -> u8 {
        let active = self.active_workspace(output).unwrap_or(1);
        let here = self.workspaces.iter().filter_map(|ws| ws.at);
        let mut numbers: Vec<u8> = here.filter(|(o, _)| *o == output).map(|(_, n)| n).collect();
        numbers.sort_unstable();
        let higher = numbers.iter().find(|n| **n > active);
        higher.or(numbers.first()).copied().unwrap_or(active)
    }

    fn deck_move(&mut self) -> bool {
        let out = self.deck_open;
        let Some(group) = self.take_focused() else { return false };
        if out {
            self.deck_open = false;
            let at = self.active_or_new();
            self.put(at, &group);
        } else {
            self.deck.push(group.0[0]);
            self.deck_history.extend(group.0);
            self.tidy();
        }
        true
    }

    fn focus_towards(&mut self, dir: Direction) -> bool {
        if let (Some(at), Some(id)) = (self.active(), self.focused())
            && let Some(next) = self.neighbor(at, id, dir)
        {
            self.focus_in(at, next);
            return true;
        }
        let next = self.output_towards(dir);
        self.current = next.or(self.current);
        next.is_some()
    }

    /// Goes through the tiles in their order, then the floating windows by age.
    fn focus_next(&mut self) -> bool {
        let (Some(at), Some(id)) = (self.active(), self.focused()) else { return false };
        let ws = &self.workspaces[at];
        let tiles = ws.layout.layout(inset(self.usable(at), self.gap), self.gap);
        let mut order: Vec<WindowId> =
            tiles.iter().filter_map(|(key, _)| ws.tiles[key].top()).collect();
        let mut floats = ws.floats.clone();
        floats.sort_unstable();
        order.extend(floats);
        order.retain(|w| self.in_front(at, *w));
        let here = order.iter().position(|w| *w == id).unwrap_or(0);
        let next = order[(here + 1) % order.len()];
        self.focus_in(at, next);
        next != id
    }

    fn neighbor(&self, at: usize, id: WindowId, dir: Direction) -> Option<WindowId> {
        let ws = &self.workspaces[at];
        if ws.fullscreen.is_some() {
            return None;
        }
        let usable = self.usable(at);
        if let Some(key) = ws.tile_of(id) {
            let next = ws.layout.neighbor(key, dir, inset(usable, self.gap), self.gap)?;
            return ws.tiles[&next].top();
        }
        let center = |id| {
            let rect = self.float_rect(id, usable);
            (rect.x + rect.w / 2, rect.y + rect.h / 2)
        };
        let (x, y) = center(id);
        let distance = |id| {
            let (dx, dy) = (center(id).0 - x, center(id).1 - y);
            match dir {
                Direction::Left => -dx,
                Direction::Right => dx,
                Direction::Up => -dy,
                Direction::Down => dy,
            }
        };
        let others = ws.floats.iter().copied().filter(|w| distance(*w) > 0);
        others.min_by_key(|w| distance(*w))
    }

    fn move_focused(&mut self, dir: Direction) -> bool {
        let (dx, dy) = match dir {
            Direction::Left => (-STEP, 0),
            Direction::Right => (STEP, 0),
            Direction::Up => (0, -STEP),
            Direction::Down => (0, STEP),
        };
        if self.change_float(|rect| IRect { x: rect.x + dx, y: rect.y + dy, ..rect }) {
            return true;
        }
        let (Some(at), Some(id)) = (self.active(), self.focused()) else { return false };
        let area = inset(self.usable(at), self.gap);
        let ws = &mut self.workspaces[at];
        if ws.fullscreen.is_some() {
            return false;
        }
        if let Some(key) = ws.tile_of(id)
            && let Some(next) = ws.layout.neighbor(key, dir, area, self.gap)
        {
            return ws.layout.swap(key, next);
        }
        let Some(output) = self.output_towards(dir) else { return false };
        let Some(group) = self.take_focused() else { return false };
        self.current = Some(output);
        let at = self.active_or_new();
        self.put(at, &group);
        true
    }

    fn resize_focused(&mut self, dir: Direction) -> bool {
        let (dw, dh) = match dir {
            Direction::Left => (-STEP, 0),
            Direction::Right => (STEP, 0),
            Direction::Up => (0, -STEP),
            Direction::Down => (0, STEP),
        };
        // Floating windows grow around their middle.
        let grow = |rect: IRect| {
            let (w, h) = ((rect.w + dw).max(STEP), (rect.h + dh).max(STEP));
            IRect { x: rect.x - (w - rect.w) / 2, y: rect.y - (h - rect.h) / 2, w, h }
        };
        if self.change_float(grow) {
            return true;
        }
        let (Some(at), Some(id)) = (self.active(), self.focused()) else { return false };
        let ws = &mut self.workspaces[at];
        let Some(key) = ws.tile_of(id).filter(|_| ws.fullscreen.is_none()) else { return false };
        let opposite = match dir {
            Direction::Left => Direction::Right,
            Direction::Right => Direction::Left,
            Direction::Up => Direction::Down,
            Direction::Down => Direction::Up,
        };
        // At the edge of the screen the opposite side moves instead.
        ws.layout.resize(key, dir, TILE_STEP) || ws.layout.resize(key, opposite, -TILE_STEP)
    }

    /// Changes the place of the focused window if it floats or is a card.
    fn change_float(&mut self, change: impl Fn(IRect) -> IRect) -> bool {
        let (Some(id), Some(output)) = (self.focused(), self.current.and_then(|o| self.output(o)))
        else {
            return false;
        };
        let usable = output.usable;
        let rect = if self.deck.contains(id) {
            self.card_rect(id, usable)
        } else if self.deck_open
            || self.active().is_some_and(|at| {
                let ws = &self.workspaces[at];
                ws.floats.contains(&id) && ws.fullscreen != Some(id)
            })
        {
            self.float_rect(id, usable)
        } else {
            return false;
        };
        let relative = IRect { x: rect.x - usable.x, y: rect.y - usable.y, ..rect };
        let changed = fit(change(relative), usable);
        let window = self.windows.get_mut(&id).expect("focused windows exist");
        window.rect = Some(IRect { x: changed.x - usable.x, y: changed.y - usable.y, ..changed });
        true
    }

    fn focus_layer(&mut self, at: usize, id: WindowId) -> bool {
        let ws = &self.workspaces[at];
        if ws.fullscreen.is_some() {
            return false;
        }
        let floats = ws.floats.contains(&id);
        let mut others = ws.history.iter().rev().copied();
        let next = others.find(|w| ws.floats.contains(w) != floats && self.in_front(at, *w));
        next.inspect(|next| self.focus_in(at, *next)).is_some()
    }

    fn toggle_float(&mut self, at: usize, id: WindowId) -> bool {
        let area = inset(self.usable(at), self.gap);
        let ws = &mut self.workspaces[at];
        if ws.floats.contains(&id) {
            self.next_tile += 1;
            let key = WindowId(self.next_tile);
            if !ws.layout.insert(key, ws.current_tile(), area, self.gap) {
                return false;
            }
            ws.floats.retain(|w| *w != id);
            ws.tiles.insert(key, Stack::of(id));
        } else {
            ws.remove(id);
            ws.floats.push(id);
            ws.history.push(id);
        }
        ws.fullscreen = None;
        true
    }

    fn flip(&mut self, forward: bool) -> bool {
        let turn = |stack: &mut Stack| {
            if forward {
                stack.next();
            } else {
                stack.prev();
            }
            stack.len() > 1
        };
        if self.deck_open {
            return turn(&mut self.deck);
        }
        let (Some(at), Some(id)) = (self.active(), self.focused()) else { return false };
        let ws = &mut self.workspaces[at];
        let Some(key) = ws.tile_of(id).filter(|_| ws.fullscreen.is_none()) else { return false };
        let stack = ws.tiles.get_mut(&key).expect("tile_of returns existing tiles");
        let flipped = turn(stack);
        if let Some(top) = stack.top() {
            to_end(&mut ws.history, top);
        }
        flipped
    }

    fn stack_into(&mut self, at: usize, id: WindowId) -> bool {
        let ws = &mut self.workspaces[at];
        let Some(key) = ws.tile_of(id).filter(|_| ws.fullscreen.is_none()) else { return false };
        // Removing a tile names the neighbor that takes over its space.
        let Some(neighbor) = ws.layout.clone().remove(key) else { return false };
        ws.remove(id);
        ws.tiles.get_mut(&neighbor).expect("the layout only has existing tiles").push(id);
        ws.history.push(id);
        true
    }

    fn stack_out(&mut self, at: usize, id: WindowId) -> bool {
        let area = inset(self.usable(at), self.gap);
        let ws = &mut self.workspaces[at];
        let Some(key) = ws.tile_of(id).filter(|_| ws.fullscreen.is_none()) else { return false };
        self.next_tile += 1;
        let new = WindowId(self.next_tile);
        if ws.tiles[&key].len() < 2 || !ws.layout.insert(new, Some(key), area, self.gap) {
            return false;
        }
        ws.remove(id);
        ws.tiles.insert(new, Stack::of(id));
        ws.history.push(id);
        true
    }

    // Placement

    fn float_rect(&self, id: WindowId, usable: IRect) -> IRect {
        let window = &self.windows[&id];
        let hint = window.size_hint.filter(|_| window.own_size);
        let rect = window.rect.or_else(|| self.beside_parent(id, hint?, usable));
        fit(rect.unwrap_or(centered(hint.unwrap_or(float_size(usable)), usable)), usable)
    }

    /// Where a tall strip of tools stands, as the Android emulator's: next to
    /// the floating window it belongs to, not in the middle on top of it.
    /// Relative to `usable`, like the place of any floating window.
    fn beside_parent(&self, id: WindowId, (w, h): (i32, i32), usable: IRect) -> Option<IRect> {
        let parent = self.windows[&id].parent.filter(|_| is_strip((w, h)))?;
        let at = self.workspace_of(id).filter(|at| self.workspace_of(parent) == Some(*at))?;
        if !self.workspaces[at].floats.contains(&parent) {
            return None;
        }
        let of = self.float_rect(parent, usable);
        let (left, right) = (of.x - self.gap - w, of.x + of.w + self.gap);
        let no_room = right + w > usable.x + usable.w && left >= usable.x;
        let x = if no_room { left } else { right };
        Some(IRect { x: x - usable.x, y: of.y - usable.y, w, h })
    }

    /// Cards leave room above for the strips of the cards behind.
    fn card_rect(&self, id: WindowId, usable: IRect) -> IRect {
        let size = (usable.w * 3 / 5, usable.h * 7 / 10);
        let wanted = self.windows[&id].rect.unwrap_or(centered(size, usable));
        let room = (self.deck.len() as i32 - 1).clamp(0, MAX_EDGES) * EDGE;
        let below = IRect { y: usable.y + room, h: usable.h - room, ..usable };
        fit(IRect { y: wanted.y - room, ..wanted }, below)
    }

    /// What is on screen, monitor by monitor, bottom to top.
    pub fn placements(&self) -> Vec<Placement> {
        let shown = |output: &Output| {
            let mut places = self.placements_on(output.id, output.active);
            if self.current == Some(output.id) {
                places.extend(self.deck_placements());
            }
            places
        };
        self.outputs.iter().flat_map(shown).collect()
    }

    /// The workspaces of a monitor that have windows or are on screen.
    pub fn numbers(&self, output: OutputId) -> Vec<u8> {
        let here = self.workspaces.iter().filter_map(|ws| ws.at);
        let mut numbers: Vec<u8> = here.filter(|(o, _)| *o == output).map(|(_, n)| n).collect();
        numbers.extend(self.active_workspace(output));
        numbers.sort_unstable();
        numbers.dedup();
        numbers
    }

    /// Where the windows of a workspace are, or would be if it were on screen.
    pub fn placements_on(&self, output: OutputId, number: u8) -> Vec<Placement> {
        let mut out = Vec::new();
        let (Some(output), Some(at)) = (self.output(output), self.find(output, number)) else {
            return out;
        };
        let mut add = |window, rect, role| {
            out.push(Placement { window, output: output.id, rect, role });
        };
        let ws = &self.workspaces[at];
        if let Some(id) = ws.fullscreen {
            add(id, output.area, Role::Fullscreen);
        } else {
            for (key, tile) in ws.layout.layout(inset(output.usable, self.gap), self.gap) {
                let mut stack = ws.tiles[&key].iter();
                let Some(top) = stack.next() else { continue };
                let room = (tile.h - crate::dwindle::MIN_TILE.1) / EDGE;
                let behind: Vec<_> = stack.take(room.clamp(0, MAX_EDGES) as usize).collect();
                let above = behind.len() as i32 * EDGE;
                let rect = IRect { y: tile.y + above, h: tile.h - above, ..tile };
                for (id, rect, depth) in edges(rect, behind) {
                    add(id, rect, Role::StackEdge { depth });
                }
                add(top, rect, Role::Tile);
            }
        }
        for id in &ws.floats {
            if self.in_front(at, *id) && ws.fullscreen != Some(*id) {
                add(*id, self.float_rect(*id, output.usable), Role::Float);
            }
        }
        out
    }

    /// The deck on the monitor with focus, if it is open.
    fn deck_placements(&self) -> Vec<Placement> {
        let mut out = Vec::new();
        let output = self.current.and_then(|id| self.output(id));
        let (true, Some(top), Some(output)) = (self.deck_open, self.deck.top(), output) else {
            return out;
        };
        let mut add = |window, rect, role| {
            out.push(Placement { window, output: output.id, rect, role });
        };
        if self.deck_full == Some(top) {
            add(top, output.area, Role::Fullscreen);
            for id in &self.deck_history {
                if *id != top && self.card_of(*id) == Some(top) {
                    add(*id, self.float_rect(*id, output.usable), Role::Float);
                }
            }
            return out;
        }
        let rect = self.card_rect(top, output.usable);
        let front = Rect { x: rect.x as f32, y: rect.y as f32, w: rect.w as f32, h: rect.h as f32 };
        let behind: Vec<_> = self.deck.iter().skip(1).take(MAX_EDGES as usize).collect();
        for (at, id) in behind.into_iter().enumerate().rev() {
            let depth = at as u8 + 1;
            let r = card_behind(front, depth.into());
            let r = IRect {
                x: r.x.round() as i32,
                y: r.y as i32,
                w: r.w.round() as i32,
                h: r.h.round() as i32,
            };
            add(id, r, Role::DeckEdge { depth });
        }
        add(top, rect, Role::DeckCard);
        for id in &self.deck_history {
            if *id != top && self.card_of(*id) == Some(top) {
                add(*id, self.float_rect(*id, output.usable), Role::Float);
            }
        }
        out
    }

    /// The area of a monitor, with and without what bars take.
    pub fn areas(&self, output: OutputId) -> Option<(IRect, IRect)> {
        self.output(output).map(|o| (o.area, o.usable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspended_when_it_cannot_be_seen() {
        let at = |role| Placement {
            window: WindowId(1),
            output: OutputId(1),
            rect: IRect::default(),
            role,
        };
        assert!(!suspended(Some(&at(Role::Tile)), false));
        assert!(!suspended(Some(&at(Role::Fullscreen)), false));
        assert!(suspended(Some(&at(Role::Tile)), true), "locked or dark");
        assert!(suspended(Some(&at(Role::StackEdge { depth: 1 })), false));
        assert!(suspended(Some(&at(Role::DeckEdge { depth: 1 })), false));
        assert!(suspended(None, false), "put away, or covered by a fullscreen window");
    }
    use std::collections::HashSet;

    const FULL: IRect = IRect { x: 0, y: 0, w: 2560, h: 1440 };
    const A: OutputId = OutputId(1);
    const B: OutputId = OutputId(2);

    fn w(id: u64) -> WindowId {
        WindowId(id)
    }

    fn new(id: u64) -> NewWindow {
        NewWindow {
            id: w(id),
            parent: None,
            size_hint: None,
            max_size: (0, 0),
            dialog: false,
            float: false,
        }
    }

    /// One monitor with windows 1 to `n`, the last one focused.
    fn desktop(n: u64) -> Desktop {
        let mut d = Desktop::new(8);
        d.output_added(A, "eDP-1", FULL);
        (1..=n).for_each(|id| d.open(new(id)));
        d
    }

    /// Cards 1 to `cards` in a closed deck with 1 on top, and tile 9.
    fn decked(cards: u64) -> Desktop {
        let mut d = desktop(0);
        d.open(new(9));
        for id in (1..=cards).rev() {
            d.open(new(id));
            assert!(d.apply(&Action::DeckMove));
        }
        assert!(!d.deck_open());
        d
    }

    fn place(d: &Desktop, id: u64) -> Option<Placement> {
        let found: Vec<_> = d.placements().into_iter().filter(|p| p.window == w(id)).collect();
        assert!(found.len() < 2, "window {id} is on screen twice");
        found.first().copied()
    }

    fn overlap(a: IRect, b: IRect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    #[test]
    fn tiles_keep_an_outer_gap() {
        let d = desktop(2);
        let (a, b) = (place(&d, 1).unwrap().rect, place(&d, 2).unwrap().rect);
        assert_eq!(a, IRect { x: 8, y: 8, w: 1268, h: 1424 });
        assert_eq!(b, IRect { x: 1284, y: 8, w: 1268, h: 1424 });
        assert_eq!(d.focused(), Some(w(2)));
    }

    #[test]
    fn deck_cycles_without_end() {
        let mut d = decked(3);
        for top in [1, 2, 3, 1, 2] {
            assert!(d.apply(&Action::Deck));
            assert_eq!(d.focused(), Some(w(top)));
            assert_eq!(place(&d, top).unwrap().role, Role::DeckCard);
        }
        // Two whole cards peek out behind the top one, each a little
        // smaller, with the shape of the top one.
        assert_eq!(place(&d, 3).unwrap().role, Role::DeckEdge { depth: 1 });
        assert_eq!(place(&d, 1).unwrap().role, Role::DeckEdge { depth: 2 });
        let top = place(&d, 2).unwrap().rect;
        for (id, depth) in [(3, 1), (1, 2)] {
            let edge = place(&d, id).unwrap().rect;
            assert_eq!(edge.y, top.y - depth * EDGE, "{edge:?}");
            let by = 1.0 - 0.05 * depth as f32;
            assert!((edge.w as f32 - top.w as f32 * by).abs() <= 1.0, "{edge:?} {top:?}");
            assert!((edge.h as f32 - top.h as f32 * by).abs() <= 1.0, "{edge:?} {top:?}");
            assert!((edge.x + edge.w / 2 - top.x - top.w / 2).abs() <= 1, "centred: {edge:?}");
            assert!(edge.bottom() < top.bottom(), "only its top shows");
        }
        // The card is drawn last, above the tiles.
        assert_eq!(d.placements().last().unwrap().window, w(2));
    }

    #[test]
    fn deck_reopens_on_last_card() {
        let mut d = decked(3);
        d.apply(&Action::Deck);
        d.apply(&Action::Deck);
        assert!(d.apply(&Action::Dismiss));
        assert!(!d.deck_open());
        d.apply(&Action::Deck);
        assert_eq!(d.focused(), Some(w(2)));
    }

    #[test]
    fn single_card_toggles() {
        let mut d = decked(1);
        d.apply(&Action::Deck);
        assert_eq!(d.focused(), Some(w(1)));
        d.apply(&Action::Deck);
        assert!(!d.deck_open());
        assert_eq!(d.focused(), Some(w(9)));
    }

    #[test]
    fn empty_deck_does_not_open() {
        let mut d = desktop(1);
        assert!(!d.apply(&Action::Deck));
        assert_eq!(d.focused(), Some(w(1)));
    }

    #[test]
    fn dismiss_with_nothing_open() {
        let mut d = desktop(2);
        let before = d.placements();
        assert!(!d.apply(&Action::Dismiss));
        assert_eq!(d.placements(), before);
        assert_eq!(d.focused(), Some(w(2)));
    }

    #[test]
    fn tile_under_deck_closes() {
        let mut d = decked(1);
        d.open(new(8));
        d.apply(&Action::Deck);
        d.close(w(8));
        assert_eq!(d.focused(), Some(w(1)), "the deck keeps focus");
        d.apply(&Action::Dismiss);
        assert_eq!(d.focused(), Some(w(9)));
        d.apply(&Action::Deck);
        d.close(w(9));
        d.apply(&Action::Dismiss);
        assert_eq!(d.focused(), None);
    }

    #[test]
    fn deck_move_round_trip() {
        let mut d = desktop(2);
        assert!(d.apply(&Action::DeckMove));
        assert!(place(&d, 2).is_none(), "a closed deck is hidden");
        assert_eq!(d.focused(), Some(w(1)));
        assert_eq!(place(&d, 1).unwrap().rect.w, 2544, "the tile takes the space");
        d.apply(&Action::Deck);
        assert!(d.apply(&Action::DeckMove));
        assert_eq!(place(&d, 2).unwrap().role, Role::Tile);
        assert!(!d.deck_open());
        assert!(d.deck().is_empty());
        assert_eq!(d.focused(), Some(w(2)));
    }

    #[test]
    fn float_key_makes_the_card_in_front_a_tile() {
        let mut d = desktop(2);
        d.apply(&Action::DeckMove);
        d.apply(&Action::Deck);
        assert!(d.apply(&Action::Float));
        assert_eq!(place(&d, 2).unwrap().role, Role::Tile);
        assert!(!d.deck_open() && d.deck().is_empty());
        assert_eq!(d.focused(), Some(w(2)));
    }

    #[test]
    fn the_card_in_front_goes_fullscreen_and_back() {
        let mut d = decked(2);
        d.apply(&Action::Deck);
        assert!(d.apply(&Action::Fullscreen));
        assert_eq!(place(&d, 1).unwrap().role, Role::Fullscreen);
        assert_eq!(place(&d, 1).unwrap().rect, FULL);
        assert!(place(&d, 2).is_none(), "nothing behind it shows");
        assert_eq!(d.focused(), Some(w(1)));
        assert!(d.apply(&Action::Fullscreen));
        assert_eq!(place(&d, 1).unwrap().role, Role::DeckCard);
        d.apply(&Action::Fullscreen);
        d.apply(&Action::Deck);
        assert_eq!(place(&d, 2).unwrap().role, Role::DeckCard, "the next card as a card");
        assert_eq!(place(&d, 1).unwrap().role, Role::DeckEdge { depth: 1 });
    }

    #[test]
    fn deck_follows_workspace_and_output() {
        let mut d = decked(1);
        d.output_added(B, "DP-1", IRect { x: 2560, ..FULL });
        d.apply(&Action::Workspace(4));
        d.apply(&Action::Deck);
        assert_eq!(place(&d, 1).unwrap().output, A);
        assert!(d.apply(&Action::Focus(Direction::Right)), "leaves the deck for the other monitor");
        assert!(!d.deck_open());
        d.apply(&Action::Deck);
        assert_eq!(place(&d, 1).unwrap().output, B);
    }

    #[test]
    fn leaving_the_deck_puts_it_away() {
        for action in [Action::Focus(Direction::Up), Action::Workspace(2)] {
            let mut d = decked(2);
            d.apply(&Action::Deck);
            assert!(d.apply(&action));
            assert!(!d.deck_open(), "{action:?}");
        }
        let mut d = decked(1);
        d.open(new(8));
        d.apply(&Action::Deck);
        d.apply(&Action::Focus(Direction::Left));
        assert_eq!(d.focused(), Some(w(9)), "moves from the tile it came from");
        d.apply(&Action::Deck);
        d.focus_window(w(8));
        assert!(!d.deck_open());
        assert_eq!(d.focused(), Some(w(8)));
    }

    #[test]
    fn closing_top_card_shows_next() {
        let mut d = decked(2);
        d.apply(&Action::Deck);
        d.close(w(1));
        assert_eq!(d.focused(), Some(w(2)));
        d.close(w(2));
        assert!(!d.deck_open());
        assert_eq!(d.focused(), Some(w(9)));
    }

    #[test]
    fn new_window_leaves_the_deck_but_dialogs_stay() {
        let mut d = decked(1);
        d.apply(&Action::Deck);
        d.open(NewWindow {
            parent: Some(w(1)),
            size_hint: Some((400, 300)),
            dialog: true,
            ..new(20)
        });
        assert!(d.deck_open());
        assert_eq!(d.focused(), Some(w(20)));
        assert_eq!(d.placements().last().unwrap().window, w(20));
        d.close(w(20));
        assert_eq!(d.focused(), Some(w(1)));
        d.open(new(21));
        assert!(!d.deck_open());
        assert_eq!(d.focused(), Some(w(21)));
        assert_eq!(place(&d, 21).unwrap().role, Role::Tile);
    }

    #[test]
    fn card_keeps_its_own_size() {
        let mut d = decked(2);
        d.apply(&Action::Deck);
        let before = place(&d, 1).unwrap().rect;
        assert_eq!((before.w, before.h), (1536, 1008));
        d.apply(&Action::Resize(Direction::Right));
        let after = place(&d, 1).unwrap().rect;
        assert!(after.w > before.w);
        d.apply(&Action::Deck);
        assert_eq!(place(&d, 2).unwrap().rect.w, before.w);
        d.apply(&Action::Dismiss);
        d.apply(&Action::Deck);
        d.apply(&Action::Deck);
        assert_eq!(place(&d, 1).unwrap().rect, after);
    }

    #[test]
    fn stack_into_and_out() {
        let mut d = desktop(2);
        assert!(d.apply(&Action::StackInto));
        assert_eq!(d.focused(), Some(w(2)));
        let (top, edge) = (place(&d, 2).unwrap(), place(&d, 1).unwrap());
        assert_eq!(top.role, Role::Tile);
        assert_eq!(edge.role, Role::StackEdge { depth: 1 });
        assert_eq!(top.rect, IRect { x: 8, y: 8 + EDGE, w: 2544, h: 1424 - EDGE });
        assert!(!d.apply(&Action::StackInto), "nothing left to stack onto");
        assert!(d.apply(&Action::StackOut));
        assert_eq!(d.placements().iter().filter(|p| p.role == Role::Tile).count(), 2);
        assert_eq!(d.focused(), Some(w(2)));
        assert!(!d.apply(&Action::StackOut));
    }

    #[test]
    fn stack_flip_changes_focus() {
        let mut d = desktop(3);
        d.apply(&Action::StackInto);
        assert!(d.apply(&Action::StackNext));
        assert_eq!(d.focused(), Some(w(2)));
        assert!(d.apply(&Action::StackPrev));
        assert_eq!(d.focused(), Some(w(3)));
        d.focus_window(w(1));
        assert!(!d.apply(&Action::StackNext), "a single window has nothing to flip");
        d.focus_window(w(2));
        assert_eq!(place(&d, 2).unwrap().role, Role::Tile, "clicking an edge raises it");
    }

    #[test]
    fn closing_a_stacked_window_keeps_the_tile() {
        let mut d = desktop(3);
        d.apply(&Action::StackInto);
        d.close(w(3));
        assert_eq!(d.focused(), Some(w(2)));
        assert_eq!(place(&d, 2).unwrap().role, Role::Tile);
    }

    #[test]
    fn workspaces_survive_unplug() {
        let mut d = decked(1);
        d.open(new(8));
        d.apply(&Action::Workspace(3));
        d.open(new(7));
        let before = d.placements();
        d.output_removed(A);
        assert!(d.placements().is_empty());
        assert_eq!(d.focused(), None);
        d.open(new(6));
        d.close(w(6));
        d.output_added(OutputId(77), "eDP-1", FULL);
        let after = d.placements();
        assert_eq!(after.len(), before.len());
        assert!(after.iter().zip(&before).all(|(a, b)| a.window == b.window && a.rect == b.rect));
        assert_eq!(d.focused(), Some(w(7)));
        d.apply(&Action::Workspace(1));
        assert_eq!(d.focused(), Some(w(8)));
    }

    #[test]
    fn unplugged_windows_move_over_and_come_back() {
        let mut d = desktop(1);
        d.output_added(B, "DP-1", IRect { x: 2560, ..FULL });
        d.apply(&Action::Focus(Direction::Right));
        d.open(new(2));
        assert_eq!(place(&d, 2).unwrap().output, B);
        d.output_removed(B);
        assert_eq!(place(&d, 1).unwrap().output, A);
        assert!(place(&d, 2).is_none());
        assert!(d.apply(&Action::Workspace(2)), "moved to the next free number");
        assert_eq!(place(&d, 2).unwrap().output, A);
        d.output_added(OutputId(5), "DP-1", IRect { x: 2560, ..FULL });
        assert_eq!(place(&d, 2).unwrap().output, OutputId(5));
        assert_eq!(place(&d, 1).unwrap().output, A);
    }

    #[test]
    fn another_monitor_adopts_waiting_windows() {
        let mut d = desktop(1);
        d.output_removed(A);
        d.output_added(B, "HDMI-A-1", FULL);
        assert_eq!(place(&d, 1).unwrap().output, B);
        assert_eq!(d.focused(), Some(w(1)));
    }

    #[test]
    fn windows_opened_without_a_monitor_wait() {
        let mut d = Desktop::new(8);
        d.open(new(1));
        assert_eq!(d.focused(), None);
        d.output_added(A, "eDP-1", FULL);
        assert_eq!(d.focused(), Some(w(1)));
        assert!(place(&d, 1).is_some());
    }

    #[test]
    fn full_layout_floats() {
        let mut d = Desktop::new(8);
        d.output_added(A, "eDP-1", IRect { x: 0, y: 0, w: 300, h: 200 });
        (1..=8).for_each(|id| d.open(new(id)));
        assert_eq!(d.placements().len(), 8);
        assert!(d.placements().iter().any(|p| p.role == Role::Float));
        assert_eq!(d.focused(), Some(w(8)));
    }

    #[test]
    fn float_and_back() {
        let mut d = desktop(2);
        assert!(d.apply(&Action::Float));
        assert_eq!(place(&d, 2).unwrap().role, Role::Float);
        assert_eq!(d.focused(), Some(w(2)));
        let before = place(&d, 2).unwrap().rect;
        d.apply(&Action::Move(Direction::Right));
        assert!(place(&d, 2).unwrap().rect.x > before.x);
        assert!(d.apply(&Action::FocusLayer));
        assert_eq!(d.focused(), Some(w(1)));
        assert!(d.apply(&Action::FocusLayer));
        assert_eq!(d.focused(), Some(w(2)));
        assert!(d.apply(&Action::Float));
        assert_eq!(place(&d, 2).unwrap().role, Role::Tile);
    }

    #[test]
    fn floats_are_16_by_9_and_smaller() {
        let mut d = desktop(1);
        d.set_size_hint(w(1), (2560, 1440));
        assert!(d.apply(&Action::Float));
        assert!(!d.picks_own_size(w(1)), "it was a tile, its size says nothing");
        let rect = place(&d, 1).unwrap().rect;
        assert_eq!(rect, IRect { x: 576, y: 324, w: 1408, h: 792 });
        // And it moves.
        assert!(d.place_focused(IRect { x: 700, y: 400, ..rect }));
        assert_eq!(place(&d, 1).unwrap().rect, IRect { x: 700, y: 400, ..rect });
        // On a tall screen it is held to its height.
        let mut d = Desktop::new(8);
        d.output_added(A, "tall", IRect { x: 0, y: 0, w: 1000, h: 300 });
        d.open(NewWindow { float: true, ..new(1) });
        let rect = place(&d, 1).unwrap().rect;
        assert_eq!((rect.w, rect.h), (426, 240));
    }

    #[test]
    fn some_windows_float_from_the_start() {
        let mut d = desktop(1);
        d.open(NewWindow { float: true, size_hint: Some((800, 600)), ..new(2) });
        let place = place(&d, 2).unwrap();
        assert_eq!(place.role, Role::Float);
        assert_eq!((place.rect.w, place.rect.h), (800, 600), "the size it chose, not ours");
        assert_eq!(d.focused(), Some(w(2)));
        // Until it has drawn it has ours. More than the screen is cut to it.
        d.open(NewWindow { float: true, ..new(3) });
        assert_eq!(self::place(&d, 3).map(|p| (p.rect.w, p.rect.h)), Some((1408, 792)));
        d.open(NewWindow { float: true, size_hint: Some((9000, 600)), ..new(4) });
        let wide = self::place(&d, 4).unwrap().rect;
        assert!(wide.w <= 2560 && wide.h == 600, "{wide:?}");
    }

    #[test]
    fn a_window_that_cannot_fill_the_screen_floats() {
        let mut d = desktop(1);
        // As Cloudflare's app: a narrow range of sizes, none of them the screen.
        d.open(NewWindow { max_size: (710, 760), size_hint: Some((698, 748)), ..new(2) });
        let place = place(&d, 2).unwrap();
        assert_eq!((place.role, place.rect.w, place.rect.h), (Role::Float, 698, 748));
        assert!(d.picks_own_size(w(2)));
        // As a browser: a largest size no screen reaches.
        d.open(NewWindow { max_size: (16384, 16384), ..new(3) });
        assert!(!d.floating(w(3)));
    }

    #[test]
    fn only_what_floats_on_screen_is_floating() {
        let mut d = desktop(1);
        d.open(NewWindow { parent: Some(w(1)), dialog: true, ..new(2) });
        d.open(NewWindow { float: true, ..new(3) });
        assert!(!d.floating(w(1)), "a tile");
        assert!(d.floating(w(2)), "a dialog");
        assert!(d.floating(w(3)), "afloat by a rule");
        d.set_fullscreen(w(3), true);
        assert!(!d.floating(w(3)), "full screen");
        assert!(!d.floating(w(9)), "unknown");
    }

    #[test]
    fn dialogs_follow_the_size_the_app_picks() {
        let mut d = desktop(1);
        d.open(NewWindow {
            parent: Some(w(1)),
            size_hint: Some((400, 300)),
            dialog: true,
            ..new(2)
        });
        assert!(d.picks_own_size(w(2)));
        d.set_size_hint(w(2), (500, 200));
        let rect = place(&d, 2).unwrap().rect;
        assert_eq!((rect.w, rect.h, rect.x), (500, 200, 1030));
        d.set_size_hint(w(2), (500, 9000));
        assert!(!d.picks_own_size(w(2)), "too big for the screen, so it has to be told");
        d.set_size_hint(w(2), (500, 200));
        d.apply(&Action::Resize(Direction::Right));
        assert!(!d.picks_own_size(w(2)), "the user picked");
        d.set_size_hint(w(2), (100, 100));
        assert_eq!(place(&d, 2).unwrap().rect.w, 540);
        assert!(!d.picks_own_size(w(1)), "tiles never pick");
    }

    #[test]
    fn a_strip_of_tools_stands_beside_its_window() {
        let mut d = desktop(1);
        let phone = NewWindow { size_hint: Some((408, 907)), float: true, ..new(2) };
        d.open(phone);
        let tools = |id| NewWindow {
            parent: Some(w(2)),
            size_hint: Some((54, 506)),
            dialog: true,
            ..new(id)
        };
        d.open(tools(3));
        let rects = |d: &Desktop| (place(d, 2).unwrap().rect, place(d, 3).unwrap().rect);
        let (phone, strip) = rects(&d);
        assert_eq!((strip.w, strip.h), (54, 506));
        assert_eq!((strip.x, strip.y), (phone.x + phone.w + d.gap, phone.y));
        // It goes where the phone goes, on the other side at the screen's edge.
        d.restore_float(w(2), IRect { x: 2560 - 408, ..phone });
        let (phone, strip) = rects(&d);
        assert_eq!((strip.x + strip.w + d.gap, strip.y), (phone.x, phone.y));
        // A question the phone asks still comes in the middle.
        d.open(NewWindow { size_hint: Some((400, 300)), ..tools(4) });
        assert_eq!(place(&d, 4).unwrap().rect.x, (2560 - 400) / 2);
    }

    #[test]
    fn a_strip_of_tools_that_opens_first_finds_its_window() {
        let mut d = desktop(1);
        let strip = NewWindow { size_hint: Some((54, 506)), dialog: true, ..new(2) };
        d.open(strip);
        d.open(NewWindow { size_hint: Some((408, 907)), float: true, ..new(3) });
        d.give_strip(w(2), w(3));
        let phone = place(&d, 3).unwrap().rect;
        assert_eq!(place(&d, 2).unwrap().rect.x, phone.x + phone.w + d.gap);
        // It has one, so another window of the app does not take it. Nor does
        // a strip take a window, or a window another window.
        d.open(NewWindow { size_hint: Some((408, 907)), float: true, ..new(4) });
        d.give_strip(w(2), w(4));
        d.give_strip(w(3), w(2));
        d.give_strip(w(3), w(4));
        let parents = [2, 3, 4].map(|id| d.windows[&w(id)].parent);
        assert_eq!(parents, [Some(w(3)), None, None]);
        // Its window hides and comes back as a new one.
        d.close(w(3));
        d.give_strip(w(2), w(4));
        assert_eq!(d.windows[&w(2)].parent, Some(w(4)));
    }

    #[test]
    fn a_floating_game_made_full_screen_is_told_the_screens_size() {
        let mut d = desktop(1);
        // As a float rule opens a game.
        d.open(NewWindow { size_hint: Some((854, 480)), float: true, ..new(2) });
        d.focus_window(w(2));
        assert!(d.picks_own_size(w(2)), "floating, it picks its size");
        d.apply(&Action::Fullscreen);
        assert!(!d.picks_own_size(w(2)), "full screen, it is told the screen's");
        d.apply(&Action::Fullscreen);
        assert!(d.picks_own_size(w(2)), "back to floating, its own again");
    }

    #[test]
    fn the_wall_shows_with_no_windows_or_small_floating_ones() {
        let place = |role, rect| Placement { window: w(1), output: A, rect, role };
        let small = IRect { x: 100, y: 100, w: 800, h: 600 };
        let tile = place(Role::Tile, FULL);
        let (float, big) = (place(Role::Float, small), place(Role::Float, FULL));
        assert!(shows_wall(FULL, &[]));
        assert!(shows_wall(FULL, &[&float]));
        assert!(!shows_wall(FULL, &[&float, &tile]), "a tile covers it");
        assert!(!shows_wall(FULL, &[&big]), "a float as big as the screen covers it");
        assert!(!shows_wall(FULL, &[&place(Role::Fullscreen, FULL)]));
        assert!(!shows_wall(FULL, &[&place(Role::DeckCard, small)]), "the deck covers it");
    }

    #[test]
    fn fullscreen_covers_and_returns() {
        let mut d = desktop(2);
        d.set_usable(A, IRect { y: 60, h: 1380, ..FULL });
        assert!(d.apply(&Action::Fullscreen));
        assert_eq!(d.placements().len(), 1);
        assert_eq!(place(&d, 2).unwrap().rect, FULL);
        assert_eq!(place(&d, 2).unwrap().role, Role::Fullscreen);
        d.open(NewWindow { parent: Some(w(2)), dialog: true, ..new(3) });
        assert_eq!(d.placements().len(), 2, "its dialog shows above it");
        d.close(w(3));
        assert!(d.apply(&Action::Fullscreen));
        assert_eq!(place(&d, 2).unwrap().rect.y, 68);
        d.apply(&Action::Fullscreen);
        d.open(new(4));
        assert_eq!(place(&d, 4).unwrap().role, Role::Tile, "a new window is never hidden");
    }

    #[test]
    fn focus_next_reaches_every_window() {
        let mut d = desktop(5);
        d.focus_window(w(4));
        d.apply(&Action::Float);
        d.focus_window(w(5));
        d.apply(&Action::Float);
        d.focus_window(w(2));
        d.apply(&Action::StackInto);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..4 {
            assert!(d.apply(&Action::FocusNext));
            seen.insert(d.focused().unwrap().0);
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
        assert!(!Desktop::new(0).apply(&Action::FocusNext));
        assert!(!desktop(0).apply(&Action::FocusNext));
        assert!(!desktop(1).apply(&Action::FocusNext));
    }

    #[test]
    fn workspace_next_skips_empty_ones() {
        let mut d = desktop(3);
        d.apply(&Action::SendToWorkspace(4));
        d.apply(&Action::SendToWorkspace(9));
        let mut seen = Vec::new();
        for _ in 0..4 {
            assert!(d.apply(&Action::WorkspaceNext));
            seen.push(d.active_workspace(d.current_output().unwrap()).unwrap());
        }
        assert_eq!(seen, [4, 9, 1, 4]);
        assert!(!desktop(1).apply(&Action::WorkspaceNext));
        assert!(!desktop(0).apply(&Action::WorkspaceNext));
    }

    #[test]
    fn move_swaps_tiles() {
        let mut d = desktop(2);
        let (one, two) = (place(&d, 1).unwrap().rect, place(&d, 2).unwrap().rect);
        assert!(d.apply(&Action::Move(Direction::Left)));
        assert_eq!((place(&d, 1).unwrap().rect, place(&d, 2).unwrap().rect), (two, one));
        assert!(!d.apply(&Action::Move(Direction::Left)));
    }

    #[test]
    fn resize_works_from_both_sides() {
        let mut d = desktop(2);
        let before = place(&d, 2).unwrap().rect.w;
        assert!(d.apply(&Action::Resize(Direction::Left)));
        let wider = place(&d, 2).unwrap().rect.w;
        assert!(wider > before);
        // No edge to push on the right, so the left one follows.
        assert!(d.apply(&Action::Resize(Direction::Right)));
        assert_eq!(place(&d, 2).unwrap().rect.w, before);
    }

    #[test]
    fn send_to_workspace_takes_only_the_window() {
        let mut d = desktop(2);
        assert!(d.apply(&Action::SendToWorkspace(5)));
        assert!(place(&d, 2).is_none());
        assert_eq!(d.focused(), Some(w(1)));
        assert!(d.apply(&Action::Workspace(5)));
        assert_eq!(d.focused(), Some(w(2)));
        assert!(!d.apply(&Action::SendToWorkspace(5)));
    }

    #[test]
    fn a_floating_window_sent_away_still_floats() {
        let mut d = desktop(1);
        d.open(NewWindow { max_size: (710, 760), ..new(2) });
        assert!(d.apply(&Action::SendToWorkspace(5)));
        assert!(d.apply(&Action::Workspace(5)));
        assert!(d.floating(w(2)));
    }

    #[test]
    fn other_actions_are_not_layout() {
        let mut d = desktop(1);
        for action in [Action::Close, Action::Quit, Action::Lock, Action::Spawn("x".into())] {
            assert!(!d.apply(&action));
        }
    }

    #[test]
    fn random_actions_hold() {
        let mut d = Desktop::new(8);
        let mut seed = 42u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut alive: Vec<u64> = Vec::new();
        let mut outputs: Vec<u64> = Vec::new();
        let mut last = 0;
        let dir =
            |n| [Direction::Left, Direction::Right, Direction::Up, Direction::Down][n as usize];
        for round in 0..20_000 {
            match next(33) {
                0..=4 if alive.len() < 25 => {
                    last += 1;
                    let parent = (next(4) == 0 && !alive.is_empty())
                        .then(|| w(alive[next(alive.len() as u64) as usize]));
                    let size_hint =
                        (next(3) == 0).then(|| (next(4000) as i32 - 10, next(3000) as i32 - 10));
                    d.open(NewWindow {
                        id: w(last),
                        parent,
                        size_hint,
                        max_size: (0, 0),
                        dialog: parent.is_some(),
                        float: false,
                    });
                    alive.push(last);
                }
                5..=7 if !alive.is_empty() => {
                    let id = alive.swap_remove(next(alive.len() as u64) as usize);
                    d.close(w(id));
                }
                8 => {
                    // Two monitor names that come and go with new ids.
                    if let Some(at) = outputs.iter().position(|o| o % 2 == next(2)) {
                        d.output_removed(OutputId(outputs.swap_remove(at)));
                    } else {
                        let id = round * 2 + if outputs.iter().any(|o| o % 2 == 0) { 1 } else { 0 };
                        if !outputs.iter().any(|o| o % 2 == id % 2) {
                            let (w, h) = (200 + next(2400) as i32, 200 + next(1300) as i32);
                            let area = IRect { x: 2600 * (id % 2) as i32, y: 0, w, h };
                            d.output_added(
                                OutputId(id),
                                if id % 2 == 0 { "one" } else { "two" },
                                area,
                            );
                            outputs.push(id);
                        }
                    }
                }
                9 if !alive.is_empty() => {
                    d.focus_window(w(alive[next(alive.len() as u64) as usize]))
                }
                10..=12 => _ = d.apply(&Action::Focus(dir(next(4)))),
                13 => _ = d.apply(&Action::Move(dir(next(4)))),
                14 => _ = d.apply(&Action::Resize(dir(next(4)))),
                15 | 16 => _ = d.apply(&Action::Workspace(1 + next(4) as u8)),
                17 => _ = d.apply(&Action::SendToWorkspace(1 + next(4) as u8)),
                18 => _ = d.apply(&Action::Fullscreen),
                19 => _ = d.apply(&Action::Float),
                20 | 21 => _ = d.apply(&Action::Deck),
                22 | 23 => _ = d.apply(&Action::DeckMove),
                24 => _ = d.apply(&Action::StackNext),
                25 => _ = d.apply(&Action::StackInto),
                26 => _ = d.apply(&Action::StackOut),
                27 => _ = d.apply(&Action::Dismiss),
                28 => _ = d.apply(&Action::FocusLayer),
                29 => _ = d.apply(&Action::FocusNext),
                30 => _ = d.apply(&Action::WorkspaceNext),
                31 => _ = d.apply(&Action::TurnSplit),
                _ => _ = d.apply(&Action::StackPrev),
            }
            let placed = d.placements();
            let ids: HashSet<_> = placed.iter().map(|p| p.window).collect();
            assert_eq!(ids.len(), placed.len(), "round {round}: placed twice");
            assert!(
                ids.iter().all(|id| alive.contains(&id.0)),
                "round {round}: a closed window is placed"
            );
            assert!(
                placed.iter().all(|p| p.rect.w >= 1 && p.rect.h >= 1),
                "round {round}: empty size"
            );
            assert!(
                placed.iter().all(|p| outputs.contains(&p.output.0)),
                "round {round}: lost output"
            );
            match d.focused() {
                Some(focus) => {
                    assert!(ids.contains(&focus), "round {round}: {focus:?} is focused but hidden")
                }
                None => assert!(
                    ids.is_empty() || outputs.is_empty() || d.active().is_none(),
                    "round {round}"
                ),
            }
            let tiles: Vec<_> = placed.iter().filter(|p| p.role == Role::Tile).collect();
            for (i, a) in tiles.iter().enumerate() {
                assert!(
                    tiles[i + 1..].iter().all(|b| !overlap(a.rect, b.rect)),
                    "round {round}: tiles overlap"
                );
            }
            let mut known: Vec<_> = d.windows().map(|w| w.0).collect();
            let mut expected = alive.clone();
            known.sort_unstable();
            expected.sort_unstable();
            assert_eq!(known, expected, "round {round}: a window got lost");
        }
    }

    #[test]
    fn a_window_goes_back_where_it_was_kept() {
        let mut d = desktop(1);
        d.open(NewWindow { float: true, ..new(2) });
        assert!(d.send(w(1), A, 3));
        let float = IRect { x: 100, y: 200, w: 640, h: 360 };
        d.restore_float(w(2), float);
        assert_eq!(d.home_of(w(1)), Some((A, 3, None)), "a tile, on workspace 3");
        assert_eq!(d.home_of(w(2)), Some((A, 1, Some(float))), "a float, where it was");
        assert_eq!(place(&d, 2).unwrap().rect, float);
    }
}
