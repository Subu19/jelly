//! The real display: GPU, monitors, keyboard and mouse without any other
//! desktop. Follows Smithay's Anvil, see NOTICE.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use jelly_core::{
    config::{Acceleration, Display, Touchpad},
    desktop::OutputId,
    typing::Pad,
};
use smithay::{
    backend::{
        allocator::{
            Fourcc, Modifier,
            format::FormatSet,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode,
            NodeType, VrrSupport,
            compositor::{FrameError, FrameFlags},
            exporter::gbm::{GbmFramebufferExporter, NodeFilter},
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{ImportDma, gles::GlesRenderer},
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::utils::OutputPresentationFeedback,
    input::keyboard::LedState,
    output::{Mode, Output, OutputModeSource, PhysicalProperties},
    reexports::{
        calloop::{EventLoop, RegistrationToken},
        drm::control::{
            Device as ControlDevice, Mode as DrmMode, ModeFlags, ModeTypeFlags, connector, crtc,
            property,
        },
        input::{AccelProfile, Device as InputDevice, DeviceCapability, Libinput},
        rustix::fs::OFlags,
        wayland_protocols::wp::{
            linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
            presentation_time::server::wp_presentation_feedback::Kind,
        },
    },
    utils::DeviceFd,
    wayland::{
        dmabuf::DmabufFeedbackBuilder,
        drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd},
        presentation::Refresh,
    },
};
use smithay_drm_extras::{
    display_info,
    drm_scanner::{DrmScanEvent, DrmScanner},
};
use tracing::{error, info, warn};

use crate::{
    backend::{Backend, Drawn, Feedback, Stretch},
    paint::Scene,
    render::{BACKGROUND, Redraw, refresh_time},
    state::{Jelly, Screen, add_scaled_modes, mode_info},
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;
type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type Frame = Option<OutputPresentationFeedback>;

/// Hearing of a new frame this much after it was shown counts as a stall:
/// at 165 Hz it is a third of the time there is to draw the next one.
const STALL: Duration = Duration::from_millis(2);
const FORMATS: [Fourcc; 4] =
    [Fourcc::Abgr2101010, Fourcc::Argb2101010, Fourcc::Abgr8888, Fourcc::Argb8888];

/// A graphics card with monitors on it.
struct Card {
    manager: DrmOutputManager<Allocator, Exporter, Frame, DrmDeviceFd>,
    scanner: DrmScanner,
    monitors: HashMap<crtc::Handle, Monitor>,
    events: RegistrationToken,
}

struct Monitor {
    id: OutputId,
    drm: DrmOutput<Allocator, Exporter, Frame, DrmDeviceFd>,
    /// Its refresh rate can follow an app.
    vrr: bool,
    /// Its card was reset because of this monitor. Once has to be enough.
    reset: bool,
    /// The ways it can be driven, as the card knows them, and smaller sizes
    /// its panel fitter scales up.
    modes: Vec<DrmMode>,
    /// Its own size, at which smaller sizes the card cannot scale are drawn.
    own: (u16, u16),
    /// While one of those is used.
    stretch: Option<Stretch>,
    /// Where its compositor takes the size to draw at, when not stretching.
    auto: OutputModeSource,
}

impl Monitor {
    /// How to drive it at `mode`, best first: as the card has it, else at
    /// its own size with the picture stretched.
    fn ways(&self, mode: Mode) -> Vec<(DrmMode, bool)> {
        let exact = self.modes.iter().copied().find(|m| Mode::from(*m) == mode);
        let smaller = mode.size.w < i32::from(self.own.0) && mode.size.h < i32::from(self.own.1);
        let own =
            self.modes.iter().copied().find(|m| {
                m.size() == self.own && Mode::from(*m).refresh == mode.refresh && smaller
            });
        exact.map(|m| (m, false)).into_iter().chain(own.map(|m| (m, true))).collect()
    }

    fn stretching(&mut self, stretch: bool) {
        self.stretch = stretch.then(Stretch::default);
        let (w, h) = self.own;
        let source = match stretch {
            true => OutputModeSource::Static {
                size: (i32::from(w), i32::from(h)).into(),
                scale: 1.0.into(),
                transform: smithay::utils::Transform::Normal,
            },
            false => self.auto.clone(),
        };
        self.drm.with_compositor(|drm| drm.set_output_mode_source(source));
        // What was on its way was for the old mode.
        let _ = self.drm.frame_submitted();
        self.drm.reset_buffers();
    }
}

/// Asks the card to scale smaller modes up to the whole panel, keeping their
/// shape, as `xrandr` does on a laptop. Says whether it can.
fn fit_to_panel(device: &impl ControlDevice, connector: connector::Handle) -> bool {
    let Ok(properties) = device.get_properties(connector) else { return false };
    let (handles, values) = properties.as_props_and_values();
    for (&handle, &value) in handles.iter().zip(values) {
        let Ok(info) = device.get_property(handle) else { continue };
        if info.name().to_bytes() != b"scaling mode" {
            continue;
        }
        let property::ValueType::Enum(choices) = info.value_type() else { return false };
        let (raw, names) = choices.values();
        let named = |name: &[u8]| {
            raw.iter().zip(names).find(|(_, n)| n.name().to_bytes() == name).map(|(r, _)| *r)
        };
        let Some(fit) = named(b"Full aspect").or_else(|| named(b"Full")) else { return false };
        if value == fit || named(b"Full") == Some(value) {
            return true;
        }
        return match device.set_property(connector, handle, fit) {
            Ok(()) => true,
            Err(error) => {
                warn!("the panel fitter stays off: {error}");
                false
            }
        };
    }
    false
}

/// `native` at a smaller size: the same timings with less of each line and
/// fewer lines shown, which the panel fitter scales up.
fn smaller_mode(native: DrmMode, (width, height): (u16, u16)) -> DrmMode {
    let mut raw: drm_ffi::drm_mode_modeinfo = native.into();
    raw.hdisplay = width;
    raw.vdisplay = height;
    raw.type_ = (raw.type_ & !ModeTypeFlags::PREFERRED.bits()) | ModeTypeFlags::USERDEF.bits();
    let name = format!("{width}x{height}");
    raw.name = [0; 32];
    for (to, byte) in raw.name.iter_mut().zip(name.bytes().take(31)) {
        *to = byte as _;
    }
    raw.into()
}

pub struct Tty {
    pub session: LibSeatSession,
    pub renderer: GlesRenderer,
    /// Belongs to the card that draws.
    allocator: Allocator,
    main: DrmNode,
    cards: HashMap<DrmNode, Card>,
    inputs: Vec<InputDevice>,
    touchpad: Touchpad,
    pub display: Display,
    asleep: bool,
    /// How warm the screens are, as last set.
    night: Option<u32>,
    /// Frames the display read straight from an app's picture.
    pub scanout_frames: u64,
}

/// The card to draw with: from the config, else the panel's, else the one
/// the machine started with, else any.
fn candidates(wanted: Option<&Path>, seat: &str) -> Vec<DrmNode> {
    let panel = jelly_glass::panel_render_node("/sys".as_ref());
    let first = primary_gpu(seat).ok().flatten();
    let paths = wanted.map(PathBuf::from).into_iter().chain(panel).chain(first);
    let paths = paths.chain(all_gpus(seat).unwrap_or_default());
    let mut nodes = Vec::new();
    for path in paths {
        let node = DrmNode::from_path(&path).ok();
        match node.and_then(|node| node.node_with_type(NodeType::Primary)?.ok()) {
            Some(node) if !nodes.contains(&node) => nodes.push(node),
            Some(_) => {}
            None => warn!("{} is not a usable card", path.display()),
        }
    }
    nodes
}

struct Opened {
    drm: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    events: smithay::backend::drm::DrmDeviceNotifier,
}

fn open(session: &mut LibSeatSession, path: &Path) -> Res<Opened> {
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = DrmDeviceFd::new(DeviceFd::from(session.open(path, flags)?));
    let (drm, events) = DrmDevice::new(fd.clone(), true)?;
    Ok(Opened { drm, gbm: GbmDevice::new(fd)?, events })
}

fn renderer(gbm: &GbmDevice<DrmDeviceFd>) -> Res<GlesRenderer> {
    // SAFETY: the display keeps the device alive, and only this renderer
    // uses the context.
    unsafe {
        let display = EGLDisplay::new(gbm.clone())?;
        let context = EGLContext::new_with_priority(&display, ContextPriority::High)?;
        Ok(GlesRenderer::new(context)?)
    }
}

pub fn session() -> Res<(LibSeatSession, smithay::backend::session::libseat::LibSeatSessionNotifier)>
{
    LibSeatSession::new().map_err(|error| {
        format!("could not take over the display, is this a text terminal? {error}").into()
    })
}

impl Tty {
    /// Sets colours this warm on the screens that are on, 6500 K being plain.
    /// False if any refused.
    fn set_gamma(&self, kelvin: u32, on: &[OutputId]) -> bool {
        use smithay::reexports::drm::control::Device as _;
        let mut all = true;
        for card in self.cards.values() {
            let device = card.manager.device();
            let lit = card.monitors.iter().filter(|(_, monitor)| on.contains(&monitor.id));
            for (crtc, _) in lit {
                let len = device.get_crtc(*crtc).map(|info| info.gamma_length() as usize);
                let Ok(len @ 1..) = len else { continue };
                let [r, g, b] = jelly_core::night::ramp(len, kelvin);
                if let Err(error) = device.set_gamma(*crtc, &r, &g, &b) {
                    warn!("night light: {error}");
                    all = false;
                }
            }
        }
        all
    }

    pub fn start(
        event_loop: &EventLoop<'static, Jelly>,
        jelly: &mut Jelly,
        mut session: LibSeatSession,
        session_events: smithay::backend::session::libseat::LibSeatSessionNotifier,
    ) -> Res<()> {
        let seat = session.seat();
        let udev = UdevBackend::new(&seat)?;
        let devices: Vec<(DrmNode, PathBuf)> = udev
            .device_list()
            .filter_map(|(id, path)| Some((DrmNode::from_dev_id(id).ok()?, path.to_owned())))
            .collect();

        let mut main = None;
        for node in candidates(jelly.config.gpu.as_deref(), &seat) {
            let Some((_, path)) = devices.iter().find(|(id, _)| *id == node) else { continue };
            let opened = open(&mut session, path).and_then(|o| Ok((renderer(&o.gbm)?, o)));
            match opened {
                Ok((renderer, opened)) => {
                    info!("drawing with {}", path.display());
                    main = Some((node, renderer, opened));
                    break;
                }
                Err(error) => error!("cannot draw with {}: {error}", path.display()),
            }
        }
        let (main, renderer, opened) = main.ok_or("found no working graphics card")?;
        let flags = GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT;
        let allocator = GbmAllocator::new(opened.gbm.clone(), flags);
        jelly.backend = Backend::Tty(Box::new(Tty {
            session: session.clone(),
            renderer,
            allocator,
            main,
            cards: HashMap::new(),
            inputs: Vec::new(),
            touchpad: jelly.config.touchpad.clone(),
            display: jelly.config.display,
            asleep: false,
            night: None,
            scanout_frames: 0,
        }));
        let render = main.node_with_type(NodeType::Render).and_then(Result::ok);
        jelly.gbm = Some(opened.gbm.clone());
        jelly.announce_buffers(render.or(Some(main)));
        jelly.prepare_drawing()?;
        let device = opened.drm.device_fd().clone();
        if jelly.config.display.explicit_sync && supports_syncobj_eventfd(&device) {
            jelly.syncobj_state = Some(DrmSyncobjState::new::<Jelly>(&jelly.dh, device));
        }
        jelly.add_card(main, opened)?;
        for (node, path) in devices.into_iter().filter(|(node, _)| *node != main) {
            jelly.open_card(node, &path);
        }
        let connected =
            |tty: &mut Tty| tty.cards.values().any(|card| card.scanner.crtcs().next().is_some());
        if jelly.screens.is_empty() && jelly.tty().is_some_and(connected) {
            return Err("there are monitors, but none of them works".into());
        }

        let handle = event_loop.handle();
        let interface = LibinputSessionInterface::from(session);
        let mut libinput = Libinput::new_with_udev(interface);
        libinput.udev_assign_seat(&seat).map_err(|()| "could not open the input devices")?;
        let inputs = LibinputInputBackend::new(libinput.clone());
        handle.insert_source(inputs, |event, _, jelly| jelly.on_device_input(event))?;
        handle.insert_source(session_events, move |event, _, jelly| match event {
            SessionEvent::PauseSession => {
                info!("another session took the display");
                libinput.suspend();
                jelly.fall_asleep();
            }
            SessionEvent::ActivateSession => {
                info!("back on the display");
                if libinput.resume().is_err() {
                    error!("could not resume the input devices");
                }
                jelly.wake_up();
            }
        })?;
        handle.insert_source(udev, |event, _, jelly| match event {
            UdevEvent::Added { device_id, path } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    jelly.open_card(node, &path);
                }
            }
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    jelly.scan_card(node);
                }
            }
            UdevEvent::Removed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    jelly.remove_card(node);
                }
            }
        })?;
        Ok(())
    }

    fn monitor(&mut self, id: OutputId) -> Option<&mut Monitor> {
        self.cards.values_mut().flat_map(|c| c.monitors.values_mut()).find(|m| m.id == id)
    }

    pub fn draw(&mut self, screen: &Screen, scene: &[Scene], feedback: Feedback) -> Res<Drawn> {
        if self.asleep {
            return Ok(Drawn::Asleep);
        }
        let found = self.cards.values_mut().flat_map(|c| c.monitors.values_mut());
        let monitor = found.into_iter().find(|m| m.id == screen.id).ok_or("no such monitor")?;
        let covered = screen.covered;
        let mut flags = FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT;
        // Our own pictures are 10 bits deep and games' mostly 8: the display
        // reads either, so the format need not match ours.
        if covered && self.display.direct {
            flags |= FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY;
        }
        // Nothing is drawn behind a fullscreen window. A black background is
        // what the display shows under an app's picture by itself.
        let background = if covered { [0.0, 0.0, 0.0, 1.0] } else { BACKGROUND };
        // A size the card cannot scale is drawn at that size first, then
        // stretched over the whole monitor.
        let stretched;
        let (scene, inner) = match &mut monitor.stretch {
            Some(stretch) => {
                let own = (i32::from(monitor.own.0), i32::from(monitor.own.1)).into();
                match stretch.draw(&mut self.renderer, &screen.output, scene, background, own)? {
                    Some((picture, states)) => {
                        stretched = [picture];
                        flags = FrameFlags::empty();
                        (&stretched[..], Some(states))
                    }
                    None => return Ok(Drawn::Same),
                }
            }
            None => (scene, None),
        };
        let vrr = covered && screen.vrr && monitor.vrr;
        let switched = monitor.drm.with_compositor(|drm| {
            if drm.vrr_enabled() == vrr { Ok(()) } else { drm.use_vrr(vrr) }
        });
        if let Err(error) = switched
            && std::mem::take(&mut monitor.vrr)
        {
            warn!("the refresh rate stays fixed: {error}");
        }
        let result = monitor
            .drm
            .render_frame(&mut self.renderer, scene, background, flags)
            .map_err(|error| error.to_string());
        let states = match result {
            Ok(result) if result.is_empty => return Ok(Drawn::Same),
            Ok(result) => {
                use smithay::backend::drm::compositor::PrimaryPlaneElement;
                if result.needs_sync()
                    && let PrimaryPlaneElement::Swapchain(e) = &result.primary_element
                {
                    e.sync.wait()?;
                }
                if matches!(result.primary_element, PrimaryPlaneElement::Element(_)) {
                    self.scanout_frames += 1;
                }
                inner.unwrap_or(result.states)
            }
            Err(error) => return Err(error.into()),
        };
        let monitor = self.monitor(screen.id).ok_or("no such monitor")?;
        match monitor.drm.queue_frame(Some(feedback(&states))) {
            Ok(()) => {
                monitor.reset = false;
                Ok(Drawn::OnItsWay)
            }
            Err(FrameError::EmptyFrame) => Ok(Drawn::Same),
            Err(FrameError::DrmError(DrmError::DeviceInactive)) => Ok(Drawn::Asleep),
            Err(error) => {
                // The other session may have wired the monitors differently.
                // Then nothing fits until all of the card starts over.
                let refused = matches!(error, FrameError::DrmError(DrmError::TestFailed(_)));
                if refused && !std::mem::replace(&mut monitor.reset, true) {
                    self.reset_card_of(screen.id);
                    return Ok(Drawn::StartOver);
                }
                Err(error.into())
            }
        }
    }

    fn reset_card_of(&mut self, id: OutputId) {
        let has_it = |card: &&mut Card| card.monitors.values().any(|monitor| monitor.id == id);
        let Some(card) = self.cards.values_mut().find(has_it) else { return };
        info!("starting the monitors over");
        let reset = card.manager.device_mut().reset_state();
        // This also makes every monitor draw all of its next picture.
        if let Err(error) = reset.and_then(|()| card.manager.lock().activate(false)) {
            warn!("could not reset a card: {error}");
        }
    }

    pub fn use_mode(&mut self, id: OutputId, mode: Mode, old: Option<Mode>) -> Res<()> {
        let Tty { cards, renderer, .. } = self;
        let mut found = cards.values_mut().flat_map(|card| card.monitors.values_mut());
        let monitor = found.find(|monitor| monitor.id == id).ok_or("no such monitor")?;
        let elements = DrmOutputRenderElements::<GlesRenderer, Scene>::default();
        let ways = monitor.ways(mode);
        let mut refused = "no such mode".to_string();
        for (drm_mode, stretch) in ways {
            // The card tests the mode before it takes it.
            match monitor.drm.use_mode(drm_mode, renderer, &elements) {
                Ok(()) => {
                    monitor.stretching(stretch);
                    if stretch {
                        info!("the card does not scale this size: Jelly stretches it");
                    }
                    return Ok(());
                }
                Err(error) => refused = error.to_string(),
            }
        }
        // In case it got half way.
        for (drm_mode, stretch) in old.map(|old| monitor.ways(old)).unwrap_or_default() {
            if monitor.drm.use_mode(drm_mode, renderer, &elements).is_ok() {
                monitor.stretching(stretch);
                break;
            }
        }
        Err(refused.into())
    }

    pub fn set_on(&mut self, id: OutputId, on: bool) {
        let Some(monitor) = self.monitor(id) else { return };
        if on {
            let _ = monitor.drm.frame_submitted();
            monitor.drm.reset_buffers();
        } else if let Err(error) = monitor.drm.with_compositor(|drm| drm.clear()) {
            warn!("a monitor stays on: {error}");
        }
    }

    pub fn go_dark(&mut self) -> bool {
        let mut all = true;
        for monitor in self.cards.values().flat_map(|card| card.monitors.values()) {
            if let Err(error) = monitor.drm.with_compositor(|drm| drm.clear()) {
                warn!("a monitor stays on: {error}");
                all = false;
            }
        }
        all
    }

    /// The next picture turns them on. It has to be a whole one.
    pub fn light_up(&mut self) {
        for monitor in self.cards.values().flat_map(|card| card.monitors.values()) {
            let _ = monitor.drm.frame_submitted();
            monitor.drm.reset_buffers();
        }
    }

    pub fn set_leds(&mut self, leds: LedState) {
        self.inputs.iter_mut().for_each(|device| device.led_update(leds.into()));
    }

    pub fn set_touchpad(&mut self, touchpad: &Touchpad) {
        self.touchpad = touchpad.clone();
        self.inputs.iter_mut().for_each(|device| set_up(device, touchpad));
    }
}

