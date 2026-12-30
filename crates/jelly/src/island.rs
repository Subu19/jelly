//! The shell: our own program for bar, launcher and notifications. It draws
//! only content. The glass below it is drawn here, so it can bend what is
//! behind it and flow from one shape into the next.

use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Child, Command},
    sync::Arc,
    time::{Duration, Instant},
};

use jelly_core::{
    blob::GlassShape,
    centre::Centre,
    desktop::OutputId,
    dwindle::WindowId,
    geom::Rect,
    goo::Goo,
    ipc::{
        BUBBLE, CENTRE, DROP, Event, MonitorState, PANEL, PILL, Panel, STATUS, State, TOOLS, TRAY,
        WORKSPACES, WindowName, is_beside,
    },
    session,
    theme::{CENTRE_SIZE, DROP_RADIUS, PANEL_RADIUS},
};
use jelly_glass::{GlassElement, GlassStyle, Rung};
use smithay::{
    backend::{
        input::{InputTime, KeyState},
        renderer::element::Id,
    },
    desktop::{LayerSurface, Window, layer_map_for_output},
    input::keyboard::{KeyboardTarget, Keycode, ModifiersState},
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{self, Event as ChannelEvent},
            timer::{TimeoutAction, Timer},
        },
        rustix::{
            io::{FdFlags, fcntl_setfd},
            net::sockopt::socket_peercred,
            process::{Pid, Signal, kill_process},
        },
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Physical, Point, Rectangle, SERIAL_COUNTER},
};
use tracing::{info, warn};

use crate::{
    handlers::has_picture,
    ipc::names,
    paint::{Shaders, Still},
    pane::{Material, Pane, Skin, glass, on_output, style},
    parts::PillParts,
    state::{ClientState, Jelly},
};

const PROGRAM: &str = "jelly-shell";
const MAX_STARTS: usize = 3;
/// Shapes closer than this flow into each other.
pub(crate) const FUSE: f32 = 16.0;
/// A pill taller than this has grown to show something.
const BUSY: f32 = 40.0;
/// The corners of a grown pill, like the island of a phone.
const GROWN_RADIUS: f32 = 28.0;
/// The glass behind the active workspace.
const LENS_HEIGHT: f32 = 28.0;
/// Keys typed before the launcher shows wait for it this long.
const PATIENCE: Duration = Duration::from_millis(500);
/// Without a panel for this long after asking, the shell counts as hung.
const HUNG: Duration = Duration::from_secs(3);

/// The glass of one monitor: the island, and the drops that split off it.
pub struct Island {
    id: Id,
    /// The island's one glass: the pill on the bar, and on an empty
    /// workspace the master in the middle, the same glass moving between.
    pane: Pane,
    /// Drawn under the windows, as the master is: from when it leaves for
    /// the middle until it is back on the bar, where nothing covers it.
    low: bool,
    /// A notice while the island is down: one of the master's drops flies
    /// up to the bar and grows into it, and goes back to it once read.
    notice: Pane,
    /// The glass of the shell's windows growing out of the island or going
    /// back into it: one with the island's, goo and all.
    pub windows: Vec<GlassShape>,
    /// How frosted the island is for those windows' glass, 0 to 1: it
    /// clears slowly once they are back in, never in one frame.
    frost: f32,
    /// The pill when nothing else is open.
    home: Rect,
    /// A panel is open; it poured out of the pill.
    open: bool,
    /// The panel's glass, which flows out of the pill and back into it, or
    /// out of the master in the middle, whose glass it holds meanwhile.
    panel: Pane,
    /// What the panel showed when it was last drawn, and where: it fades as
    /// the glass shrinks after the panel itself is gone.
    pub ghost: Option<(Point<i32, Physical>, Vec<Still>)>,
    /// What the open panel poured out of, and goes back into, wherever it
    /// has gone meanwhile.
    parent: Parent,
    /// The blob beside the pill it hangs under, as last seen: the status
    /// icons or the tray. Closed, it goes back into that one.
    mouth: Option<Rect>,
    drops: Vec<(LayerSurface, Pane)>,
    /// The drops still joined to the pill; tearing off shakes it.
    joined: Vec<LayerSurface>,
    /// The workspaces and the status icons, each its own piece of glass.
    sats: Vec<(LayerSurface, Pane)>,
    /// Where the shell says the active workspace is in the pill.
    pub selector: Option<(f32, f32)>,
    /// The glass behind it, which slides from number to number.
    lens: Pane,
    /// Test drops, for feeling and tuning the goo.
    goo: Option<Goo>,
    /// The master in the middle of an empty workspace, below the windows.
    pub centre: Centre,
    centre_id: Id,
    /// What the pill holds, each part on its way.
    pub parts: PillParts,
    /// The shell names them, so that each is cut to the glass by itself.
    pub named: bool,
    /// What the shell says the open panel's knobs are.
    pub knobs: Vec<[f32; 5]>,
    /// Their glass, and what kind each is: 0 a frosted thumb, 1 one held
    /// and lifted into a clear lens, 2 a clear selection or button, 3 a
    /// button under a press, 4 a clear one, 5 a thumb under the pointer
    /// and 6 a live lens on a control the shell moves, exactly where drawn.
    knob_panes: Vec<(Pane, u8)>,
    /// Where the open panel's surface is.
    panel_at: Option<Rect>,
    /// The open panel's content has come, and the panel only changes size
    /// where it hangs, as when a row comes or the next panel swaps in: the
    /// content and the knobs stay while the glass follows.
    steady: bool,
    jelly: f32,
}

/// The shell opens something that takes the keys.
pub struct Opening {
    keys: Vec<(Keycode, ModifiersState)>,
    timer: Option<RegistrationToken>,
}

/// A knob that is a live lens: a control the shell moves under the pointer.
const LIVE: u8 = 6;

/// How far a knob moves before it counts as another knob, not a slide.
const JUMP: f32 = 40.0;

/// A knob that lands on another thing is there at once: glass never morphs
/// from one control into another. Small moves, a switch sliding or a thumb
/// dragged, still spring, and so does a knob of the same size along its
/// row: a choice changing.
fn jumps(was: Rect, to: Rect) -> bool {
    let ([ax, ay], [bx, by]) = (was.center(), to.center());
    let along = (ay - by).abs() < 0.5 && (was.w - to.w).abs() < 0.5;
    (ax - bx).hypot(ay - by) > JUMP && !along
}

/// The blob beside the pill a panel pours out of: the one whose right edge
/// it hangs under, the status icons or the tray beside them. Not the one
/// whose middle is nearer: a wide Wi-Fi panel is nearer the tray's.
/// What a panel came out of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Parent {
    /// The island: the pill, or the master while it is down.
    Body,
    /// The status icons or the tray beside it.
    Icons,
}

/// Where the pill is: it hangs from the middle of the monitor. Asked for
/// another size, a surface is placed for that at once, while its picture
/// still has the old one: without this it would jump aside for a frame.
fn hung(place: Rectangle<i32, Logical>, area: Rectangle<i32, Logical>) -> Rect {
    let (w, h) = (place.size.w as f32, place.size.h as f32);
    let middle = area.loc.x as f32 + area.size.w as f32 / 2.0;
    Rect { x: middle - w / 2.0, y: place.loc.y as f32, w, h }
}

fn rect_of(shape: GlassShape) -> Rect {
    let ([x, y], [w, h]) = (shape.center, shape.half);
    Rect { x: x - w, y: y - h, w: 2.0 * w, h: 2.0 * h }
}

/// Just inside `rect`: what lies right on glass fuses into a blob a little
/// bigger than it, which would shrink at once as it goes.
fn inset(rect: Rect, radius: f32) -> (Rect, f32) {
    let by = FUSE.min(rect.w / 4.0).min(rect.h / 4.0);
    let inside =
        Rect { x: rect.x + by, y: rect.y + by, w: rect.w - 2.0 * by, h: rect.h - 2.0 * by };
    (inside, (radius - by).max(0.0))
}

