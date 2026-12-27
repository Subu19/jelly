//! Everything the compositor knows, and how it starts.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, Stdio},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use jelly_core::{
    config::{Config, Look},
    desktop::{Action, Desktop, OutputId, Placement},
    dwindle::WindowId,
    geom::IRect,
    ipc::Carried,
    ipc::MonitorDetails,
    outputs::{self, Lid, LidClosed, ModeInfo, OutputConfig, Placing},
    stage::{Stage, Style},
};
use jelly_glass::GpuTimer;
use smithay::{
    backend::{
        allocator::{Format, dmabuf::Dmabuf},
        drm::DrmNode,
        renderer::{ImportDma, ImportMemWl, element::Id},
    },
    desktop::{LayerSurface, PopupManager, Window, layer_map_for_output},
    input::{
        Seat, SeatState,
        keyboard::{KeyboardHandle, KeyboardSource, Keycode, XkbConfig, repeat::KeyRepeat, xkb},
        pointer::{CursorImageStatus, PointerHandle},
    },
    output::{Output, Scale},
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{
            Client, Display, DisplayHandle,
            backend::{ClientData, GlobalId},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Clock, Logical, Monotonic, Point, Rectangle, Size, Transform},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufFeedback, DmabufFeedbackBuilder, DmabufGlobal, DmabufState},
        drm_syncobj::DrmSyncobjState,
        fixes::FixesState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        image_capture_source::OutputCaptureSourceState,
        image_copy_capture::ImageCopyCaptureState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        security_context::{SecurityContext, SecurityContextState},
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::{XdgShellState, decoration::XdgDecorationState},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        socket::ListeningSocketSource,
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::{VirtualKeyboardDevice, VirtualKeyboardManagerState},
        xdg_activation::XdgActivationState,
        xdg_foreign::XdgForeignState,
    },
};
use tracing::{error, info, warn};

use crate::{
    Options,
    backend::Backend,
    capture::{Capture, Picking},
    cursor::Cursors,
    island::{Island, Opening},
    label::Labels,
    lock::Lock,
    overview::{Drag, Fingers},
    paint::{Shaders, Still},
    pane::Pane,
    render::{Perf, Redraw},
    scene::Ghost,
    wall::Wall,
};

/// A window that has drawn itself at least once.
pub struct Win {
    pub id: WindowId,
    pub window: Window,
    pub urgent: bool,
    /// How often it was told to draw.
    pub frames: u64,
    /// Identifies its title strip to the damage tracker.
    pub strip: Id,
    /// The same for its edge and shadow.
    pub halo: Id,
    /// The same for the shade over it while another window has focus.
    pub veil: Id,
    /// The same for the glass behind it, when it asks for one.
    pub backdrop: Id,
    /// The same for the plain smoke that stands in for it while it moves.
    pub haze: Id,
    /// What it showed last, for fading out.
    pub last: Vec<Still>,
    /// The shell's own: its menus get glass, and it grows out of the island
    /// even as a tile. See [`Jelly::grows`] for the rest that grow.
    pub ours: bool,
}

impl Win {
    pub fn surface(&self) -> &WlSurface {
        self.window.toplevel().expect("only Wayland windows are added").wl_surface()
    }

    /// The size its picture stands for. Until the app has drawn itself at the
    /// size we asked for, the old picture gets stretched. After that the app
    /// decides: a terminal may leave out half a letter.
    pub fn natural_size(&self, asked: Size<i32, Logical>) -> Size<i32, Logical> {
        let toplevel = self.window.toplevel().expect("only Wayland windows are added");
        let answered = toplevel.with_committed_state(|state| {
            state.is_some_and(|state| state.size.is_none_or(|size| size == asked))
        });
        if answered { asked } else { self.window.geometry().size }
    }
}

/// A monitor.
pub struct Screen {
    pub id: OutputId,
    pub output: Output,
    pub global: GlobalId,
    pub redraw: Redraw,
    pub timer: Option<RegistrationToken>,
    /// When the picture now on its way to the screen was handed over.
    pub flip_since: Option<Instant>,
    /// When drawing started to fail, if it does.
    pub failing_since: Option<Instant>,
    /// By one fullscreen window that rests.
    pub covered: bool,
    /// Something drawn on it moves, as of the last step.
    pub moving: bool,
    /// More than the shade of focus changes: glass may take less care.
    pub shifting: bool,
    /// What apps should draw to so this monitor can show it directly.
    pub near: Option<DmabufFeedback>,
    /// Its refresh rate can follow a fullscreen app.
    pub vrr_supported: bool,
    /// And it may.
    pub vrr: bool,
    /// The mode last set for it, so one that did not take is not tried again
    /// and again.
    pub asked: Option<ModeInfo>,
}

impl Screen {
    /// Nothing has reached this monitor for a while, though it should have.
    pub fn is_stuck(&self) -> bool {
        let since = self.flip_since.or(self.failing_since);
        since.is_some_and(|since| since.elapsed() > Duration::from_secs(5))
    }

    /// What it is and how it is set, as told to `jelly msg` and the shell.
    pub fn details(&self, primary: bool) -> MonitorDetails {
        let properties = self.output.physical_properties();
        let known = |text: String| if text == "Unknown" { String::new() } else { text };
        let info = |mode| mode_info(&self.output, mode);
        let place = self.output.current_location();
        MonitorDetails {
            make: known(properties.make),
            model: known(properties.model),
            serial: known(properties.serial_number),
            size_mm: [properties.size.w, properties.size.h],
            modes: self.output.modes().into_iter().map(info).collect(),
            mode: self.output.current_mode().map(info),
            scale: self.output.current_scale().fractional_scale(),
            transform: from_transform(self.output.current_transform()),
            position: [place.x, place.y],
            vrr_supported: self.vrr_supported,
            vrr: self.vrr_supported && self.vrr,
            enabled: true,
            builtin: self.builtin(),
            primary,
        }
    }

