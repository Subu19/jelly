//! Runs X11 apps through `xwayland-satellite`, a separate program: if X11
//! crashes, the session goes on.

use std::{
    os::{
        fd::{AsRawFd, BorrowedFd},
        linux::net::SocketAddrExt,
        unix::{
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use smithay::reexports::{
    calloop::channel::{self, Event},
    rustix::io::{FdFlags, fcntl_setfd},
};
use tracing::{info, warn};

use crate::state::Jelly;

const PROGRAM: &str = "xwayland-satellite";
const MAX_STARTS: usize = 3;

fn file(number: u32) -> String {
    format!("/tmp/.X11-unix/X{number}")
}

/// Opens the sockets of a display, unless someone else has it. Apps can
/// connect from then on, and wait until the program answers.
fn take(number: u32) -> Option<[UnixListener; 2]> {
    let file = file(number);
    if Path::new(&format!("/tmp/.X{number}-lock")).exists() || UnixStream::connect(&file).is_ok() {
        return None;
    }
    // Some X servers have lost their file, but still listen on the name.
    let name = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&file).ok()?).ok()?;
    // Nobody listens on it, so it is left over.
    let _ = std::fs::remove_file(&file);
    Some([name, UnixListener::bind(&file).ok()?])
}

/// Removes what [`start`] left in the file system.
pub fn tidy(jelly: &Jelly) {
    let number = jelly.x11_display.as_ref().and_then(|display| display[1..].parse().ok());
    number.inspect(|number| drop(std::fs::remove_file(file(*number))));
}

// ponytail: started with the session, not when the first X11 app asks. Costs
// some memory; listen on the X11 socket ourselves if that matters.
pub fn start(jelly: &mut Jelly) {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|dir| dir.join(PROGRAM).is_file()) {
        return warn!("X11 apps will not work: {PROGRAM} is not installed");
    }
    let taken = (0..100).find_map(|number| Some((number, take(number)?)));
    let Some((number, sockets)) = taken else { return warn!("no X11 display is free") };
    let display = format!(":{number}");
    let mut command = Command::new(PROGRAM);
    command.arg(&display);
    for socket in &sockets {
        command.args(["-listenfd", &socket.as_raw_fd().to_string()]);
    }
    let inherited = sockets.each_ref().map(|socket| socket.as_raw_fd());
    // SAFETY: only calls `fcntl`, which is allowed between fork and exec. The
    // sockets stay open as long as the thread below.
    unsafe {
        command.pre_exec(move || {
            for socket in inherited {
                fcntl_setfd(BorrowedFd::borrow_raw(socket), FdFlags::empty())?;
            }
            Ok(())
        });
    }
    jelly.give_env(&mut command);
    command.stderr(Stdio::null());
    jelly.x11_display = Some(display.clone());
    info!("X11 apps use :{number}");

    let (sender, ended) = channel::channel();
    std::thread::spawn(move || {
        let _sockets = sockets;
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
