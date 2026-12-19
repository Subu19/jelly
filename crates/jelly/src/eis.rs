//! Keys and pointer through libei, for the shell's portals. An app the user
//! lets control Jelly (Deskflow as a client, remote desktops) sends them in;
//! an app the user lets capture input (Deskflow as a server) gets them
//! instead of the desktop once the pointer crosses one of its barriers, until
//! it gives them back.
//!
//! Only the shell connects, after asking the user, and hands the connection
//! to the app. One socket for each way, since which way a connection goes is
//! only said after it is made.

use std::{
    io,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
};

use jelly_core::ipc::{Barrier, Captured, Event as Told, eis_path};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, ButtonState, Event, InputBackend, InputEvent, InputTime,
            KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
        },
        libei::{EiInput, EiInputConnection, EiInputEvent, EiRegion},
    },
    input::keyboard::Keycode,
    reexports::{
        calloop::{Interest, Mode, PostAction, generic::Generic},
        reis::{
            self,
            calloop::{EisRequestSource, EisRequestSourceEvent},
            eis,
            request::{Connection, Device, DeviceCapability, EisRequest},
        },
    },
    utils::{Logical, Point},
};
use tracing::{info, warn};

use crate::state::{Jelly, xkb_config};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// What captures input, and where.
#[derive(Default)]
pub struct Eis {
    /// Apps that take input when it is captured, with their devices.
    takers: Vec<Taker>,
    barriers: Vec<Barrier>,
    /// While input is captured: the number of this capture.
    pub captured: Option<u32>,
    activations: u32,
    /// Keys down while captured, by their Linux codes: the ways out.
    held: Vec<u32>,
    next: u64,
}

struct Taker {
    id: u64,
    connection: Connection,
    devices: Vec<Device>,
}

/// Removes the sockets at the end.
pub struct Sockets(Vec<PathBuf>);

impl Drop for Sockets {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn listen(jelly: &mut Jelly) -> Res<Sockets> {
    let mut sockets = Sockets(Vec::new());
    for capture in [false, true] {
        let path = eis_path(&jelly.socket, capture).ok_or("XDG_RUNTIME_DIR is not set")?;
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        sockets.0.push(path.clone());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let source = Generic::new(listener, Interest::READ, Mode::Level);
        jelly.handle.insert_source(source, move |_, listener, jelly| {
            match listener.accept() {
                Ok((stream, _)) => jelly.eis_connected(stream, capture),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => warn!("could not accept a libei connection: {error}"),
            }
            Ok(PostAction::Continue)
        })?;
    }
    Ok(sockets)
}

/// Linux key codes of the ways out: Ctrl, Alt, Backspace, F1 to F10, F11, F12.
const CTRL: [u32; 2] = [29, 97];
const ALT: [u32; 2] = [56, 100];
fn way_out(code: u32) -> bool {
    matches!(code, 14 | 59..=68 | 87 | 88)
}

impl Jelly {
    fn eis_connected(&mut self, stream: UnixStream, capture: bool) {
        if !self.options.test && !self.is_shell_process(&stream) {
            return warn!("only Jelly's shell may connect to libei");
        }
        let context = match eis::Context::new(stream) {
            Ok(context) => context,
            Err(error) => return warn!("no libei connection: {error}"),
        };
        let added = if capture {
            self.eis.next += 1;
            let id = self.eis.next;
            let source = EisRequestSource::new(context, 1);
            self.handle
                .insert_source(source, move |event, connection, jelly| {
                    Ok(jelly.on_taker(id, event, connection))
                })
                .map(drop)
                .map_err(|error| error.error)
        } else {
            let source = EiInput::new(context);
            self.handle
                .insert_source(source, |event, connection, jelly| {
                    jelly.on_controller(event, connection)
                })
                .map(drop)
                .map_err(|error| error.error)
        };
        if let Err(error) = added {
            warn!("no libei connection: {error}");
        }
    }

    /// An app that controls Jelly sent something.
    fn on_controller(&mut self, event: EiInputEvent, connection: &mut EiInputConnection) {
        match event {
            EiInputEvent::Connected => {
                info!(
                    "{} controls the keyboard and pointer",
                    connection.name().unwrap_or("an app")
                );
                let seat = connection.add_seat("default");
                if let Err(error) = seat.add_keyboard("keyboard", xkb_config(&self.config)) {
                    warn!("no keyboard for libei: {error}");
                }
                seat.add_pointer("pointer");
                let regions: Vec<_> = self
                    .screens
                    .iter()
                    .map(|screen| EiRegion {
                        rect: screen.area(),
                        scale: screen.output.current_scale().fractional_scale() as f32,
                        mapping_id: Some(screen.output.name()),
                    })
                    .collect();
                seat.add_pointer_absolute("pointer absolute", &regions);
            }
            // Keys it held would stay down for ever.
            EiInputEvent::Disconnected => self.release_keys(),
            // Its positions are already on the desktop, not on one monitor.
            EiInputEvent::Event(InputEvent::PointerMotionAbsolute { event }) => {
                if !self.user_active() && self.lock.is_none() {
                    let to = Point::<f64, Logical>::from((event.x(), event.y()));
                    self.move_pointer(to, Event::time(&event));
                }
            }
            EiInputEvent::Event(InputEvent::Special(_)) => {}
            EiInputEvent::Event(event) => self.on_input(event),
        }
    }

