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
    config::Look,
    desktop::OutputId,
    geom::Rect,
    ipc::{DROP, Event, MonitorState, PANEL, PILL, Panel, State, WindowName},
};
use jelly_glass::{GlassElement, GlassStyle, Rung};
use smithay::{
    backend::{
        input::{InputTime, KeyState},
        renderer::element::Id,
    },
    desktop::{LayerSurface, layer_map_for_output},
    input::keyboard::{FilterResult, KeyboardTarget, Keycode, ModifiersState},
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{self, Event as ChannelEvent},
            timer::{TimeoutAction, Timer},
        },
        rustix::io::{FdFlags, fcntl_setfd},
        wayland_server::Resource,
    },
    utils::{IsAlive, Logical, Point, SERIAL_COUNTER},
};
use tracing::{info, warn};

use crate::{
    handlers::has_picture,
    ipc::names,
    paint::Shaders,
    pane::{Pane, glass, on_output, style},
    state::{ClientState, Jelly},
};

const PROGRAM: &str = "jelly-shell";
const MAX_STARTS: usize = 3;
const PANEL_RADIUS: f32 = 26.0;
/// Shapes closer than this flow into each other.
const FUSE: f32 = 16.0;
/// Keys typed before the launcher shows wait for it this long.
const PATIENCE: Duration = Duration::from_millis(500);

/// The glass of one monitor: the island, and the drops that split off it.
pub struct Island {
    id: Id,
    pane: Pane,
    /// The pill when nothing else is open.
    home: Rect,
    /// Its place now belongs to a panel.
    open: bool,
    drops: Vec<(LayerSurface, Pane)>,
}

/// The shell opens something that takes the keys.
pub struct Opening {
    keys: Vec<(Keycode, ModifiersState)>,
    timer: Option<RegistrationToken>,
}

impl Island {
    pub fn step(&mut self, dt: f32) -> bool {
        let mut moving = self.pane.step(dt);
        self.drops.retain_mut(|(layer, pane)| {
            let moves = pane.step(dt);
            moving |= moves;
            // Back in the pill, it is part of it.
            moves || layer.alive() && has_picture(layer.wl_surface())
        });
        moving
    }

    fn settle(&mut self) {
        self.pane.settle();
        self.drops.retain(|(layer, _)| layer.alive() && has_picture(layer.wl_surface()));
        self.drops.iter_mut().for_each(|(_, pane)| pane.settle());
    }

    pub fn glass(
        &self,
        shaders: &Shaders,
        look: Look,
        rung: Rung,
        corner: Point<i32, Logical>,
        scale: f32,
        covered: bool,
    ) -> Option<GlassElement> {
        // A fullscreen window covers the pill, but not what opens over it.
        let island = (!covered || self.open).then_some(&self.pane).filter(|pane| pane.shown());
        let opacity = island.map_or(1.0, Pane::opacity);
        let panes = island.into_iter().chain(self.drops.iter().map(|(_, pane)| pane));
        let shapes: Vec<_> =
            panes.take(8).map(|pane| on_output(pane.shape(), corner, scale)).collect();
        let style = GlassStyle { opacity, ..style(look, scale) };
        (!shapes.is_empty())
            .then(|| glass(shaders, self.id.clone(), shapes, FUSE * scale, style, rung))
    }
}