    /// The laptop's own panel.
    pub fn builtin(&self) -> bool {
        ["eDP-", "LVDS-", "DSI-"].iter().any(|kind| self.output.name().starts_with(kind))
    }

    pub fn area(&self) -> Rectangle<i32, Logical> {
        let size = self.output.current_mode().map(|mode| mode.size).unwrap_or_default();
        let size = self.output.current_transform().transform_size(size);
        let scale = self.output.current_scale().fractional_scale();
        let size = size.to_f64().to_logical(scale).to_i32_round();
        Rectangle::new(self.output.current_location(), size)
    }
}

/// One piece of glass on a control of a window.
#[derive(Clone)]
pub struct Lens {
    pub id: Id,
    /// From the window's corner, in layout pixels.
    pub rect: [f32; 4],
    /// How much of it shows, 0 to 1.
    pub shown: f32,
    /// `None` is a capsule.
    pub radius: Option<f32>,
    /// Panel glass rather than Control.
    pub panel: bool,
    /// Light where it was pressed, 0 to 1.
    pub glow: f32,
    /// Its highlights turned, in radians.
    pub tilt: f32,
    /// How far a hand holding it has drawn it, in layout pixels.
    pub pull: [f32; 2],
}

impl Lens {
    /// Clear, whole and at rest, with no place yet.
    pub fn new(id: Id) -> Lens {
        Lens {
            id,
            rect: [0.0; 4],
            shown: 1.0,
            radius: None,
            panel: false,
            glow: 0.0,
            tilt: 0.0,
            pull: [0.0; 2],
        }
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor: CompositorClientState,
    /// Set for sandboxed apps.
    pub sandbox: Option<SecurityContext>,
    /// It is our own shell.
    pub shell: bool,
}

impl ClientData for ClientState {}

/// The list of keys on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyList {
    Hidden,
    /// Until the next key.
    Open,
}

/// Where a panel is, how much it reserves, which layer it is on, what it
/// wants of the keyboard and whether it shows a picture.
pub type LayerSeen =
    (Option<Rectangle<i32, Logical>>, Rectangle<i32, Logical>, Layer, KeyboardInteractivity, bool);

pub struct Jelly {
    pub handle: LoopHandle<'static, Jelly>,
    pub signal: LoopSignal,
    pub dh: DisplayHandle,
    pub socket: OsString,
    pub options: Options,
    pub clock: Clock<Monotonic>,
    pub backend: Backend,
    /// The X11 display apps should use, once there is one.
    pub x11_display: Option<String>,

