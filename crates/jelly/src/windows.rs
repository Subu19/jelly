//! Carries out on real windows what the desktop decides.

use jelly_core::{
    desktop::{NewWindow, OutputId, Placement, Role, suspended},
    dwindle::WindowId,
};
use smithay::{
    backend::{input::InputTime, renderer::element::Id},
    desktop::{
        LayerSurface, PopupManager, Window, WindowSurfaceType, layer_map_for_output,
        utils::{output_update, under_from_surface_tree},
    },
    input::pointer::MotionEvent,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::State,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER, Size, Transform},
    wayland::{
        compositor::{
            TraversalAction, send_surface_state, with_states, with_surface_tree_downward,
        },
        fractional_scale::with_fractional_scale,
        keyboard_shortcuts_inhibit::{KeyboardShortcutsInhibitor, KeyboardShortcutsInhibitorSeat},
        pointer_constraints::with_pointer_constraint,
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer},
            xdg::{SurfaceCachedState, ToplevelSurface},
        },
    },
};

use crate::{
    handlers::{has_picture, root_of},
    scene::{Ghost, title_of},
    state::{Jelly, Win, area, rect},
};

/// What is at a point on screen.
#[derive(Default)]
pub struct Under {
    /// The surface there and where its corner is.
    pub surface: Option<(WlSurface, Point<f64, Logical>)>,
    pub window: Option<WindowId>,
    pub layer: Option<LayerSurface>,
}

/// The first version of `xdg_toplevel` that has `suspended`.
const SUSPENDED_SINCE: u32 = 6;

/// Tells an app its size and state. `unseen`: locked, or the screens are off.
fn instruct(
    toplevel: &ToplevelSurface,
    place: Option<&Placement>,
    own_size: bool,
    active: bool,
    unseen: bool,
) {
    let role = place.map(|p| p.role);
    let tiled = matches!(role, Some(Role::Tile | Role::DeckCard));
    let in_full = place.is_some_and(|p| p.drawn_in_full());
    // Older apps are not sent it, and get no configure for it either.
    let hidden = toplevel.xdg_toplevel().version() >= SUSPENDED_SINCE && suspended(place, unseen);
    toplevel.with_pending_state(|state| {
        let mut set = |name, on| {
            if on {
                state.states.set(name)
            } else {
                state.states.unset(name)
            };
        };
        set(State::Activated, active);
        // Hidden apps can stop drawing.
        set(State::Suspended, hidden);
        if let Some(place) = place.filter(|_| in_full) {
            set(State::Fullscreen, role == Some(Role::Fullscreen));
            for side in [State::TiledLeft, State::TiledRight, State::TiledTop, State::TiledBottom] {
                set(side, tiled);
            }
            state.size = (!own_size).then(|| Size::from((place.rect.w, place.rect.h)));
            state.bounds = Some(Size::from((place.rect.w, place.rect.h)));
        }
    });
}

impl Jelly {
    pub fn window_committed(&mut self, surface: &WlSurface) {
        let is_it = |w: &Window| w.toplevel().is_some_and(|t| t.wl_surface() == surface);
        if let Some(at) = self.waiting.iter().position(is_it) {
            let window = self.waiting[at].clone();
            let toplevel = window.toplevel().expect("only Wayland windows are added").clone();
            window.on_commit();
            if has_picture(surface) {
                self.waiting.remove(at);
                self.show_window(window);
            } else if !toplevel.is_initial_configure_sent() {
                self.propose_size(&window);
                toplevel.send_configure();
            }
            return;
        }
        let Some(win) = self.windows.iter().find(|win| win.surface() == surface) else { return };
        let (id, window) = (win.id, win.window.clone());
        window.on_commit();
        if !has_picture(surface) {
            // It hid itself and may come back.
            self.window_gone(surface);
            self.waiting.push(window);
            return;
        }
        if self.desktop.picks_own_size(id) {
            let size = window.geometry().size;
            self.desktop.set_size_hint(id, (size.w, size.h));
            let place = self.placements.iter().find(|p| p.window == id).map(|p| p.rect);
            if place.is_some_and(|place| (place.w, place.h) != (size.w, size.h)) {
                self.refresh();
            }
        }
    }

