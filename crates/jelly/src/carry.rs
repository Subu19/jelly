//! What is dragged over the bar: the island is told of it and can hold it,
//! and the workspaces' numbers open under it.

use std::{
    io::{Read, Write},
    os::fd::OwnedFd,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use jelly_core::{
    desktop::{Action, OutputId},
    ipc::{Carried, Event as Told, PILL, WORKSPACES, picture_in},
};
use smithay::{
    desktop::{LayerSurface, layer_map_for_output},
    input::dnd::{DndAction, Source, SourceMetadata},
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{self, Event},
            timer::{TimeoutAction, Timer},
        },
        rustix::event::{PollFd, PollFlags, Timespec, poll},
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{IsAlive, Logical, Point},
};
use tracing::warn;

use crate::{regions, state::Jelly};

/// A drag rests this long on a number before its workspace opens.
const REST: Duration = Duration::from_millis(500);
/// A larger picture is not held, nor waited for longer than this.
const MOST: u64 = 40_000_000;
const PATIENCE: Duration = Duration::from_secs(10);
/// What a text is asked for as, the best first.
const TEXTS: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// A drag's source, for its grab and for us.
pub struct Shared<S>(pub Arc<S>);

impl<S: IsAlive> IsAlive for Shared<S> {
    fn alive(&self) -> bool {
        self.0.alive()
    }
}

impl<S: Source> Source for Shared<S> {
    fn is_client_local(&self, target: &dyn std::any::Any) -> bool {
        self.0.is_client_local(target)
    }

    fn metadata(&self) -> Option<SourceMetadata> {
        self.0.metadata()
    }

    fn accepted(&self, mime_type: Option<String>) {
        self.0.accepted(mime_type);
    }

    fn choose_action(&self, action: DndAction) {
        self.0.choose_action(action);
    }

    fn send(&self, mime_type: &str, fd: OwnedFd) {
        self.0.send(mime_type, fd);
    }

    fn drop_performed(&self) {
        self.0.drop_performed();
    }

    fn cancel(&self) {
        self.0.cancel();
    }

    fn finished(&self) {
        self.0.finished();
    }
}

/// A picture or a text on its way into a file of the shelf's own.
struct Caught {
    turn: u64,
    /// Whether it was let go over the island; not known while it is dragged.
    held: Option<bool>,
    /// The place in it that was, by name.
    on: Option<String>,
    /// Once read: its file, or that it could not be had.
    file: Option<Option<PathBuf>>,
}

/// An app's drag under way.
#[derive(Default)]
pub struct Carry {
    what: Option<Carried>,
    source: Option<Arc<dyn Source>>,
    /// The drag under way was asked for what it carries.
    asked: bool,
    /// Also of drags that are over, while their apps still send.
    caught: Vec<Caught>,
    turns: u64,
    /// The number it rests on, and what opens its workspace.
    rests: Option<((OutputId, u8), Option<RegistrationToken>)>,
    /// What the shell was told last.
    told: Option<Carried>,
    /// The place in the island it is over, as the shell was told.
    over: Option<String>,
}

impl Carry {
    /// Files, a picture or a text: the island comes up to the bar for it.
    pub fn calls(&self) -> bool {
        matches!(self.what, Some(Carried::Files | Carried::Picture | Carried::Text))
    }
}

impl Jelly {
    pub fn carry_began(&mut self, source: Arc<dyn Source>) {
        self.carry_ended(None);
        self.carry.what = source.metadata().map(|about| Carried::of(&about.mime_types));
        self.carry.source = Some(source);
        self.carry.over = None;
    }

    /// The drag ended, `dropped` there or, without, given up.
    pub fn carry_ended(&mut self, dropped: Option<Point<f64, Logical>>) {
        let over = dropped.is_some_and(|at| self.on_layer(at, PILL).is_some());
        (self.carry.what, self.carry.source, self.carry.asked) = (None, None, false);
        self.rests_on(None);
        // What was let go before is held whatever comes after.
        for caught in &mut self.carry.caught {
            if caught.held.is_none() {
                caught.held = Some(over);
                caught.on = self.carry.over.clone().filter(|_| over);
            }
        }
        self.keep_caught();
    }

    /// Tells the shell what is dragged now, a window as well.
    pub fn tell_carried(&mut self) {
        let window = || self.dragged_window().map(|_| Carried::Window);
        let now = self.carry.what.or_else(window);
        if self.carry.told != now {
            self.carry.told = now;
            self.tell(&Told::Dragging(now));
            self.state_changed = true;
            self.queue_redraw();
        }
    }