fn mouth(panel: Option<Rect>, icons: Option<Rect>, tray: Option<Rect>) -> Option<Rect> {
    match (icons, tray, panel) {
        (Some(icons), Some(tray), Some(place)) => {
            let away = |r: Rect| (r.x + r.w - (place.x + place.w)).abs();
            Some(if away(tray) < away(icons) { tray } else { icons })
        }
        (icons, tray, _) => icons.or(tray),
    }
}

impl Island {
    /// The open panel goes at once, glass and knobs: the screenshot tool
    /// froze it into its picture, which it must not be drawn over.
    pub fn drop_panel(&mut self) {
        self.panel = Pane::new();
        self.ghost = None;
        self.knobs.clear();
        self.knob_panes.clear();
        self.panel_at = None;
    }

    /// What the closed panel showed, fading as its glass shrinks.
    pub fn ghost(&self) -> Vec<Still> {
        let alpha = self.panel.text();
        let ghost = self.ghost.as_ref().filter(|_| self.panel_at.is_none() && alpha > 0.004);
        ghost.map_or_else(Vec::new, |(at, parts)| parts.iter().map(|p| p.at(*at, alpha)).collect())
    }

    /// The pill is meant to be on the bar, not hidden while the master is
    /// in the middle. Not how far its glass has come: the pill grows under
    /// the pointer, and judged by its glass it would let go of the pointer
    /// that grew it, shrink back, take it again, and flap.
    pub fn pill_wanted(&self) -> bool {
        if self.low { self.notice.wanted() } else { self.pane.wanted() }
    }

    /// How much the clock on the master shows.
    pub fn clock(&self) -> f32 {
        if self.low { self.centre.text(self.pane.shape()) } else { 0.0 }
    }

    /// Where the island's glass is now, as a rectangle and its roundness:
    /// what comes out of it starts there, and what goes back goes there.
    /// Just inside it: glass lying right on it would fuse into a blob a
    /// little bigger than it, which would shrink at once as it goes.
    fn body(&self) -> (Rect, f32) {
        let shape = self.pane.shape();
        inset(rect_of(shape), shape.radius.min(shape.half[0]).min(shape.half[1]))
    }

    /// Where the island's glass is going, for what goes back into it: the
    /// two meet on the way, never a detour to where it was. Just inside
    /// it, as [`Island::body`]. `None` while it shows nowhere.
    pub fn body_now(&self) -> Option<(Rect, f32)> {
        if !self.pane.wanted() {
            return None;
        }
        let place = self.pane.place();
        let radius = match self.centre.down() {
            true => place.w.min(place.h) / 2.0,
            false => (place.h / 2.0).min(GROWN_RADIUS),
        };
        Some(inset(place, radius))
    }

    /// Drawn under the windows: the island is down, or not back on the bar.
    /// Something went back into it, as a drop: it stretches after it and
    /// wobbles, as when a panel is swallowed.
    pub fn take_in(&mut self) {
        if self.pane.shown() && !self.low {
            self.pane.tug([0.0, 1.0]);
            self.pane.jolt();
        }
    }

    pub fn low(&self) -> bool {
        self.low
    }

    /// How much of the pill's parts shows: all while the glass is about where
    /// the pill hangs, none while it travels to or from the middle.
    fn near_home(&self) -> f32 {
        let (glass, home) = (rect_of(self.pane.shape()), self.home);
        let ([x, _], [hx, _]) = (glass.center(), home.center());
        let off = (glass.y - home.y).abs().max((x - hx).abs());
        self.pane.opacity() * (1.0 - (off - 16.0) / 24.0).clamp(0.0, 1.0)
    }

    /// The island's glass, from the middle of the top edge of `pill`.
    pub fn glass_on(&self, pill: Rect) -> Rect {
        let glass = rect_of(self.pane.shape());
        Rect { x: glass.x - pill.center()[0], y: glass.y - pill.y, ..glass }
    }

    /// True while anything that is drawn moves. `covered`: a fullscreen
    /// window hides the pill and what sits on it, as in [`Island::glass`],
    /// so their motion is no reason to draw.
    pub fn step(&mut self, dt: f32, covered: bool) -> bool {
        let travels = self.pane.step(dt);
        let mut hidden = self.lens.step(dt) | self.notice.step(dt);
        let mut moving = self.panel.step(dt);
        // Where the pill is not seen, what it holds need not travel.
        if covered || self.low {
            self.parts.rest();
        } else {
            hidden |= self.parts.step(dt);
        }
        self.give_back();
        // On the bar a fullscreen window hides it; down, it is what shows.
        if self.low {
            moving |= travels
        } else {
            hidden |= travels
        }
        // What came out of the master and lies over it: its drops go in,
        // and come out again once it has gone back in.
        let goal = f32::from(u8::from(!self.windows.is_empty()));
        let was = self.frost;
        self.frost = match goal > was {
            true => (was + dt * 4.0).min(goal),
            false => (was - dt * 4.0).max(goal),
        };
        moving |= self.frost != was;
        let over = self.panel.shown() && self.parent == Parent::Body;
        self.centre.cover(over || !self.windows.is_empty());
        moving |= self.centre.step(dt, travels);
        // Back on the bar it is drawn there again, over the windows: only
        // once it is there, where none covers it, so nothing pops.
        if self.centre.down() {
            self.low = true;
        } else if self.low {
            let at = rect_of(self.pane.shape());
            let home = self.home;
            let near = |a: f32, b: f32| (a - b).abs() < 4.0;
            let there = near(at.x, home.x) && near(at.y, home.y) && near(at.h, home.h);
            self.low = !(there || !self.pane.shown());
        }
        self.place_knobs();
        for (pane, _) in &mut self.knob_panes {
            hidden |= pane.step(dt);
        }
        // Gone and faded: forgotten.
        while self.knob_panes.len() > self.knobs.len()
            && self.knob_panes.last().is_some_and(|(pane, _)| !pane.shown())
        {
            self.knob_panes.pop();
        }
        for (layer, pane) in &mut self.sats {
            let moves = pane.step(dt);
            if covered && !layer.namespace().starts_with(TOOLS) {
                hidden |= moves;
            } else {
                moving |= moves;
            }
        }
        if let Some(goo) = &mut self.goo {
            let pill = self.pane.shape();
            let [x, y] = pill.center;
            let [w, h] = pill.half;
            goo.set_master(Rect { x: x - w, y: y - h, w: 2.0 * w, h: 2.0 * h }, pill.radius);
            moving |= goo.step(dt);
            if goo.is_empty() {
                self.goo = None;
            }
        }
        // A drop that leaves the pill's reach tears off: the pill wobbles.
        let pill = self.home;
        let apart = |r: Rect| {
            let gap_x = (r.x - (pill.x + pill.w)).max(pill.x - (r.x + r.w));
            let gap_y = (r.y - (pill.y + pill.h)).max(pill.y - (r.y + r.h));
            gap_x.max(gap_y) > FUSE
        };
        let mut torn = false;
        self.joined.retain(|layer| {
            let drop = self.drops.iter().find(|(known, _)| known == layer);
            let off = drop.is_none_or(|(_, pane)| {
                let s = pane.shape();
                let r = Rect {
                    x: s.center[0] - s.half[0],
                    y: s.center[1] - s.half[1],
                    w: 2.0 * s.half[0],
                    h: 2.0 * s.half[1],
                };
                apart(r)
            });
            torn |= off && drop.is_some();
            !off
        });
        if torn && self.pane.shown() && !self.low {
            self.pane.jolt();
            hidden = true;
        }
        self.drops.retain_mut(|(layer, pane)| {
            let moves = pane.step(dt);
            moving |= moves;
            // Back in the pill, it is part of it.
            moves || layer.alive() && has_picture(layer.wl_surface())
        });
        moving || hidden && !covered
    }