    fn describe(&self, window: &Window, id: WindowId) -> NewWindow {
        let toplevel = window.toplevel().expect("only Wayland windows are added");
        let parent = toplevel.parent();
        let parent = self.windows.iter().find(|win| Some(win.surface()) == parent.as_ref());
        let (least, most) = with_states(toplevel.wl_surface(), |states| {
            let mut limits = states.cached_state.get::<SurfaceCachedState>();
            let limits = limits.current();
            (limits.min_size, limits.max_size)
        });
        let fixed = least == most && least.w > 0 && least.h > 0;
        let (app_id, title) = crate::ipc::names(window);
        // Our own settings app knows its size; GPUI cannot say it is fixed.
        let ours = app_id == "jelly-settings" && least.w > 0 && least.h > 0;
        let size = if ours { least } else { window.geometry().size };
        // One that comes back after a restart floats if it floated before.
        let back = self.restoring.iter().find(|place| place.app_id == app_id);
        let floated = back.is_some_and(|place| place.float.is_some());
        NewWindow {
            id,
            parent: parent.map(|win| win.id),
            size_hint: Some((size.w, size.h)),
            max_size: (most.w, most.h),
            dialog: parent.is_some() || fixed || ours,
            // Decided once, when it is first told its size: a window that is
            // shown as a tile must not turn into a float when it draws.
            float: self
                .float_plans
                .iter()
                .find(|(surface, _)| surface == toplevel.wl_surface())
                .map_or_else(
                    || self.config.floats(&app_id, &title) || floated,
                    |(_, float)| *float,
                ),
        }
    }

    /// Works out where a window will go, so it draws at the right size at once.
    fn propose_size(&mut self, window: &Window) {
        let toplevel = window.toplevel().expect("only Wayland windows are added");
        let id = WindowId(u64::MAX);
        let mut plan = self.desktop.clone();
        let new = self.describe(window, id);
        self.float_plans.retain(|(surface, _)| {
            smithay::utils::IsAlive::alive(surface) && surface != toplevel.wl_surface()
        });
        self.float_plans.push((toplevel.wl_surface().clone(), new.float));
        plan.open(new);
        if wants_fullscreen(toplevel) {
            plan.set_fullscreen(id, true);
        }
        let places = plan.placements();
        let place = places.iter().find(|p| p.window == id);
        // Not yet suspended for the lock: an app may wait with its first
        // picture, and then it would never be shown.
        instruct(toplevel, place, plan.picks_own_size(id), true, false);
    }

    fn show_window(&mut self, window: Window) {
        self.next_id += 1;
        let id = WindowId(self.next_id);
        self.desktop.open(self.describe(&window, id));
        let ours = self.shells_own(&window);
        let app_id = crate::ipc::names(&window).0;
        // The helper for X11 apps only says whose a window is if that one
        // was there first. The Android emulator shows its tools first.
        for win in self.windows.iter().filter(|_| !app_id.is_empty()) {
            if crate::ipc::names(&win.window).0 == app_id {
                self.desktop.give_strip(win.id, id);
            }
        }
        self.put_back(id, &app_id);
        let surface = window.toplevel().map(|t| t.wl_surface().clone());
        self.float_plans.retain(|(known, _)| Some(known) != surface.as_ref());
        if window.toplevel().is_some_and(wants_fullscreen) {
            self.desktop.set_fullscreen(id, true);
        }
        // Asked once it is in its place: only what floats there grows.
        if self.grows(id, ours)
            && let Some((from, radius)) = self.sprout(id)
        {
            self.stage.grow_from(id, from, radius);
        }
        let (strip, halo, veil) = (Id::new(), Id::new(), Id::new());
        let (backdrop, haze) = (Id::new(), Id::new());
        let last = Vec::new();
        let urgent = false;
        self.windows.push(Win {
            id,
            window,
            urgent,
            frames: 0,
            strip,
            halo,
            veil,
            backdrop,
            haze,
            last,
            ours,
        });
        self.refresh();
    }

