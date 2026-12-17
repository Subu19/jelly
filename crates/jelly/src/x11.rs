//! Runs X11 apps through `xwayland-satellite`, a separate program: if X11
//! crashes, the session goes on.

use std::{
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use smithay::reexports::calloop::channel::{self, Event};
use tracing::{info, warn};

use crate::state::Jelly;

const PROGRAM: &str = "xwayland-satellite";
const MAX_STARTS: usize = 3;

// ponytail: started with the session, not when the first X11 app asks. Costs
// some memory; listen on the X11 socket ourselves if that matters.
pub fn start(jelly: &mut Jelly) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|dir| dir.join(PROGRAM).is_file()) {
        return warn!("X11 apps will not work: {PROGRAM} is not installed");
    }
    // Some X servers have lost their file, but still listen on the name.
    let listens = |n: &u32| {
        let name = SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{n}"));
        name.and_then(|name| UnixStream::connect_addr(&name)).is_ok()
    };
    let free = |n: &u32| {
        !Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
            && !Path::new(&format!("/tmp/.X{n}-lock")).exists()
            && !listens(n)
    };
    let Some(number) = (0..100).find(free) else { return warn!("no X11 display is free") };
    let display = format!(":{number}");
    let mut command = Command::new(PROGRAM);
    command.arg(&display);
    jelly.give_env(&mut command);
    command.stderr(Stdio::null());
    jelly.x11_display = Some(display.clone());
    info!("X11 apps use :{number}");

    let (sender, ended) = channel::channel();
    std::thread::spawn(move || {
        let mut starts: Vec<Instant> = Vec::new();
        loop {
            starts.retain(|start| start.elapsed() < Duration::from_secs(60));
            if starts.len() >= MAX_STARTS {
                let _ = sender.send(format!("{PROGRAM} keeps crashing"));
                return;
            }
            starts.push(Instant::now());
            if let Err(error) = command.spawn().and_then(|mut child| child.wait()) {
                let _ = sender.send(format!("{PROGRAM} does not start: {error}"));
                return;
            }
        }
    });
    let added = jelly.handle.insert_source(ended, |event, _, jelly| {
        if let Event::Msg(reason) = event {
            warn!("X11 apps stop working: {reason}");
            jelly.x11_display = None;
        }
    });
    if let Err(error) = added {
        warn!("cannot watch {PROGRAM}: {error}");
    }
}
