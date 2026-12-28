//! The socket behind `jelly msg`.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use jelly_core::{
    desktop::{Action, Role},
    dwindle::WindowId,
    ipc::{MonitorDetails, OutputInfo, PerfInfo, Reply, Request, WindowInfo, socket_path},
};
use smithay::{
    backend::input::{ButtonState, InputTime, KeyState},
    desktop::Window,
    reexports::calloop::{Interest, Mode, PostAction, generic::Generic},
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};
use tracing::warn;

use crate::{
    backend::{Backend, Headless},
    state::Lens,
    state::{Jelly, rect},
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// No request is longer than this.
const MAX_LINE: usize = 64 * 1024;

/// Removes the socket at the end.
pub struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn listen(jelly: &mut Jelly) -> Res<Socket> {
    let path = socket_path(&jelly.socket).ok_or("XDG_RUNTIME_DIR is not set")?;
    // The Wayland socket of this name is locked by us, so this one is stale.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let socket = Socket(path);
    std::fs::set_permissions(&socket.0, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    jelly.handle.insert_source(source, |_, listener, jelly| {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Err(error) = serve(jelly, stream) {
                    warn!("could not answer a message: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => warn!("could not accept a message: {error}"),
        }
        Ok(PostAction::Continue)
    })?;
    Ok(socket)
}

fn serve(jelly: &mut Jelly, stream: UnixStream) -> Res<()> {
    static CONNECTIONS: AtomicU64 = AtomicU64::new(0);
    let conn = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
    stream.set_nonblocking(true)?;
    let mut input = Vec::new();
    let source = Generic::new(stream, Interest::READ, Mode::Level);
    let added = jelly.handle.insert_source(source, move |_, stream, jelly| {
        let action = take_lines(jelly, stream, &mut input, conn);
        if matches!(action, PostAction::Remove) {
            // Screens it shares stop with it, and its listener goes.
            jelly.end_casts_of(conn);
            jelly.listeners.retain(|(_, _, of)| *of != conn);
        }
        Ok(action)
    });
    added.map_err(|error| error.error)?;
    Ok(())
}

/// Answers what came on a connection. `Remove`: it is over.
fn take_lines(
    jelly: &mut Jelly,
    stream: &UnixStream,
    input: &mut Vec<u8>,
    conn: u64,
) -> PostAction {
    let mut stream: &UnixStream = stream;
    let mut part = [0; 4096];
    match stream.read(&mut part) {
        Ok(0) => return PostAction::Remove,
        Ok(n) => input.extend_from_slice(&part[..n]),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
        Err(_) => return PostAction::Remove,
    }
    while let Some(end) = input.iter().position(|byte| *byte == b'\n') {
        let line: Vec<u8> = input.drain(..=end).collect();
        let reply = match serde_json::from_slice(&line) {
            // One listener per connection, however often it asks.
            Ok(Request::Subscribe) if jelly.listeners.iter().any(|(_, _, of)| *of == conn) => {
                continue;
            }
            Ok(Request::Subscribe) => {
                let Ok(mut copy) = stream.try_clone() else { return PostAction::Remove };
                let shell = jelly.options.test || jelly.is_shell_process(&copy);
                if shell {
                    jelly.greet_shell(&mut copy);
                }
                jelly.listeners.push((copy, shell, conn));
                (jelly.told, jelly.state_changed) = (None, true);
                continue;
            }
            Ok(Request::Cast { target, cursor }) => {
                let Ok(copy) = stream.try_clone() else { return PostAction::Remove };
                // The user chose what to share in the shell's dialog;
                // nobody else may start a share behind their back.
                if !jelly.options.test && !jelly.is_shell_process(&copy) {
                    Reply::Error("only Jelly's shell shares screens".into())
                } else if jelly.lock.is_some() {
                    Reply::Error("the screen is locked".into())
                } else {
                    match jelly.start_cast(target, cursor, conn, copy) {
                        // The answer comes once PipeWire has the stream.
                        Ok(()) => continue,
                        Err(error) => Reply::Error(format!("cannot share the screen: {error}")),
                    }
                }
            }
            // Where input goes is for the portal, which asked the user.
            Ok(Request::Capture(_) | Request::CaptureRelease(_))
                if !jelly.options.test && !jelly.is_shell_process(stream) =>
            {
                Reply::Error("only Jelly's shell captures input".into())
            }
            Ok(Request::Capture(barriers)) => {
                jelly.set_barriers(barriers);
                Reply::Ok
            }
            Ok(Request::CaptureRelease(at)) => {
                jelly.end_capture();
                if let Some([x, y]) = at {
                    jelly.move_pointer((x, y).into(), InputTime::now());
                }
                Reply::Ok
            }
            // Glass over a window's controls is the shell's to place.
            Ok(Request::Lenses { .. }) if !jelly.options.test && !jelly.is_jelly_app(stream) => {
                Reply::Error("only Jelly's own programs place lenses".into())
            }
            Ok(Request::Knobs(_)) if !jelly.options.test && !jelly.is_shell_process(stream) => {
                Reply::Error("only Jelly's shell places lenses".into())
            }
            Ok(request) => jelly.answer(request),
            Err(error) => Reply::Error(error.to_string()),
        };
        let Ok(mut reply) = serde_json::to_vec(&reply) else {
            return PostAction::Remove;
        };
        reply.push(b'\n');
        // Whoever does not read its replies is dropped, not waited for.
        if stream.write_all(&reply).is_err() {
            return PostAction::Remove;
        }
    }
    if input.len() > MAX_LINE { PostAction::Remove } else { PostAction::Continue }
}

/// App id and title.
pub fn names(window: &Window) -> (String, String) {
    let Some(toplevel) = window.toplevel() else { return Default::default() };
    with_states(toplevel.wl_surface(), |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let names = data.map(|data| {
            let data = data.lock().unwrap();
            (data.app_id.clone().unwrap_or_default(), data.title.clone().unwrap_or_default())
        });
        names.unwrap_or_default()
    })
}

/// More than any panel has controls.
const MOST_KNOBS: usize = 64;
/// A window's floats and the controls in motion on them: as many as a
/// panel has knobs, so a toolbar of lens buttons never loses its glass.
pub const MOST_LENSES: usize = MOST_KNOBS;

impl Jelly {
    fn answer(&mut self, request: Request) -> Reply {
        let testing = self.options.test;
        // An update that ends while locked brings the new shell all the same.
        let harmless = |action: &Action| {
            matches!(action, Action::Lock | Action::Adjust(_) | Action::ReloadShell)
        };
        if self.lock.is_some()
            && match &request {
                Request::Action(action) => !harmless(action),
                request => matches!(
                    request,
                    Request::FocusWindow(_) | Request::Thumbnails(_) | Request::TryOutputs(_)
                ),
            }
        {
            return Reply::Error("the screen is locked".into());
        }
        match request {
            Request::Action(action) => {
                self.act(&action);
                Reply::Ok
            }
            Request::Knobs(knobs) => {
                // Each is a pane of glass: a real size, and not without end.
                let fine =
                    |k: &&[f32; 5]| k.iter().all(|v| v.is_finite()) && k[2] > 0.0 && k[3] > 0.0;
                let knobs: Vec<_> = knobs.iter().filter(fine).take(MOST_KNOBS).copied().collect();
                for island in self.islands.values_mut() {
                    island.knobs = knobs.clone();
                }
                self.place_islands();
                self.queue_redraw();
                Reply::Ok
            }
            Request::Lenses { app, lenses, shown, radius, material, glow, tilt, pull, home } => {
                if let Some(home) = home.filter(|h| h.iter().all(|v| v.is_finite())) {
                    self.popover_home(&app, home);
                }
                // Each is a pane of glass: a real size, and not without end.
                let fine =
                    |l: &[f32; 4]| l.iter().all(|v| v.is_finite()) && l[2] > 0.0 && l[3] > 0.0;
                let finite = |v: &[f32], at: usize| {
                    v.get(at).copied().filter(|v| v.is_finite()).unwrap_or(0.0)
                };
                let mut old = self.lenses.remove(&app).unwrap_or_default().into_iter();
                let lenses: Vec<_> = lenses
                    .into_iter()
                    .enumerate()
                    .filter(|(_, l)| fine(l))
                    .take(MOST_LENSES)
                    .map(|(at, rect)| {
                        let shown = shown.get(at).filter(|s| s.is_finite());
                        Lens {
                            // Kept, so glass that moved is the same glass.
                            id: old
                                .next()
                                .map_or_else(smithay::backend::renderer::element::Id::new, |l| {
                                    l.id
                                }),
                            rect,
                            shown: shown.map_or(1.0, |s| s.clamp(0.0, 1.0)),
                            radius: radius.get(at).copied().filter(|r| *r >= 0.0),
                            panel: material.get(at) == Some(&1),
                            glow: finite(&glow, at).clamp(0.0, 1.0),
                            tilt: finite(&tilt, at).clamp(-0.5, 0.5),
                            // However far a shell says, a hand's reach is short.
                            pull: pull.get(at).map_or([0.0; 2], |p| {
                                p.map(|v| if v.is_finite() { v.clamp(-400.0, 400.0) } else { 0.0 })
                            }),
                        }
                    })
                    .collect();
                if !lenses.is_empty() {
                    self.lenses.insert(app, lenses);
                }
                self.queue_redraw();
                Reply::Ok
            }
            Request::Beat(beat) => {
                // Only worth a frame where the master shows, or wakes.
                let loud = beat.iter().any(|b| *b > 0.0);
                let mut moved = Vec::new();
                for (id, island) in self.islands.iter_mut() {
                    if island.centre.hear(beat) || loud && island.centre.down() {
                        moved.push(*id);
                    }
                }
                if !moved.is_empty() {
                    self.queue_redraw_where(|screen| moved.contains(&screen));
                }
                Reply::Ok
            }
            Request::Nudge => {
                let island = self.desktop.current_output().and_then(|id| self.islands.get_mut(&id));
                if let Some(island) = island {
                    island.take_in();
                    self.queue_redraw();
                }
                Reply::Ok
            }
            Request::FocusWindow(id) => {
                let id = WindowId(id);
                if self.win(id).is_none() {
                    return Reply::Error("no such window".into());
                }
                self.stage.set_overview(false);
                self.desktop.focus_window(id);
                self.refresh();
                Reply::Ok
            }
            Request::Windows => Reply::Windows(self.window_infos()),
            Request::Outputs => Reply::Outputs(self.output_infos()),
            Request::Perf => Reply::Perf(PerfInfo {
                frames: self.perf.frames,
                missed: self.perf.missed,
                refreshes: self.perf.refreshes,
                missed_moving: self.perf.missed_moving,
                stalls: self.perf.stalls,
                scanout_frames: self.tty().map_or(0, |tty| tty.scanout_frames),
                cpu_ms_p50: self.perf.cpu(0.5),
                cpu_ms_p95: self.perf.cpu(0.95),
                gpu_ms_p50: self.perf.gpu(0.5),
                gpu_ms_p95: self.perf.gpu(0.95),
                moving: self.moving,
                overview: self.stage.overview(),
                locked: self.lock.is_some(),
            }),
            Request::KeepAwake(who) => {
                let ended = who.is_empty() && !self.shell_holds.0.is_empty();
                self.shell_holds = (who, Instant::now());
                // Time counts from the end of the film.
                if ended {
                    self.last_input = Instant::now();
                }
                self.tell_awake();
                Reply::Ok
            }
            Request::Version => Reply::Version(env!("CARGO_PKG_VERSION").into()),
            Request::Screenshot(path) => {
                self.save_screenshot(path);
                Reply::Ok
            }
            Request::ScreenshotPart { monitor, part } => {
                self.screenshot_part(&monitor, part);
                Reply::Ok
            }
            Request::Thumbnails(width) => {
                self.thumbnails(width);
                Reply::Ok
            }
            Request::Key { code, pressed } if testing => {
                let state = if pressed { KeyState::Pressed } else { KeyState::Released };
                // xkb counts from 8.
                let code = (code + 8).into();
                if !self.wakes_by_key(state) && !self.capture_key(code, state, InputTime::now()) {
                    self.on_key(code, state, InputTime::now());
                }
                Reply::Ok
            }
            Request::Monitor { name, size } if testing => {
                match (size, self.screens.iter().find(|s| s.output.name() == name)) {
                    (Some(size), None) if matches!(self.backend, Backend::Headless(_)) => {
                        Headless::plug(self, &name, size);
                    }
                    (None, Some(screen)) => self.remove_screen(screen.id),
                    _ => return Reply::Error("no such change is possible".into()),
                }
                Reply::Ok
            }
            Request::Pointer { x, y } if testing => {
                self.move_pointer((x, y).into(), InputTime::now());
                Reply::Ok
            }
            Request::Button { code, pressed } if testing => {
                let state = if pressed { ButtonState::Pressed } else { ButtonState::Released };
                self.on_button(code, state, InputTime::now());
                Reply::Ok
            }
            Request::Swipe { dx, dy, ms } if testing => {
                // Time for the fingers is what the test says.
                let fingers = self.fingers.get_or_insert_default();
                let time = fingers.time() + ms * 1000;
                self.swipe_moved((dx, dy).into(), time);
                Reply::Ok
            }
            Request::Pinch(scale) if testing => {
                self.pinched(scale);
                Reply::Ok
            }
            Request::SwipeEnd { cancelled, ms } if testing => {
                let time = self.fingers.as_ref().map_or(0, |f| f.time()) + ms * 1000;
                self.swipe_ended(cancelled, time);
                Reply::Ok
            }
            Request::Selector { monitor, at } => {
                let screen = self.screens.iter().find(|s| s.output.name() == monitor);
                if let Some(island) = screen.and_then(|s| self.islands.get_mut(&s.id)) {
                    island.selector = at;
                }
                self.place_islands();
                self.queue_redraw();
                Reply::Ok
            }
            Request::Goo(count) => {
                self.goo(count);
                self.queue_redraw();
                Reply::Ok
            }
            Request::TryOutputs(settings) => {
                self.try_outputs(settings);
                Reply::Ok
            }
            Request::KeepOutputs | Request::RevertOutputs if self.trial.is_none() => {
                Reply::Error("no monitor settings are being tried".into())
            }
            Request::KeepOutputs => {
                self.end_trial(true);
                Reply::Ok
            }
            Request::RevertOutputs => {
                self.end_trial(false);
                Reply::Ok
            }
            Request::Lid(closed) if testing => {
                self.on_lid(closed);
                Reply::Ok
            }
            Request::Step(ms) if testing => {
                self.tick_trial(Duration::from_millis(ms));
                self.step(Duration::from_millis(ms));
                self.queue_redraw();
                Reply::Ok
            }
            Request::Device { ms, touchpad, input } if testing => {
                self.device_input(ms * 1000, touchpad, input);
                Reply::Ok
            }
            _ => Reply::Error("only works in test runs".into()),
        }
    }

    fn window_infos(&self) -> Vec<WindowInfo> {
        let focused = self.desktop.focused();
        let info = |win: &crate::state::Win| {
            let place = self.placements.iter().find(|p| p.window == win.id);
            let (app_id, title) = names(&win.window);
            let role = match place.map(|p| p.role) {
                Some(Role::Tile) => "tile",
                Some(Role::Float) => "float",
                Some(Role::DeckCard) => "card",
                Some(Role::StackEdge { .. } | Role::DeckEdge { .. }) => "edge",
                Some(Role::Fullscreen) => "fullscreen",
                None => "hidden",
            };
            let size = win.window.geometry().size;
            WindowInfo {
                id: win.id.0,
                app_id,
                title,
                focused: focused == Some(win.id),
                urgent: win.urgent,
                role: role.into(),
                rect: place.map(|p| [p.rect.x, p.rect.y, p.rect.w, p.rect.h]),
                size: [size.w, size.h],
                frames: win.frames,
            }
        };
        self.windows.iter().map(info).collect()
    }

    pub(crate) fn output_infos(&self) -> Vec<OutputInfo> {
        let info = |screen: &crate::state::Screen| {
            let area = rect(screen.area());
            OutputInfo {
                name: screen.output.name(),
                focused: self.desktop.current_output() == Some(screen.id),
                workspace: self.desktop.active_workspace(screen.id).unwrap_or(0),
                rect: [area.x, area.y, area.w, area.h],
                on: !self.dark,
                refresh: screen.output.current_mode().map_or(0, |mode| mode.refresh),
                covered: screen.covered,
                full_glass: self.rung(screen.id) == jelly_glass::Rung::Full,
                details: screen.details(self.is_primary(screen.id)),
            }
        };
        let off = |screen| {
            let info = info(screen);
            let details = MonitorDetails { enabled: false, ..info.details };
            OutputInfo { focused: false, on: false, details, ..info }
        };
        self.screens.iter().map(info).chain(self.off.iter().map(off)).collect()
    }
}

/// `jelly msg ...`: sends one request and prints the reply.
pub fn send(words: &[String]) -> Res<()> {
    let request = match words.first().map(String::as_str) {
        None => return Err("say what: windows, outputs, perf, version, screenshot FILE, or an action like `focus left`".into()),
        Some("windows") => Request::Windows,
        Some("outputs") => Request::Outputs,
        Some("perf") => Request::Perf,
        Some("version") => Request::Version,
        Some("goo") if words.len() == 2 => Request::Goo(words[1].parse()?),
        // Like `try-outputs '{"eDP-1": {"mode": "2560x1440@60"}}'`.
        Some("try-outputs") if words.len() == 2 => Request::TryOutputs(serde_json::from_str(&words[1])?),
        Some("keep-outputs") => Request::KeepOutputs,
        Some("revert-outputs") => Request::RevertOutputs,
        Some("screenshot") if words.len() == 2 => {
            Request::Screenshot(std::path::absolute(&words[1])?)
        }
        _ => Request::Action(words.join(" ").parse::<Action>()?),
    };
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("not inside a Wayland session")?;
    let path = socket_path(&display).ok_or("XDG_RUNTIME_DIR is not set")?;
    let mut stream = UnixStream::connect(&path)
        .map_err(|error| format!("this session is not Jelly ({}: {error})", path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = serde_json::to_vec(&request)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    match serde_json::from_str(&reply)? {
        Reply::Ok => {}
        Reply::Error(error) => return Err(error.into()),
        Reply::Windows(windows) => println!("{}", serde_json::to_string_pretty(&windows)?),
        Reply::Outputs(outputs) => println!("{}", serde_json::to_string_pretty(&outputs)?),
        Reply::Perf(perf) => println!("{}", serde_json::to_string_pretty(&perf)?),
        Reply::Version(version) => println!("{version}"),
        Reply::Cast(info) => println!("{}", serde_json::to_string_pretty(&info)?),
    }
    Ok(())
}