    /// The pointer moved, maybe with something held.
    pub fn carry_moved(&mut self, at: Point<f64, Logical>) {
        if self.carry.what.is_none() && self.dragged_window().is_none() {
            return self.rests_on(None);
        }
        self.rests_on(self.number_at(at));
        let reads = matches!(self.carry.what, Some(Carried::Picture | Carried::Text));
        if !reads {
            return;
        }
        let island = self.on_layer(at, PILL);
        if island.is_some() && !self.carry.asked {
            self.read_carried();
        }
        let over = island.and_then(|(_, surface, at)| named_at(&surface, at));
        if over != self.carry.over {
            self.carry.over = over.clone();
            self.tell(&Told::Over(over));
        }
    }

    /// The number of the bar at this place, and its monitor.
    pub fn number_at(&self, at: Point<f64, Logical>) -> Option<(OutputId, u8)> {
        let (id, surface, at) = self.on_layer(at, WORKSPACES)?;
        // The shell names them as it names the island's parts.
        Some((id, named_at(&surface, at)?.strip_prefix("workspace.")?.parse().ok()?))
    }

    /// The island is at this place.
    pub fn island_at(&self, at: Point<f64, Logical>) -> bool {
        self.on_layer(at, PILL).is_some()
    }

    /// The bar's surface called this at a place, and where on it that is.
    fn on_layer(&self, at: Point<f64, Logical>, name: &str) -> Option<Spot> {
        let screen = self.screen_at(at).filter(|screen| !self.hides_panels(screen.id))?;
        let on = at - screen.output.current_location().to_f64();
        let map = layer_map_for_output(&screen.output);
        // Any app may name its surface so: only the shell's own counts.
        let ours = |l: &&LayerSurface| l.namespace().starts_with(name) && self.is_shell(l);
        map.layers().filter(ours).find_map(|layer| {
            let place = map.layer_geometry(layer)?.to_f64();
            let inside = place.contains(on);
            inside.then(|| (screen.id, layer.wl_surface().clone(), on - place.loc))
        })
    }

    fn rests_on(&mut self, number: Option<(OutputId, u8)>) {
        if self.carry.rests.as_ref().map(|(on, _)| *on) == number {
            return;
        }
        if let Some((_, Some(timer))) = self.carry.rests.take() {
            self.handle.remove(timer);
        }
        let Some((output, workspace)) = number else { return };
        // cost: one wake, only while a drag rests on a workspace's number.
        let timer = self.handle.insert_source(Timer::from_duration(REST), move |_, _, jelly| {
            if let Some((_, timer)) = &mut jelly.carry.rests {
                *timer = None;
            }
            if let Some(window) = jelly.dragged_window() {
                // It comes along, still held by the pointer.
                if jelly.desktop.send(window, output, workspace) {
                    jelly.desktop.focus_window(window);
                    jelly.refresh();
                }
            } else if jelly.carry.what.is_some()
                && jelly.desktop.active_workspace(output) != Some(workspace)
            {
                jelly.desktop.focus_output(output);
                jelly.act(&Action::Workspace(workspace));
            }
            TimeoutAction::Drop
        });
        self.carry.rests = Some(((output, workspace), timer.ok()));
    }

    /// Asks the app for what it drags: only now that it came to the island.
    fn read_carried(&mut self) {
        let Some(source) = self.carry.source.clone().filter(|source| source.alive()) else {
            return;
        };
        let offered = source.metadata().map(|about| about.mime_types).unwrap_or_default();
        let picture = self.carry.what == Some(Carried::Picture);
        let text = || TEXTS.into_iter().find(|kind| offered.iter().any(|has| has == kind));
        let kind = if picture { picture_in(&offered) } else { text().map(|kind| (kind, "txt")) };
        // Once for each drag, also when it has nothing we can read.
        self.carry.asked = true;
        let Some((kind, end)) = kind else { return };
        let Ok((from, to)) = std::io::pipe() else { return };
        source.send(kind, to.into());
        self.carry.turns += 1;
        let turn = self.carry.turns;
        self.carry.caught.push(Caught { turn, held: None, on: None, file: None });
        // An app that dies half way ends its data as one that is done does.
        let app = self.pointer.grab_start_data().and_then(|start| start.focus);
        let app = app.and_then(|(surface, _)| surface.client());
        let (tell, done) = channel::channel::<Option<PathBuf>>();
        let added = self.handle.insert_source(done, move |event, _, jelly| {
            let Event::Msg(mut file) = event else { return };
            let gone = app.as_ref().is_some_and(|app| app.get_credentials(&jelly.dh).is_err());
            if gone && let Some(half) = file.take() {
                forget(half);
            }
            if let Some(caught) = jelly.carry.caught.iter_mut().find(|c| c.turn == turn) {
                caught.file = Some(file);
            }
            jelly.keep_caught();
        });
        if let Err(error) = added {
            self.carry.caught.retain(|caught| caught.turn != turn);
            return warn!("cannot wait for what is dragged: {error}");
        }
        // Apps may take their time, and the disk as well.
        std::thread::spawn(move || {
            let file = read(from.into(), picture).and_then(|bytes| write(&bytes, end));
            let file = file.inspect_err(|error| warn!("the island cannot hold this: {error}"));
            let _ = tell.send(file.ok());
        });
    }