    pub fn window_gone(&mut self, surface: &WlSurface) {
        let Some(at) = self.windows.iter().position(|win| win.surface() == surface) else { return };
        let win = self.windows.remove(at);
        // Read while the desktop still knows on which monitor it was.
        let into = if self.grows(win.id, win.ours) { self.sprout(win.id) } else { None };
        self.desktop.close(win.id);
        if self.stage.close(win.id, into) {
            let (title, size) = (title_of(&win.window), win.window.geometry().size);
            let Win { id, strip, halo, last: parts, .. } = win;
            self.ghosts.push(Ghost { id, title, size, parts, strip, halo });
        }
        self.refresh();
        self.restart_if_closed();
    }

    pub fn win(&self, id: WindowId) -> Option<&Win> {
        self.windows.iter().find(|win| win.id == id)
    }

    /// Brings windows, focus and screen in line with the desktop. Call it
    /// after every change.
    pub fn refresh(&mut self) {
        self.perf.refreshes += 1;
        for screen in &self.screens {
            let mut free = layer_map_for_output(&screen.output).non_exclusive_zone();
            free.loc += screen.output.current_location();
            self.desktop.set_usable(screen.id, rect(free));
        }
        self.placements = self.desktop.placements();
        self.watch_wall();
        let focused = self.desktop.focused();
        let seen = self.seen_places();
        let unseen = self.unseen();
        for win in &mut self.windows {
            let active = focused == Some(win.id);
            win.urgent &= !active;
            let toplevel = win.window.toplevel().expect("only Wayland windows are added");
            let place = seen.iter().find(|p| p.window == win.id);
            instruct(toplevel, place, self.desktop.picks_own_size(win.id), active, unseen);
            toplevel.send_pending_configure();
        }
        for screen in &self.screens {
            for win in &self.windows {
                let here = |p: &&Placement| p.window == win.id && p.output == screen.id;
                let place = seen.iter().find(here).filter(|p| p.drawn_in_full());
                output_update(&screen.output, place.map(|_| win.window.bbox()), win.surface());
            }
        }
        self.tell_scales();
        self.update_focus();
        self.update_pointer();
        self.update_constraint();
        self.place_panes();
        self.place_islands();
        self.tell_awake();
        self.state_changed = true;
        let outputs: Vec<OutputId> = self.screens.iter().map(|screen| screen.id).collect();
        self.stage.sync(&self.desktop, &outputs);
        self.queue_redraw();
    }

    /// Tells apps how large to draw on the monitor they are on.
    fn tell_scales(&self) {
        for screen in &self.screens {
            let scale = screen.output.current_scale();
            let tell = |surface: &WlSurface| {
                with_surface_tree_downward(
                    surface,
                    (),
                    |_, _, ()| TraversalAction::DoChildren(()),
                    |surface, states, ()| {
                        let whole = scale.integer_scale();
                        send_surface_state(surface, states, whole, Transform::Normal);
                        let exact = scale.fractional_scale();
                        with_fractional_scale(states, |s| s.set_preferred_scale(exact));
                    },
                    |_, _, ()| true,
                );
            };
            for place in self.placements.iter().filter(|p| p.output == screen.id) {
                let Some(win) = self.win(place.window) else { continue };
                tell(win.surface());
                PopupManager::popups_for_surface(win.surface())
                    .for_each(|(popup, _)| tell(popup.wl_surface()));
            }
            layer_map_for_output(&screen.output).layers().for_each(|l| tell(l.wl_surface()));
        }
    }