    pub config: Config,
    pub desktop: Desktop,
    /// Where everything is, from the last refresh. Bottom to top.
    pub placements: Vec<Placement>,
    pub windows: Vec<Win>,
    /// Windows that have not drawn anything yet.
    pub waiting: Vec<Window>,
    /// Whether a window not shown yet floats, as decided when it was first
    /// told its size.
    pub float_plans: Vec<(WlSurface, bool)>,
    pub next_id: u64,
    pub screens: Vec<Screen>,
    /// Monitors turned off by the config, in the order they came.
    pub off: Vec<Screen>,
    /// Monitor settings being tried, over the config.
    pub trial: Option<crate::trial::Trial>,
    /// Tried ones that were kept, until the config reloads with them.
    pub kept_outputs: BTreeMap<String, OutputConfig>,
    /// Keys the trial took, whose release it takes too.
    pub trial_keys: Vec<u32>,
    /// The laptop's lid is closed.
    pub lid_closed: bool,
    pub popups: PopupManager,
    /// Where everything is drawn, on its way to where it belongs.
    pub stage: Stage,
    /// Something is on its way.
    pub moving: bool,
    /// When things last moved. `None` while all is at rest.
    pub last_step: Option<Instant>,
    /// Windows with a picture on screen, from the last scenes.
    pub visible: Vec<(OutputId, WindowId)>,
    /// Layers each screen's last scene left out: (screen, top, below).
    /// Under a fullscreen window the top ones; alone on the screen, those
    /// below too. They hear no frame callbacks, so they draw nothing.
    pub unlit: Vec<(OutputId, bool, bool)>,
    pub ghosts: Vec<Ghost>,
    /// Glass behind the popups of the shell's own windows.
    pub popovers: Vec<crate::popover::Popover>,
    pub islands: HashMap<OutputId, Island>,
    /// Glass on the controls of the shell's windows, by app id. Kept by name:
    /// the shell says where it is before its window shows.
    pub lenses: HashMap<String, Vec<Lens>>,
    /// Who is told whether the look draws glass.
    pub glass_managers: Vec<crate::regions::JellyGlassManagerV1>,
    pub opening: Option<Opening>,
    pub shell_starts: Vec<Instant>,
    /// Connections that want to hear about changes.
    /// Who wants to hear of changes, and whether it is our shell.
    /// Subscribed connections: whether it is the shell, and its number.
    pub listeners: Vec<(UnixStream, bool, u64)>,
    /// Input through libei, for the portals.
    pub eis: crate::eis::Eis,
    pub shell_pid: Option<u32>,
    /// The shell's own connection, cut when the shell ends.
    pub shell_client: Option<smithay::reexports::wayland_server::Client>,
    /// The shell being replaced by a new one, until that one has drawn.
    pub old_shell: Option<(u32, smithay::reexports::wayland_server::Client)>,
    /// What the next shell to listen is asked to open: the windows of the
    /// one before.
    pub reopen: Vec<jelly_core::ipc::Event>,
    /// Where windows that come back after a restart go, see `session`.
    pub restoring: Vec<jelly_core::session::Place>,
    /// Jelly restarts once the windows it asked to close are gone: since
    /// when, and how to bring them back if they do not all go.
    pub restarting: Option<(Instant, jelly_core::session::Saved)>,
    /// When the shell was asked for a panel that has not come yet, and the
    /// command that does the same.
    pub unanswered: Option<(Instant, Option<String>)>,
    /// The panel the shell was last asked for.
    pub asked_panel: Option<jelly_core::ipc::Panel>,
    /// Caps Lock, as the shell was last told.
    pub caps_lock: bool,
    /// What the Caps Lock key is sent as.
    pub caps_key: jelly_core::caps::CapsKey,
    /// The pointer is in the hot corner; it must leave before it counts again.
    pub in_corner: bool,
    /// Three or more fingers pinch: the scale so far.
    pub pinch: Option<f64>,
    pub state_changed: bool,
    pub told: Option<jelly_core::ipc::State>,
    pub keys_pane: Pane,
    pub hint_pane: Pane,
    pub hint: String,
    pub lock: Option<Lock>,
    pub picking: Option<Picking>,
    pub captures: Vec<Capture>,
    /// Screens shared through PipeWire, and the connection to it once there
    /// was one.
    pub casts: Vec<crate::cast::Cast>,
    /// What draws each picture of the share chooser, kept while it asks:
    /// one that did not change is not drawn again. Gone once a share starts.
    pub thumb_painters: HashMap<String, crate::capture::Painter>,
    /// When the chooser last asked; a timer drops the painters once it stops.
    pub thumbs_asked: Option<(Instant, RegistrationToken)>,
    pub pipewire: Option<crate::cast::PipeWire>,
    pub render_node: Option<DrmNode>,
    /// The drawing GPU's one gbm device. A second one in this process
    /// crashed Mesa 26.3 (iris) the moment a screen share started.
    pub gbm:
        Option<smithay::backend::allocator::gbm::GbmDevice<smithay::backend::drm::DrmDeviceFd>>,
    /// A menu has the keyboard and the pointer.
    pub menu_open: bool,
    /// A swipe moved since the last frame: refreshed once, before it draws.
    pub swiped: bool,
    /// The virtual keyboard whose keymap is in use.
    pub typed_by: Option<VirtualKeyboardDevice>,
    /// What virtual keyboards hold down.
    pub typed_keys: Vec<(KeyboardSource, Keycode)>,
    /// The screens are off because nobody is there.
    pub dark: bool,
    pub last_input: Instant,
    pub idle_timer: Option<RegistrationToken>,
    /// What asks to keep the screens on.
    pub awake: Vec<WlSurface>,
    /// What the shell says keeps them on, and when it said so.
    pub shell_holds: (Vec<String>, Instant),
    pub wall: Wall,
    /// Identify the workspaces in the overview to the damage tracker. Number
    /// 0 is the wallpaper itself.
    pub cell_ids: HashMap<(OutputId, u8), [Id; 2]>,
    pub shaders: Option<Rc<Shaders>>,
    pub gpu_timer: Option<GpuTimer>,
    /// A panel that took focus by a click.
    pub layer_focus: Option<LayerSurface>,
    /// What each panel looked like at its last commit, to tell a new picture
    /// from a change that needs the layout redone.
    pub layers_seen: HashMap<WlSurface, LayerSeen>,
    pub focus: Option<WlSurface>,

    pub seat: Seat<Jelly>,
    pub keyboard: KeyboardHandle<Jelly>,
    pub pointer: PointerHandle<Jelly>,
    pub key_repeat: KeyRepeat<Jelly>,
    /// Keys that triggered an action and are still down.
    pub held: Vec<(Keycode, Option<Action>)>,
    /// Plain keys resize the focused window.
    pub resizing: bool,
    /// A window the pointer moves or resizes.
    pub drag: Option<Drag>,
    pub fingers: Option<Fingers>,
    /// The swipe on the touchpad is ours, not an app's.
    pub swiping: bool,
    /// Typing on any keyboard quiets the touchpads for a moment.
    pub typing: jelly_core::typing::Typing,
    pub key_list: KeyList,
    /// Runs while Super is held alone, before the list of keys shows.
    pub cursor: CursorImageStatus,
    pub cursors: Cursors,
    /// What apps last heard about the pointer: the surface under it and where
    /// that surface was.
    pub under_pointer: Option<(WlSurface, Point<f64, Logical>)>,
    pub drag_icon: Option<WlSurface>,
    /// What an app's drag under way carries.
    pub carried: Option<Carried>,
    /// The user took the shortcuts and the pointer back from this surface.
    pub let_go: Option<WlSurface>,
    /// The app whose panel the user closed last, and when.
    pub dismissed: Option<(Client, Instant)>,
    pub pointer_hint: Option<(WlSurface, Point<f64, Logical>)>,

    pub labels: Labels,
    pub perf: Perf,

    pub activation_state: XdgActivationState,
    pub capture_source_state: OutputCaptureSourceState,
    pub capture_state: ImageCopyCaptureState,
    pub compositor_state: CompositorState,
    pub data_control_state: DataControlState,
    pub data_device_state: DataDeviceState,
    pub dmabuf_state: DmabufState,
    pub buffers: Option<DmabufFeedback>,
    pub syncobj_state: Option<DrmSyncobjState>,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub foreign_state: XdgForeignState,
    pub idle_state: IdleNotifierState<Jelly>,
    pub inhibit_state: KeyboardShortcutsInhibitState,
    pub layer_shell_state: WlrLayerShellState,
    pub primary_selection_state: PrimarySelectionState,
    pub seat_state: SeatState<Jelly>,
    pub shm_state: ShmState,
    pub xdg_shell_state: XdgShellState,
}

/// Turns an xkb key name into its number.
pub fn key_number(name: &str) -> Option<u32> {
    let key = xkb::keysym_from_name(name, xkb::KEYSYM_CASE_INSENSITIVE).raw();
    (key != 0).then_some(key)
}