    /// The glass under a press gives a little; a release lets all go.
    /// True if anything changes.
    pub fn press(&mut self, (x, y): (f32, f32), down: bool) -> bool {
        let inside = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        let mut any = false;
        let mut push = |pane: &mut Pane| {
            if !down || pane.shown() && inside(pane.place()) {
                any |= pane.press(down);
            }
        };
        // The island's glass, on the bar or as the master in the middle.
        push(&mut self.pane);
        self.sats.iter_mut().for_each(|(_, pane)| push(pane));
        any
    }

    /// A panel gone back into what it came out of shows nothing any more.
    fn give_back(&mut self) {
        if !self.panel.shown() {
            self.ghost = None;
        }
    }

    fn settle(&mut self) {
        self.pane.settle();
        self.parts.rest();
        self.lens.settle();
        self.panel.settle();
        self.notice.settle();
        self.give_back();
        self.centre.settle();
        self.low = self.centre.down();
        self.place_knobs();
        self.knob_panes.iter_mut().for_each(|(pane, _)| pane.settle());
        self.drops.retain(|(layer, _)| layer.alive() && has_picture(layer.wl_surface()));
        self.drops.iter_mut().for_each(|(_, pane)| pane.settle());
        self.sats.iter_mut().for_each(|(_, pane)| pane.settle());
    }

    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Skin,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
        covered: bool,
    ) -> Option<GlassElement> {
        // A fullscreen window covers the pill, but not what pours out of it.
        // Down in the middle, the island and what came out of it are drawn
        // under the windows instead, in `low_glass`.
        let up = !self.low;
        let island = (!covered && up).then_some(&self.pane).filter(|pane| pane.shown());
        let notice = (!covered).then_some(&self.notice).filter(|pane| pane.shown());
        // Over the windows unless it lies on the master down in the middle.
        let here = up || self.parent == Parent::Icons || !self.centre.down();
        let panel = Some(&self.panel).filter(|pane| pane.shown() && here);
        let opacity = island.into_iter().chain(panel).chain(notice).map(Pane::opacity);
        let opacity = opacity.reduce(f32::max).unwrap_or(1.0);
        let windows = if up { self.windows.clone() } else { Vec::new() };
        let panel = panel.map(Pane::shape).into_iter().chain(windows);
        let panel = panel.chain(notice.map(Pane::shape));
        // They sit apart from the pill and never flow into it. Before the
        // drops, so that they always fit.
        // The screenshot tool's toolbar shows over its frozen screen.
        let kept = |layer: &LayerSurface| !covered || layer.namespace().starts_with(TOOLS);
        let sats = self.sats.iter().filter(|(layer, _)| kept(layer)).map(|(_, pane)| pane.shape());
        let sats = sats.map(|shape| GlassShape { fuse: 0.5, ..shape });
        let drops = sats.chain(self.drops.iter().map(|(_, pane)| pane.shape()));
        let shapes: Vec<_> = match &self.goo {
            // Its master stands in for the pill.
            Some(goo) => goo.shapes().into_iter().chain(panel).chain(drops).collect(),
            None => island.map(Pane::shape).into_iter().chain(panel).chain(drops).collect(),
        };
        let shapes: Vec<_> = shapes
            .into_iter()
            .take(jelly_glass::MAX_SHAPES)
            .map(|shape| on_output(shape, corner, scale))
            .collect();
        // One glass for all of it: a lens, frosting over as a panel or a
        // notice with words on it pours out.
        let words = self.panel.shown().then(|| self.panel.opacity());
        // A window's glass while it grows or goes back is frosted, as it is.
        let words = words.into_iter().chain(up.then_some(self.frost));
        let words = words.into_iter().chain(self.drops.iter().map(|(_, pane)| pane.opacity()));
        let words = words.fold(0.0, f32::max);
        let lens = style(look, Material::Lens, scale);
        let mut mixed = lens.mix(style(look, Material::Panel, scale), words);
        // A window's glass grows as the glass the window will have, so
        // nothing changes where the island hands it over.
        if up && !self.panel.shown() {
            mixed = mixed.mix(style(look, Material::Window, scale), self.frost);
        }
        let style = GlassStyle { opacity, ..mixed };
        (!shapes.is_empty())
            .then(|| glass(shaders, self.id.clone(), shapes, FUSE * scale, style, rung))
    }

    /// The knobs ride on the panel's glass as it moves, and come once it
    /// has nearly grown to its size.
    fn place_knobs(&mut self) {
        let glass = self.panel.shape();
        let (cx, cy, hw, hh) = (glass.center[0], glass.center[1], glass.half[0], glass.half[1]);
        let on = self.panel_at.filter(|at| {
            self.panel.shown() && (self.steady || 2.0 * hw > at.w * 0.85 && 2.0 * hh > at.h * 0.85)
        });
        let knobs: Vec<(Rect, u8)> = on
            .map(|at| {
                // Where the shell drew them: the panel's words are there
                // already while its glass still grows, and the knobs must
                // sit on them, not be squeezed into the growing glass.
                let (sx, sy, ox, oy) = (1.0, 1.0, at.x, at.y);
                let place = |&[x, y, w, h, kind]: &[f32; 5]| {
                    let kind = kind.round().clamp(0.0, 6.0) as u8;
                    // Lifted, it swells into a lens; pressed, it swells;
                    // under the pointer, a little, and wobbles as it does.
                    let grow = match kind {
                        1 => 1.35,
                        3 => 1.18,
                        4 | 5 => 1.12,
                        _ => 1.0,
                    };
                    let (gw, gh) = (w * grow, h * grow);
                    let (mx, my) = (ox + (x + w / 2.0) * sx, oy + (y + h / 2.0) * sy);
                    (Rect { x: mx - gw / 2.0, y: my - gh / 2.0, w: gw, h: gh }, kind)
                };
                self.knobs.iter().map(place).collect()
            })
            .unwrap_or_default();
        let riding = on.is_some_and(|at| {
            let [ax, ay] = at.center();
            (2.0 * hw - at.w).abs() > 0.5
                || (2.0 * hh - at.h).abs() > 0.5
                || (cx - ax).hypot(cy - ay) > 0.5
        });
        if self.knob_panes.len() < knobs.len() {
            self.knob_panes.resize_with(knobs.len(), || (Pane::new(), 0));
        }
        for (at, (pane, kind)) in self.knob_panes.iter_mut().enumerate() {
            let knob = knobs.get(at).copied();
            *kind = knob.map_or(*kind, |(_, k)| k);
            let place = knob.map(|(rect, _)| rect);
            if let Some(rect) = place.filter(|rect| pane.shown() && jumps(pane.place(), *rect)) {
                pane.start_from(rect, rect.h.min(rect.w) / 2.0, self.jelly);
            }
            match place {
                // While the panel still moves, its knobs ride on it exactly:
                // springs of their own would trail behind, as if sliding in.
                // A panel that only changes size stays put: a switch flipped
                // as it does still slides.
                // A live lens: the shell springs it already; a spring here
                // would trail behind the control it lies on.
                Some(rect) if riding && !self.steady || *kind == LIVE => {
                    pane.set(Some(rect), rect.h.min(rect.w) / 2.0, self.jelly);
                    pane.settle();
                }
                Some(rect) => pane.set(Some(rect), rect.h.min(rect.w) / 2.0, self.jelly),
                // Gone from the panel: gone at once, never fading over the
                // next page's controls.
                None => *pane = Pane::new(),
            }
        }
    }

    /// The island under the windows: down in the middle as the master, or
    /// on its way, with what came out of it there.
    pub fn low_glass(
        &self,
        shaders: &Shaders,
        look: Skin,
        rung: Rung,
        accent: [u8; 3],
        corner: Point<i32, Logical>,
        scale: f32,
    ) -> Option<GlassElement> {
        if !self.low || !self.pane.shown() {
            return None;
        }
        let master = self.centre.shapes(self.pane.shape());
        let panel = Some(&self.panel)
            .filter(|p| p.shown() && self.parent == Parent::Body && self.centre.down());
        // The island first, then what came out of it, then its own drops:
        // those go first when there are too many.
        let (first, rest) = master.split_at(master.len().min(1));
        let shapes = first.iter().copied().chain(panel.map(Pane::shape));
        let shapes = shapes.chain(self.windows.iter().copied()).chain(rest.iter().copied());
        let shapes: Vec<_> = shapes
            .take(jelly_glass::MAX_SHAPES)
            .map(|shape| on_output(shape, corner, scale))
            .collect();
        // Frosted as the panel's words show, clear again as they go: never
        // a step when the panel has gone back in.
        let words = panel.map_or(0.0, Pane::text);
        let words = words.max(self.frost);
        let mut mixed =
            style(look, Material::Lens, scale).mix(style(look, Material::Panel, scale), words);
        if panel.is_none() {
            mixed = mixed.mix(style(look, Material::Window, scale), self.frost);
        }
        let mut style = mixed;
        // The music lights it from inside in the accent's colour.
        let glow = self.centre.glow() * 0.35;
        let accent = accent.map(|v| f32::from(v) / 255.0);
        for (tint, accent) in style.tint.iter_mut().zip(accent) {
            *tint += (accent - *tint) * glow;
        }
        (!shapes.is_empty())
            .then(|| glass(shaders, self.centre_id.clone(), shapes, FUSE * scale, style, rung))
    }

    /// The knobs of the open panel: frosted white at rest, a clear lens
    /// while held.
    pub fn knobs(
        &self,
        shaders: &Shaders,
        look: Skin,
        corner: Point<i32, Logical>,
        scale: f32,
        front: bool,
    ) -> Vec<GlassElement> {
        // Thumbs lie in front of what the panel draws; selections behind
        // its words, which stay sharp.
        let here = |(_, kind): &&(Pane, u8)| (*kind < 2 || *kind >= 5) == front;
        // A live lens only where glass bends: elsewhere its tint is solid
        // and would hide the control.
        let liquid = look.look == jelly_core::config::Look::Liquid;
        // ponytail: one element per knob, each copies what is behind it.
        // Fine for the handful a panel has; share one pass if it shows up.
        let tint = |kind: u8| match kind {
            0 => [0.97, 0.97, 1.0, 0.86],
            1 => [1.0, 1.0, 1.0, 0.04],
            3 => [1.0, 1.0, 1.0, 0.2],
            // Under the pointer: a clear drop lit a little, a thumb whiter.
            4 => [1.0, 1.0, 1.0, 0.17],
            5 => [1.0, 1.0, 1.0, 0.94],
            _ => [1.0, 1.0, 1.0, 0.12],
        };
        // A live lens fades with the control's drawn look under it.
        let shown =
            |at: usize| self.knobs.get(at).map_or(1.0, |k| jelly_core::ipc::live_shown(k[4]));
        let glass = |(at, (pane, kind)): (usize, &(Pane, u8))| match *kind {
            LIVE if !liquid => None,
            LIVE => pane.glass_as(shaders, look, corner, scale, Material::Control, None, shown(at)),
            kind => {
                let tint = Some(tint(kind));
                pane.glass_as(shaders, look, corner, scale, Material::Panel, tint, 1.0)
            }
        };
        let panes = self.knob_panes.iter().enumerate();
        panes.filter(|(_, knob)| here(knob)).filter_map(glass).collect()
    }

    /// The lens behind the active workspace, in the accent's color.
    pub fn lens(
        &self,
        shaders: &Shaders,
        look: Skin,
        accent: [u8; 3],
        corner: Point<i32, Logical>,
        scale: f32,
        covered: bool,
    ) -> Option<GlassElement> {
        if covered || self.open {
            return None;
        }
        let [r, g, b] = accent.map(|v| f32::from(v) / 255.0);
        let tint = Some([r, g, b, 0.5]);
        self.lens.glass_as(shaders, look, corner, scale, Material::Panel, tint, 1.0)
    }
}

