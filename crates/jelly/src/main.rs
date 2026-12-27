//! Jelly, a tiling Wayland session.

mod apps;
mod backend;
mod blur;
mod capture;
mod carry;
mod cast;
mod cursor;
mod eis;
mod environment;
mod handlers;
mod input;
mod ipc;
mod island;
mod label;
mod lock;
mod logind;
mod overview;
mod paint;
mod pane;
mod parts;
mod password;
mod popover;
mod regions;
mod render;
mod restart;
mod scene;
mod state;
mod supervisor;
mod trial;
mod tty;
mod wall;
mod windows;
mod x11;

use std::{
    ffi::OsStr,
    io::{IsTerminal, Write},
    mem::MaybeUninit,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use smithay::reexports::{
    calloop::{
        EventLoop, Interest, Mode, PostAction,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    rustix::{
        fs::inotify,
        io::Errno,
        process::{Signal, set_parent_process_death_signal},
    },
};
use tracing::{error, info, warn};

use crate::{
    backend::{Headless, Nested},
    state::{Jelly, Screen, read_config},
    tty::Tty,
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

const HELP: &str = "\
Jelly, a tiling Wayland session.

  jelly                 in a window, or as a session from a text terminal
  jelly session         as a session, from a text terminal
  jelly session --locked  the same, behind the lock screen: the login
                        screen of a session the system starts by itself
  jelly msg WORDS...    talks to the running session, `jelly msg` tells more

  --config FILE         instead of ~/.config/jelly/config.toml";

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub config: Option<PathBuf>,
    /// Draw on the real display.
    tty: bool,
    /// Draw into memory, at this size.
    headless: Option<(i32, i32)>,
    /// Print a byte every second as a sign of life.
    heartbeat: bool,
    /// Start behind the lock screen.
    locked: bool,
    /// Run X11 apps even without a display.
    x11: bool,
    /// Accept messages that only make sense in tests.
    pub test: bool,
    /// Time only passes when a test says so.
    pub manual_time: bool,
}

fn options(args: &[String]) -> Res<Options> {
    let base = |name, rest: &str| {
        std::env::var_os(name).filter(|dir| !dir.is_empty()).map(|dir| Path::new(&dir).join(rest))
    };
    let config = base("XDG_CONFIG_HOME", "jelly/config.toml")
        .or_else(|| base("HOME", ".config/jelly/config.toml"));
    let mut options = Options { config, ..Options::default() };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--config" => options.config = Some(std::path::absolute(value()?)?),
            "--tty" => options.tty = true,
            "--heartbeat" => options.heartbeat = true,
            "--locked" => options.locked = true,
            "--x11" => options.x11 = true,
            "--test" => options.test = true,
            "--manual-time" => options.manual_time = true,
            "--headless" => {
                let size = value()?.split_once('x').and_then(|(w, h)| {
                    let size = (w.parse().ok()?, h.parse().ok()?);
                    (size.0 > 0 && size.1 > 0).then_some(size)
                });
                options.headless = Some(size.ok_or("--headless needs a size like 1600x900")?);
            }
            _ => return Err(format!("unknown option {arg}, see jelly --help").into()),
        }
    }
    Ok(options)
}

