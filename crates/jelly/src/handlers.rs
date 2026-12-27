//! What happens when apps ask for something.

use std::{os::fd::OwnedFd, sync::Arc};

use jelly_core::{
    desktop::OutputId,
    ipc::{Carried, monitor_of},
};
use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        input::{Event, InputEvent, KeyState, KeyboardKeyEvent},
        renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state},
    },
    delegate_dispatch2,
    desktop::{
        LayerSurface, PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab,
        PopupUngrabStrategy, Window, WindowSurfaceType, find_popup_root_surface,
        get_popup_toplevel_coords, layer_map_for_output,
    },
    input::{
        Seat, SeatHandler, SeatState,
        dnd::{DnDGrab, DndGrabHandler, DndTarget, GrabType, Source},
        keyboard::{FilterResult, KeysymHandle, LedState, ModifiersState},
        pointer::{CursorImageStatus, Focus, PointerHandle},
    },
    output::Output,
    reexports::{
        calloop::Interest,
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as Decoration,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            Client, Resource,
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
            },
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SurfaceAttributes, add_blocker, add_pre_commit_hook, get_parent, is_sync_subsurface,
            with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier, get_dmabuf},
        drm_syncobj::{DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState},
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        input_method::{InputMethodHandler, InputMethodSeat, PopupSurface as ImePopup},
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor,
        },
        output::OutputHandler,
        pointer_constraints::{
            ConstraintRemove, PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
        },
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
        },
        selection::{
            SelectionHandler, SelectionTarget,
            data_device::{
                DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, set_data_device_focus,
            },
            primary_selection::{
                PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        shell::{
            wlr_layer::{
                Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData, WlrLayerShellHandler,
                WlrLayerShellState,
            },
            xdg::{
                PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
                decoration::XdgDecorationHandler,
            },
        },
        shm::{ShmHandler, ShmState},
        text_input::TextInputActivation,
        virtual_keyboard::{
            VirtualKeyboardBackend, VirtualKeyboardDevice, VirtualKeyboardHandler,
            VirtualKeyboardSpecialEvent,
        },
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
    },
};
use tracing::warn;

use crate::state::{ClientState, Jelly};

delegate_dispatch2!(Jelly);

pub fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

pub fn root_of(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

impl CompositorHandler for Jelly {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client.get_data::<ClientState>().expect("every client gets this data").compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        // A frame the GPU has not finished must not hold up the screen: the
        // commit waits, and the last picture stays.
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            let ready = with_states(surface, |states| {
                let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
                sync.pending().acquire_point.clone()
            });
            let dmabuf = with_states(surface, |states| {
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                match attributes.pending().buffer.as_ref() {
                    Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                    _ => None,
                }
            });
            let (Some(client), true) = (surface.client(), dmabuf.is_some()) else { return };
            // The app says itself when it is ready, or the kernel knows.
            if let Some(Ok((blocker, source))) = ready.map(|ready| ready.generate_blocker()) {
                let client = client.clone();
                let added = state.handle.insert_source(source, move |_, _, state| {
                    let dh = state.dh.clone();
                    state.client_compositor_state(&client).blocker_cleared(state, &dh);
                    Ok(())
                });
                if added.is_ok() {
                    return add_blocker(surface, blocker);
                }
            }
            if let Some(Ok((blocker, source))) =
                dmabuf.map(|dmabuf| dmabuf.generate_blocker(Interest::READ))
            {
                let added = state.handle.insert_source(source, move |_, _, state| {
                    let dh = state.dh.clone();
                    state.client_compositor_state(&client).blocker_cleared(state, &dh);
                    Ok(())
                });
                if added.is_ok() {
                    add_blocker(surface, blocker);
                }
            }
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        // Before its last picture is let go.
        self.islands.values_mut().for_each(|island| island.parts.hold(surface));
        on_commit_buffer_handler::<Self>(surface);
        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
            && let Err(error) = popup.send_configure()
        {
            warn!("could not place a popup: {error}");
        }
        if is_sync_subsurface(surface) {
            return;
        }
        let root = root_of(surface);
        self.cast_committed(&root);
        self.window_committed(&root);
        self.layer_committed(&root);
        if self.is_visible(&root) {
            // A window or a layer redraws the screens it shows on; anything
            // else (cursor, drag icon, X11 helper) all of them.
            let window = self.windows.iter().find(|win| win.surface() == &root).map(|win| win.id);
            let layer = |output: &Output| {
                let map = layer_map_for_output(output);
                map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL).is_some()
            };
            let layered: Vec<OutputId> =
                self.screens.iter().filter(|s| layer(&s.output)).map(|s| s.id).collect();
            match window {
                Some(id) => {
                    let on: Vec<OutputId> =
                        self.visible.iter().filter(|(_, w)| *w == id).map(|(o, _)| *o).collect();
                    self.queue_redraw_where(|screen| on.contains(&screen));
                }
                None if !layered.is_empty() => {
                    self.queue_redraw_where(|screen| layered.contains(&screen))
                }
                None => self.queue_redraw(),
            }
        }
    }
}