/// Touchpads are the devices that can tap; other pointers are mice.
fn set_up(device: &mut InputDevice, touchpad: &Touchpad) {
    let pad = device.config_tap_finger_count() > 0;
    if pad {
        let _ = device.config_tap_set_enabled(touchpad.tap);
        let _ = device.config_scroll_set_natural_scroll_enabled(touchpad.natural_scroll);
        if device.config_dwt_is_available() {
            let _ = device.config_dwt_set_enabled(touchpad.disable_while_typing);
        }
    }
    if !device.has_capability(DeviceCapability::Pointer) {
        return;
    }
    if device.config_middle_emulation_is_available() {
        let _ = device.config_middle_emulation_set_enabled(touchpad.middle_click);
    }
    if device.config_accel_is_available() {
        let (speed, profile) = match pad {
            true => (touchpad.speed, touchpad.acceleration),
            false => (touchpad.mouse_speed, touchpad.mouse_acceleration),
        };
        let _ = device.config_accel_set_speed(speed.clamp(-1.0, 1.0));
        let _ = device.config_accel_set_profile(match profile {
            Acceleration::Adaptive => AccelProfile::Adaptive,
            Acceleration::Flat => AccelProfile::Flat,
        });
    }
}

impl Jelly {
    pub fn tty(&mut self) -> Option<&mut Tty> {
        match &mut self.backend {
            Backend::Tty(tty) => Some(tty),
            _ => None,
        }
    }