    /// A panel that takes all keys while it is open, like a launcher.
    pub fn exclusive_layer(&self) -> Option<LayerSurface> {
        self.screens.iter().find_map(|screen| {
            let map = layer_map_for_output(&screen.output);
            let mut above = map.layers_on(Layer::Overlay).chain(map.layers_on(Layer::Top));
            let exclusive = |layer: &&LayerSurface| {
                let wants = layer.cached_state().keyboard_interactivity;
                wants == KeyboardInteractivity::Exclusive && has_picture(layer.wl_surface())
            };
            above.find(exclusive).cloned()
        })
    }

    fn update_focus(&mut self) {
        self.layer_focus = self
            .layer_focus
            .take()
            .filter(|layer| layer.alive() && layer.can_receive_keyboard_focus());
        let layer = self.exclusive_layer().or(self.layer_focus.clone());
        let window = || self.win(self.desktop.focused()?).map(|win| win.surface().clone());
        let wanted = layer.map(|layer| layer.wl_surface().clone()).or_else(window);
        let wanted = wanted.filter(|_| self.lock.is_none());
        if wanted == self.focus {
            return;
        }
        let old = std::mem::replace(&mut self.focus, wanted.clone());
        self.let_go = None;
        if let Some(inhibitor) = self.inhibitor() {
            inhibitor.activate();
        }
        let serial = SERIAL_COUNTER.next_serial();
        // Menus close when their app loses focus.
        if let Some(old) = old.filter(|old| old.alive()) {
            for (popup, _) in PopupManager::popups_for_surface(&old) {
                let _ = PopupManager::dismiss_popup(&old, &popup);
            }
        }
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        // An input method also grabs the keyboard, and may keep it.
        if std::mem::take(&mut self.menu_open) {
            pointer.unset_grab(self, serial, InputTime::now());
            if !self.typing_help() {
                keyboard.unset_grab(self);
            }
        }
        keyboard.set_focus(self, wanted, serial);
    }

    /// What keeps our shortcuts from working in the focused window.
    pub fn inhibitor(&self) -> Option<KeyboardShortcutsInhibitor> {
        self.seat.keyboard_shortcuts_inhibitor_for_surface(self.focus.as_ref()?)
    }

    /// Games can hold the pointer, but only while they are in use. Returns
    /// whether one does.
    pub fn update_constraint(&mut self) -> bool {
        let Some((surface, origin)) = self.under_pointer.clone() else { return false };
        let at = self.pointer.current_location() - origin;
        let root = Some(root_of(&surface));
        let in_use = root == self.focus && self.let_go != root;
        with_pointer_constraint(&surface, &self.pointer, |constraint| {
            let Some(constraint) = constraint else { return false };
            if !in_use {
                if constraint.is_active() {
                    constraint.deactivate();
                }
                return false;
            }
            if !constraint.is_active()
                && constraint.region().is_none_or(|r| r.contains(at.to_i32_floor()))
            {
                constraint.activate();
            }
            constraint.is_active()
        })
    }

    /// Windows can move under a pointer that stays still.
    fn update_pointer(&mut self) {
        let pointer = self.pointer.clone();
        let location = pointer.current_location();
        let under = self.under(location).surface;
        if pointer.is_grabbed() || under == self.under_pointer {
            return;
        }
        self.under_pointer = under.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let time = InputTime::now();
        pointer.motion(self, under, &MotionEvent { location, serial, time });
        pointer.frame(self);
    }

    /// Where the visible part of a window or panel starts.
    pub fn origin_of(&self, root: &WlSurface) -> Option<Point<i32, Logical>> {
        if let Some(win) = self.windows.iter().find(|win| win.surface() == root) {
            let place = self.placements.iter().find(|p| p.window == win.id)?;
            return Some(area(place.rect).loc);
        }
        self.screens.iter().find_map(|screen| {
            let map = layer_map_for_output(&screen.output);
            let layer = map.layer_for_surface(root, WindowSurfaceType::TOPLEVEL)?;
            Some(screen.output.current_location() + map.layer_geometry(layer)?.loc)
        })
    }

