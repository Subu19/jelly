//! The lock screen, and what happens when nobody is there.
//!
//! The compositor draws it itself: while it is locked nothing else is part of
//! the picture, and no key or click reaches an app.

use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use jelly_core::{desktop::Action, geom::Rect};
use smithay::{
    backend::input::{InputTime, KeyState},
    input::keyboard::{FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState, keysyms},
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{self, Event},
            timer::{TimeoutAction, Timer},
        },
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{IsAlive, SERIAL_COUNTER},
    wayland::idle_inhibit::IdleInhibitHandler,
};
use tracing::{info, warn};

use crate::{
    handlers::root_of,
    input::{Emergency, chord, emergency},
    pane::Pane,
    render::Redraw,
    state::Jelly,
};

/// Longer passwords are not taken.
const LONGEST: usize = 512;
/// The system has this long to say whether a password is right.
const ANSWER: Duration = Duration::from_secs(30);

/// What was typed. Its memory is never copied, and wiped at the end.
struct Typed(Vec<u8>);

impl Typed {
    fn new() -> Typed {
        Typed(Vec::with_capacity(LONGEST))
    }

    fn push(&mut self, letter: char) {
        let mut bytes = [0; 4];
        let bytes = letter.encode_utf8(&mut bytes).as_bytes();
        if self.0.len() + bytes.len() <= LONGEST {
            self.0.extend_from_slice(bytes);
        }
    }

    fn pop(&mut self) {
        // Up to the start of the last letter.
        while let Some(byte) = self.0.pop() {
            if byte & 0xc0 != 0x80 {
                break;
            }
        }
    }

    fn letters(&self) -> usize {
        self.0.iter().filter(|byte| *byte & 0xc0 != 0x80).count()
    }

    fn wipe(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
        self.0.clear();
    }
}

impl Drop for Typed {
    fn drop(&mut self) {
        // Letters that were taken back are still in memory.
        self.0.resize(LONGEST, 0);
        self.wipe();
    }
}

pub struct Lock {
    typed: Typed,
    checking: bool,
    /// Counts the checks, so a late answer to an old one means nothing.
    checks: u64,
    /// What the last try came to.
    pub says: String,
    pub pane: Pane,
    minute: Option<RegistrationToken>,
}

impl Lock {
    pub fn letters(&self) -> usize {
        self.typed.letters()
    }

    pub fn checking(&self) -> bool {
        self.checking
    }
}

/// Minutes since midnight, here.
pub fn minutes_now() -> u32 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let now = now as libc::time_t;
    // SAFETY: the time and the parts are ours.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        parts
    };
    (parts.tm_hour * 60 + parts.tm_min) as u32
}

/// Hours and minutes here and now, and the date.
pub fn clock() -> (String, String) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let now = now as libc::time_t;
    let write = |form: &std::ffi::CStr| {
        let mut text = [0u8; 64];
        // SAFETY: the time and the buffer are ours, and `strftime` stays
        // inside the buffer.
        let length = unsafe {
            let mut parts = std::mem::zeroed();
            libc::localtime_r(&now, &mut parts);
            libc::strftime(text.as_mut_ptr().cast(), text.len(), form.as_ptr(), &parts)
        };
        String::from_utf8_lossy(&text[..length]).into_owned()
    };
    (write(c"%H:%M"), write(c"%A, %e %B"))
}

enum Verdict {
    Right,
    Wrong(String),
}

/// Blocks until the system has an answer. The checker waits in `held`
/// meanwhile, where the timer that gives up on it can end it.
fn ask(
    checker: &PathBuf,
    args: &[&str],
    password: &Typed,
    held: &Mutex<Option<Child>>,
) -> std::io::Result<Verdict> {
    let mut child =
        Command::new(checker).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (input, output) = (child.stdin.take(), child.stdout.take());
    *held.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
    if let Some(mut input) = input {
        input.write_all(&password.0)?;
    }
    let mut said = String::new();
    if let Some(output) = output {
        output.take(4096).read_to_string(&mut said)?;
    }
    let child = held.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(mut child) = child else { return Err(std::io::ErrorKind::TimedOut.into()) };
    let status = child.wait()?;
    if status.success() {
        return Ok(Verdict::Right);
    }
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    Ok(Verdict::Wrong(last.unwrap_or("that was not it, try again").trim().to_string()))
}