    fn on_device_input(&mut self, event: InputEvent<LibinputInputBackend>) {
        let leds = self.keyboard.led_state();
        let Some(tty) = self.tty() else { return };
        match event {
            InputEvent::DeviceAdded { mut device } => {
                set_up(&mut device, &tty.touchpad);
                if device.has_capability(DeviceCapability::Keyboard) {
                    device.led_update(leds.into());
                }
                tty.inputs.push(device);
            }
            InputEvent::DeviceRemoved { device } => tty.inputs.retain(|known| *known != device),
            event if self.typing_drops(&event) => {}
            event => self.on_input(event),
        }
    }

    /// Jelly's own "off while typing": a key from any keyboard, built in,
    /// USB or virtual like keyd's, quiets every touchpad for a moment. It
    /// asks libinput only whether a device is a touchpad, never which
    /// keyboard goes with it, so the order they came in does not matter.
    fn typing_drops(&mut self, event: &InputEvent<LibinputInputBackend>) -> bool {
        use smithay::backend::input::{
            ButtonState, Event, KeyState, KeyboardKeyEvent, PointerButtonEvent, PointerMotionEvent,
        };
        let pad = |device: InputDevice| device.config_tap_finger_count() > 0;
        let (input, time) = match event {
            InputEvent::Keyboard { event } => {
                // xkb counts from 8.
                let code = event.key_code().raw() - 8;
                let (pressed, on) =
                    (event.state() == KeyState::Pressed, self.config.touchpad.disable_while_typing);
                self.typing.key(code, pressed, Event::time(event).micros(), on);
                return false;
            }
            InputEvent::PointerMotion { event } if pad(event.device()) => {
                let far = event.delta_unaccel();
                (Pad::Motion(far.x.hypot(far.y)), Event::time(event).micros())
            }
            InputEvent::PointerButton { event } if pad(event.device()) => {
                let pressed = event.state() == ButtonState::Pressed;
                (Pad::Button { code: event.button_code(), pressed }, Event::time(event).micros())
            }
            InputEvent::PointerAxis { event } if pad(event.device()) => {
                (Pad::Scroll, Event::time(event).micros())
            }
            InputEvent::GestureSwipeBegin { event } => {
                (Pad::GestureBegin { hold: false }, Event::time(event).micros())
            }
            InputEvent::GesturePinchBegin { event } => {
                (Pad::GestureBegin { hold: false }, Event::time(event).micros())
            }
            InputEvent::GestureHoldBegin { event } => {
                (Pad::GestureBegin { hold: true }, Event::time(event).micros())
            }
            InputEvent::GestureSwipeUpdate { event } => (Pad::Gesture, Event::time(event).micros()),
            InputEvent::GesturePinchUpdate { event } => (Pad::Gesture, Event::time(event).micros()),
            InputEvent::GestureSwipeEnd { event } => (Pad::GestureEnd, Event::time(event).micros()),
            InputEvent::GesturePinchEnd { event } => (Pad::GestureEnd, Event::time(event).micros()),
            InputEvent::GestureHoldEnd { event } => (Pad::GestureEnd, Event::time(event).micros()),
            _ => return false,
        };
        !self.typing.pad(input, time)
    }