/// Not from inside a sandbox.
fn trusted(client: &Client) -> bool {
    client.get_data::<ClientState>().is_none_or(|state| state.sandbox.is_none())
}

pub fn from_transform(transform: Transform) -> outputs::Transform {
    use outputs::Transform as T;
    match transform {
        Transform::Normal => T::Normal,
        Transform::_90 => T::R90,
        Transform::_180 => T::R180,
        Transform::_270 => T::R270,
        Transform::Flipped => T::Flipped,
        Transform::Flipped90 => T::Flipped90,
        Transform::Flipped180 => T::Flipped180,
        Transform::Flipped270 => T::Flipped270,
    }
}

pub fn mode_info(output: &Output, mode: smithay::output::Mode) -> ModeInfo {
    let preferred = output.preferred_mode() == Some(mode);
    let scaled = output.user_data().get::<ScaledModes>().is_some_and(|s| s.0.contains(&mode));
    ModeInfo { width: mode.size.w, height: mode.size.h, refresh: mode.refresh, preferred, scaled }
}

/// The modes of a monitor that are smaller sizes scaled up to fill it.
struct ScaledModes(Vec<smithay::output::Mode>);

/// Offers smaller sizes for a monitor to be scaled up from, once it has its
/// own modes, and returns them.
pub fn add_scaled_modes(output: &Output) -> Vec<smithay::output::Mode> {
    let infos: Vec<_> = output.modes().into_iter().map(|m| mode_info(output, m)).collect();
    let modes: Vec<_> = outputs::scaled_modes(&infos)
        .into_iter()
        .map(|m| smithay::output::Mode { size: (m.width, m.height).into(), refresh: m.refresh })
        .collect();
    modes.iter().for_each(|mode| output.add_mode(*mode));
    output.user_data().insert_if_missing(|| ScaledModes(modes.clone()));
    modes
}

pub fn to_transform(transform: outputs::Transform) -> Transform {
    use outputs::Transform as T;
    match transform {
        T::Normal => Transform::Normal,
        T::R90 => Transform::_90,
        T::R180 => Transform::_180,
        T::R270 => Transform::_270,
        T::Flipped => Transform::Flipped,
        T::Flipped90 => Transform::Flipped90,
        T::Flipped180 => Transform::Flipped180,
        T::Flipped270 => Transform::Flipped270,
    }
}

pub fn rect(area: Rectangle<i32, Logical>) -> IRect {
    IRect { x: area.loc.x, y: area.loc.y, w: area.size.w, h: area.size.h }
}

pub fn area(rect: IRect) -> Rectangle<i32, Logical> {
    Rectangle::new((rect.x, rect.y).into(), (rect.w, rect.h).into())
}

impl Jelly {
    pub fn new(
        event_loop: &EventLoop<'static, Jelly>,
        options: Options,
        config: Config,
        seat_name: &str,
    ) -> Result<Jelly, Box<dyn std::error::Error>> {
        let handle = event_loop.handle();
        // The fonts for labels are found on a thread; this wakes the loop to
        // draw the labels left out meanwhile.
        let (fonts_found, found) = smithay::reexports::calloop::ping::make_ping()?;
        handle.insert_source(found, |_, _, jelly: &mut Jelly| jelly.queue_redraw())?;
        let display = Display::<Jelly>::new()?;
        let dh = display.handle();

        let source = ListeningSocketSource::new_auto()?;
        let socket = source.socket_name().to_owned();
        handle.insert_source(source, |stream, _, state| {
            if let Err(error) = state.dh.insert_client(stream, Arc::new(ClientState::default())) {
                warn!("could not add a client: {error}");
            }
        })?;
        let source = Generic::new(display, Interest::READ, Mode::Level);
        handle.insert_source(source, |_, display, state| {
            // SAFETY: the display is never dropped or replaced.
            unsafe { display.get_mut() }.dispatch_clients(state)?;
            Ok(PostAction::Continue)
        })?;

        let clock = Clock::new();
        let primary_selection_state = PrimarySelectionState::new::<Jelly>(&dh);
        let data_control_state =
            DataControlState::new::<Jelly, _>(&dh, Some(&primary_selection_state), trusted);
        CursorShapeManagerState::new::<Jelly>(&dh);
        FixesState::new::<Jelly>(&dh);
        crate::blur::init(&dh);
        Jelly::init_regions(&dh);
        FractionalScaleManagerState::new::<Jelly>(&dh);
        IdleInhibitManagerState::new::<Jelly>(&dh);
        InputMethodManagerState::new::<Jelly, _>(&dh, trusted);
        TextInputManagerState::new::<Jelly>(&dh);
        VirtualKeyboardManagerState::new::<Jelly, _>(&dh, trusted);
        OutputManagerState::new_with_xdg_output::<Jelly>(&dh);
        PointerConstraintsState::new::<Jelly>(&dh);
        PointerGesturesState::new::<Jelly>(&dh);
        PresentationState::new::<Jelly>(&dh, clock.id() as u32);
        RelativePointerManagerState::new::<Jelly>(&dh);
        SecurityContextState::new::<Jelly, _>(&dh, trusted);
        SinglePixelBufferState::new::<Jelly>(&dh);
        ViewporterState::new::<Jelly>(&dh);
        XdgDecorationState::new::<Jelly>(&dh);

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, seat_name);
        let pointer = seat.add_pointer();
        let keys = &config.keyboard;
        let keyboard = seat
            .add_keyboard(xkb_config(&config), keys.repeat_delay, keys.repeat_rate)
            .or_else(|error| {
                error!("the keyboard settings do not work, using the defaults: {error}");
                seat.add_keyboard(XkbConfig::default(), keys.repeat_delay, keys.repeat_rate)
            })?;
        keyboard.set_compositor_side_repeat(true);