impl Jelly {
    fn layer_committed(&mut self, surface: &WlSurface) {
        let of = |output: &Output| {
            let map = layer_map_for_output(output);
            map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL).cloned()
        };
        let found = self.screens.iter().find_map(|s| Some((s.output.clone(), of(&s.output)?)));
        let Some((output, layer)) = found else { return };
        // The new shell's pill is up, so the old one's may go.
        let ours = |c: Client| self.shell_client.as_ref().is_some_and(|shell| shell.id() == c.id());
        if self.old_shell.is_some()
            && layer.namespace().starts_with(jelly_core::ipc::PILL)
            && has_picture(surface)
            && surface.client().is_some_and(ours)
        {
            self.end_old_shell();
        }
        let seen = {
            let mut map = layer_map_for_output(&output);
            map.arrange();
            let state = layer.cached_state();
            (
                map.layer_geometry(&layer),
                map.non_exclusive_zone(),
                state.layer,
                state.keyboard_interactivity,
                has_picture(surface),
            )
        };
        let greeted = with_states(surface, |states| {
            let data = states.data_map.get::<LayerSurfaceData>();
            data.is_some_and(|data| data.lock().unwrap().initial_configure_sent)
        });
        if !greeted {
            layer.layer_surface().send_configure();
        }
        // A bar that only draws a new picture changes nothing the layout or
        // the focus depend on, and the commit already queued the redraw. The
        // keys still go: a panel that answers a new request by drawing again
        // is what tells Jelly the shell is alive.
        if self.layers_seen.insert(surface.clone(), seen) != Some(seen) {
            self.refresh();
        }
        self.replay_keys();
    }

    /// Whether a change of this window, panel, popup or cursor shows.
    fn is_visible(&self, root: &WlSurface) -> bool {
        if self.waiting.iter().any(|w| w.toplevel().is_some_and(|t| t.wl_surface() == root)) {
            return false;
        }
        match self.windows.iter().find(|win| win.surface() == root) {
            Some(win) => self.visible.iter().any(|(_, id)| *id == win.id),
            None => true,
        }
    }

    /// Keeps a popup on the screen its parent is on.
    fn place_popup(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let Ok(root) = find_popup_root_surface(&kind) else { return };
        let Some(origin) = self.origin_of(&root) else { return };
        let Some(screen) = self.screen_at(origin.to_f64()).or(self.screens.first()) else { return };
        let mut target = screen.area();
        target.loc -= origin + get_popup_toplevel_coords(&kind);
        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}

impl BufferHandler for Jelly {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Jelly {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for Jelly {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        if self.import(&dmabuf) {
            let _ = notifier.successful::<Jelly>();
        } else {
            notifier.failed();
        }
    }
}

impl XdgShellHandler for Jelly {
    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.state_changed = true;
    }

    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.waiting.push(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.waiting.retain(|w| w.toplevel() != Some(&surface));
        self.window_gone(surface.wl_surface());
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.state_changed = true;
        // Title strips show it.
        self.queue_redraw();
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<WlOutput>) {
        self.set_fullscreen(&surface, true);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.set_fullscreen(&surface, false);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        // A tile already fills its place, but the app has to get an answer.
        if surface.is_initial_configure_sent() {
            surface.send_configure();
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.place_popup(&surface);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            warn!("could not add a popup: {error}");
        }
    }

    fn popup_destroyed(&mut self, _surface: PopupSurface) {
        self.queue_redraw();
    }

    fn reposition_request(&mut self, popup: PopupSurface, positioner: PositionerState, token: u32) {
        popup.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.place_popup(&popup);
        popup.send_repositioned(token);
    }

    fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, serial: Serial) {
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else { return };
        // Only the app in use may hold the keyboard.
        if self.focus.as_ref() != Some(&root) {
            let _ = PopupManager::dismiss_popup(&root, &kind);
            return;
        }
        let Ok(mut grab) = self.popups.grab_popup(root, kind, &self.seat, serial) else { return };
        let previous = grab.previous_serial().unwrap_or(serial);
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        // An input method keeps the keyboard. Menus do without it.
        // ponytail: keys in menus go through the app then, popup focus if an app needs it.
        let typing_help = self.typing_help();
        let taken = keyboard.is_grabbed()
            && !typing_help
            && !(keyboard.has_grab(serial) || keyboard.has_grab(previous))
            || pointer.is_grabbed() && !(pointer.has_grab(serial) || pointer.has_grab(previous));
        if taken {
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }
        if !typing_help {
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }
        self.menu_open = true;
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
    }
}

impl XdgDecorationHandler for Jelly {
    // Windows have no title bars here, so nobody should draw one.
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| state.decoration_mode = Some(Decoration::ServerSide));
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, _mode: Decoration) {
        self.new_decoration(toplevel.clone());
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.request_mode(toplevel, Decoration::ServerSide);
    }

    fn decoration_destroyed(&mut self, _toplevel: ToplevelSurface) {}
}

impl WlrLayerShellHandler for Jelly {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let focused = self.screens.iter().find(|s| Some(s.id) == self.desktop.current_output());
        let mut wanted = output.as_ref().and_then(Output::from_resource);
        // The shell has a bar for every monitor and names its pieces after it.
        if let Some(name) = monitor_of(&namespace) {
            let mut screens = self.screens.iter();
            wanted = screens.find(|s| s.output.name() == name).map(|s| s.output.clone());
        }
        let Some(output) = wanted.or(focused.map(|s| s.output.clone())) else {
            return surface.send_close();
        };
        if let Some(app) = surface.wl_surface().client()
            && self.just_dismissed(&app)
            && self.shows_nothing(&app)
        {
            self.disconnect_app(&app);
            return;
        }
        let layer = LayerSurface::new(surface, namespace);
        if let Err(error) = layer_map_for_output(&output).map_layer(&layer) {
            warn!("could not add a panel: {error}");
        }
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        self.place_popup(&popup);
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        for screen in &self.screens {
            let mut map = layer_map_for_output(&screen.output);
            let layer = map.layers().find(|l| *l.layer_surface() == surface).cloned();
            if let Some(layer) = layer {
                map.unmap_layer(&layer);
            }
        }
        self.layer_focus = self.layer_focus.take().filter(|l| *l.layer_surface() != surface);
        self.layers_seen.remove(surface.wl_surface());
        self.refresh();
    }
}

impl SeatHandler for Jelly {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Jelly> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let client = focused.and_then(|surface| self.dh.get_client(surface.id()).ok());
        set_data_device_focus(&self.dh, seat, client.clone());
        set_primary_focus(&self.dh, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor = image;
        self.queue_redraw();
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, leds: LedState) {
        self.backend.set_leds(leds);
    }
}

// Needed by the cursor shape protocol.
impl smithay::input::tablet::TabletSeatHandler for Jelly {
    type ToolFocus = WlSurface;
}

impl SelectionHandler for Jelly {
    /// A picture of ours, as a PNG file.
    type SelectionUserData = Arc<Vec<u8>>;

    fn send_selection(
        &mut self,
        _: SelectionTarget,
        _: String,
        to: OwnedFd,
        _: Seat<Self>,
        file: &Arc<Vec<u8>>,
    ) {
        crate::capture::give(file.clone(), to);
    }
}

impl DataDeviceHandler for Jelly {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.data_device_state
    }
}

impl PrimarySelectionHandler for Jelly {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.primary_selection_state
    }
}

impl DataControlHandler for Jelly {
    fn data_control_state(&mut self) -> &mut DataControlState {
        &mut self.data_control_state
    }
}

impl WaylandDndGrabHandler for Jelly {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        let pointer = self.pointer.clone();
        let (GrabType::Pointer, Some(start)) = (kind, pointer.grab_start_data()) else { return };
        self.drag_icon = icon;
        self.carries(source.metadata().map(|about| Carried::of(&about.mime_types)));
        let grab = DnDGrab::new_pointer(&self.dh, start, source, seat);
        pointer.set_grab(self, grab, serial, Focus::Keep);
    }
}