    /// On another virtual terminal: nothing of ours is seen.
    pub fn away(&self) -> bool {
        matches!(&self.backend, crate::backend::Backend::Tty(tty) if tty.asleep)
    }

    fn fall_asleep(&mut self) {
        self.plain_gamma();
        if let Some(tty) = self.tty() {
            tty.asleep = true;
            tty.cards.values_mut().for_each(|card| card.manager.pause());
        }
        self.watch_wall();
        // Nobody reports pictures while we are away, so stop waiting for them.
        for screen in &mut self.screens {
            screen.flip_since = None;
            screen.failing_since = None;
        }
        self.release_keys();
        // Whatever it remembers held down will never be let go of.
        self.typing = Default::default();
    }

    /// Night light: warm screens from evening to morning, if turned on.
    /// `again`: also when it seems set already, as after a new monitor.
    pub fn update_night(&mut self, again: bool) {
        use jelly_core::night;
        let config = &self.config;
        let (from, to) = (config.night_from, config.night_to);
        let warm = config.night_light && night::is_night(crate::lock::minutes_now(), from, to);
        let kelvin = if warm { config.night_kelvin } else { night::PLAIN };
        let on: Vec<OutputId> = self.screens.iter().map(|screen| screen.id).collect();
        let Some(tty) = self.tty() else { return };
        if !again && tty.night == Some(kelvin) {
            return;
        }
        // Remembered only once it took, so a failure is tried again.
        tty.night = tty.set_gamma(kelvin, &on).then_some(kelvin);
    }