    /// An app that captures input said something.
    fn on_taker(
        &mut self,
        id: u64,
        event: Result<EisRequestSourceEvent, reis::Error>,
        connection: &mut Connection,
    ) -> PostAction {
        let event = match event {
            Ok(EisRequestSourceEvent::Request(EisRequest::Disconnect)) => None,
            Ok(event) => Some(event),
            Err(error) => {
                warn!("the app capturing input failed: {error}");
                None
            }
        };
        let Some(event) = event else {
            self.eis.takers.retain(|taker| taker.id != id);
            // Nothing takes the input any more: it is the desktop's again.
            if self.eis.takers.is_empty() {
                self.end_capture();
            }
            return PostAction::Remove;
        };
        match event {
            EisRequestSourceEvent::Connected => {
                let all = DeviceCapability::Pointer
                    | DeviceCapability::Button
                    | DeviceCapability::Scroll
                    | DeviceCapability::Keyboard;
                let _ = connection.add_seat(Some("default"), all);
                let connection = connection.clone();
                self.eis.takers.push(Taker { id, connection, devices: Vec::new() });
            }
            // Bound again: the devices it wants now, in place of the old.
            EisRequestSourceEvent::Request(EisRequest::Bind(bind)) => {
                let Some(taker) = self.eis.takers.iter_mut().find(|taker| taker.id == id) else {
                    return PostAction::Remove;
                };
                taker.devices.drain(..).for_each(|device| device.remove());
                let virtual_ = eis::device::DeviceType::Virtual;
                if bind.capabilities.contains(DeviceCapability::Pointer) {
                    let kinds = DeviceCapability::Pointer
                        | DeviceCapability::Button
                        | DeviceCapability::Scroll;
                    let device = bind.seat.add_device(Some("pointer"), virtual_, kinds, |_| {});
                    taker.devices.push(device);
                }
                if bind.capabilities.contains(DeviceCapability::Keyboard) {
                    // shortcut: no keymap is sent, so the app assumes its
                    // default one; send ours if layouts come out wrong.
                    let kinds = DeviceCapability::Keyboard.into();
                    let device = bind.seat.add_device(Some("keyboard"), virtual_, kinds, |_| {});
                    taker.devices.push(device);
                }
                for device in &taker.devices {
                    device.resumed();
                    if let Some(activation) = self.eis.captured {
                        device.start_emulating(activation);
                    }
                }
            }
            EisRequestSourceEvent::Request(_) => {}
        }
        let _ = connection.flush();
        PostAction::Continue
    }

    /// From the portal: where input is captured from now on.
    pub fn set_barriers(&mut self, mut barriers: Vec<Barrier>) {
        // Checked here too, as the portal does: only on a monitor's outer edge.
        let on = self.output_infos().into_iter().filter(|o| o.details.enabled);
        let zones: Vec<[i32; 4]> = on.map(|o| o.rect).collect();
        barriers.retain(|barrier| barrier.fits(&zones));
        if barriers.is_empty() {
            self.end_capture();
        }
        self.eis.barriers = barriers;
    }

    /// Captures input if the pointer going from `from` to `to` crosses a
    /// barrier. Returns whether it did.
    pub fn capture_crossed(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) -> bool {
        if self.eis.captured.is_some() || self.eis.takers.is_empty() || self.lock.is_some() {
            return false;
        }
        let crossed = self.eis.barriers.iter().find_map(|barrier| {
            Some((barrier.id, barrier.crossed([from.x, from.y], [to.x, to.y])?))
        });
        let Some((barrier, at)) = crossed else { return false };
        // Keys down now are let go here, or they would stay down.
        self.release_keys();
        self.eis.activations = self.eis.activations.wrapping_add(1);
        let activation = self.eis.activations;
        self.eis.captured = Some(activation);
        for taker in &self.eis.takers {
            taker.devices.iter().for_each(|device| device.start_emulating(activation));
            let _ = taker.connection.flush();
        }
        info!("input is captured at barrier {barrier}");
        self.tell(&Told::Capture(Some(Captured { barrier, at, activation })));
        true
    }