        Ok(Jelly {
            signal: event_loop.get_signal(),
            socket,
            options,
            clock,
            backend: Backend::None,
            x11_display: None,
            desktop: Desktop::new(config.gap),
            placements: Vec::new(),
            stage: Stage::new(stage_style(&config)),
            moving: false,
            last_step: None,
            visible: Vec::new(),
            unlit: Vec::new(),
            ghosts: Vec::new(),
            popovers: Vec::new(),
            islands: HashMap::new(),
            lenses: HashMap::new(),
            glass_managers: Vec::new(),
            opening: None,
            shell_starts: Vec::new(),
            listeners: Vec::new(),
            eis: Default::default(),
            shell_pid: None,
            shell_client: None,
            old_shell: None,
            reopen: Vec::new(),
            restoring: Vec::new(),
            restarting: None,
            unanswered: None,
            asked_panel: None,
            caps_lock: false,
            caps_key: Default::default(),
            in_corner: false,
            pinch: None,
            state_changed: false,
            told: None,
            keys_pane: Pane::new(),
            hint_pane: Pane::new(),
            hint: String::new(),
            lock: None,
            picking: None,
            captures: Vec::new(),
            casts: Vec::new(),
            thumb_painters: HashMap::new(),
            thumbs_asked: None,
            pipewire: None,
            render_node: None,
            gbm: None,
            menu_open: false,
            swiped: false,
            typed_by: None,
            typed_keys: Vec::new(),
            dark: false,
            last_input: Instant::now(),
            idle_timer: None,
            awake: Vec::new(),
            shell_holds: (Vec::new(), Instant::now()),
            wall: Wall::default(),
            cell_ids: HashMap::new(),
            shaders: None,
            gpu_timer: None,
            config,
            windows: Vec::new(),
            waiting: Vec::new(),
            float_plans: Vec::new(),
            next_id: 0,
            screens: Vec::new(),
            off: Vec::new(),
            trial: None,
            kept_outputs: BTreeMap::new(),
            trial_keys: Vec::new(),
            lid_closed: false,
            popups: PopupManager::default(),
            layer_focus: None,
            layers_seen: HashMap::new(),
            focus: None,
            seat,
            keyboard,
            pointer,
            key_repeat: KeyRepeat::new(handle.clone()),
            held: Vec::new(),
            resizing: false,
            drag: None,
            fingers: None,
            swiping: false,
            typing: Default::default(),
            key_list: KeyList::Hidden,
            cursor: CursorImageStatus::default_named(),
            cursors: Cursors::new(),
            under_pointer: None,
            drag_icon: None,
            carried: None,
            let_go: None,
            dismissed: None,
            pointer_hint: None,
            labels: Labels::new(move || fonts_found.ping()),
            perf: Perf::default(),
            activation_state: XdgActivationState::new::<Jelly>(&dh),
            capture_source_state: OutputCaptureSourceState::new_with_filter::<Jelly, _>(
                &dh, trusted,
            ),
            capture_state: ImageCopyCaptureState::new_with_filter::<Jelly, _>(&dh, trusted),
            compositor_state: CompositorState::new::<Jelly>(&dh),
            data_control_state,
            data_device_state: DataDeviceState::new::<Jelly>(&dh),
            dmabuf_state: DmabufState::new(),
            dmabuf_global: None,
            buffers: None,
            syncobj_state: None,
            foreign_state: XdgForeignState::new::<Jelly>(&dh),
            idle_state: IdleNotifierState::new(&dh, handle.clone()),
            inhibit_state: KeyboardShortcutsInhibitState::new::<Jelly>(&dh),
            layer_shell_state: WlrLayerShellState::new_with_filter::<Jelly, _>(&dh, trusted),
            primary_selection_state,
            seat_state,
            shm_state: ShmState::new::<Jelly>(&dh, vec![]),
            xdg_shell_state: XdgShellState::new::<Jelly>(&dh),
            handle,
            dh,
        })
    }

    /// The drawing GPU's gbm device: the backend's own, or opened once.
    pub fn gpu(
        &mut self,
    ) -> Option<smithay::backend::allocator::gbm::GbmDevice<smithay::backend::drm::DrmDeviceFd>>
    {
        if self.gbm.is_none() {
            let path = self.render_node?.dev_path()?;
            let file = std::fs::File::options().read(true).write(true).open(path).ok()?;
            let fd = smithay::utils::DeviceFd::from(std::os::fd::OwnedFd::from(file));
            let fd = smithay::backend::drm::DrmDeviceFd::new(fd);
            self.gbm = smithay::backend::allocator::gbm::GbmDevice::new(fd).ok();
        }
        self.gbm.clone()
    }

    /// Tells apps which kinds of buffers the GPU takes. Needs the backend.
    pub fn announce_buffers(&mut self, node: Option<DrmNode>) {
        self.render_node = node;
        let Some(renderer) = self.backend.renderer() else { return };
        self.shm_state.update_formats(renderer.shm_formats());
        let formats: Vec<Format> = renderer.dmabuf_formats().into_iter().collect();
        let feedback = node.and_then(|node| {
            DmabufFeedbackBuilder::new(node.dev_id(), formats.clone()).build().ok()
        });
        self.dmabuf_global = Some(match feedback {
            Some(feedback) => {
                let state = &mut self.dmabuf_state;
                let global =
                    state.create_global_with_default_feedback::<Jelly>(&self.dh, &feedback);
                self.buffers = Some(feedback);
                global
            }
            None => self.dmabuf_state.create_global::<Jelly>(&self.dh, formats),
        });
    }

    /// Makes what drawing needs. Needs the backend.
    pub fn prepare_drawing(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.wall.set_path(self.config.wallpaper.clone(), self.config.wallpaper_plays);
        let renderer = self.backend.renderer().ok_or("no GPU")?;
        self.shaders = Some(Rc::new(Shaders::new(renderer)?));
        self.gpu_timer = GpuTimer::new(renderer);
        Ok(())
    }

    pub fn import(&mut self, dmabuf: &Dmabuf) -> bool {
        self.backend.renderer().is_some_and(|r| r.import_dmabuf(dmabuf, None).is_ok())
    }

    // Monitors

    /// The monitor the bar and island are meant for when only one has them:
    /// the first the config calls primary, else the first.
    pub fn is_primary(&self, id: OutputId) -> bool {
        let marked = self.screens.iter().find(|screen| self.wanted(&screen.output).primary);
        marked.or(self.screens.first()).is_some_and(|screen| screen.id == id)
    }

    pub fn add_screen(&mut self, output: Output) -> OutputId {
        self.next_id += 1;
        let id = OutputId(self.next_id);
        let global = output.create_global::<Jelly>(&self.dh);
        info!("monitor {} connected", output.name());
        let redraw = Redraw::Idle;
        let asked = output.current_mode().map(|mode| mode_info(&output, mode));
        self.screens.push(Screen {
            id,
            output,
            global,
            redraw,
            timer: None,
            flip_since: None,
            failing_since: None,
            covered: false,
            moving: false,
            shifting: false,
            near: None,
            vrr_supported: false,
            vrr: false,
            asked,
        });
        self.arrange_screens();
        if let [screen] = &self.screens[..] {
            let area = rect(screen.area());
            let middle = (area.x + area.w / 2, area.y + area.h / 2);
            self.pointer.set_location(Point::from(middle).to_f64());
        }
        id
    }

    pub fn remove_screen(&mut self, id: OutputId) {
        let off = self.off.iter().position(|s| s.id == id).map(|at| self.off.remove(at));
        let Some(screen) = off.or_else(|| self.take_screen(id)) else { return };
        info!("monitor {} disconnected", screen.output.name());
        self.arrange_screens();
    }

    /// Takes a monitor out of use: apps, panels and windows leave it.
    fn take_screen(&mut self, id: OutputId) -> Option<Screen> {
        let at = self.screens.iter().position(|s| s.id == id)?;
        let mut screen = self.screens.remove(at);
        if let Some(timer) = screen.timer.take() {
            self.handle.remove(timer);
        }
        (screen.redraw, screen.flip_since, screen.failing_since) = (Redraw::Idle, None, None);
        for layer in layer_map_for_output(&screen.output).layers() {
            layer.layer_surface().send_close();
        }
        screen.output.leave_all();
        self.captures.retain(|capture| !capture.shows(&screen.output));
        self.layer_focus = None;
        // Apps may not have heard yet and still ask for it, which would be a
        // deadly mistake if it were gone.
        let global = screen.global.clone();
        self.dh.disable_global::<Jelly>(global.clone());
        // cost: one wake, once per monitor that goes.
        let later = Timer::from_duration(Duration::from_secs(10));
        let added = self.handle.insert_source(later, move |_, _, jelly| {
            jelly.dh.remove_global::<Jelly>(global.clone());
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("could not set a timer: {error}");
        }
        self.desktop.output_removed(id);
        self.cell_ids.retain(|(output, _), _| *output != id);
        Some(screen)
    }

    /// Turns monitors on and off as the config says, but never the last.
    fn switch_screens(&mut self) {
        let mut all: Vec<_> = self.screens.iter().chain(&self.off).collect();
        all.sort_by_key(|screen| screen.id.0);
        let mut wanted: Vec<bool> =
            all.iter().map(|s| self.wanted(&s.output).enabled.unwrap_or(true)).collect();
        // A closed lid turns the panel off while another monitor is on.
        let another = all.iter().zip(&wanted).any(|(screen, on)| *on && !screen.builtin());
        if self.lid_closed && another && self.config.lid != Lid::Nothing {
            let panels = all.iter().zip(&mut wanted).filter(|(screen, _)| screen.builtin());
            panels.for_each(|(_, on)| *on = false);
        }
        let all: Vec<_> = all.into_iter().map(|s| (s.id, s.output.clone())).collect();
        for (((id, output), wanted), on) in
            all.into_iter().zip(&wanted).zip(outputs::kept_on(&wanted))
        {
            let name = output.name();
            if on && !wanted {
                warn!("monitor {name} stays on: no other monitor is");
            }
            if let Some(at) = self.off.iter().position(|s| s.id == id).filter(|_| on) {
                let mut screen = self.off.remove(at);
                screen.global = output.create_global::<Jelly>(&self.dh);
                self.backend.set_on(id, true);
                info!("monitor {name} turned on");
                self.screens.push(screen);
            } else if !on && let Some(screen) = self.take_screen(id) {
                self.backend.set_on(id, false);
                info!("monitor {name} turned off");
                self.off.push(screen);
            }
        }
        self.screens.sort_by_key(|s| s.id.0);
    }

    /// The lid closed or opened.
    pub fn on_lid(&mut self, closed: bool) {
        if std::mem::replace(&mut self.lid_closed, closed) == closed {
            return;
        }
        info!("lid {}", if closed { "closed" } else { "opened" });
        if !closed {
            self.arrange_screens();
            self.user_active();
            return;
        }
        let another = self.screens.iter().any(|screen| !screen.builtin());
        match outputs::lid_closed(self.config.lid, another) {
            LidClosed::PanelOff => self.arrange_screens(),
            LidClosed::Lock => self.lock(),
            LidClosed::Suspend => {
                self.lock();
                // Tests run on real laptops, which must stay awake.
                if self.options.test {
                    info!("would suspend now");
                } else {
                    self.spawn("systemctl suspend");
                }
            }
            LidClosed::Dark => self.go_dark(),
            LidClosed::Nothing => {}
        }
    }

    /// Drives a monitor another way, or leaves it as it was if that fails.
    fn set_mode(&mut self, at: usize, wanted: ModeInfo) {
        let screen = &mut self.screens[at];
        let output = screen.output.clone();
        if screen.asked.replace(wanted) == Some(wanted) {
            return;
        }
        let (old, modes) = (output.current_mode(), output.modes());
        let Some(new) = modes.into_iter().find(|mode| mode_info(&output, *mode) == wanted) else {
            return;
        };
        if old == Some(new) {
            return;
        }
        let hertz = new.refresh as f32 / 1000.0;
        match self.backend.use_mode(screen.id, new, old) {
            Ok(()) => {
                info!("{}: {}x{} at {hertz} Hz", output.name(), new.size.w, new.size.h);
                output.change_current_state(Some(new), None, None, None);
                // A new mode may come with plain colours.
                self.update_night(true);
            }
            Err(error) => {
                warn!("{} stays as it was, {hertz} Hz refused: {error}", output.name());
                let (w, h) = (new.size.w, new.size.h);
                let body =
                    format!("{} stays as it was: {w} × {h} was refused ({error})", output.name());
                self.tell(&jelly_core::ipc::Event::Notice("Resolution not changed".into(), body));
            }
        }
    }

    /// What the config says about a monitor, or settings tried or kept.
    pub fn wanted(&self, output: &Output) -> OutputConfig {
        let (made, name) = (output.physical_properties(), output.name());
        let base = self.config.output(&made.make, &made.model, &made.serial_number, &name);
        let keys = outputs::keys(&made.make, &made.model, &made.serial_number, &name);
        let tried = self.trial.as_ref().map(|trial| &trial.settings);
        let mut over = tried.into_iter().chain([&self.kept_outputs]);
        match over.find_map(|settings| keys.iter().find_map(|key| settings.get(key))) {
            Some(over) => {
                let scale = over.scale.map(jelly_core::config::clamp_scale).or(base.scale);
                OutputConfig { scale, ..over.clone() }
            }
            None => base,
        }
    }

    /// Sets the monitors as the config says, puts them where it says or
    /// side by side, and tells the desktop.
    pub fn arrange_screens(&mut self) {
        self.switch_screens();
        let wanted: Vec<_> = self.screens.iter().map(|s| self.wanted(&s.output)).collect();
        for (at, wanted) in wanted.iter().enumerate() {
            let output = &self.screens[at].output;
            let modes: Vec<_> = output.modes().into_iter().map(|m| mode_info(output, m)).collect();
            if let Some(mode) = wanted.mode.unwrap_or_default().pick(&modes) {
                self.set_mode(at, mode);
            }
        }
        // A window of another desktop is drawn upside down and stays so.
        let turns = !matches!(self.backend, Backend::Window(_));
        for (screen, wanted) in self.screens.iter_mut().zip(&wanted) {
            let scale = Scale::Fractional(wanted.scale.unwrap_or(1.0));
            let transform = turns.then(|| to_transform(wanted.transform.unwrap_or_default()));
            screen.output.change_current_state(None, transform, Some(scale), None);
            screen.vrr = wanted.vrr.unwrap_or(self.config.display.vrr);
        }
        let placing = self.screens.iter().zip(&wanted).map(|(screen, wanted)| {
            let size = screen.area().size;
            Placing { size: [size.w, size.h], position: wanted.position, enabled: true }
        });
        let places = outputs::arrange(&placing.collect::<Vec<_>>());
        for (screen, place) in self.screens.iter().zip(places) {
            let [x, y] = place.unwrap_or_default();
            screen.output.change_current_state(None, None, None, Some((x, y).into()));
            layer_map_for_output(&screen.output).arrange();
            self.desktop.output_added(screen.id, &screen.output.name(), rect(screen.area()));
        }
        let sizes: Vec<_> = self.screens.iter().filter_map(|s| s.output.current_mode()).collect();
        self.wall.keep_only(&sizes.iter().map(|mode| mode.size).collect::<Vec<_>>());
        let location = self.clamp_to_screens(self.pointer.current_location());
        self.pointer.set_location(location);
        self.refresh();
    }

    pub fn clamp_to_screens(&self, to: Point<f64, Logical>) -> Point<f64, Logical> {
        let clamp = |area: Rectangle<i32, Logical>| {
            let (from, size) = (area.loc.to_f64(), area.size.to_f64());
            let x = to.x.clamp(from.x, from.x + (size.w - 1.0).max(0.0));
            let y = to.y.clamp(from.y, from.y + (size.h - 1.0).max(0.0));
            Point::<f64, Logical>::from((x, y))
        };
        let distance = |at: &Point<f64, Logical>| (at.x - to.x).powi(2) + (at.y - to.y).powi(2);
        let points = self.screens.iter().map(|screen| clamp(screen.area()));
        points.min_by(|a, b| distance(a).total_cmp(&distance(b))).unwrap_or(to)
    }

    pub fn screen_at(&self, at: Point<f64, Logical>) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.area().to_f64().contains(at))
    }

    // Config

    pub fn set_own_keymap(&mut self) {
        let (keyboard, config) = (self.keyboard.clone(), self.config.clone());
        if let Err(error) = keyboard.set_xkb_config(self, xkb_config(&config)) {
            error!("the keyboard settings do not work, keeping the old layout: {error}");
        }
    }

    pub fn reload_config(&mut self) {
        let Some(path) = self.options.config.clone() else { return };
        let config = match read_config(&path) {
            Ok(config) => config,
            Err(error) => return error!("keeping the old config, {}: {error}", path.display()),
        };
        info!("config reloaded");
        if !config.unknown.is_empty() {
            warn!(
                "config keys this Jelly does not know, left alone: {}",
                config.unknown.join(", ")
            );
        }
        // It has the kept monitor settings now, if the shell wrote them.
        self.kept_outputs.clear();
        let old = std::mem::replace(&mut self.config, config);
        if old.keyboard != self.config.keyboard {
            self.typed_by = None;
            self.set_own_keymap();
            let keys = &self.config.keyboard;
            self.keyboard.change_repeat_info(keys.repeat_rate, keys.repeat_delay);
        }
        self.backend.set_touchpad(&self.config.touchpad);
        self.update_night(true);
        if self.idle_timer.is_some() || self.options.test || matches!(self.backend, Backend::Tty(_))
        {
            self.watch_idle();
        }
        if let Backend::Tty(tty) = &mut self.backend {
            tty.display = self.config.display;
        }
        self.desktop.set_gap(self.config.gap);
        self.stage.set_style(stage_style(&self.config));
        if old.look != self.config.look {
            self.tell_glass_drawn();
        }
        self.wall.set_path(self.config.wallpaper.clone(), self.config.wallpaper_plays);
        self.arrange_screens();
        self.theme_apps();
    }

    // Programs

    /// Runs a shell command as an app of this session.
    pub fn spawn(&self, command: &str) {
        info!("starting {command}");
        let mut process = Command::new("sh");
        process.args(["-c", command]);
        self.give_env(&mut process);
        // Forking a compositor this size takes a moment: not on the loop.
        let command = command.to_string();
        std::thread::spawn(move || match process.spawn() {
            // Someone has to wait for it, or it stays as a zombie.
            Ok(mut child) => drop(child.wait()),
            Err(error) => error!("could not start {command}: {error}"),
        });
    }

    pub fn give_env(&self, process: &mut Command) {
        // What belongs to another session, and what makes apps insist on X11.
        let other = ["DISPLAY", "XAUTHORITY", "WAYLAND_SOCKET"];
        let x11 = ["QT_QPA_PLATFORM", "GDK_BACKEND", "SDL_VIDEODRIVER", "SDL_VIDEO_DRIVER"];
        for name in other.into_iter().chain(x11) {
            process.env_remove(name);
        }
        process.env("WAYLAND_DISPLAY", &self.socket);
        if let Ok(program) = std::env::current_exe() {
            process.env("JELLY", program);
        }
        if let Some(dir) =
            self.yazi_dir().filter(|_| std::env::var_os("YAZI_CONFIG_HOME").is_none())
        {
            process.env("YAZI_CONFIG_HOME", dir);
        }
        process.env("JELLY_TERMINAL", self.terminal());
        if let Some(config) = &self.options.config {
            process.env("JELLY_CONFIG", config);
        }
        process.env("XDG_CURRENT_DESKTOP", "jelly").env("XDG_SESSION_TYPE", "wayland");
        // GTK apps (and Firefox) open files through the portal, so their
        // Open and Save dialogs are Jelly Files; GTK 4 is asked by GDK_DEBUG.
        // Chromium and Electron ask the portal by themselves.
        for (name, value) in [("GTK_USE_PORTAL", "1"), ("GDK_DEBUG", "portals")] {
            if std::env::var_os(name).is_none() {
                process.env(name, value);
            }
        }
        if let Some(display) = &self.x11_display {
            process.env("DISPLAY", display);
        }
        if !nvidia_works() {
            // A dead NVIDIA card makes every Vulkan app wait for seconds.
            if std::env::var_os("VK_LOADER_DRIVERS_DISABLE").is_none() {
                process.env("VK_LOADER_DRIVERS_DISABLE", "nvidia*");
            }
            // And its driver is asked first for OpenGL without a window,
            // which web views use: some abort instead of trying the next.
            if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_none()
                && std::path::Path::new(MESA_EGL).exists()
            {
                process.env("__EGL_VENDOR_LIBRARY_FILENAMES", MESA_EGL);
            }
        }
        // Apps start at the usual priority, not at the compositor's raised
        // one (see dist/jelly.rules) nor at a login screen's lowered one
        // where the system lets us.
        // SAFETY: setpriority is async-signal-safe and touches no memory.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(process, || {
                libc::setpriority(libc::PRIO_PROCESS, 0, 0);
                Ok(())
            });
        }
        // The supervisor listens on our stdout.
        process.stdin(Stdio::null()).stdout(Stdio::null());
    }
}