    /// Plain colours again for whoever has the screens next: on leaving,
    /// and when another session takes the display.
    pub fn plain_gamma(&mut self) {
        let on: Vec<OutputId> = self.screens.iter().map(|screen| screen.id).collect();
        let plain = Some(jelly_core::night::PLAIN);
        if let Some(tty) = self.tty().filter(|tty| tty.night.is_some_and(|k| Some(k) != plain)) {
            tty.set_gamma(jelly_core::night::PLAIN, &on);
            tty.night = None;
        }
    }

    fn wake_up(&mut self) {
        let Some(tty) = self.tty() else { return };
        tty.asleep = false;
        self.dark = false;
        self.last_input = std::time::Instant::now();
        let Some(tty) = self.tty() else { return };
        let nodes: Vec<DrmNode> = tty.cards.keys().copied().collect();
        for card in tty.cards.values_mut() {
            if let Err(error) = card.manager.lock().activate(false) {
                error!("could not get a card back: {error}");
            }
            for monitor in card.monitors.values() {
                // A picture that was on its way when we left may never be
                // reported, and the next one would wait for it forever.
                let _ = monitor.drm.frame_submitted();
                monitor.drm.reset_buffers();
            }
        }
        // Coming back must not light up what the config turned off.
        let off: Vec<OutputId> = self.off.iter().map(|screen| screen.id).collect();
        off.into_iter().for_each(|id| self.backend.set_on(id, false));
        // Monitors may have come and gone meanwhile.
        nodes.into_iter().for_each(|node| self.scan_card(node));
        for screen in &mut self.screens {
            if screen.timer.is_none() {
                screen.redraw = Redraw::Idle;
            }
        }
        self.refresh();
        self.update_night(true);
    }

