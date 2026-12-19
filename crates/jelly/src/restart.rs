//! Restarting Jelly as the new version after an update, with the apps that
//! were open coming back where they were. Best effort, see
//! `jelly_core::session`: each app is asked to close first, as when logging
//! out, so one with unsaved work can ask about it.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use jelly_core::{
    dwindle::WindowId,
    geom::IRect,
    ipc::Event,
    session::{self, Launch, Place, Saved},
};
use smithay::reexports::{
    calloop::timer::{TimeoutAction, Timer},
    wayland_server::Resource,
};
use tracing::{info, warn};

use crate::{
    ipc::names,
    state::{Jelly, Win},
};

/// How long apps have to close, and to ask about unsaved work.
const PATIENCE: Duration = Duration::from_secs(20);
/// Windows that open later than this go where new ones go.
const FORGET: Duration = Duration::from_secs(60);

fn session_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(session::FILE))
}

impl Jelly {
    /// Where a window is now, so the next one of its app goes there.
    pub fn place_of(&self, win: &Win) -> Place {
        let home = self.desktop.home_of(win.id);
        let output = home.and_then(|(id, ..)| self.screens.iter().find(|s| s.id == id));
        Place {
            app_id: names(&win.window).0,
            output: output.map(|screen| screen.output.name()).unwrap_or_default(),
            workspace: home.map_or(0, |(_, number, _)| number),
            float: home.and_then(|(.., rect)| rect).map(|r| [r.x, r.y, r.w, r.h]),
        }
    }

    /// Windows that open soon go to these places.
    pub fn expect(&mut self, places: Vec<Place>) {
        self.restoring.extend(places);
        // cost: one wake, once per restart: a deadline.
        let forget = Timer::from_duration(FORGET);
        let added = self.handle.insert_source(forget, |_, _, jelly| {
            jelly.restoring.clear();
            TimeoutAction::Drop
        });
        if let Err(error) = added {
            warn!("windows that come back may go anywhere: {error}");
        }
    }

    /// A window that just opened goes where its app's was before.
    pub fn put_back(&mut self, id: WindowId, app_id: &str) {
        let Some(place) = session::take(&mut self.restoring, app_id) else { return };
        let output = self.screens.iter().find(|s| s.output.name() == place.output);
        if let Some(output) = output.map(|screen| screen.id) {
            self.desktop.send(id, output, place.workspace);
        }
        if let Some([x, y, w, h]) = place.float {
            self.desktop.restore_float(id, IRect { x, y, w, h });
        }
    }

