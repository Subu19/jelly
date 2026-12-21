//! Keys, pointer and what they do.

use std::time::{Duration, Instant};

use jelly_core::{
    config::Chord,
    desktop::Action,
    dwindle::Direction,
    ipc::{self, DeviceInput, Event as Told, Panel},
    typing::Pad,
};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
            GestureEndEvent, GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _,
            InputBackend, InputEvent, InputTime, KeyState, KeyboardKeyEvent, PointerAxisEvent,
            PointerButtonEvent, PointerMotionEvent, Switch, SwitchState, SwitchToggleEvent,
        },
        session::Session,
    },
    desktop::{LayerSurface, layer_map_for_output},
    input::{
        keyboard::{FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState, keysyms},
        pointer::{
            AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
            GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, MotionEvent,
            RelativeMotionEvent,
        },
    },
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{
            Client, Resource, backend::DisconnectReason, protocol::wl_surface::WlSurface,
        },
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER},
    wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint},
};
use tracing::{info, warn};

use crate::{
    backend::Backend,
    state::{Jelly, KeyList},
};

pub enum Emergency {
    Quit,
    Terminal(i32),
}

/// Ways out that nothing may take away.
pub fn emergency(modifiers: &ModifiersState, key: Keysym) -> Option<Emergency> {
    if !(modifiers.ctrl && modifiers.alt) {
        return None;
    }
    match key.raw() {
        keysyms::KEY_BackSpace => Some(Emergency::Quit),
        raw @ keysyms::KEY_F1..=keysyms::KEY_F12 => {
            Some(Emergency::Terminal((raw - keysyms::KEY_F1) as i32 + 1))
        }
        _ => None,
    }
}

pub fn chord(modifiers: &ModifiersState, key: Keysym) -> Chord {
    Chord {
        logo: modifiers.logo,
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        key: key.raw(),
    }
}

/// Whether a key does nothing but close the open list of keys.
fn closes_list(modifiers: &ModifiersState, key: Keysym, jelly: &Jelly) -> bool {
    let chord = chord(modifiers, key);
    let action = jelly.config.action(chord);
    matches!(action, Some(Action::Keys | Action::Dismiss))
        || chord == Chord { key: keysyms::KEY_Escape, ..Chord::default() }
}

/// How long a panel has to close when asked to.
const GRACE: Duration = Duration::from_millis(500);

/// What a key does while resizing. `Some(None)`: it ends that.
fn resize_key(modifiers: &ModifiersState, key: Keysym) -> Option<Option<Direction>> {
    if modifiers.logo || modifiers.ctrl || modifiers.alt || modifiers.shift {
        return None;
    }
    Some(match key.raw() {
        keysyms::KEY_Left | keysyms::KEY_j => Some(Direction::Left),
        keysyms::KEY_Down | keysyms::KEY_k => Some(Direction::Down),
        keysyms::KEY_Up | keysyms::KEY_l => Some(Direction::Up),
        keysyms::KEY_Right | keysyms::KEY_semicolon => Some(Direction::Right),
        keysyms::KEY_Return | keysyms::KEY_Escape => None,
        _ => return None,
    })
}

/// What plain keys do in the overview.
fn overview_key(modifiers: &ModifiersState, key: Keysym) -> Option<Action> {
    let dir = match key.raw() {
        keysyms::KEY_Left | keysyms::KEY_h | keysyms::KEY_j => Direction::Left,
        keysyms::KEY_Down | keysyms::KEY_k => Direction::Down,
        keysyms::KEY_Up | keysyms::KEY_l => Direction::Up,
        keysyms::KEY_Right | keysyms::KEY_semicolon => Direction::Right,
        number @ keysyms::KEY_1..=keysyms::KEY_9 => {
            return Some(Action::Workspace((number - keysyms::KEY_0) as u8));
        }
        keysyms::KEY_0 => return Some(Action::Workspace(10)),
        keysyms::KEY_Tab => return Some(Action::FocusNext),
        keysyms::KEY_Return | keysyms::KEY_Escape => return Some(Action::Overview),
        _ => return None,
    };
    Some(if modifiers.shift { Action::Move(dir) } else { Action::Focus(dir) })
}