    /// Another card than the main one. If it does not work, we go without.
    fn open_card(&mut self, node: DrmNode, path: &Path) {
        let Some(tty) = self.tty() else { return };
        if tty.cards.contains_key(&node) {
            return;
        }
        let opened = open(&mut tty.session, path);
        if let Err(error) = opened.and_then(|opened| self.add_card(node, opened)) {
            error!("going without {}: {error}", path.display());
        }
    }

    fn add_card(&mut self, node: DrmNode, opened: Opened) -> Res<()> {
        let handle = self.handle.clone();
        let events =
            handle.insert_source(opened.events, move |event, metadata, jelly| match event {
                DrmEvent::VBlank(crtc) => jelly.on_vblank(node, crtc, metadata.take()),
                DrmEvent::Error(error) => error!("display error: {error}"),
            });
        let events = events.map_err(|error| error.error)?;
        let Some(tty) = self.tty() else { return Err("not on a display".into()) };
        // Another card has to be able to read what the main card draws.
        let main = node == tty.main;
        let formats = tty.renderer.egl_context().dmabuf_render_formats().iter().copied();
        let formats: FormatSet =
            formats.filter(|format| main || format.modifier == Modifier::Linear).collect();
        let exporter = GbmFramebufferExporter::new(opened.gbm.clone(), NodeFilter::None);
        let manager = DrmOutputManager::new(
            opened.drm,
            tty.allocator.clone(),
            exporter,
            Some(opened.gbm),
            FORMATS,
            formats,
        );
        let card = Card { manager, scanner: DrmScanner::new(), monitors: HashMap::new(), events };
        tty.cards.insert(node, card);
        self.scan_card(node);
        Ok(())
    }

    fn remove_card(&mut self, node: DrmNode) {
        let Some(card) = self.tty().and_then(|tty| tty.cards.remove(&node)) else { return };
        for monitor in card.monitors.values() {
            self.remove_screen(monitor.id);
        }
        self.handle.remove(card.events);
    }