impl DndGrabHandler for Jelly {
    fn dropped(
        &mut self,
        _target: Option<DndTarget<'_, Self>>,
        _validated: bool,
        _seat: Seat<Self>,
        _location: Point<f64, Logical>,
    ) {
        self.drag_icon = None;
        self.carries(None);
        self.queue_redraw();
    }
}

impl Jelly {
    /// A drag began or ended: the island comes up to hold what it carries.
    pub fn carries(&mut self, what: Option<Carried>) {
        if std::mem::replace(&mut self.carried, what) != what {
            self.tell(&jelly_core::ipc::Event::Dragging(what));
            self.state_changed = true;
            self.queue_redraw();
        }
    }
}

impl KeyboardShortcutsInhibitHandler for Jelly {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.inhibit_state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        if self.let_go.as_ref() != Some(inhibitor.wl_surface()) {
            inhibitor.activate();
        }
    }
}

impl PointerConstraintsHandler for Jelly {
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {
        self.update_constraint();
    }

    fn remove_constraint(
        &mut self,
        _surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        removed: ConstraintRemove,
    ) {
        // A game that lets go of the pointer says where it should appear.
        if let Some((surface, at)) = self.pointer_hint.take()
            && matches!(removed, ConstraintRemove::Destroyed(PointerConstraint::Locked(_)))
            && let Some(origin) = self.origin_of(&root_of(&surface))
        {
            pointer.set_location(self.clamp_to_screens(origin.to_f64() + at));
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        if with_pointer_constraint(surface, pointer, |c| c.is_some_and(|c| c.is_active())) {
            self.pointer_hint = Some((surface.clone(), location));
        }
    }
}

impl XdgActivationHandler for Jelly {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        // Only apps the user is dealing with can pass focus on. Others still
        // get a token, which only marks the window.
        let in_use = self.focus.as_ref().and_then(|surface| surface.client());
        let same_app = in_use.is_some_and(|app| data.client_id == Some(app.id()));
        let current = same_app
            && data.serial.is_some_and(|(serial, _)| {
                let last = self.keyboard.last_enter().into_iter().chain(self.pointer.last_enter());
                last.into_iter().any(|last| serial.is_no_older_than(&last))
            });
        data.user_data.insert_if_missing_threadsafe(|| FromUser(current));
        true
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let from_user = data.user_data.get::<FromUser>().is_some_and(|from| from.0);
        let fresh = data.timestamp.elapsed().as_secs() < 10;
        self.activation_state.remove_token(&token);
        let Some(win) = self.windows.iter_mut().find(|win| *win.surface() == surface) else {
            return;
        };
        if from_user && fresh {
            let id = win.id;
            self.desktop.focus_window(id);
        } else {
            win.urgent = true;
        }
        self.refresh();
    }
}

struct FromUser(bool);

impl FractionalScaleHandler for Jelly {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        if let Some(screen) = self.screens.first() {
            let scale = screen.output.current_scale().fractional_scale();
            with_states(&surface, |states| {
                with_fractional_scale(states, |s| s.set_preferred_scale(scale));
            });
        }
    }
}

impl SecurityContextHandler for Jelly {
    fn context_created(&mut self, source: SecurityContextListenerSource, sandbox: SecurityContext) {
        let added = self.handle.insert_source(source, move |stream, _, state| {
            let data = ClientState { sandbox: Some(sandbox.clone()), ..ClientState::default() };
            if let Err(error) = state.dh.insert_client(stream, Arc::new(data)) {
                warn!("could not add a sandboxed client: {error}");
            }
        });
        if let Err(error) = added {
            warn!("could not listen for a sandbox: {error}");
        }
    }
}

impl XdgForeignHandler for Jelly {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.foreign_state
    }
}

impl OutputHandler for Jelly {}

impl InputMethodHandler for Jelly {
    fn new_popup(&mut self, surface: ImePopup) {
        if let Err(error) = self.popups.track_popup(surface.into()) {
            warn!("could not add a popup: {error}");
        }
    }

    fn dismiss_popup(&mut self, surface: ImePopup) {
        if let Some(parent) = surface.get_parent().map(|parent| parent.surface.clone()) {
            let _ = PopupManager::dismiss_popup(&parent, &surface.into());
        }
        self.queue_redraw();
    }