    /// Hands the shell what was both read and let go over the island, and
    /// throws away what was let go elsewhere.
    fn keep_caught(&mut self) {
        let settled = |caught: &mut Caught| caught.held.is_some() && caught.file.is_some();
        let settled: Vec<Caught> = self.carry.caught.extract_if(.., settled).collect();
        for Caught { held, on, file, .. } in settled {
            match file.flatten() {
                file if held == Some(true) => {
                    if let Some(on) = on.filter(|_| file.is_some()) {
                        self.tell(&Told::CaughtOn(on));
                    }
                    self.tell(&Told::Caught(file));
                }
                Some(file) => forget(file),
                None => {}
            }
        }
    }
}

/// A monitor, a surface of the bar, and a place on it.
type Spot = (OutputId, WlSurface, Point<f64, Logical>);

/// The part of `surface` at this place on it, by its name.
fn named_at(surface: &WlSurface, at: Point<f64, Logical>) -> Option<String> {
    let on = regions::parts(surface).into_iter().find(|part| {
        let (rect, x, y) = (part.rect, at.x as f32, at.y as f32);
        (0.0..rect.w).contains(&(x - rect.x)) && (0.0..rect.h).contains(&(y - rect.y))
    })?;
    Some(on.name)
}

/// Takes away a file of ours that was not wanted after all.
fn forget(file: PathBuf) {
    std::thread::spawn(move || std::fs::remove_file(file));
}

fn read(from: OwnedFd, picture: bool) -> std::io::Result<Vec<u8>> {
    let (started, mut from) = (Instant::now(), std::fs::File::from(from));
    let (mut bytes, mut part) = (Vec::new(), vec![0; 1 << 16]);
    loop {
        let left = PATIENCE.saturating_sub(started.elapsed());
        let wait = Timespec { tv_sec: left.as_secs() as i64, tv_nsec: left.subsec_nanos().into() };
        if poll(&mut [PollFd::new(&from, PollFlags::IN)], Some(&wait))? == 0 {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        match from.read(&mut part)? {
            0 => break,
            n => bytes.extend_from_slice(&part[..n]),
        }
        if bytes.len() as u64 > MOST {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
    }
    let empty = bytes.is_empty() || !picture && bytes.iter().all(u8::is_ascii_whitespace);
    if empty { Err(std::io::ErrorKind::UnexpectedEof.into()) } else { Ok(bytes) }
}

/// Into the shelf's own folder, which the shell empties after a restart of
/// the computer. Only the user can read it.
fn write(bytes: &[u8], end: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
    let state = state.or_else(home).ok_or(std::io::ErrorKind::NotFound)?;
    let folder = state.join(jelly_core::ipc::SHELF);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&folder)?;
    let name = match end {
        "txt" => title(&String::from_utf8_lossy(bytes)),
        _ => "Picture".to_string(),
    };
    for nth in 1.. {
        let more = if nth > 1 { format!(" {nth}") } else { String::new() };
        let path = folder.join(format!("{name}{more}.{end}"));
        let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path);
        match file {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            file => return file?.write_all(bytes).map(|()| path),
        }
    }
    unreachable!("some number is free")
}

/// A text's first words, as a file may be called.
fn title(text: &str) -> String {
    let plain = |c: char| if c.is_alphanumeric() || "-_.,".contains(c) { c } else { ' ' };
    let words: String = text.chars().take(200).map(plain).collect();
    let words: Vec<&str> = words.split_whitespace().take(5).collect();
    let name: String = words.join(" ").chars().take(40).collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { "Text".into() } else { name.into() }
}

#[cfg(test)]
mod tests {
    use super::title;

    #[test]
    fn a_text_is_called_after_its_first_words() {
        assert_eq!(title("  Dear Ana, thank you for the cake!\nBill"), "Dear Ana, thank you for");
        assert_eq!(title("../../etc/passwd"), "etc passwd");
        assert_eq!(title("https://example.org/a?b"), "https example.org a b");
        assert_eq!(title("…!?"), "Text");
        assert!(title(&"ü".repeat(300)).chars().count() <= 40);
    }
}