    /// Looks for monitors that came or went.
    fn scan_card(&mut self, node: DrmNode) {
        // Nothing can be set up while away. Coming back looks again.
        let Some(tty) = self.tty().filter(|tty| !tty.asleep) else { return };
        let Some(card) = tty.cards.get_mut(&node) else { return };
        let events = match card.scanner.scan_connectors(card.manager.device()) {
            Ok(events) => events,
            Err(error) => return warn!("could not look for monitors: {error}"),
        };
        for event in events {
            if let DrmScanEvent::Disconnected { crtc: Some(crtc), .. }
            | DrmScanEvent::Changed { crtc: Some(crtc), .. } = event
            {
                self.disconnect(node, crtc);
            }
        }
        // Whatever is there and not in use yet, so failures get another try.
        let Some(card) = self.tty().and_then(|tty| tty.cards.get_mut(&node)) else { return };
        let new = card.scanner.crtcs().filter(|(_, crtc)| !card.monitors.contains_key(crtc));
        let new: Vec<_> = new.map(|(info, crtc)| (info.clone(), crtc)).collect();
        for (info, crtc) in new {
            if let Err(error) = self.connect(node, &info, crtc) {
                error!(
                    "could not use {}-{}: {error}",
                    info.interface().as_str(),
                    info.interface_id()
                );
            }
        }
    }

    fn connect(&mut self, node: DrmNode, info: &connector::Info, crtc: crtc::Handle) -> Res<()> {
        let config = self.config.clone();
        let tty = self.tty().ok_or("not on a display")?;
        let card = tty.cards.get_mut(&node).ok_or("the card is gone")?;
        let preferred = |mode: &&_| {
            let mode: &smithay::reexports::drm::control::Mode = mode;
            mode.mode_type().contains(ModeTypeFlags::PREFERRED)
        };
        let modes = info.modes();
        let first = modes.iter().find(preferred).or(modes.first()).ok_or("it has no modes")?;
        // The fastest mode at the preferred size, else the preferred one.
        let usable = modes.iter().filter(|mode| {
            mode.size() == first.size() && !mode.flags().contains(ModeFlags::INTERLACE)
        });
        let refresh = |mode: &&_| Mode::from(**mode).refresh;
        let fastest = usable.max_by_key(refresh).filter(|mode| refresh(mode) > refresh(&first));
        let mut choices: Vec<_> = fastest.into_iter().chain([first]).copied().collect();

        let name = format!("{}-{}", info.interface().as_str(), info.interface_id());
        let details = display_info::for_connector(card.manager.device(), info.handle());
        let detail = |text: Option<String>| text.unwrap_or_else(|| "Unknown".into());
        let (w, h) = info.size().unwrap_or((0, 0));
        let properties = PhysicalProperties {
            size: (w as i32, h as i32).into(),
            subpixel: info.subpixel().into(),
            make: detail(details.as_ref().and_then(|d| d.make())),
            model: detail(details.as_ref().and_then(|d| d.model())),
            serial_number: detail(details.as_ref().and_then(|d| d.serial())),
        };
        let made = &properties;
        let wanted = config.output(&made.make, &made.model, &made.serial_number, &name);
        let output = Output::new(name.clone(), properties);
        let progressive = modes.iter().filter(|mode| !mode.flags().contains(ModeFlags::INTERLACE));
        progressive.clone().for_each(|mode| output.add_mode(Mode::from(*mode)));
        output.set_preferred(Mode::from(*first));
        let scaled = add_scaled_modes(&output);
        // Only a laptop's own panel: a monitor would be sent these timings
        // as they are. Elsewhere Jelly stretches the picture itself.
        let panel = matches!(
            info.interface(),
            connector::Interface::EmbeddedDisplayPort
                | connector::Interface::LVDS
                | connector::Interface::DSI
        );
        let fitted: Vec<DrmMode> = if panel && fit_to_panel(card.manager.device(), info.handle()) {
            let at_own = |rate| {
                progressive
                    .clone()
                    .find(|m| m.size() == first.size() && Mode::from(**m).refresh == rate)
            };
            let size = |mode: &Mode| (mode.size.w as u16, mode.size.h as u16);
            scaled
                .iter()
                .filter_map(|mode| Some(smaller_mode(*at_own(mode.refresh)?, size(mode))))
                .collect()
        } else {
            Vec::new()
        };
        let ways = progressive.clone().chain(&fitted);
        // The config's mode first, if the monitor has it.
        let infos: Vec<_> =
            output.modes().into_iter().map(|mode| mode_info(&output, mode)).collect();
        if let Some(wanted) = wanted.mode.and_then(|mode| mode.pick(&infos)) {
            let same = |mode: &&_| mode_info(&output, Mode::from(**mode)) == wanted;
            choices.splice(0..0, ways.clone().find(same).copied());
        }
        let mut attempt = Err("no mode was tried".to_string());
        for drm_mode in choices {
            let mode = Mode::from(drm_mode);
            output.change_current_state(Some(mode), None, None, None);
            let hertz = mode.refresh as f32 / 1000.0;
            info!("{name}: {}x{} at {hertz} Hz", mode.size.w, mode.size.h);
            let result = card.manager.lock().initialize_output::<_, Scene>(
                crtc,
                drm_mode,
                &[info.handle()],
                &output,
                None,
                &mut tty.renderer,
                &DrmOutputRenderElements::default(),
            );
            attempt = result.map_err(|error| error.to_string());
            match &attempt {
                Ok(_) => break,
                Err(error) => warn!("{name} refuses this mode: {error}"),
            }
        }
        let drm = attempt?;
        let (vrr, formats, device) = drm.with_compositor(|drm| {
            let vrr = drm.vrr_supported(info.handle());
            let surface = drm.surface();
            let formats = surface.plane_info().formats.clone();
            (matches!(vrr, Ok(VrrSupport::Supported)), formats, surface.device_fd().dev_id())
        });
        // Always something the GPU can draw as well, in case the display
        // refuses after all.
        let usable = tty.renderer.dmabuf_formats();
        let (id_of_main, all) = (tty.main.dev_id(), usable.iter().copied().collect::<Vec<_>>());
        let both: Vec<_> = formats.iter().filter(|f| usable.contains(f)).copied().collect();
        let near = device.ok().and_then(|device| {
            DmabufFeedbackBuilder::new(id_of_main, all)
                .add_preference_tranche(device, TrancheFlags::Scanout, both, 4..=6)
                .build()
                .ok()
        });
        info!("{name}: {} refresh rate", if vrr { "variable" } else { "fixed" });
        let auto = OutputModeSource::from(&output);
        let id = self.add_screen(output);
        if let Some(screen) = self.screens.iter_mut().chain(&mut self.off).find(|s| s.id == id) {
            screen.near = near;
            screen.vrr_supported = vrr;
        }
        if let Some(card) = self.tty().and_then(|tty| tty.cards.get_mut(&node)) {
            let modes = ways.copied().collect();
            let own = first.size();
            let monitor = Monitor { id, drm, vrr, reset: false, modes, own, stretch: None, auto };
            card.monitors.insert(crtc, monitor);
        }
        // The config may want it off: it was not there to turn off before.
        if self.off.iter().any(|screen| screen.id == id) {
            self.backend.set_on(id, false);
        }
        if self.dark {
            // It joins the others, until someone is there.
            self.backend.go_dark();
        }
        self.update_night(true);
        Ok(())
    }