    /// Panels are covered by a fullscreen window, unless one has the keys.
    pub fn hides_panels(&self, screen: OutputId) -> bool {
        let full = |p: &Placement| p.output == screen && p.role == Role::Fullscreen;
        self.placements.iter().any(full) && self.exclusive_layer().is_none()
    }

    /// The same order as in drawing, front to back.
    pub fn under(&self, at: Point<f64, Logical>) -> Under {
        let Some(screen) = self
            .screen_at(at)
            .filter(|_| self.drag.is_none() && self.lock.is_none() && self.picking.is_none())
        else {
            return Under::default();
        };
        let overview = self.stage.overview();
        // Asked first, because it needs the same map.
        let full = self.hides_panels(screen.id);
        let map = layer_map_for_output(&screen.output);
        let corner = screen.output.current_location();
        // The clock in the middle takes clicks only while it shows.
        let island = self.islands.get(&screen.id);
        let centre_shows = island.is_some_and(|i| i.clock() > 0.0);
        // Nor the pill, while the master is down in the middle instead.
        let pill_shows = island.is_none_or(|i| i.pill_wanted());
        let on_layers = |kind| {
            map.layers_on(kind).rev().find_map(|layer| {
                let name = layer.namespace();
                if name.starts_with(jelly_core::ipc::CENTRE) && !centre_shows
                    || name.starts_with(jelly_core::ipc::PILL) && !pill_shows
                {
                    return None;
                }
                let origin = corner + map.layer_geometry(layer)?.loc;
                let hit = layer.surface_under(at - origin.to_f64(), WindowSurfaceType::ALL);
                let (surface, offset) = hit?;
                let surface = Some((surface, (origin + offset).to_f64()));
                Some(Under { surface, layer: Some(layer.clone()), window: None })
            })
        };
        let places = || self.placements.iter().rev().filter(|p| p.output == screen.id);

        on_layers(Layer::Overlay)
            .or_else(|| if full { None } else { on_layers(Layer::Top) })
            .or_else(|| overview.then(Under::default))
            .or_else(|| {
                places().filter(|p| p.drawn_in_full()).find_map(|place| {
                    let win = self.win(place.window)?;
                    let origin = area(place.rect).loc;
                    let mut popups = PopupManager::popups_for_surface(win.surface());
                    popups.find_map(|(popup, offset)| {
                        let origin = origin + offset - popup.geometry().loc;
                        let local = at - origin.to_f64();
                        let kind = WindowSurfaceType::ALL;
                        let (surface, offset) =
                            under_from_surface_tree(popup.wl_surface(), local, (0, 0), kind)?;
                        let surface = Some((surface, (origin + offset).to_f64()));
                        Some(Under { surface, window: Some(win.id), layer: None })
                    })
                })
            })
            .or_else(|| {
                let place = places().find(|p| area(p.rect).to_f64().contains(at))?;
                let win = self.win(place.window)?;
                let origin = area(place.rect).loc - win.window.geometry().loc;
                let local = at - origin.to_f64();
                let hit = place.drawn_in_full().then(|| {
                    let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
                    under_from_surface_tree(win.surface(), local, (0, 0), kind)
                });
                let surface = hit.flatten().map(|(s, offset)| (s, (origin + offset).to_f64()));
                Some(Under { surface, window: Some(win.id), layer: None })
            })
            .or_else(|| on_layers(Layer::Bottom))
            .or_else(|| on_layers(Layer::Background))
            .unwrap_or_default()
    }
}

fn wants_fullscreen(toplevel: &ToplevelSurface) -> bool {
    toplevel.with_pending_state(|state| state.states.contains(State::Fullscreen))
}