/// Whether two `/proc/<pid>/exe` links are one program. A program replaced
/// by an update reads "... (deleted)" in the processes still running it.
pub fn same_program(a: &std::path::Path, b: &std::path::Path) -> bool {
    let bare = |path: &std::path::Path| {
        let text = path.to_string_lossy();
        text.strip_suffix(" (deleted)").unwrap_or(&text).to_owned()
    };
    bare(a) == bare(b)
}

/// Finds the program: next to our own, else installed.
pub fn program(testing: bool) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("JELLY_SHELL") {
        return Some(named.into()).filter(|path: &PathBuf| path.is_file());
    }
    if testing {
        return None;
    }
    let beside = std::env::current_exe().ok().map(|exe| exe.with_file_name(PROGRAM));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installed = std::env::split_paths(&path).map(|dir| dir.join(PROGRAM));
    beside.into_iter().chain(installed).find(|path| path.is_file())
}

impl Jelly {
    pub fn start_shell(&mut self) {
        if !self.config.shell {
            return;
        }
        let Some(program) = program(self.options.test) else {
            return info!(
                "no {PROGRAM}, so there is no bar and the launcher comes from the config"
            );
        };
        self.shell_starts.retain(|start| start.elapsed() < Duration::from_secs(60));
        if self.shell_starts.len() >= MAX_STARTS {
            return warn!("{PROGRAM} keeps crashing, going on without it");
        }
        self.shell_starts.push(Instant::now());
        self.spawn_shell(&program);
    }

    fn spawn_shell(&mut self, program: &PathBuf) {
        let mut child = match self.run_shell(program) {
            Ok(child) => child,
            Err(error) => return warn!("could not start {}: {error}", program.display()),
        };
        let pid = child.id();
        self.shell_pid = Some(pid);
        let client = self.shell_client.clone();
        let (sender, ended) = channel::channel();
        std::thread::spawn(move || {
            let _ = sender.send(child.wait().map(|status| status.to_string()));
        });
        let added = self.handle.insert_source(ended, move |event, _, jelly| {
            if let ChannelEvent::Msg(how) = event {
                warn!("{PROGRAM} ended: {}", how.unwrap_or_else(|error| error.to_string()));
                // Whatever still holds its socket, its surfaces go with it:
                // a dead shell's pill must never stay on the bar.
                if let Some(client) = &client {
                    let reason = smithay::reexports::wayland_server::backend::DisconnectReason::ConnectionClosed;
                    jelly.dh.backend_handle().kill_client(client.id(), reason);
                }
                // One that was replaced by a newer one is simply gone.
                if jelly.shell_pid != Some(pid) {
                    return;
                }
                (jelly.shell_pid, jelly.shell_client) = (None, None);
                // The new one died while taking over: the old one stays.
                if let Some((old, client)) = jelly.old_shell.take() {
                    warn!("the new {PROGRAM} did not start, keeping the one before");
                    (jelly.shell_pid, jelly.shell_client) = (Some(old), Some(client));
                    jelly.reopen.clear();
                    return;
                }
                jelly.start_shell();
            }
        });
        if let Err(error) = added {
            warn!("cannot watch {PROGRAM}: {error}");
        }
    }