    fn disconnect(&mut self, node: DrmNode, crtc: crtc::Handle) {
        let Some(tty) = self.tty() else { return };
        let Some(card) = tty.cards.get_mut(&node) else { return };
        let Some(monitor) = card.monitors.remove(&crtc) else { return };
        let id = monitor.id;
        drop(monitor);
        let restored = card.manager.lock().try_to_restore_modifiers::<_, Scene>(
            &mut tty.renderer,
            &DrmOutputRenderElements::default(),
        );
        if let Err(error) = restored {
            warn!("could not tidy up after a monitor: {error}");
        }
        self.remove_screen(id);
    }

    fn on_vblank(&mut self, node: DrmNode, crtc: crtc::Handle, when: Option<DrmEventMetadata>) {
        let now = self.clock.now();
        // The display said when the frame came; how long ago is that?
        let shown = when.as_ref().and_then(|when| match when.time {
            DrmEventTime::Monotonic(time) if time > Duration::ZERO => Some(time),
            _ => None,
        });
        if shown.is_some_and(|shown| Duration::from(now).saturating_sub(shown) > STALL) {
            self.perf.stalls += 1;
        }
        let Some(card) = self.tty().and_then(|tty| tty.cards.get_mut(&node)) else { return };
        let Some(monitor) = card.monitors.get_mut(&crtc) else { return };
        let id = monitor.id;
        let submitted = monitor.drm.frame_submitted();
        let screen = self.screens.iter().find(|screen| screen.id == id);
        match submitted {
            Ok(Some(Some(mut feedback))) => {
                let time = when.as_ref().and_then(|when| match when.time {
                    DrmEventTime::Monotonic(time) if time > Duration::ZERO => Some(time.into()),
                    _ => None,
                });
                let flags = match time {
                    Some(_) => Kind::Vsync | Kind::HwClock | Kind::HwCompletion,
                    None => Kind::Vsync,
                };
                let refresh = screen.map(|screen| refresh_time(&screen.output));
                let refresh = refresh.map_or(Refresh::Unknown, Refresh::fixed);
                let sequence = when.map_or(0, |when| when.sequence.into());
                feedback.presented(time.unwrap_or(now), refresh, sequence, flags);
            }
            Ok(_) => {}
            Err(error) => warn!("a picture did not make it: {error}"),
        }
        self.frame_done(id);
    }
}