    /// What is open, and how to start it again: one command per process,
    /// as an app with many windows brings them back itself.
    fn save(&self) -> Saved {
        let mut saved = Saved::default();
        let mut started = Vec::new();
        for win in &self.windows {
            let toplevel = win.window.toplevel().expect("only Wayland windows are added");
            // Dialogs come back with their app, if it brings them.
            if toplevel.parent().is_some() {
                continue;
            }
            let place = self.place_of(win);
            let client = win.surface().client();
            let ours = self.shell_client.as_ref().map(|shell| shell.id());
            let pid = client.as_ref().and_then(|c| c.get_credentials(&self.dh).ok()).map(|c| c.pid);
            // The shell opens its own windows again, see `greet_shell`.
            if client.map(|c| c.id()) == ours || pid.is_some_and(|pid| started.contains(&pid)) {
                saved.places.push(place);
                continue;
            }
            let read =
                |what: &str| pid.and_then(|pid| std::fs::read(format!("/proc/{pid}/{what}")).ok());
            let command = read("cmdline").as_deref().and_then(session::command);
            // A sandbox's own path, as of a Flatpak, is not one to start here.
            let command =
                command.filter(|c| !Path::new(&c[0]).is_absolute() || Path::new(&c[0]).exists());
            match command {
                Some(command) => {
                    started.extend(pid);
                    let cwd =
                        pid.and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok());
                    saved.launch.push(Launch { app_id: place.app_id.clone(), command, cwd });
                }
                None => {
                    let (app_id, title) = names(&win.window);
                    let name = if app_id.is_empty() { title } else { app_id };
                    if !saved.missing.contains(&name) {
                        saved.missing.push(name);
                    }
                }
            }
            saved.places.push(place);
        }
        saved
    }

    /// Saves what is open, asks every window to close, and restarts once
    /// they all have: an editor may first ask to save, and gets its answer.
    pub fn restart(&mut self) {
        if self.restarting.is_some() {
            return;
        }
        let saved = self.save();
        let written =
            session_file().ok_or_else(|| "no XDG_RUNTIME_DIR".to_string()).and_then(|path| {
                let text = serde_json::to_vec(&saved).map_err(|error| error.to_string())?;
                std::fs::write(path, text).map_err(|error| error.to_string())
            });
        if let Err(error) = written {
            warn!("the open apps will not come back: {error}");
        }
        info!("restarting once {} windows have closed", self.windows.len());
        for win in &self.windows {
            win.window.toplevel().expect("only Wayland windows are added").send_close();
        }
        let asked = Instant::now();
        self.restarting = Some((asked, saved));
        let added =
            // cost: one wake, once per restart: a deadline.
            self.handle.insert_source(Timer::from_duration(PATIENCE), move |_, _, jelly| {
                if jelly.restarting.as_ref().is_some_and(|(when, _)| *when == asked) {
                    jelly.call_off_restart();
                }
                TimeoutAction::Drop
            });
        if let Err(error) = added {
            warn!("cannot wait for the apps: {error}");
        }
        self.restart_if_closed();
    }

    /// Whenever a window goes: the last one lets Jelly restart.
    pub fn restart_if_closed(&mut self) {
        if self.restarting.is_some() && self.windows.is_empty() {
            info!("restarting");
            crate::RESTART.store(true, Ordering::Relaxed);
            self.signal.stop();
        }
    }

    /// Some windows stayed, maybe asking about unsaved work: Jelly goes on,
    /// and what had closed opens again.
    fn call_off_restart(&mut self) {
        let Some((_, saved)) = self.restarting.take() else { return };
        if let Some(path) = session_file() {
            let _ = std::fs::remove_file(path);
        }
        let open: Vec<String> = self.windows.iter().map(|win| names(&win.window).0).collect();
        warn!("{} windows did not close, so Jelly does not restart", open.len());
        let stayed = self.windows.iter().map(|win| crate::scene::title_of(&win.window));
        let stayed = stayed.collect::<Vec<_>>().join(", ");
        let body = format!("{stayed} did not close. Close what is left, then restart again.");
        self.reopen.push(Event::Notice("Jelly did not restart".into(), body));
        self.resume(saved, &open);
    }

    /// After a restart: the apps that were open start again.
    pub fn resume_saved(&mut self) {
        let Some(path) = session_file() else { return };
        let Ok(text) = std::fs::read(&path) else { return };
        // Read once: a Jelly that crashes and starts again does not start
        // them all again.
        let _ = std::fs::remove_file(&path);
        let saved = match serde_json::from_slice::<Saved>(&text) {
            Ok(saved) => saved,
            Err(error) => return warn!("cannot read the apps to bring back: {error}"),
        };
        if !saved.missing.is_empty() {
            let body = format!("{}: open them again yourself.", saved.missing.join(", "));
            self.reopen.push(Event::Notice("Some apps did not come back".into(), body));
        }
        self.resume(saved, &[]);
    }

    /// Starts what is not open, and expects its windows. The shell hears
    /// about its own when it listens, or now if it does.
    fn resume(&mut self, saved: Saved, open: &[String]) {
        let back = |app_id: &String| !open.contains(app_id);
        // What the config starts is started by it; its windows still go back.
        let startup = &self.config.startup;
        let again = |launch: &&Launch| {
            back(&launch.app_id) && !session::started_by(&launch.command, startup)
        };
        for launch in saved.launch.iter().filter(again) {
            launch_again(self, launch);
        }
        let places: Vec<_> = saved.places.into_iter().filter(|place| back(&place.app_id)).collect();
        self.reopen.extend(places.iter().filter_map(|place| session::shell_event(&place.app_id)));
        self.expect(places);
        if self.listeners.iter().any(|(_, shell, _)| *shell) {
            for event in std::mem::take(&mut self.reopen) {
                self.tell(&event);
            }
        }
    }
}

fn launch_again(jelly: &Jelly, launch: &Launch) {
    let Some((program, args)) = launch.command.split_first() else { return };
    let mut process = Command::new(program);
    process.args(args);
    if let Some(cwd) = launch.cwd.as_ref().filter(|cwd| cwd.is_dir()) {
        process.current_dir(cwd);
    }
    jelly.give_env(&mut process);
    info!("starting {program} again");
    match process.spawn() {
        // Someone has to wait for it, or it stays as a zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(error) => warn!("could not start {program} again: {error}"),
    }
}