    /// Starts the shell on disk next to the running one, which ends once the
    /// new one has drawn its pill, so the bar never blinks. Its Files and
    /// Settings windows open again in the new one, where they were.
    pub fn reload_shell(&mut self) {
        if self.old_shell.is_some() {
            return;
        }
        let (Some(pid), Some(client)) = (self.shell_pid, self.shell_client.clone()) else {
            // None runs, maybe given up on: a new one gets a fresh start.
            self.shell_starts.clear();
            return self.start_shell();
        };
        let Some(program) = program(self.options.test).filter(|_| self.config.shell) else {
            return;
        };
        info!("starting the new {PROGRAM}");
        let theirs = |win: &&crate::state::Win| {
            win.surface().client().is_some_and(|c| c.id() == client.id())
        };
        let places: Vec<_> =
            self.windows.iter().filter(theirs).map(|win| self.place_of(win)).collect();
        self.reopen =
            places.iter().filter_map(|place| session::shell_event(&place.app_id)).collect();
        self.expect(places);
        self.old_shell = Some((pid, client));
        self.spawn_shell(&program);
        // One that takes long to draw still takes over in the end.
        // cost: one wake, once per shell start: a deadline.
        let timer = Timer::from_duration(HUNG);
        let added = self.handle.insert_source(timer, move |_, _, jelly| {
            if jelly.old_shell.as_ref().is_some_and(|(old, _)| *old == pid) {
                warn!("the new {PROGRAM} is slow to draw, ending the old one anyway");
                jelly.end_old_shell();
            }
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("cannot time the new {PROGRAM}: {error}");
        }
    }

    /// The new shell has drawn: the old one goes.
    pub fn end_old_shell(&mut self) {
        let Some((pid, _)) = self.old_shell.take() else { return };
        if let Some(pid) = Pid::from_raw(pid as i32) {
            let _ = kill_process(pid, Signal::TERM);
        }
    }

    /// Tells a shell that just started to listen what the one before had open.
    pub fn greet_shell(&mut self, stream: &mut UnixStream) {
        use std::io::Write;
        for event in std::mem::take(&mut self.reopen) {
            if let Ok(mut line) = serde_json::to_vec(&event) {
                line.push(b'\n');
                let _ = stream.write_all(&line);
            }
        }
    }

    /// The shell gets a connection of its own, so no other program can pass
    /// as the island.
    fn run_shell(&mut self, program: &PathBuf) -> Result<Child, Box<dyn std::error::Error>> {
        let (ours, its) = UnixStream::pair()?;
        let data = ClientState { shell: true, ..ClientState::default() };
        self.shell_client = Some(self.dh.insert_client(ours, Arc::new(data))?);
        let mut command = Command::new(program);
        self.give_env(&mut command);
        use std::os::fd::AsRawFd;
        command.env("WAYLAND_SOCKET", its.as_raw_fd().to_string());
        // This one program inherits it.
        fcntl_setfd(&its, FdFlags::empty())?;
        Ok(command.spawn()?)
    }

    // Glass

    pub fn is_shell(&self, layer: &LayerSurface) -> bool {
        // A session under test has no shell: a test's bar or panel stands
        // in for it.
        let name = layer.namespace();
        let stands_in = name.starts_with(PILL) || name.starts_with(WORKSPACES) || name == PANEL;
        if self.options.test && stands_in {
            return true;
        }
        let client = layer.wl_surface().client();
        client.is_some_and(|c| c.get_data::<ClientState>().is_some_and(|data| data.shell))
    }

    /// The shell's own window (Settings, Files…): trusted with glass behind
    /// its menus, and it grows out of the island even as a tile.
    pub fn shells_own(&self, window: &Window) -> bool {
        let client = window.toplevel().and_then(|t| t.wl_surface().client());
        let shell =
            client.as_ref().is_some_and(|c| c.get_data::<ClientState>().is_some_and(|d| d.shell));
        // A session under test has no shell: its own windows stand in. Reel is
        // an app of its own, there as well.
        let name = names(window).0;
        if shell || self.options.test && name.starts_with("jelly-") && name != "jelly-reel" {
            return true;
        }
        // trust: the executable is the boundary, not the app id: a client that
        // only claims `jelly-files` gets nothing. Asked once, as it maps.
        let pid = client.and_then(|c| c.get_credentials(&self.dh).ok()).map(|c| c.pid as u32);
        pid.is_some_and(|pid| self.runs_shell_program(pid))
    }

    /// Whether window `id` grows out of the island and goes back into it:
    /// the shell's own, and anyone's that floats, like a dialog. Not the
    /// same as being the shell's, which also trusts it with menu glass.
    pub fn grows(&self, id: WindowId, ours: bool) -> bool {
        ours || self.desktop.floating(id)
    }

    /// Where the window `id` grows out of and goes back into: the
    /// master while it is down in the middle of the window's monitor, else
    /// the pill, which stretches after it.
    pub fn sprout(&mut self, id: WindowId) -> Option<(Rect, f32)> {
        // Reduced motion: it fades in where it opens instead.
        if !self.animates() || self.config.ui.reduce_motion {
            return None;
        }
        let here = self.desktop.placements().into_iter().find(|p| p.window == id);
        let output = here.map(|p| p.output).or_else(|| self.desktop.current_output())?;
        let island = self.islands.get_mut(&output)?;
        if !island.pane.shown() {
            return None;
        }
        // Pulled out of it: it stretches after what leaves.
        if !island.low {
            island.pane.tug([0.0, 1.0]);
        }
        Some(island.body())
    }

    /// How much of a surface shows while the glass below it is on its way.
    pub fn island_text(&self, output: OutputId, layer: &LayerSurface) -> f32 {
        let Some(island) = self.islands.get(&output).filter(|_| self.is_shell(layer)) else {
            return 1.0;
        };
        let name = layer.namespace();
        if is_beside(name) {
            let mut sats = island.sats.iter();
            return sats.find(|(sat, _)| sat == layer).map_or(1.0, |(_, pane)| pane.text());
        }
        if name == PANEL {
            return if island.steady { island.panel.opacity() } else { island.panel.text() };
        }
        if name.starts_with(CENTRE) {
            return island.clock();
        }
        // Down, what the pill says is on the notice that flew up from it.
        if name.starts_with(PILL) {
            return match (island.low, island.named) {
                (true, _) => island.notice.text(),
                // Its parts are cut to the glass, one by one.
                (false, true) => island.near_home(),
                (false, false) => island.pane.text(),
            };
        }
        let mut drops = island.drops.iter();
        drops.find(|(drop, _)| drop == layer).map_or(1.0, |(_, pane)| pane.text())
    }

    /// The pill of the monitor `id`: its surface, and where that lies.
    pub fn pill_on(&self, id: OutputId) -> Option<(WlSurface, Rect)> {
        let screen = self.screens.iter().find(|screen| screen.id == id)?;
        let map = layer_map_for_output(&screen.output);
        let ours = |l: &&LayerSurface| l.namespace().starts_with(PILL) && self.is_shell(l);
        let layer = map.layers().find(ours)?;
        let mut place = map.layer_geometry(layer)?;
        place.loc += screen.output.current_location();
        Some((layer.wl_surface().clone(), hung(place, screen.area())))
    }

    /// Lets the parts of each pill follow what the shell drew last.
    pub fn follow_parts(&mut self) {
        let ids: Vec<OutputId> = self.islands.keys().copied().collect();
        for id in ids {
            let still = !self.animates() || self.hides_panels(id);
            let Some((surface, place)) = self.pill_on(id) else { continue };
            let Some(island) = self.islands.get_mut(&id) else { continue };
            let glass = island.glass_on(place);
            let still = still || island.low || !island.pane.shown();
            island.parts.follow(&surface, glass, still);
            island.named = island.parts.known();
        }
    }

    /// Lets the glass follow the surfaces of the shell.
    pub fn place_islands(&mut self) {
        let (jelly, still) = (self.config.wobble(), !self.animates());
        let mut islands = std::mem::take(&mut self.islands);
        islands.retain(|id, _| self.screens.iter().any(|screen| screen.id == *id));
        for screen in &self.screens {
            let map = layer_map_for_output(&screen.output);
            let corner = screen.output.current_location();
            let shown =
                |layer: &&LayerSurface| self.is_shell(layer) && has_picture(layer.wl_surface());
            let place = |layer: &LayerSurface| {
                let mut place = map.layer_geometry(layer)?;
                place.loc += corner;
                if layer.namespace().starts_with(PILL) {
                    return Some(hung(place, screen.area()));
                }
                let (x, y) = (place.loc.x as f32, place.loc.y as f32);
                Some(Rect { x, y, w: place.size.w as f32, h: place.size.h as f32 })
            };
            let find = |is: &dyn Fn(&str) -> bool| {
                map.layers().filter(shown).find(|layer| is(layer.namespace())).and_then(place)
            };
            let pill = find(&|name| name.starts_with(PILL));
            let panel = find(&|name| name == PANEL);
            let island = islands.entry(screen.id).or_insert_with(|| {
                let area = screen.area();
                let x = area.loc.x as f32 + area.size.w as f32 / 2.0;
                let home = Rect { x: x - 60.0, y: area.loc.y as f32 - 40.0, w: 120.0, h: 36.0 };
                let (pane, drops) = (Pane::new(), Vec::new());
                let (selector, lens) = (None, Pane::new());
                let (goo, sats, panel) = (None, Vec::new(), Pane::new());
                let (open, centre, centre_id) = (false, Centre::new(), Id::new());
                let (knobs, knob_panes) = (Vec::new(), Vec::new());
                Island {
                    joined: Vec::new(),
                    panel_at: None,
                    steady: false,
                    jelly,
                    ghost: None,
                    parent: Parent::Body,
                    mouth: None,
                    low: false,
                    notice: Pane::new(),
                    windows: Vec::new(),
                    frost: 0.0,
                    knobs,
                    knob_panes,
                    id: Id::new(),
                    pane,
                    home,
                    open,
                    panel,
                    drops,
                    sats,
                    selector,
                    lens,
                    goo,
                    centre,
                    centre_id,
                    parts: PillParts::default(),
                    named: false,
                }
            });
            island.home = pill.unwrap_or(island.home);
            island.open = panel.is_some();
            let home = island.home;
            let inside =
                Rect { x: home.x + 8.0, y: home.y + 4.0, w: home.w - 16.0, h: home.h - 8.0 };
            // Nothing open here: the master is down in the middle, and what
            // opens grows out of it, or out of the icon it belongs to.
            let bare = self.bare(screen.id);
            let middle = find(&|name| name.starts_with(CENTRE)).unwrap_or_else(|| {
                let area = screen.area();
                let (w, h) = (area.size.w as f32, area.size.h as f32);
                let side = CENTRE_SIZE;
                let (x, y) =
                    (area.loc.x as f32 + (w - side) / 2.0, area.loc.y as f32 + (h - side) / 2.0);
                Rect { x, y, w: side, h: side }
            });
            let status = find(&|name| name.starts_with(STATUS));
            let tray = find(&|name| name.starts_with(TRAY));
            let status = mouth(panel, status, tray);
            // It stays down while a panel is open: one master, never two.
            // A notice does not call it up: one of its drops flies up instead.
            let busy = pill.is_some_and(|pill| pill.h > BUSY);
            island.centre.set(bare.then_some(middle), island.home);
            island.centre.liven(self.config.visualizer.amount());
            // Without motion it is where it goes at once, so the pill must
            // know now whether the master is home.
            if still {
                island.centre.settle();
            }
            // What a panel comes out of, and goes back into: where it is now.
            let parent_at = |island: &Island, parent: Parent| match (parent, island.mouth) {
                (Parent::Icons, Some(icons)) => (icons, icons.h / 2.0),
                _ if island.pane.shown() || island.low => island.body(),
                _ => (inside, inside.h / 2.0),
            };
            match panel {
                Some(place) => {
                    let [px, py] = place.center();
                    let [mx, my] = middle.center();
                    let centred = (px - mx).abs() < 60.0 && (py - my).abs() < 200.0;
                    // A panel hanging nearer the status icons than the pill
                    // pours out of the icons: a short way, its own bar.
                    let near_icons = status.is_some_and(|icons| {
                        let ([ix, iy], [hx, hy]) = (icons.center(), home.center());
                        (px - ix).hypot(py - iy) < (px - hx).hypot(py - hy)
                    });
                    island.mouth = status;
                    if !island.panel.shown() {
                        // Born of the island where it is now, the pill or the
                        // master, breath and all; or of the icons. It is
                        // remembered: that is where it goes back.
                        island.parent = match !centred && near_icons && status.is_some() {
                            true => Parent::Icons,
                            false => Parent::Body,
                        };
                        let (from, radius) = parent_at(island, island.parent);
                        island.panel.start_from(from, radius, jelly);
                        // What it pours out of stretches after it.
                        if island.parent == Parent::Body {
                            let ([fx, fy], [tx, ty]) = (from.center(), place.center());
                            island.pane.tug([tx - fx, ty - fy]);
                        }
                    }
                    // Same top, and the side it hangs from: it only changed size.
                    let was = island.panel_at.filter(|_| island.panel.shown());
                    let in_place = was.is_some_and(|was| {
                        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
                        let middle = |r: Rect| r.x + r.w / 2.0;
                        near(was.y, place.y)
                            && (near(was.x, place.x)
                                || near(was.x + was.w, place.x + place.w)
                                || near(middle(was), middle(place)))
                    });
                    island.steady = in_place && (island.steady || island.panel.text() > 0.99);
                    island.panel.set(Some(place), PANEL_RADIUS, jelly);
                }
                None => {
                    island.steady = false;
                    // Back into what it came out of, to where that is going.
                    let (to, radius) = match island.parent {
                        Parent::Body => {
                            island.body_now().unwrap_or_else(|| parent_at(island, Parent::Body))
                        }
                        icons => parent_at(island, icons),
                    };
                    island.panel.swallow(to, radius);
                }
            }
            if !island.panel.shown() {
                island.parent = Parent::Body;
            }
            for layer in map.layers().filter(shown).filter(|l| l.namespace() == DROP) {
                let Some(place) = place(layer) else { continue };
                let radius = DROP_RADIUS.min(place.h / 2.0);
                let at = island.drops.iter().position(|(known, _)| known == layer);
                let at = at.unwrap_or_else(|| {
                    let mut pane = Pane::new();
                    // Pulled out of the island where it is, which stretches
                    // after it: the pill, or the master while it is down.
                    let (from, radius) = match island.low {
                        true => island.body(),
                        false => (inside, inside.h / 2.0),
                    };
                    pane.start_from(from, radius, jelly);
                    let ([px, py], [dx, dy]) = (from.center(), place.center());
                    island.pane.tug([dx - px, dy - py]);
                    island.joined.push(layer.clone());
                    island.drops.push((layer.clone(), pane));
                    island.drops.len() - 1
                });
                island.drops[at].1.set(Some(place), radius, jelly);
            }
            island.sats.retain(|(layer, _)| layer.alive() && has_picture(layer.wl_surface()));
            for layer in map.layers().filter(shown).filter(|l| is_beside(l.namespace())) {
                let Some(place) = place(layer) else { continue };
                let at = island.sats.iter().position(|(known, _)| known == layer);
                let at = at.unwrap_or_else(|| {
                    let mut pane = Pane::new();
                    // The screenshot toolbar swells out of a drop.
                    if layer.namespace().starts_with(TOOLS) {
                        let [x, y] = place.center();
                        let drop = Rect { x: x - place.h / 2.0, y: y - place.h / 2.0, ..place };
                        pane.start_from(Rect { w: place.h, ..drop }, place.h / 2.0, jelly);
                    }
                    // A second activity buds off the pill's side.
                    if layer.namespace().starts_with(BUBBLE) && island.pane.shown() && !island.low {
                        let pill = island.home;
                        let bud = Rect { x: pill.x + pill.w - pill.h, w: pill.h, ..pill };
                        pane.start_from(bud, pill.h / 2.0, jelly);
                        let ([fx, fy], [tx, ty]) = (bud.center(), place.center());
                        island.pane.tug([tx - fx, ty - fy]);
                    }
                    island.sats.push((layer.clone(), pane));
                    island.sats.len() - 1
                });
                island.sats[at].1.set(Some(place), place.h / 2.0, jelly);
            }
            // The knobs sit on the panel, and leave with it.
            (island.panel_at, island.jelly) = (panel, jelly);
            island.place_knobs();
            let workspaces = find(&|name| name.starts_with(WORKSPACES));
            // One glass: on an empty workspace it goes down to the middle and
            // is the master there; otherwise it is the pill on the bar.
            let down = island.centre.down();
            let round = (island.home.h / 2.0).min(GROWN_RADIUS);
            let body = island.pane.shape();
            if down {
                island.pane.set(Some(middle), middle.w / 2.0, jelly);
                match pill.filter(|_| busy) {
                    // A notice while it is down: one of its drops flies up
                    // and grows into it, and the master stays.
                    Some(place) => {
                        if !island.notice.shown() {
                            // Already on the pill as the island goes down:
                            // it stays there as the pill was. Else one of
                            // the master's drops flies up into it.
                            let from = match island.low {
                                false => Some(body),
                                true => island.centre.lend(body),
                            };
                            if let Some(from) = from {
                                island.notice.start_from(rect_of(from), from.radius, jelly);
                            }
                        }
                        island.notice.set(Some(place), round, jelly);
                    }
                    // Read: it flies back down to where its drop is now.
                    None => match island.centre.lent(body) {
                        Some(drop) if island.notice.shown() => {
                            let GlassShape { center: [x, y], .. } = island.notice.shape();
                            let [dx, dy] = drop.center;
                            if (x - dx).hypot(y - dy) < 4.0 {
                                island.notice.vanish();
                                island.centre.returned();
                            } else {
                                island.notice.swallow(rect_of(drop), drop.radius);
                            }
                        }
                        Some(_) => island.centre.returned(),
                        None => island.notice.set(None, round, jelly),
                    },
                }
            } else {
                // Back on the bar, a notice still out goes into the pill.
                island.centre.returned();
                island.pane.set(pill, round, jelly);
                if island.notice.shown() {
                    let (to, radius) = island.body_now().unwrap_or_else(|| island.body());
                    island.notice.swallow(to, radius);
                }
            }
            // A drop that is done goes back into the island, where it is now.
            let back = match island.low {
                true => island.body_now().unwrap_or_else(|| island.body()),
                false => (inside, inside.h / 2.0),
            };
            for (layer, pane) in &mut island.drops {
                if !layer.alive()
                    || !has_picture(layer.wl_surface())
                    || map.layer_geometry(layer).is_none()
                {
                    pane.set(Some(back.0), back.1, jelly);
                }
            }
            // Only on the pill at rest, where the numbers are.
            let lens = island.selector.zip(workspaces.or(pill)).filter(|_| panel.is_none());
            let lens = lens.map(|((x, w), pill)| {
                // A pill around the number, never a tight circle.
                let wide = (w + 12.0).max(LENS_HEIGHT + 10.0);
                let y = pill.y + (pill.h - LENS_HEIGHT) / 2.0;
                Rect { x: pill.x + x + (w - wide) / 2.0, y, w: wide, h: LENS_HEIGHT }
            });
            island.lens.set(lens, LENS_HEIGHT / 2.0, jelly);
            if still {
                island.settle();
            }
        }
        self.islands = islands;
    }

    /// Splits `count` test drops out of the island of the monitor in use,
    /// in a row below it, or takes them all back with 0.
    pub fn goo(&mut self, count: u32) {
        let tuning = self.config.goo;
        let Some(id) = self.desktop.current_output() else { return };
        let Some(island) = self.islands.get_mut(&id) else { return };
        let pill = island.pane.shape();
        let [x, y] = pill.center;
        let [w, h] = pill.half;
        let master = Rect { x: x - w, y: y - h, w: 2.0 * w, h: 2.0 * h };
        let goo = island.goo.get_or_insert_with(|| Goo::new(master, pill.radius, tuning));
        goo.set_tuning(tuning);
        for i in 0..8 {
            goo.close(i);
        }
        let (size, space) = (56.0, 14.0);
        let row = count as f32 * size + count.saturating_sub(1) as f32 * space;
        for i in 0..count.min(7) {
            let left = x - row / 2.0 + i as f32 * (size + space);
            let drop = Rect { x: left, y: master.y + master.h + 16.0, w: size, h: size };
            goo.open(i, drop, size / 2.0);
        }
    }

    /// The master is down in the middle of this monitor. What is dragged
    /// calls it up to the bar.
    pub fn bare(&self, id: OutputId) -> bool {
        self.config.centre
            && !self.carry.calls()
            && self.lock.is_none()
            && !self.stage.overview()
            && !self.placements.iter().any(|place| place.output == id)
    }

    /// The master sits in the middle of the monitor in use: nothing is
    /// open there and it is turned on.
    pub fn empty_here(&self) -> bool {
        let Some(id) = self.desktop.current_output() else { return false };
        self.config.centre
            && self.lock.is_none()
            && self.desktop.focused().is_none()
            && self.layer_focus.is_none()
            && !self.keyboard.is_grabbed()
            && !self.placements.iter().any(|place| place.output == id)
    }

    // Messages

    /// Lets the shell open something. Without it, the command does it.
    pub fn open_panel(&mut self, panel: Panel, command: Option<String>) {
        self.asked_panel = Some(panel);
        if !self.tell(&Event::Open(panel)) {
            command.inspect(|command| self.spawn(command));
            return;
        }
        if self.unanswered.is_none() {
            let asked = Instant::now();
            self.unanswered = Some((asked, command));
            // cost: one wake per unanswered command: a deadline.
            let timer = Timer::from_duration(HUNG);
            let added = self.handle.insert_source(timer, move |_, _, jelly| {
                jelly.replace_hung_shell(asked);
                TimeoutAction::Drop
            });
            if let Err(error) = added {
                warn!("cannot tell if {PROGRAM} hangs: {error}");
            }
        }
        // cost: one wake, once: a deadline.
        let timer = self.handle.insert_source(Timer::from_duration(PATIENCE), |_, _, jelly| {
            if jelly.opening.take().is_some_and(|opening| !opening.keys.is_empty()) {
                warn!("the launcher took too long, dropping what was typed");
            }
            TimeoutAction::Drop
        });
        self.stop_opening();
        self.opening = Some(Opening { keys: Vec::new(), timer: timer.ok() });
    }

    /// It was asked for a panel, and nothing came.
    fn replace_hung_shell(&mut self, asked: Instant) {
        if self.unanswered.as_ref().is_none_or(|(when, _)| *when != asked) {
            return;
        }
        warn!("{PROGRAM} hangs, starting it again");
        let command = self.unanswered.take().and_then(|(_, command)| command);
        self.listeners.retain(|(stream, shell, _)| {
            if *shell {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            !shell
        });
        if let Some(pid) = self.shell_pid.and_then(|pid| Pid::from_raw(pid as i32)) {
            let _ = kill_process(pid, Signal::KILL);
        }
        command.inspect(|command| self.spawn(command));
    }

    /// Whether process `pid` runs the same program as the shell we started.
    /// Unreadable means no.
    pub fn runs_shell_program(&self, pid: u32) -> bool {
        let exe = |pid: u32| std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        let Some(shell) = self.shell_pid else { return false };
        matches!((exe(pid), exe(shell)), (Some(a), Some(b)) if same_program(&a, &b))
    }

    /// Whether the other end of a connection is the shell or one of Jelly's
    /// apps (the same program): trusted to place its own lenses, nothing more.
    pub fn is_jelly_app(&self, stream: &UnixStream) -> bool {
        self.is_shell_process(stream)
            || socket_peercred(stream)
                .is_ok_and(|peer| self.runs_shell_program(peer.pid.as_raw_nonzero().get() as u32))
    }

    /// Whether the other end of a connection is the shell that we started.
    pub fn is_shell_process(&self, stream: &UnixStream) -> bool {
        let peer = socket_peercred(stream).ok();
        peer.is_some_and(|peer| self.shell_pid == Some(peer.pid.as_raw_nonzero().get() as u32))
    }

    fn stop_opening(&mut self) -> Vec<(Keycode, ModifiersState)> {
        let Some(opening) = self.opening.take() else { return Vec::new() };
        opening.timer.inspect(|timer| self.handle.remove(*timer));
        opening.keys
    }

    /// Keeps a key for the launcher that is about to open.
    pub fn keep_key(&mut self, code: Keycode, modifiers: ModifiersState) -> bool {
        self.opening.as_mut().map(|opening| opening.keys.push((code, modifiers))).is_some()
    }

    /// Hands over the kept keys once the launcher has the keyboard.
    pub fn replay_keys(&mut self) {
        if self.exclusive_layer().is_none() {
            return;
        }
        self.unanswered = None;
        if self.opening.is_none() {
            return;
        }
        let (keyboard, seat) = (self.keyboard.clone(), self.seat.clone());
        let keys = self.stop_opening();
        let Some(to) = self.focus.clone().filter(|_| !keys.is_empty()) else { return };
        let tell = |jelly: &mut Jelly, modifiers| {
            KeyboardTarget::modifiers(&to, &seat, jelly, modifiers, SERIAL_COUNTER.next_serial());
        };
        let down = keyboard.pressed_keys();
        for (at, (code, modifiers)) in keys.iter().enumerate() {
            tell(self, *modifiers);
            let mut send = |state| {
                let (serial, time) = (SERIAL_COUNTER.next_serial(), InputTime::now());
                keyboard.input_forward(self, *code, state, serial, time, false);
            };
            send(KeyState::Pressed);
            let again = keys[at + 1..].iter().any(|(later, _)| later == code);
            if again || !down.contains(code) {
                send(KeyState::Released);
            } else {
                // The launcher also gets to hear when it goes up.
                self.held.retain(|(held, _)| held != code);
            }
        }
        // What is down right now.
        tell(self, keyboard.modifier_state());
    }

    /// Sends an event to whoever listens. Returns whether the shell does.
    pub fn tell(&mut self, event: &Event) -> bool {
        use std::io::Write;
        let Ok(mut line) = serde_json::to_vec(event) else { return false };
        line.push(b'\n');
        // Whoever does not keep up is dropped, not waited for.
        self.listeners.retain_mut(|(stream, _, _)| {
            let ok = stream.write_all(&line).is_ok();
            if !ok {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            ok
        });
        self.listeners.iter().any(|(_, shell, _)| *shell)
    }

    /// What its screen leaves above and below a window, in layout pixels.
    fn room(&self, id: jelly_core::dwindle::WindowId) -> Option<[f32; 2]> {
        let place = self.placements.iter().find(|p| p.window == id)?;
        let screen = self.screens.iter().find(|s| s.id == place.output)?.area();
        let above = place.rect.y - screen.loc.y;
        let below = screen.loc.y + screen.size.h - place.rect.bottom();
        Some([above.max(0) as f32, below.max(0) as f32])
    }

    /// Tells the shell what changed since the last time.
    pub fn tell_state(&mut self) {
        if !std::mem::take(&mut self.state_changed) || self.listeners.is_empty() {
            return;
        }
        let current = self.desktop.current_output();
        let monitor = |screen: &crate::state::Screen| MonitorState {
            name: screen.output.name(),
            focused: current == Some(screen.id),
            workspace: self.desktop.active_workspace(screen.id).unwrap_or(0),
            covered: self.hides_panels(screen.id),
            workspaces: self.desktop.numbers(screen.id),
            bare: self.bare(screen.id),
            width: screen.area().size.w as f32,
            height: screen.area().size.h as f32,
            details: screen.details(self.is_primary(screen.id)),
        };
        let name = |win: &crate::state::Win| {
            let (app_id, title) = names(&win.window);
            let client = win.surface().client();
            let pid = client.and_then(|c| c.get_credentials(&self.dh).ok()).map(|c| c.pid as u32);
            let on_screen = |p: &&jelly_core::desktop::Placement| p.window == win.id;
            let shown = self.placements.iter().find(on_screen).is_some_and(|p| {
                p.role == jelly_core::desktop::Role::Fullscreen || !self.hides_panels(p.output)
            });
            // The room its screen leaves it, for menus that need to go up.
            let room = win.ours.then(|| self.room(win.id)).flatten();
            WindowName { id: win.id.0, app_id, title, pid, shown: Some(shown), room }
        };
        let state = State {
            monitors: self.screens.iter().map(monitor).collect(),
            windows: self.windows.iter().map(name).collect(),
            deck: self.desktop.deck().len(),
            accent: self.config.accent,
            tone: self.config.tone,
            terminal: self.terminal(),
            look: Some(self.config.look),
            lenses: self.config.look == jelly_core::config::Look::Liquid,
            popovers: self.config.look == jelly_core::config::Look::Liquid,
            pours: self.config.look == jelly_core::config::Look::Liquid,
            floats: self.config.look == jelly_core::config::Look::Liquid,
            places: true,
            still: self.config.visualizer == jelly_core::config::Visualizer::Off,
            unseen: self.unseen(),
            ui: self.config.ui.clone(),
        };
        if self.told.as_ref() != Some(&state) {
            self.tell(&Event::State(state.clone()));
            self.told = Some(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_replaced_by_an_update_is_still_the_same_program() {
        let p = std::path::Path::new;
        assert!(same_program(p("/usr/bin/jelly-shell"), p("/usr/bin/jelly-shell")));
        assert!(same_program(p("/usr/bin/jelly-shell (deleted)"), p("/usr/bin/jelly-shell")));
        assert!(!same_program(p("/usr/bin/evil"), p("/usr/bin/jelly-shell")));
    }

    #[test]
    fn knobs_slide_within_a_control_and_jump_to_another() {
        let thumb = |x: f32, y: f32| Rect { x, y, w: 28.0, h: 22.0 };
        assert!(!jumps(thumb(10.0, 20.0), thumb(24.0, 20.0)), "a switch flipped slides");
        assert!(!jumps(thumb(10.0, 20.0), thumb(10.0, 58.0)), "a row came above: it slides");
        assert!(jumps(thumb(10.0, 20.0), thumb(10.0, 120.0)), "another row's: there at once");
        let part = |x: f32| Rect { x, y: 200.0, w: 100.0, h: 30.0 };
        assert!(!jumps(part(0.0), part(200.0)), "a choice slides along its row");
        let wider = Rect { w: 140.0, ..part(200.0) };
        assert!(jumps(part(0.0), wider), "another choice: there at once");
    }

    /// As on the owner's screen: Discord's tray left of the status icons.
    #[test]
    fn a_panel_pours_out_of_the_blob_it_hangs_under() {
        let icons = Rect { x: 2305.0, y: 6.0, w: 240.0, h: 36.0 };
        let tray = Rect { x: 2225.0, y: 6.0, w: 68.0, h: 36.0 };
        // Wi-Fi: wide, its right edge under the icons', its middle nearer the tray's.
        let wifi = Rect { x: 2120.0, y: 56.0, w: 428.0, h: 420.0 };
        assert_eq!(mouth(Some(wifi), Some(icons), Some(tray)), Some(icons));
        // The tray's own drop hangs under the tray.
        let drop = Rect { x: 1993.0, y: 56.0, w: 300.0, h: 120.0 };
        assert_eq!(mouth(Some(drop), Some(icons), Some(tray)), Some(tray));
        assert_eq!(mouth(None, None, Some(tray)), Some(tray));
    }
}