fn stage_style(config: &Config) -> Style {
    let minimal = config.look == Look::Minimal;
    let radius = if minimal { 0.0 } else { config.corners };
    jelly_core::spring::set_motion(config.ui.motion, config.ui.reduce_motion);
    Style { jelly: config.wobble(), still: minimal, radius }
}

/// Where Mesa says it does OpenGL, for apps that must not ask NVIDIA.
const MESA_EGL: &str = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";

/// Read once: the cards do not change while Jelly runs.
fn nvidia_works() -> bool {
    static WORKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WORKS.get_or_init(nvidia_found)
}

fn nvidia_found() -> bool {
    let cards = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten();
    let mut vendors =
        cards.filter_map(|card| std::fs::read_to_string(card.path().join("device/vendor")).ok());
    vendors.any(|vendor| vendor.trim() == "0x10de")
}

pub fn xkb_config(config: &Config) -> XkbConfig<'_> {
    let keys = &config.keyboard;
    XkbConfig {
        layout: &keys.layout,
        variant: &keys.variant,
        options: (!keys.options.is_empty()).then(|| keys.options.clone()),
        ..XkbConfig::default()
    }
}

/// A missing file is an empty one.
pub fn read_config(path: &PathBuf) -> Result<Config, Box<dyn std::error::Error>> {
    let text = match std::fs::read_to_string(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text?,
    };
    Ok(Config::parse(&text, key_number)?)
}

pub const REFRESH_FALLBACK: Duration = Duration::from_micros(16_667);