impl Jelly {
    pub fn lock(&mut self) {
        if self.lock.is_some() {
            return;
        }
        info!("locking");
        // Nobody can say yes to settings on trial behind the lock.
        self.end_trial(false);
        self.release_keys();
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), InputTime::now());
        if std::mem::take(&mut self.menu_open) && !self.typing_help() {
            keyboard.unset_grab(self);
        }
        self.drag_icon = None;
        self.carry_ended(None);
        self.picking = None;
        self.opening = None;
        self.unanswered = None;
        self.lock = Some(Lock {
            typed: Typed::new(),
            checking: false,
            checks: 0,
            says: String::new(),
            pane: Pane::new(),
            minute: None,
        });
        self.next_minute();
        self.refresh();
    }

    pub fn unlock(&mut self) {
        let Some(lock) = self.lock.take() else { return };
        lock.minute.inspect(|timer| self.handle.remove(*timer));
        info!("unlocked");
        self.user_active();
        self.refresh();
    }

    /// Keeps the clock right. Timers stand still during sleep, so this is
    /// also for waking up.
    pub fn next_minute(&mut self) {
        let Some(lock) = &mut self.lock else { return };
        lock.minute.take().inspect(|timer| self.handle.remove(*timer));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let rest = Duration::from_secs(60 - now.as_secs() % 60);
        // cost: one wake a minute while locked and the screens are on.
        let timer = self.handle.insert_source(Timer::from_duration(rest), |_, _, jelly| {
            if let Some(lock) = &mut jelly.lock {
                lock.minute = None;
            }
            // Dark: nobody reads the clock; `user_active` starts it again.
            if !jelly.dark {
                jelly.queue_redraw();
                jelly.next_minute();
            }
            TimeoutAction::Drop
        });
        if let Some(lock) = &mut self.lock {
            lock.minute = timer.ok();
        }
    }

    /// All keys go here while it is locked.
    pub fn lock_key(&mut self, code: Keycode, state: KeyState, time: InputTime) {
        let (keyboard, serial) = (self.keyboard.clone(), SERIAL_COUNTER.next_serial());
        let filter = |jelly: &mut Jelly, modifiers: &ModifiersState, key: KeysymHandle<'_>| {
            jelly.held.retain(|(held, _)| *held != code);
            if state == KeyState::Pressed {
                jelly.held.push((code, None));
                jelly.lock_pressed(modifiers, &key);
            }
            FilterResult::Intercept(())
        };
        keyboard.input::<(), _>(self, code, state, serial, time, filter);
    }

    // ponytail: no dead keys. The password needs its letters on the keyboard.
    fn lock_pressed(&mut self, modifiers: &ModifiersState, key: &KeysymHandle<'_>) {
        let plain = key.raw_latin_sym_or_raw_current_sym().unwrap_or(Keysym::NoSymbol);
        if let Some(Emergency::Terminal(number)) = emergency(modifiers, plain) {
            return self.switch_terminal(number);
        }
        // Sound and light are fine, all other actions are not.
        let action = self.config.action(chord(modifiers, plain)).cloned();
        if let Some(action @ Action::Adjust(_)) = action {
            return self.act(&action);
        }
        // What comes during a check is for the next try.
        let Some(lock) = self.lock.as_mut() else { return };
        let letter = key.modified_sym();
        match letter.raw() {
            keysyms::KEY_Return | keysyms::KEY_KP_Enter if lock.checking => return,
            keysyms::KEY_Return | keysyms::KEY_KP_Enter => return self.check_password(),
            keysyms::KEY_Escape => lock.typed.wipe(),
            keysyms::KEY_BackSpace if modifiers.ctrl => lock.typed.wipe(),
            keysyms::KEY_BackSpace => lock.typed.pop(),
            keysyms::KEY_u if modifiers.ctrl => lock.typed.wipe(),
            _ if modifiers.ctrl || modifiers.alt || modifiers.logo => {}
            _ => match letter.key_char().filter(|letter| !letter.is_control()) {
                Some(letter) => {
                    lock.typed.push(letter);
                    if !lock.checking {
                        lock.says.clear();
                    }
                }
                None => return,
            },
        }
        self.place_panes();
        self.queue_redraw();
    }

    fn check_password(&mut self) {
        // Tests must not count as failures of a real account.
        let checker = std::env::var_os("JELLY_TEST_CHECKER").filter(|_| self.options.test);
        let Some(lock) = self.lock.as_mut().filter(|lock| lock.letters() > 0) else { return };
        let typed = std::mem::replace(&mut lock.typed, Typed::new());
        lock.checking = true;
        lock.checks += 1;
        lock.says = "checking".into();
        let check = lock.checks;
        let (tell, told) = channel::channel();
        let held = Arc::new(Mutex::new(None));
        let given_up = held.clone();
        std::thread::spawn(move || {
            // This name still works after the file was replaced.
            let verdict = match checker {
                Some(checker) => ask(&checker.into(), &[], &typed, &held),
                None => ask(&"/proc/self/exe".into(), &["check-password"], &typed, &held),
            };
            let _ = tell.send(verdict);
        });
        let added = self.handle.insert_source(told, move |event, _, jelly| {
            let Event::Msg(verdict) = event else { return };
            let Some(lock) = jelly.lock.as_mut().filter(|lock| lock.checks == check) else {
                return;
            };
            lock.checking = false;
            lock.says = match verdict {
                Ok(Verdict::Right) => return jelly.unlock(),
                Ok(Verdict::Wrong(why)) => jelly_core::locked_out(&why).unwrap_or(why),
                Err(error) => {
                    warn!("could not check the password: {error}");
                    format!("could not check it: {error}")
                }
            };
            jelly.place_panes();
            jelly.queue_redraw();
        });
        if let Err(error) = added
            && let Some(lock) = &mut self.lock
        {
            (lock.checking, lock.says) = (false, format!("could not check it: {error}"));
        }
        let answer = if self.options.test { Duration::from_secs(1) } else { ANSWER };
        // cost: one wake per password check: its deadline.
        let added = self.handle.insert_source(Timer::from_duration(answer), move |_, _, jelly| {
            let lock = jelly.lock.as_mut().filter(|lock| lock.checks == check && lock.checking);
            if let Some(lock) = lock {
                warn!("the check of the password hangs");
                // Not yet waited for, so not yet anyone else's pid.
                let child = given_up.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(mut child) = child {
                    let _ = child.kill();
                    // Reaped off the loop: never block it, even for a moment.
                    std::thread::spawn(move || child.wait());
                }
                // Its answer no longer counts.
                lock.checks += 1;
                (lock.checking, lock.says) = (false, "no answer, try again".into());
                jelly.queue_redraw();
            }
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("could not set a timer: {error}");
        }
        self.place_panes();
        self.queue_redraw();
    }

    /// Where the glass for the password is.
    pub fn lock_place(&self) -> Option<Rect> {
        let letters = self.lock.as_ref()?.letters();
        let current = self.desktop.current_output();
        let screen = self.screens.iter().find(|s| Some(s.id) == current)?;
        let on = screen.area();
        // It swells with every letter, up to a point.
        let w = 260.0 + letters.min(20) as f32 * 9.0;
        let x = on.loc.x as f32 + (on.size.w as f32 - w) / 2.0;
        let y = on.loc.y as f32 + (on.size.h as f32 * 0.56).round();
        Some(Rect { x, y, w, h: 56.0 })
    }

    // Nobody there

    /// Nothing can be seen: the screens are off, or locked.
    pub fn unseen(&self) -> bool {
        self.dark || self.lock.is_some()
    }

    /// Someone used a key, the pointer or the touchpad. Returns whether that
    /// only turned the screens back on.
    pub fn user_active(&mut self) -> bool {
        self.last_input = Instant::now();
        let seat = self.seat.clone();
        self.idle_state.notify_activity(&seat);
        if !std::mem::take(&mut self.dark) {
            return false;
        }
        info!("turning the screens on");
        self.backend.light_up();
        // Windows are no longer suspended; this also redraws.
        self.refresh();
        // Both rest while the screens are off.
        self.next_minute();
        self.watch_idle();
        true
    }

    pub fn go_dark(&mut self) {
        info!("turning the screens off");
        // A picture that cannot be turned off must not stay as it is.
        self.dark = self.backend.go_dark();
        if !self.dark {
            self.backend.light_up();
        }
        // Tells the windows they are suspended.
        self.refresh();
        // Nobody reports pictures that were on their way.
        for screen in &mut self.screens {
            (screen.flip_since, screen.failing_since) = (None, None);
            screen.redraw = Redraw::Queued;
        }
    }

    /// Looks again whenever the next thing could be due.
    pub fn watch_idle(&mut self) {
        self.idle_timer.take().inspect(|timer| self.handle.remove(*timer));
        let idle = &self.config.idle;
        let (dark_after, lock_after) = (idle.screen_off(), idle.lock());
        if self.keeps_awake() {
            self.last_input = Instant::now();
        }
        let passed = self.last_input.elapsed();
        if lock_after.is_some_and(|after| passed >= after) {
            self.lock();
        }
        if dark_after.is_some_and(|after| passed >= after) && !self.dark {
            self.go_dark();
        }
        // Dark, and locked if it ever locks: nothing more to do until
        // someone comes back, and `user_active` looks again then.
        if self.dark && (lock_after.is_none() || self.lock.is_some()) {
            return;
        }
        let next = [dark_after, lock_after].into_iter().flatten();
        let next = next.filter(|after| *after > passed).min().map(|after| after - passed);
        // With everything done, it is still good to look now and then.
        let next = next.or(dark_after.or(lock_after));
        let Some(next) = next else { return };
        // cost: no event for "nobody did anything for this long"; one wake
        // when the next thing is due, none once dark and locked.
        let timer = Timer::from_duration(next.max(Duration::from_millis(50)));
        let added = self.handle.insert_source(timer, |_, _, jelly| {
            jelly.idle_timer = None;
            jelly.watch_idle();
            TimeoutAction::Drop
        });
        self.idle_timer = added.ok();
    }

    /// A film plays, for example. Only counts while it can be seen.
    fn keeps_awake(&self) -> bool {
        // The shell repeats itself every few seconds while it holds.
        let told = !self.shell_holds.0.is_empty() && self.shell_holds.1.elapsed() < HELD_FOR;
        self.lock.is_none()
            && (told
                || self.awake.iter().any(|surface| {
                    let root = root_of(surface);
                    let seen = |id| self.visible.iter().any(|(_, window)| *window == id);
                    self.windows.iter().any(|win| *win.surface() == root && seen(win.id))
                }))
    }

    pub fn tell_awake(&mut self) {
        self.awake.retain(IsAlive::alive);
        let awake = self.keeps_awake();
        self.idle_state.set_is_inhibited(awake);
    }
}

/// How long the shell's word counts without being repeated.
const HELD_FOR: Duration = Duration::from_secs(60);

impl IdleInhibitHandler for Jelly {
    fn inhibit(&mut self, surface: WlSurface) {
        self.awake.push(surface);
        self.tell_awake();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.awake.retain(|known| *known != surface);
        // Time counts from the end of the film.
        self.last_input = Instant::now();
        self.tell_awake();
    }
}

#[cfg(test)]
mod tests {
    use super::Typed;

    #[test]
    fn letters_come_and_go_whole() {
        let mut typed = Typed::new();
        "aß🦀".chars().for_each(|letter| typed.push(letter));
        assert_eq!(typed.letters(), 3);
        typed.pop();
        assert_eq!(typed.0, "aß".as_bytes());
        typed.pop();
        assert_eq!(typed.0, b"a");
        typed.pop();
        typed.pop();
        assert_eq!(typed.letters(), 0);
        let place = typed.0.as_ptr();
        (0..2000).for_each(|_| typed.push('x'));
        assert_eq!((typed.letters(), typed.0.as_ptr()), (512, place), "it must not move");
    }
}
