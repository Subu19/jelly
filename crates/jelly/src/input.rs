//! Keys, pointer and what they do.

use std::time::Duration;

use jelly_core::{config::Chord, desktop::Action};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
            InputTime, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
            PointerMotionEvent,
        },
        session::Session,
    },
    desktop::{LayerSurface, Window, layer_map_for_output},
    input::{
        keyboard::{FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState, keysyms},
        pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
    },
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Resource, backend::DisconnectReason, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER},
    wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint},
};
use tracing::{info, warn};

use crate::{backend::Backend, state::Jelly};

enum Emergency {
    Quit,
    Terminal(i32),
}

/// Ways out that nothing may take away.
fn emergency(modifiers: &ModifiersState, key: Keysym) -> Option<Emergency> {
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

fn chord(modifiers: &ModifiersState, key: Keysym) -> Chord {
    Chord {
        logo: modifiers.logo,
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        key: key.raw(),
    }
}

impl Jelly {
    pub fn on_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        match event {
            InputEvent::Keyboard { event } => {
                self.on_key(event.key_code(), event.state(), Event::time(&event));
            }
            InputEvent::PointerMotion { event } => self.on_motion::<B>(&event),
            InputEvent::PointerMotionAbsolute { event } => {
                let Some(screen) = self.screens.first() else { return };
                let area = screen.area();
                let at = event.position_transformed(area.size) + area.loc.to_f64();
                self.move_pointer(at, Event::time(&event));
            }
            InputEvent::PointerButton { event } => {
                self.on_button(event.button_code(), event.state(), Event::time(&event));
            }
            InputEvent::PointerAxis { event } => self.on_axis::<B>(&event),
            _ => {}
        }
    }

    pub fn on_key(&mut self, code: Keycode, state: KeyState, time: InputTime) {
        let keyboard = self.keyboard.clone();
        self.key_repeat.key_event(&keyboard, code, state, time, Self::on_repeat);
        let serial = SERIAL_COUNTER.next_serial();
        let filter = |jelly: &mut Jelly, modifiers: &ModifiersState, key: KeysymHandle<'_>| {
            if state == KeyState::Released {
                // Apps never saw the key go down.
                let used = jelly.held.iter().any(|(held, _)| *held == code);
                jelly.held.retain(|(held, _)| *held != code);
                return if used { FilterResult::Intercept(()) } else { FilterResult::Forward };
            }
            let Some(key) = key.raw_latin_sym_or_raw_current_sym() else {
                return FilterResult::Forward;
            };
            let action = match emergency(modifiers, key) {
                Some(Emergency::Quit) => Some(Action::Quit),
                Some(Emergency::Terminal(number)) => {
                    jelly.held.push((code, None));
                    jelly.switch_terminal(number);
                    return FilterResult::Intercept(());
                }
                None => {
                    let action = jelly.config.action(chord(modifiers, key)).cloned();
                    let inhibited = jelly.inhibitor().is_some_and(|i| i.is_active());
                    action.filter(|action| !inhibited || *action == Action::Dismiss)
                }
            };
            let Some(action) = action else { return FilterResult::Forward };
            jelly.held.push((code, Some(action)));
            FilterResult::Intercept(())
        };
        let used = keyboard.input::<(), _>(self, code, state, serial, time, filter).is_some();
        if used && state == KeyState::Pressed {
            let action = self.held.last().and_then(|(_, action)| action.clone());
            match action {
                Some(Action::Dismiss) if !self.dismiss() => self.spawn(&self.config.power_menu),
                Some(Action::Dismiss) | None => {}
                Some(action) => self.act(&action),
            }
        }
    }

    fn on_repeat(&mut self, code: Keycode, time: InputTime) {
        if let Some((_, action)) = self.held.iter().find(|(held, _)| *held == code) {
            if let Some(action @ Action::Resize(_)) = action.clone() {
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
        for code in keyboard.pressed_keys() {
            self.on_key(code, KeyState::Released, InputTime::now());
        }
        self.held.clear();
    }

    fn switch_terminal(&mut self, number: i32) {
        if let Backend::Tty(tty) = &mut self.backend
            && let Err(error) = tty.session.change_vt(number)
        {
            warn!("could not switch to terminal {number}: {error}");
        }
    }

    pub fn act(&mut self, action: &Action) {
        match action {
            Action::Quit => {
                info!("quitting");
                return self.signal.stop();
            }
            Action::Terminal => return self.spawn(&self.config.terminal),
            Action::Launcher => return self.spawn(&self.config.launcher),
            Action::Spawn(command) => return self.spawn(command),
            Action::Screenshot => return self.save_screenshot(None),
            Action::Lock => return warn!("locking is not built yet"),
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
    /// told to close and would linger unseen, so they get disconnected.
    fn dismiss_layer(&mut self, layer: &LayerSurface) {
        layer.layer_surface().send_close();
        for screen in &self.screens {
            layer_map_for_output(&screen.output).unmap_layer(layer);
        }
        self.refresh();
        let layer = layer.clone();
        let grace = Timer::from_duration(Duration::from_millis(500));
        let added = self.handle.insert_source(grace, move |_, _, jelly| {
            let app = layer.wl_surface().client().filter(|_| layer.alive());
            let is_its = |w: &Window| w.toplevel().and_then(|t| t.wl_surface().client()) == app;
            let mut windows = jelly.windows.iter().map(|win| &win.window).chain(&jelly.waiting);
            // Never take someone's work along with a panel.
            if let Some(app) = &app
                && !windows.any(is_its)
            {
                info!("a panel ignored being closed, disconnecting it");
                let reason = DisconnectReason::ConnectionClosed;
                jelly.dh.backend_handle().kill_client(app.id(), reason);
            }
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("could not set a timer: {error}");
        }
    }

    fn on_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        let pointer = self.pointer.clone();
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

    fn move_pointer(&mut self, to: Point<f64, Logical>, time: InputTime) {
        let location = self.clamp_to_screens(to);
        let under = self.under(location).surface;
        self.under_pointer = under.clone();
        let (pointer, serial) = (self.pointer.clone(), SERIAL_COUNTER.next_serial());
        pointer.motion(self, under, &MotionEvent { location, serial, time });
        pointer.frame(self);
        self.update_constraint();
        self.queue_redraw();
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
}

fn inside(
    region: Option<&smithay::wayland::compositor::RegionAttributes>,
    at: Point<f64, Logical>,
) -> bool {
    region.is_none_or(|region| region.contains(at.to_i32_floor()))
}