    fn popup_repositioned(&mut self, _: ImePopup) {
        self.queue_redraw();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        let win = self.windows.iter().find(|win| win.surface() == parent);
        win.map(|win| win.window.geometry()).unwrap_or_default()
    }
}

impl TextInputActivation for Jelly {}

impl VirtualKeyboardHandler for Jelly {
    /// Typed by a program. It goes to apps and never works our shortcuts.
    fn process_virtual_keyboard_event(&mut self, event: InputEvent<VirtualKeyboardBackend>) {
        let keyboard = self.keyboard.clone();
        let helper = self.seat.input_method().keyboard_grab_client();
        let is_helper = |device: &VirtualKeyboardDevice| {
            helper.is_some() && device.client().map(|c| c.id()) == helper.as_ref().map(|c| c.id())
        };
        match event {
            InputEvent::Keyboard { event } => {
                let (device, code, state) = (event.device(), event.key_code(), event.state());
                // Nobody but the user unlocks the screen.
                if self.lock.is_some() && state == KeyState::Pressed {
                    return;
                }
                let (serial, time) = (SERIAL_COUNTER.next_serial(), Event::time(&event));
                if is_helper(&device) {
                    // It gives back a key that it did not need.
                    return keyboard
                        .input_forward_bypassing_grab(self, code, state, serial, time, true);
                }
                self.take_keymap_of(&device);
                let source = device.source();
                self.typed_keys.retain(|key| *key != (source, code));
                if state == KeyState::Pressed {
                    self.typed_keys.push((source, code));
                }
                let filter =
                    |_: &mut Jelly, _: &ModifiersState, _: KeysymHandle<'_>| FilterResult::Forward;
                keyboard
                    .input_from_source::<(), _>(source, self, code, state, serial, time, filter);
            }
            InputEvent::Special(VirtualKeyboardSpecialEvent::KeymapChanged { device })
                if self.typed_by.as_ref() == Some(&device) =>
            {
                self.typed_by = None;
                self.take_keymap_of(&device);
            }
            InputEvent::Special(VirtualKeyboardSpecialEvent::Modifiers {
                device,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            }) if self.lock.is_none() && !is_helper(&device) => {
                self.take_keymap_of(&device);
                keyboard.with_xkb_state(self, |mut state| {
                    state.set_modifier_mask(mods_depressed, mods_latched, mods_locked, group);
                });
            }
            InputEvent::DeviceRemoved { device } if self.typed_by.as_ref() == Some(&device) => {
                self.take_own_keymap();
            }
            _ => {}
        }
    }
}

impl Jelly {
    /// An input method reads the keys first.
    pub fn typing_help(&self) -> bool {
        self.seat.input_method().keyboard_grab_client().is_some()
    }

    /// Its key codes only mean something in its own keymap.
    fn take_keymap_of(&mut self, device: &VirtualKeyboardDevice) {
        if self.typed_by.as_ref() == Some(device) {
            return;
        }
        let Some(keymap) = device.keymap() else { return self.take_own_keymap() };
        let keyboard = self.keyboard.clone();
        match keyboard.set_keymap_from_keymap_file(self, keymap) {
            Ok(()) => self.typed_by = Some(device.clone()),
            Err(error) => warn!("a virtual keyboard has a broken keymap: {error}"),
        }
    }

    /// Back to the keymap of the user, if a program used another one.
    pub fn take_own_keymap(&mut self) {
        if self.typed_by.take().is_some() {
            self.set_own_keymap();
        }
    }
}

impl IdleNotifierHandler for Jelly {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Jelly> {
        &mut self.idle_state
    }
}

impl DrmSyncobjHandler for Jelly {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.syncobj_state.as_mut()
    }
}

impl Jelly {
    fn set_fullscreen(&mut self, surface: &ToplevelSurface, on: bool) {
        if let Some(win) = self.windows.iter_mut().find(|w| w.surface() == surface.wl_surface()) {
            // Covering the screen takes focus, so only the window in use may.
            if on && self.desktop.focused() != Some(win.id) {
                win.urgent = true;
            } else {
                self.desktop.set_fullscreen(win.id, on);
            }
            self.refresh();
            surface.send_configure();
        } else {
            // Not on screen yet. Remembered until it is.
            surface.with_pending_state(|state| {
                if on {
                    state.states.set(xdg_toplevel::State::Fullscreen);
                } else {
                    state.states.unset(xdg_toplevel::State::Fullscreen);
                }
            });
        }
    }
}