impl Jelly {
    pub fn on_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let mut slept = false;
        let animates = self.animates();
        for island in self.islands.values_mut().filter(|_| animates) {
            slept |= island.centre.poke();
        }
        if slept {
            self.queue_redraw();
        }
        if let InputEvent::SwitchToggle { event } = &event {
            if event.switch() == Some(Switch::Lid) {
                self.on_lid(event.state() == SwitchState::On);
            }
            return;
        }
        if let InputEvent::Keyboard { event } = &event {
            if self.wakes_by_key(event.state()) {
                return;
            }
        } else if self.user_active() || self.lock.is_some() {
            return;
        }
        if self.capture_input(&event) {
            return;
        }
        match event {
            InputEvent::Keyboard { event } => {
                self.on_key(event.key_code(), event.state(), Event::time(&event));
            }
            InputEvent::PointerMotion { event } => self.on_motion::<B>(&event),
            InputEvent::PointerMotionAbsolute { event } => {
                // A tablet, or a pointer from a virtual machine, spans every
                // monitor, as the desktop is laid out.
                let mut areas = self.screens.iter().map(|screen| screen.area());
                let Some(first) = areas.next() else { return };
                let area = areas.fold(first, |all, area| all.merge(area));
                let at = event.position_transformed(area.size) + area.loc.to_f64();
                self.move_pointer(at, Event::time(&event));
            }
            InputEvent::PointerButton { event } => {
                self.on_button(event.button_code(), event.state(), Event::time(&event));
            }
            InputEvent::PointerAxis { event } => self.on_axis::<B>(&event),
            event => self.on_gesture(event),
        }
    }

    /// Three fingers are ours, everything else is for apps.
    fn on_gesture<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let (pointer, serial) = (self.pointer.clone(), SERIAL_COUNTER.next_serial());
        match event {
            InputEvent::GestureSwipeBegin { event } => {
                self.swiping = event.fingers() == 3;
                if self.swiping {
                    self.swipe_began();
                } else {
                    let (time, fingers) = (Event::time(&event), event.fingers());
                    let event = GestureSwipeBeginEvent { serial, time, fingers };
                    pointer.gesture_swipe_begin(self, &event);
                }
            }
            InputEvent::GestureSwipeUpdate { event } if self.swiping => {
                self.swipe_moved(event.delta(), Event::time(&event).micros());
            }
            InputEvent::GestureSwipeUpdate { event } => {
                let (time, delta) = (Event::time(&event), event.delta());
                pointer.gesture_swipe_update(self, &GestureSwipeUpdateEvent { time, delta });
            }
            InputEvent::GestureSwipeEnd { event } if self.swiping => {
                self.swiping = false;
                self.swipe_ended(event.cancelled(), Event::time(&event).micros());
            }
            InputEvent::GestureSwipeEnd { event } => {
                let (time, cancelled) = (Event::time(&event), event.cancelled());
                let event = GestureSwipeEndEvent { serial, time, cancelled };
                pointer.gesture_swipe_end(self, &event);
            }
            // Three fingers or more are ours; two zoom in apps.
            InputEvent::GesturePinchBegin { event } if event.fingers() >= 3 => {
                self.pinch = Some(1.0);
            }
            InputEvent::GesturePinchUpdate { event } if self.pinch.is_some() => {
                self.pinch = Some(event.scale());
            }
            InputEvent::GesturePinchEnd { event } if self.pinch.is_some() => {
                let scale = self.pinch.take().unwrap_or(1.0);
                if !event.cancelled() {
                    self.pinched(scale);
                }
            }
            InputEvent::GesturePinchBegin { event } => {
                self.pinch = None;
                let (time, fingers) = (Event::time(&event), event.fingers());
                let event = GesturePinchBeginEvent { serial, time, fingers };
                pointer.gesture_pinch_begin(self, &event);
            }
            InputEvent::GesturePinchUpdate { event } => {
                let event = GesturePinchUpdateEvent {
                    time: Event::time(&event),
                    delta: event.delta(),
                    scale: event.scale(),
                    rotation: event.rotation(),
                };
                pointer.gesture_pinch_update(self, &event);
            }
            InputEvent::GesturePinchEnd { event } => {
                let (time, cancelled) = (Event::time(&event), event.cancelled());
                let event = GesturePinchEndEvent { serial, time, cancelled };
                pointer.gesture_pinch_end(self, &event);
            }
            InputEvent::GestureHoldBegin { event } => {
                let (time, fingers) = (Event::time(&event), event.fingers());
                let event = GestureHoldBeginEvent { serial, time, fingers };
                pointer.gesture_hold_begin(self, &event);
            }
            InputEvent::GestureHoldEnd { event } => {
                let (time, cancelled) = (Event::time(&event), event.cancelled());
                let event = GestureHoldEndEvent { serial, time, cancelled };
                pointer.gesture_hold_end(self, &event);
            }
            _ => {}
        }
    }

    /// Whether this key only turned the screens on. Nobody sees what else it
    /// would do.
    pub fn wakes_by_key(&mut self, state: KeyState) -> bool {
        // The keyboard never hears of the press, so it ignores the release.
        self.user_active() && state == KeyState::Pressed
    }

    /// A key from any keyboard, with Caps Lock made what the config says.
    pub fn on_key(&mut self, code: Keycode, state: KeyState, time: InputTime) {
        let (caps, pressed) = (self.config.keyboard.caps, state == KeyState::Pressed);
        // xkb counts from 8.
        for (code, pressed) in self.caps_key.key(caps, code.raw().saturating_sub(8), pressed) {
            let state = if pressed { KeyState::Pressed } else { KeyState::Released };
            self.key(Keycode::from(code + 8), state, time);
        }
    }

    fn key(&mut self, code: Keycode, state: KeyState, time: InputTime) {
        self.take_own_keymap();
        // The lock first: Enter for the password must not keep a trial.
        if self.lock.is_some() {
            return self.lock_key(code, state, time);
        }
        if self.trial_key(code, state == KeyState::Pressed) {
            return;
        }
        let keyboard = self.keyboard.clone();
        self.key_repeat.key_event(&keyboard, code, state, time, Self::on_repeat);
        let serial = SERIAL_COUNTER.next_serial();
        let filter = |jelly: &mut Jelly, modifiers: &ModifiersState, key: KeysymHandle<'_>| {
            let key = key.raw_latin_sym_or_raw_current_sym();
            let modifier = key.is_some_and(Keysym::is_modifier_key);
            let list = jelly.key_list_on_key(key, state);
            if state == KeyState::Released {
                // Apps never saw the key go down.
                let used = jelly.held.iter().any(|(held, _)| *held == code);
                jelly.held.retain(|(held, _)| *held != code);
                return if used { FilterResult::Intercept(()) } else { FilterResult::Forward };
            }
            let Some(key) = key.filter(|_| !modifier) else { return FilterResult::Forward };
            let resize = resize_key(modifiers, key)
                .filter(|_| jelly.resizing && jelly.exclusive_layer().is_none());
            let in_overview = jelly.stage.overview() && jelly.exclusive_layer().is_none();
            let action = match emergency(modifiers, key) {
                Some(Emergency::Quit) => Some(Action::Quit),
                Some(Emergency::Terminal(number)) => {
                    jelly.held.push((code, None));
                    jelly.switch_terminal(number);
                    return FilterResult::Intercept(());
                }
                // It only closes the list, which is gone by now.
                None if list == KeyList::Open && closes_list(modifiers, key, jelly) => {
                    jelly.held.push((code, None));
                    return FilterResult::Intercept(());
                }
                None if jelly.picking.is_some() => {
                    let action = match key.raw() {
                        keysyms::KEY_Return => Some(Action::ScreenshotWindow),
                        keysyms::KEY_space => Some(Action::Screenshot),
                        keysyms::KEY_Escape => Some(Action::ScreenshotArea),
                        _ => None,
                    };
                    jelly.held.push((code, action));
                    return FilterResult::Intercept(());
                }
                // Typed faster than the launcher opens.
                None if !(modifiers.logo || modifiers.ctrl || modifiers.alt)
                    && jelly.exclusive_layer().is_none()
                    && jelly.keep_key(code, *modifiers) =>
                {
                    jelly.held.push((code, None));
                    return FilterResult::Intercept(());
                }
                // On an empty workspace, typing searches.
                None if !(modifiers.logo || modifiers.ctrl || modifiers.alt)
                    && key.key_char().is_some_and(|c| !c.is_control())
                    && jelly.exclusive_layer().is_none()
                    && !in_overview
                    && jelly.empty_here() =>
                {
                    let launcher = Some(jelly.config.launcher.clone());
                    jelly.open_panel(jelly_core::ipc::Panel::Launcher, launcher);
                    jelly.keep_key(code, *modifiers);
                    jelly.held.push((code, None));
                    return FilterResult::Intercept(());
                }
                // All plain keys are ours here. Apps must not get them.
                None if in_overview && !(modifiers.logo || modifiers.ctrl || modifiers.alt) => {
                    jelly.held.push((code, overview_key(modifiers, key)));
                    return FilterResult::Intercept(());
                }
                None if resize == Some(None) => Some(Action::ResizeMode),
                None if resize.is_some() => resize.flatten().map(Action::Resize),
                None => {
                    let action = jelly.config.action(chord(modifiers, key)).cloned();
                    let inhibited =
                        !in_overview && jelly.inhibitor().is_some_and(|i| i.is_active());
                    // Apps may take the shortcuts, but never the way to close them.
                    let closes = match action {
                        Some(Action::Dismiss) => true,
                        Some(
                            Action::Launcher
                            | Action::Power
                            | Action::Clipboard
                            | Action::Emoji
                            | Action::Wifi
                            | Action::Bluetooth
                            | Action::Sound
                            | Action::Notices,
                        ) => jelly.exclusive_layer().is_some(),
                        _ => false,
                    };
                    action.filter(|_| !inhibited || closes)
                }
            };
            let Some(action) = action else { return FilterResult::Forward };
            jelly.held.push((code, Some(action)));
            FilterResult::Intercept(())
        };
        let used = keyboard.input::<(), _>(self, code, state, serial, time, filter).is_some();
        let caps = keyboard.modifier_state().caps_lock;
        if caps != std::mem::replace(&mut self.caps_lock, caps) {
            self.tell(&jelly_core::ipc::Event::CapsLock(caps));
        }
        if used && state == KeyState::Pressed {
            let action = self.held.last().and_then(|(_, action)| action.clone());
            match action {
                Some(Action::Dismiss) => {
                    if !self.dismiss() {
                        self.act(&Action::Power);
                    }
                }
                None => {}
                Some(action) => self.act(&action),
            }
        }
    }

    /// Shows or hides the list of keys. Returns what was shown before.
    fn key_list_on_key(&mut self, key: Option<Keysym>, state: KeyState) -> KeyList {
        let before = self.key_list;
        let pressed = state == KeyState::Pressed;
        let hides = before == KeyList::Open && pressed && !key.is_some_and(Keysym::is_modifier_key);
        if hides {
            self.show_key_list(KeyList::Hidden);
        }
        before
    }

    fn show_key_list(&mut self, list: KeyList) {
        self.key_list = list;
        self.place_panes();
        self.queue_redraw();
    }

    fn on_repeat(&mut self, code: Keycode, time: InputTime) {
        if self.lock.is_some() {
            return;
        }
        if let Some((_, action)) = self.held.iter().find(|(held, _)| *held == code) {
            let repeats = |action: &Action| {
                use jelly_core::desktop::Adjust::{Brighter, Darker, Louder, Quieter};
                matches!(
                    action,
                    Action::Resize(_) | Action::Adjust(Louder | Quieter | Brighter | Darker)
                )
            };
            if let Some(action) = action.clone().filter(repeats) {
                self.act(&action);
            }
            return;
        }
        let (keyboard, serial) = (self.keyboard.clone(), SERIAL_COUNTER.next_serial());
        keyboard.input_repeat::<(), _>(self, code, serial, time, |_, _, _| FilterResult::Forward);
    }

    /// Forgets pressed keys, for when their release will never arrive.
    pub fn release_keys(&mut self) {
        self.key_repeat.stop();
        let keyboard = self.keyboard.clone();
        // These are as sent, after Caps Lock was made something else.
        self.caps_key = Default::default();
        for code in keyboard.pressed_keys() {
            self.key(code, KeyState::Released, InputTime::now());
        }
        self.held.clear();
        // Also those that programs hold down.
        for (source, code) in std::mem::take(&mut self.typed_keys) {
            let (serial, time) = (SERIAL_COUNTER.next_serial(), InputTime::now());
            let state = KeyState::Released;
            keyboard.input_from_source::<(), _>(
                source,
                self,
                code,
                state,
                serial,
                time,
                |_, _, _| FilterResult::Forward,
            );
        }
        // A gesture cut short does nothing more. A swipe's rest is dropped
        // with its fingers (`swiping` stays until they lift, so apps never
        // get a swipe they did not see begin).
        self.pinch = None;
        if self.drag.take().is_some() || self.fingers.is_some() {
            self.stage.hold(None);
            self.swipe_ended(true, 0);
            self.refresh();
        }
        self.show_key_list(KeyList::Hidden);
    }

    pub fn switch_terminal(&mut self, number: i32) {
        if let Backend::Tty(tty) = &mut self.backend
            && let Err(error) = tty.session.change_vt(number)
        {
            warn!("could not switch to terminal {number}: {error}");
        }
    }

    pub fn act(&mut self, action: &Action) {
        // An update may finish while the screen is locked; the bar is behind it.
        if self.lock.is_some() && !matches!(action, Action::Adjust(_) | Action::ReloadShell) {
            return;
        }
        if self.stage.overview() && self.act_in_overview(action) {
            return;
        }
        match action {
            Action::Quit => {
                info!("quitting");
                return self.signal.stop();
            }
            Action::Restart => return self.restart(),
            Action::ReloadShell => return self.reload_shell(),
            Action::Terminal => return self.spawn(&self.terminal()),
            // The same key closes them again; another changes the shell's.
            Action::Launcher
            | Action::Power
            | Action::Clipboard
            | Action::Emoji
            | Action::Wifi
            | Action::Bluetooth
            | Action::Sound
            | Action::Notices => {
                let (panel, command) = match action {
                    Action::Launcher => (Panel::Launcher, Some(self.config.launcher.clone())),
                    Action::Power => (Panel::Power, Some(self.config.power_menu.clone())),
                    Action::Clipboard => (Panel::Clipboard, None),
                    Action::Emoji => (Panel::Emoji, None),
                    // Without the shell, the same in a terminal.
                    Action::Wifi => (Panel::Wifi, Some(format!("{} -e nmtui", self.terminal()))),
                    Action::Bluetooth => {
                        (Panel::Bluetooth, Some(format!("{} -e bluetoothctl", self.terminal())))
                    }
                    Action::Sound => (Panel::Sound, Some("pavucontrol".into())),
                    _ => (Panel::Notices, None),
                };
                if let Some(layer) = self.exclusive_layer() {
                    let ours = layer.namespace() == jelly_core::ipc::PANEL;
                    if !ours || self.asked_panel == Some(panel) {
                        return self.dismiss_layer(&layer);
                    }
                }
                self.open_panel(panel, command);
                return;
            }
            // Settings is a window of the shell's too: no panel is asked
            // for, so nothing waits for one to come.
            Action::Settings => {
                if let Some(layer) = self.exclusive_layer() {
                    self.dismiss_layer(&layer);
                }
                self.tell(&jelly_core::ipc::Event::Open(Panel::Settings));
                return;
            }
            // Files is a window of the shell's, not a panel: a panel holding
            // the keys gives way to it. Without the shell, yazi in a terminal.
            Action::Files => {
                if let Some(layer) = self.exclusive_layer() {
                    self.dismiss_layer(&layer);
                }
                if !self.tell(&jelly_core::ipc::Event::Files) {
                    self.spawn(&format!("{} -e yazi", self.terminal()));
                }
                return;
            }
            Action::Adjust(what) => {
                if !self.tell(&Told::Adjust(*what)) {
                    self.spawn(what.command());
                }
                return;
            }
            Action::Overview => return self.set_overview(!self.stage.overview()),
            Action::ResizeMode => {
                self.resizing = !self.resizing;
                self.place_panes();
                return self.queue_redraw();
            }
            Action::Keys => {
                let open = self.key_list == KeyList::Open;
                return self.show_key_list(if open { KeyList::Hidden } else { KeyList::Open });
            }
            Action::Spawn(command) => return self.spawn(command),
            Action::Screenshot => return self.screenshot_of_all(),
            Action::ScreenshotArea => return self.screenshot_tool(),
            Action::ScreenshotWindow => return self.screenshot_of_window(),
            Action::Lock => return self.lock(),
            // A panel holding the keys is what the user sees; closing it must
            // not close the window hidden behind it.
            Action::Close if self.layer_focus.is_some() || self.exclusive_layer().is_some() => {
                self.dismiss();
                return;
            }
            Action::Close => {
                let focused = self.desktop.focused().and_then(|id| self.win(id));
                if let Some(toplevel) = focused.and_then(|win| win.window.toplevel()) {
                    toplevel.send_close();
                }
                return;
            }
            Action::Dismiss => {
                self.dismiss();
                return;
            }
            _ => {}
        }
        let left_panel = self.layer_focus.take().is_some();
        if self.desktop.apply(action) || left_panel {
            self.refresh();
        }
    }

    /// Puts away what is open, one thing at a time. Returns whether there was
    /// anything.
    fn dismiss(&mut self) -> bool {
        if let Some(layer) = self.exclusive_layer() {
            self.dismiss_layer(&layer);
            return true;
        }
        if self.stage.overview() {
            self.set_overview(false);
            return true;
        }
        // Shortcuts or the pointer, held by an app.
        let inhibitor = self.inhibitor().filter(|i| i.is_active());
        if inhibitor.is_some() || self.update_constraint() {
            inhibitor.inspect(|i| i.inactivate());
            self.let_go = self.focus.clone();
            self.update_constraint();
            return true;
        }
        let left_panel = self.layer_focus.take().is_some();
        let open = self.desktop.apply(&Action::Dismiss) || left_panel;
        if open {
            self.refresh();
        }
        open
    }

    /// Takes a panel off the screen at once. Some, like rofi, ignore being
    /// told to close or open again right away, so they get disconnected.
    pub fn dismiss_layer(&mut self, layer: &LayerSurface) {
        layer.layer_surface().send_close();
        for screen in &self.screens {
            layer_map_for_output(&screen.output).unmap_layer(layer);
        }
        self.dismissed = layer.wl_surface().client().map(|app| (app, Instant::now()));
        self.refresh();
        let layer = layer.clone();
        // cost: one wake, once, after a panel is dismissed.
        let added = self.handle.insert_source(Timer::from_duration(GRACE), move |_, _, jelly| {
            if let Some(app) = layer.wl_surface().client()
                && layer.alive()
                && jelly.shows_nothing(&app)
            {
                jelly.disconnect_app(&app);
            }
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("could not set a timer: {error}");
        }
    }

    /// Whether the user closed a panel of this app a moment ago.
    pub fn just_dismissed(&self, app: &Client) -> bool {
        self.dismissed.as_ref().is_some_and(|(which, at)| which == app && at.elapsed() < GRACE)
    }

    /// Whether an app has neither windows nor panels that are in use. Nobody's
    /// work may go along with a launcher.
    pub fn shows_nothing(&self, app: &Client) -> bool {
        let is_its = |surface: &WlSurface| surface.client().as_ref() == Some(app);
        let mut windows = self.windows.iter().map(|win| &win.window).chain(&self.waiting);
        let has_window =
            windows.any(|w| w.toplevel().is_some_and(|toplevel| is_its(toplevel.wl_surface())));
        let has_panel = self.screens.iter().any(|screen| {
            layer_map_for_output(&screen.output).layers().any(|l| is_its(l.wl_surface()))
        });
        !has_window && !has_panel
    }

    // ponytail: outside of a request, the library finishes this only when the
    // next message from any app arrives. The panel is off the screen already.
    pub fn disconnect_app(&mut self, app: &Client) {
        info!("a panel did not want to close, disconnecting it");
        let reason = DisconnectReason::ConnectionClosed;
        self.dh.backend_handle().kill_client(app.id(), reason);
    }

    pub fn on_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        self.press_pointer(state == ButtonState::Pressed);
        if self.lock.is_some() {
            return;
        }
        let pointer = self.pointer.clone();
        let at = pointer.current_location();
        let at = (at.x as f32, at.y as f32);
        let down = state == ButtonState::Pressed;
        if down {
            self.caps_key.click();
        }
        let mut pressed = false;
        // Under a fullscreen window the island's glass is not there to hold.
        let ids = self.islands.keys().copied();
        let covered: Vec<_> = ids.filter(|id| self.hides_panels(*id)).collect();
        for (id, island) in &mut self.islands {
            pressed |= island.press(at, down && !covered.contains(id));
        }
        let held = down.then_some([at.0, at.1]);
        for popover in &mut self.popovers {
            pressed |= popover.press(held);
        }
        if pressed {
            self.queue_redraw();
        }
        if self.picking.is_some() {
            return self.pick(state == ButtonState::Pressed);
        }
        // A click away from an open panel closes it, and goes no further.
        // The bar stays live: its icons switch the panel instead.
        if down && !pointer.is_grabbed() {
            let ours = |name: &str| {
                name == ipc::PANEL || name.starts_with(ipc::PILL) || ipc::is_beside(name)
            };
            let panel = self.exclusive_layer().filter(|layer| layer.namespace() == ipc::PANEL);
            let under = self.under(pointer.current_location()).layer;
            if let Some(panel) = panel
                && !under.is_some_and(|layer| ours(layer.namespace()))
            {
                return self.dismiss_layer(&panel);
            }
        }
        if !pointer.is_grabbed() && self.press(button, state) {
            return;
        }
        if state == ButtonState::Pressed && !pointer.is_grabbed() {
            let under = self.under(pointer.current_location());
            self.layer_focus = under.layer.filter(|layer| layer.can_receive_keyboard_focus());
            if let Some(id) = under.window {
                self.desktop.focus_window(id);
            }
            self.refresh();
        }
        let serial = SERIAL_COUNTER.next_serial();
        pointer.button(self, &ButtonEvent { button, state, serial, time });
        pointer.frame(self);
    }

    /// A pinch with three or more fingers ended: in opens the overview, out
    /// closes it.
    pub fn pinched(&mut self, scale: f64) {
        let over = self.stage.overview();
        if scale < 0.8 && !over || scale > 1.25 && over {
            self.set_overview(!over);
        }
    }

    /// The pointer pushed into the top left corner of a monitor opens or
    /// closes the overview, once until it leaves.
    fn hot_corner(&mut self, at: Point<f64, Logical>) {
        // Only a corner of the whole desktop: no monitor to its left or above.
        let open =
            |x: f64, y: f64| !self.screens.iter().any(|s| s.area().to_f64().contains((x, y)));
        let near = |reach: f64| {
            self.screens.iter().find(|screen| {
                let corner = screen.area().loc.to_f64();
                at.x - corner.x < reach
                    && at.y - corner.y < reach
                    && at.x >= corner.x
                    && at.y >= corner.y
                    && open(corner.x - 1.0, corner.y)
                    && open(corner.x, corner.y - 1.0)
            })
        };
        if near(24.0).is_none() {
            self.in_corner = false;
        } else if let Some(screen) = near(1.0).map(|screen| screen.id)
            && !std::mem::replace(&mut self.in_corner, true)
        {
            // Never while something is held, picked or played fullscreen.
            let calm = !self.pointer.is_grabbed()
                && self.lock.is_none()
                && self.drag.is_none()
                && self.picking.is_none()
                && !self.hides_panels(screen);
            if self.config.hot_corner && calm {
                self.set_overview(!self.stage.overview());
            }
        }
    }

    pub fn move_pointer(&mut self, to: Point<f64, Logical>, time: InputTime) {
        // Past a barrier of Deskflow's: it has the pointer now.
        if self.capture_crossed(self.pointer.current_location(), to) {
            return self.pointer.clone().frame(self);
        }
        let before = self.pointer.current_location();
        let location = self.clamp_to_screens(to);
        self.hot_corner(location);
        let found = self.under(location);
        // Focus follows the pointer, but never reshuffles the deck, takes
        // the keys from an open menu or launcher, or moves during a drag.
        let calm = !self.pointer.is_grabbed() && self.layer_focus.is_none();
        if calm {
            self.hover_in_overview(location);
        }
        let follow = found.window.filter(|_| calm && !self.desktop.deck_open());
        if let Some(id) = follow.filter(|id| self.desktop.focused() != Some(*id)) {
            self.desktop.focus_window(id);
            self.refresh();
        }
        let under = found.surface;
        self.under_pointer = under.clone();
        let (pointer, serial) = (self.pointer.clone(), SERIAL_COUNTER.next_serial());
        pointer.motion(self, under, &MotionEvent { location, serial, time });
        pointer.frame(self);
        self.update_constraint();
        self.drag_moved();
        // Glass held down stretches after the hand, wherever it is drawn.
        let mut pulled = false;
        if self.lock.is_none() {
            let at = (location.x as f32, location.y as f32);
            for island in self.islands.values_mut() {
                pulled |= island.pull(at);
            }
            for popover in &mut self.popovers {
                pulled |= popover.pull([at.0, at.1]);
            }
        }
        // The screen the pointer left and the one it is on; all of them while
        // something is dragged, which may be drawn on any.
        let was = self.screen_at(before).map(|s| s.id);
        let now = self.screen_at(location).map(|s| s.id);
        if pulled || self.drag.is_some() || self.drag_icon.is_some() || now.is_none() {
            self.queue_redraw();
        } else {
            self.queue_redraw_where(|screen| Some(screen) == was || Some(screen) == now);
        }
    }

    fn on_motion<B: InputBackend>(&mut self, event: &B::PointerMotionEvent) {
        let pointer = self.pointer.clone();
        let from = pointer.current_location();
        let under = self.under(from).surface;
        let (delta, delta_unaccel, time) =
            (event.delta(), event.delta_unaccel(), Event::time(event));
        let relative = RelativeMotionEvent { delta, delta_unaccel, time };
        pointer.relative_motion(self, under.clone(), &relative);

        // Games can lock the pointer in place or keep it inside.
        let mut to = from + delta;
        if let Some((surface, origin)) = &under {
            let stays = |surface: &WlSurface, at: Point<f64, Logical>| {
                self.under(at).surface.is_some_and(|(s, _)| s == *surface)
            };
            let allowed = with_pointer_constraint(surface, &pointer, |constraint| {
                let constraint = constraint.filter(|c| c.is_active())?;
                if !inside(constraint.region(), from - *origin) {
                    return None;
                }
                match &*constraint {
                    PointerConstraint::Locked(_) => Some(None),
                    PointerConstraint::Confined(confined) => Some(Some(confined.region().cloned())),
                }
            });
            match allowed {
                Some(None) => return pointer.frame(self),
                Some(Some(region)) => {
                    let ok = |at: Point<f64, Logical>| {
                        inside(region.as_ref(), at - *origin) && stays(surface, at)
                    };
                    if !ok(Point::from((to.x, from.y))) {
                        to.x = from.x;
                    }
                    if !ok(to) {
                        to.y = from.y;
                    }
                }
                None => {}
            }
        }
        self.move_pointer(to, time);
    }

    fn on_axis<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) {
        self.caps_key.click();
        let source = event.source();
        let mut frame = AxisFrame::new(Event::time(event)).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let steps = event.amount_v120(axis);
            let amount = event.amount(axis).unwrap_or_else(|| steps.unwrap_or(0.0) * 15.0 / 120.0);
            if amount != 0.0 {
                frame = frame
                    .relative_direction(axis, event.relative_direction(axis))
                    .value(axis, amount);
                if let Some(steps) = steps {
                    frame = frame.v120(axis, steps as i32);
                }
            } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                frame = frame.stop(axis);
            }
        }
        let pointer = self.pointer.clone();
        pointer.axis(self, frame);
        pointer.frame(self);
    }

    /// A test's input as if from a device, `now` in microseconds, through
    /// the same "off while typing" as [`crate::tty`] puts libinput's.
    pub fn device_input(&mut self, now: u64, touchpad: bool, input: DeviceInput) {
        let on = self.config.touchpad.disable_while_typing;
        let pad = match input {
            DeviceInput::Key { code, pressed } => {
                self.typing.key(code, pressed, now, on);
                let state = if pressed { KeyState::Pressed } else { KeyState::Released };
                // xkb counts from 8.
                let code = (code + 8).into();
                if !self.wakes_by_key(state) && !self.capture_key(code, state, InputTime::now()) {
                    self.on_key(code, state, InputTime::now());
                }
                return;
            }
            DeviceInput::Motion { dx, dy } => Pad::Motion(dx.hypot(dy)),
            DeviceInput::Button { code, pressed } => Pad::Button { code, pressed },
            DeviceInput::Scroll(_) => Pad::Scroll,
        };
        if touchpad && !self.typing.pad(pad, now) {
            return;
        }
        let time = InputTime::now();
        match input {
            DeviceInput::Motion { dx, dy } => {
                let to = self.pointer.current_location() + Point::from((dx, dy));
                self.move_pointer(to, time);
            }
            DeviceInput::Button { code, pressed } => {
                let state = if pressed { ButtonState::Pressed } else { ButtonState::Released };
                self.on_button(code, state, time);
            }
            DeviceInput::Scroll(dy) => {
                let frame = AxisFrame::new(time).source(AxisSource::Finger);
                let pointer = self.pointer.clone();
                pointer.axis(self, frame.value(Axis::Vertical, dy));
                pointer.frame(self);
            }
            DeviceInput::Key { .. } => {}
        }
    }
}

fn inside(
    region: Option<&smithay::wayland::compositor::RegionAttributes>,
    at: Point<f64, Logical>,
) -> bool {
    region.is_none_or(|region| region.contains(at.to_i32_floor()))
}