    /// Input is the desktop's again.
    pub fn end_capture(&mut self) {
        if self.eis.captured.take().is_none() {
            return;
        }
        self.eis.held.clear();
        self.key_repeat.stop();
        for taker in &self.eis.takers {
            taker.devices.iter().for_each(Device::stop_emulating);
            let _ = taker.connection.flush();
        }
        info!("input is the desktop's again");
        self.tell(&Told::Capture(None));
    }

    /// While input is captured, it goes to the apps that take it, and not to
    /// the desktop. Returns whether it went.
    pub fn capture_input<B: InputBackend>(&mut self, event: &InputEvent<B>) -> bool {
        if self.eis.captured.is_none() {
            return false;
        }
        // Nobody may type on another machine past the lock screen.
        if self.lock.is_some() {
            self.end_capture();
            return false;
        }
        let time = match event {
            InputEvent::Keyboard { event } => Event::time(event),
            InputEvent::PointerMotion { event } => Event::time(event),
            InputEvent::PointerButton { event } => Event::time(event),
            InputEvent::PointerAxis { event } => Event::time(event),
            // Gestures, touch and the rest go nowhere meanwhile.
            _ => return true,
        };
        match event {
            InputEvent::Keyboard { event } => {
                self.capture_key(event.key_code(), event.state(), time);
            }
            InputEvent::PointerMotion { event } => {
                let (dx, dy) = (event.delta_x() as f32, event.delta_y() as f32);
                self.send(time.micros(), |device| {
                    device
                        .interface::<eis::Pointer>()
                        .map(|pointer| pointer.motion_relative(dx, dy))
                });
            }
            InputEvent::PointerButton { event } => {
                let state = match event.state() {
                    ButtonState::Pressed => eis::button::ButtonState::Press,
                    ButtonState::Released => eis::button::ButtonState::Released,
                };
                let code = event.button_code();
                self.send(time.micros(), |device| {
                    device.interface::<eis::Button>().map(|button| button.button(code, state))
                });
            }
            InputEvent::PointerAxis { event } => {
                let steps = [Axis::Horizontal, Axis::Vertical].map(|a| event.amount_v120(a));
                let amount = [Axis::Horizontal, Axis::Vertical].map(|a| event.amount(a));
                self.send(time.micros(), |device| {
                    let scroll = device.interface::<eis::Scroll>()?;
                    if steps.iter().any(Option::is_some) {
                        let [x, y] = steps.map(|s| s.unwrap_or(0.0) as i32);
                        scroll.scroll_discrete(x, y);
                    } else {
                        let [x, y] = amount.map(|a| a.unwrap_or(0.0) as f32);
                        scroll.scroll(x, y);
                    }
                    Some(())
                });
            }
            _ => {}
        }
        true
    }

    /// A key, while input is captured: to the apps that take it. Returns
    /// whether it went.
    pub fn capture_key(&mut self, key: Keycode, state: KeyState, time: InputTime) -> bool {
        if self.eis.captured.is_none() || self.lock.is_some() {
            return false;
        }
        let code = key.raw().saturating_sub(8);
        let down = state == KeyState::Pressed;
        self.eis.held.retain(|held| *held != code);
        if down {
            self.eis.held.push(code);
        }
        // Ctrl Alt Backspace and Ctrl Alt F1..F12 stay ways out:
        // here they first give the input back.
        let held = |codes: [u32; 2]| codes.iter().any(|c| self.eis.held.contains(c));
        if down && way_out(code) && held(CTRL) && held(ALT) {
            self.end_capture();
            return true;
        }
        // Held keys repeat as more presses, as in GNOME and KDE:
        // Deskflow takes a press of the key already down as a repeat.
        let keyboard = self.keyboard.clone();
        let repeat = |jelly: &mut Jelly, key: Keycode, time: InputTime| {
            if jelly.eis.captured.is_some() {
                jelly.send_key(key.raw().saturating_sub(8), true, time.micros());
            }
        };
        self.key_repeat.key_event(&keyboard, key, state, time, repeat);
        self.send_key(code, down, time.micros());
        true
    }

    fn send_key(&self, code: u32, down: bool, micros: u64) {
        let state =
            if down { eis::keyboard::KeyState::Press } else { eis::keyboard::KeyState::Released };
        self.send(micros, |device| {
            device.interface::<eis::Keyboard>().map(|keys| keys.key(code, state))
        });
    }

    /// Sends an event on every device it is for, each in a frame of its own.
    fn send(&self, micros: u64, event: impl Fn(&Device) -> Option<()>) {
        for taker in &self.eis.takers {
            for device in &taker.devices {
                if event(device).is_some() {
                    device.frame(micros);
                }
            }
            let _ = taker.connection.flush();
        }
    }
}