/// Finds the program: next to our own, else installed.
fn program(testing: bool) -> Option<PathBuf> {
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
        let mut child = match self.run_shell(&program) {
            Ok(child) => child,
            Err(error) => return warn!("could not start {}: {error}", program.display()),
        };
        let (sender, ended) = channel::channel();
        std::thread::spawn(move || {
            let _ = sender.send(child.wait().map(|status| status.to_string()));
        });
        let added = self.handle.insert_source(ended, |event, _, jelly| {
            if let ChannelEvent::Msg(how) = event {
                warn!("{PROGRAM} ended: {}", how.unwrap_or_else(|error| error.to_string()));
                jelly.start_shell();
            }
        });
        if let Err(error) = added {
            warn!("cannot watch {PROGRAM}: {error}");
        }
    }

    /// The shell gets a connection of its own, so no other program can pass
    /// as the island.
    fn run_shell(&mut self, program: &PathBuf) -> Result<Child, Box<dyn std::error::Error>> {
        let (ours, its) = UnixStream::pair()?;
        let data = ClientState { shell: true, ..ClientState::default() };
        self.dh.insert_client(ours, Arc::new(data))?;
        let mut command = Command::new(program);
        self.give_env(&mut command);
        use std::os::fd::AsRawFd;
        command.env("WAYLAND_SOCKET", its.as_raw_fd().to_string());
        // This one program inherits it.
        fcntl_setfd(&its, FdFlags::empty())?;
        Ok(command.spawn()?)
    }

    // Glass

    fn is_shell(&self, layer: &LayerSurface) -> bool {
        let client = layer.wl_surface().client();
        client.is_some_and(|c| c.get_data::<ClientState>().is_some_and(|data| data.shell))
    }

    /// How much of a surface shows while the glass below it is on its way.
    pub fn island_text(&self, output: OutputId, layer: &LayerSurface) -> f32 {
        let Some(island) = self.islands.get(&output).filter(|_| self.is_shell(layer)) else {
            return 1.0;
        };
        let name = layer.namespace();
        if name.starts_with(PILL) || name == PANEL {
            let has_it = island.open == (name == PANEL);
            return if has_it { island.pane.text() } else { 0.0 };
        }
        let mut drops = island.drops.iter();
        drops.find(|(drop, _)| drop == layer).map_or(1.0, |(_, pane)| pane.text())
    }

    /// Lets the glass follow the surfaces of the shell.
    pub fn place_islands(&mut self) {
        let (jelly, still) = (self.config.jelly, !self.animates());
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
                Island { id: Id::new(), pane, home, open: false, drops }
            });
            island.home = pill.unwrap_or(island.home);
            island.open = panel.is_some();
            let radius = if panel.is_some() { PANEL_RADIUS } else { island.home.h / 2.0 };
            island.pane.set(panel.or(pill), radius, jelly);
            for layer in map.layers().filter(shown).filter(|l| l.namespace() == DROP) {
                let Some(place) = place(layer) else { continue };
                let radius = 22f32.min(place.h / 2.0);
                let at = island.drops.iter().position(|(known, _)| known == layer);
                let at = at.unwrap_or_else(|| {
                    let mut pane = Pane::new();
                    let home = island.home;
                    let inside = Rect {
                        x: home.x + 8.0,
                        y: home.y + 4.0,
                        w: home.w - 16.0,
                        h: home.h - 8.0,
                    };
                    pane.start_from(inside, home.h / 2.0 - 4.0, jelly);
                    island.drops.push((layer.clone(), pane));
                    island.drops.len() - 1
                });
                island.drops[at].1.set(Some(place), radius, jelly);
            }
            let home = island.home;
            for (layer, pane) in &mut island.drops {
                if !layer.alive()
                    || !has_picture(layer.wl_surface())
                    || map.layer_geometry(layer).is_none()
                {
                    let inside = Rect {
                        x: home.x + 8.0,
                        y: home.y + 4.0,
                        w: home.w - 16.0,
                        h: home.h - 8.0,
                    };
                    pane.set(Some(inside), home.h / 2.0 - 4.0, jelly);
                }
            }
            if still {
                island.settle();
            }
        }
        self.islands = islands;
    }

    // Messages

    /// Whether the shell is there to open something.
    pub fn open_panel(&mut self, panel: Panel) -> bool {
        if !self.tell(&Event::Open(panel)) {
            return false;
        }
        let timer = self.handle.insert_source(Timer::from_duration(PATIENCE), |_, _, jelly| {
            if jelly.opening.take().is_some_and(|opening| !opening.keys.is_empty()) {
                warn!("the launcher took too long, dropping what was typed");
            }
            TimeoutAction::Drop
        });
        self.stop_opening();
        self.opening = Some(Opening { keys: Vec::new(), timer: timer.ok() });
        true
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
        if self.opening.is_none() || self.exclusive_layer().is_none() {
            return;
        }
        let (keyboard, seat) = (self.keyboard.clone(), self.seat.clone());
        let keys = self.stop_opening();
        let Some(to) = self.focus.clone().filter(|_| !keys.is_empty()) else { return };
        let tell = |jelly: &mut Jelly, modifiers| {
            KeyboardTarget::modifiers(&to, &seat, jelly, modifiers, SERIAL_COUNTER.next_serial());
        };
        for (code, modifiers) in keys {
            tell(self, modifiers);
            for state in [KeyState::Pressed, KeyState::Released] {
                let (serial, time) = (SERIAL_COUNTER.next_serial(), InputTime::now());
                keyboard.input::<(), _>(self, code, state, serial, time, |_, _, _| {
                    FilterResult::Forward
                });
            }
        }
        // What is down right now.
        tell(self, keyboard.modifier_state());
    }

    /// Sends an event to whoever listens. Returns whether anyone does.
    pub fn tell(&mut self, event: &Event) -> bool {
        use std::io::Write;
        let Ok(mut line) = serde_json::to_vec(event) else { return false };
        line.push(b'\n');
        // Whoever does not keep up is dropped, not waited for.
        self.listeners.retain_mut(|stream| {
            let ok = stream.write_all(&line).is_ok();
            if !ok {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            ok
        });
        !self.listeners.is_empty()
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
        };
        let name = |win: &crate::state::Win| {
            let (app_id, title) = names(&win.window);
            WindowName { id: win.id.0, app_id, title }
        };
        let state = State {
            monitors: self.screens.iter().map(monitor).collect(),
            windows: self.windows.iter().map(name).collect(),
            deck: self.desktop.deck().len(),
            accent: self.config.accent,
            terminal: self.config.terminal.clone(),
        };
        if self.told.as_ref() != Some(&state) {
            self.tell(&Event::State(state.clone()));
            self.told = Some(state);
        }
    }
}