/// Set when Jelly should be started again on its way out: the session
/// supervisor does it, with the program as it is on disk now.
pub static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,smithay=warn".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let in_desktop = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|v| std::env::var_os(v).is_some());
    let result = match args.first().map(String::as_str) {
        Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            Ok(())
        }
        Some("check-password") => return password::run(),
        Some("msg") => ipc::send(&args[1..]),
        Some("session") => return supervisor::run(&args[1..]),
        None if !in_desktop => return supervisor::run(&args),
        _ => options(&args).and_then(run),
    };
    match result {
        Ok(()) if RESTART.load(std::sync::atomic::Ordering::Relaxed) => {
            ExitCode::from(supervisor::RESTART)
        }
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            error!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Res<()> {
    let config = match options.config.as_ref().map(read_config) {
        Some(Err(error)) => {
            error!("using the default config: {error}");
            jelly_core::config::Config::parse("", state::key_number)?
        }
        Some(Ok(config)) => config,
        None => jelly_core::config::Config::parse("", state::key_number)?,
    };
    let mut event_loop = EventLoop::<Jelly>::try_new()?;
    let session = if options.tty { Some(tty::session()?) } else { None };
    let mut jelly = Jelly::new(&event_loop, options.clone(), config, "seat0")?;
    jelly.theme_apps_now();
    if options.heartbeat {
        // Without the supervisor nobody would notice a hang.
        set_parent_process_death_signal(Some(Signal::TERM))?;
        start_heartbeat(&mut jelly)?;
    }
    match (session, options.headless) {
        (Some((session, events)), _) => Tty::start(&event_loop, &mut jelly, session, events)?,
        (None, Some(size)) => Headless::start(&mut jelly, size)?,
        (None, None) => Nested::start(&event_loop, &mut jelly)?,
    }
    // Before the first picture, so nothing behind it ever shows.
    if options.locked {
        jelly.lock();
    }
    if options.tty {
        logind::start(&mut jelly);
    }
    if options.tty || options.test {
        jelly.user_active();
        jelly.watch_idle();
    }
    wall::start(&mut jelly)?;
    let _socket = ipc::listen(&mut jelly)?;
    let _eis = eis::listen(&mut jelly)?;
    if let Err(error) = watch_config(&mut jelly) {
        info!("changes to the config need a restart: {error}");
    }
    if options.headless.is_none() || options.x11 {
        x11::start(&mut jelly);
    }
    info!("ready on {}", jelly.socket.display());
    jelly.start_shell();
    if options.tty {
        environment::publish(&jelly);
    }
    if options.tty || options.test {
        jelly.config.startup.iter().for_each(|command| jelly.spawn(command));
        jelly.resume_saved();
    }
    // The first picture must not wait until something happens.
    jelly.finish_turn();
    let ended = event_loop.run(None, &mut jelly, Jelly::finish_turn);
    jelly.plain_gamma();
    x11::tidy(&jelly);
    Ok(ended?)
}

/// Signs of life stop when no monitor shows what we send it. One broken
/// monitor among others does not end the session.
fn start_heartbeat(jelly: &mut Jelly) -> Res<()> {
    let source = Timer::immediate();
    // cost: the supervisor's only sign of life from us; once a second, for as
    // long as Jelly runs, a single byte. It is how a hang gets noticed.
    let added = jelly.handle.insert_source(source, |_, _, jelly| {
        if jelly.screens.is_empty() || !jelly.screens.iter().all(Screen::is_stuck) {
            let mut out = std::io::stdout();
            let _ = out.write_all(b".").and_then(|()| out.flush());
        }
        // cost: the heartbeat, said where the source is added.
        TimeoutAction::ToDuration(Duration::from_secs(1))
    });
    added.map_err(|error| error.error)?;
    // Night light comes and goes with the clock.
    // cost: no event for the time of day; once a minute, one comparison, and
    // nothing sent unless the warmth changes.
    let added = jelly.handle.insert_source(Timer::immediate(), |_, _, jelly| {
        jelly.update_night(false);
        // cost: night light, said where the source is added.
        TimeoutAction::ToDuration(Duration::from_secs(60))
    });
    added.map_err(|error| error.error)?;
    Ok(())
}

/// Watches the folder, because editors replace the file.
fn watch_config(jelly: &mut Jelly) -> Res<()> {
    let path = jelly.options.config.clone().ok_or("no config path")?;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err("no config folder".into());
    };
    let flags = inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK;
    let watcher = inotify::init(flags)?;
    let changes = inotify::WatchFlags::CLOSE_WRITE | inotify::WatchFlags::MOVED_TO;
    inotify::add_watch(&watcher, dir, changes)?;
    let name = name.to_owned();
    let source = Generic::new(watcher, Interest::READ, Mode::Level);
    let added = jelly.handle.insert_source(source, move |_, watcher, jelly| {
        let mut space = [MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&**watcher, &mut space);
        let mut changed = false;
        loop {
            match events.next() {
                Ok(event) => {
                    let file = event.file_name().map(|name| name.to_bytes());
                    changed |= file == Some(OsStr::as_encoded_bytes(&name));
                }
                Err(Errno::AGAIN) => break,
                Err(error) => {
                    warn!("no longer watching the config: {error}");
                    return Ok(PostAction::Remove);
                }
            }
        }
        if changed {
            jelly.reload_config();
        }
        Ok(PostAction::Continue)
    });
    added.map_err(|error| error.error)?;
    Ok(())
}
