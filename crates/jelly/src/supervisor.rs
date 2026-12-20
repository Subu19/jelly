//! Runs the compositor as a child and starts it again if it crashes or
//! hangs; if it keeps doing so, ends the session, so the login screen or
//! terminal comes back.

use std::{
    io::Read,
    process::{Child, Command, ExitCode, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

use smithay::reexports::rustix::process::{Pid, Signal, kill_process};
use tracing::{error, info};

use crate::environment::Before;

/// Without a sign of life for this long, the compositor counts as hung.
const LIMIT: Duration = Duration::from_secs(10);
/// How long the compositor may take to give its first sign of life.
const START: Duration = Duration::from_secs(60);
/// The compositor ends with this to be started again, as after an update.
pub const RESTART: u8 = 75;
/// How long it may take to clean up after being told to end.
const GRACE: Duration = Duration::from_secs(2);
/// Crashes in a minute after which it is not started again: it would only
/// crash on, and the user is better off at the login screen.
const MOST_CRASHES: usize = 3;

/// Recent crashes, to tell one bad moment from a compositor that cannot run.
#[derive(Default)]
struct Crashes(Vec<Duration>);

impl Crashes {
    /// One more crash at `now`; whether to start it again.
    fn again(&mut self, now: Duration) -> bool {
        self.0.retain(|at| now.saturating_sub(*at) < Duration::from_secs(60));
        self.0.push(now);
        self.0.len() < MOST_CRASHES
    }
}

/// Times are from a clock that stops during suspend, as `Instant` does here.
struct Watchdog {
    limit: Duration,
    last: Duration,
}

impl Watchdog {
    fn new(limit: Duration) -> Self {
        Watchdog { limit, last: Duration::ZERO }
    }

    fn beat(&mut self, now: Duration) {
        self.last = now;
    }

    /// Starting up may take longer: a slow GPU compiles its shaders and
    /// every monitor is set up before the first sign of life.
    fn expired(&self, now: Duration) -> bool {
        let limit = if self.last.is_zero() { self.limit.max(START) } else { self.limit };
        now.saturating_sub(self.last) > limit
    }
}

pub fn run(args: &[String]) -> ExitCode {
    // Taken now: once an update replaces the program, ours reads "(deleted)".
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            error!("could not find myself: {error}");
            return ExitCode::FAILURE;
        }
    };
    // Asked for once, as the login screen. After a crash the session may
    // have been left alone, so it comes back locked whatever was asked.
    let asked = args.iter().any(|arg| arg == "--locked");
    let args: Vec<&String> = args.iter().filter(|arg| *arg != "--locked").collect();
    let start = |locked: bool| {
        Command::new(&program)
            .args(["--tty", "--heartbeat"])
            .args(locked.then_some("--locked"))
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
    };
    let before = Before::remember();
    let (since, mut crashes) = (Instant::now(), Crashes::default());
    let mut locked = asked;
    loop {
        let how = match start(std::mem::take(&mut locked)) {
            Ok(child) => watch(child, LIMIT),
            Err(error) => {
                error!("could not start: {error}");
                before.restore();
                return ExitCode::FAILURE;
            }
        };
        match how {
            None => info!("restarting the compositor"),
            Some(how) if how == ExitCode::SUCCESS => {
                before.restore();
                return how;
            }
            Some(_) if crashes.again(since.elapsed()) => {
                info!("starting the compositor again after a crash");
                locked = true;
            }
            Some(how) => {
                error!("it crashed {MOST_CRASHES} times in a minute, ending the session");
                before.restore();
                return how;
            }
        }
    }
}

/// Waits until the child ends, and makes it end if it goes quiet. `None`
/// if it asked to be started again.
fn watch(mut child: Child, limit: Duration) -> Option<ExitCode> {
    let (sender, beats) = mpsc::channel();
    if let Some(mut output) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut bytes = [0; 16];
            while output.read(&mut bytes).is_ok_and(|n| n > 0) && sender.send(()).is_ok() {}
        });
    }
    let started = Instant::now();
    let mut dog = Watchdog::new(limit);
    loop {
        // cost: the watchdog has to notice silence, which sends no event;
        // 5 wakes a second in a small process of its own, for the session.
        match beats.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => dog.beat(started.elapsed()),
            Err(RecvTimeoutError::Timeout) => {}
            // Its end of the pipe closed, so it has just ended.
            // cost: at most once, as it ends.
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(50)),
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Some(ExitCode::SUCCESS),
            Ok(Some(status)) if status.code() == Some(i32::from(RESTART)) => return None,
            Ok(Some(status)) => {
                error!("the compositor crashed: {status}");
                return Some(ExitCode::FAILURE);
            }
            Ok(None) => {}
            Err(error) => {
                error!("lost the compositor: {error}");
                return Some(ExitCode::FAILURE);
            }
        }
        if dog.expired(started.elapsed()) {
            error!("no sign of life for {limit:?}, ending the session");
            end(&mut child);
            return Some(ExitCode::FAILURE);
        }
    }
}

fn end(child: &mut Child) {
    if let Some(pid) = Pid::from_raw(child.id() as i32) {
        let _ = kill_process(pid, Signal::TERM);
    }
    let told = Instant::now();
    while told.elapsed() < GRACE {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        // cost: while it ends, for at most GRACE.
        std::thread::sleep(Duration::from_millis(20));
    }
    info!("it did not listen, killing it");
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn child(script: &str) -> Child {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]).stdout(Stdio::piped()).spawn().unwrap()
    }

    #[test]
    fn watchdog_expires_only_after_the_limit() {
        let mut dog = Watchdog::new(SECOND * 10);
        assert!(!dog.expired(SECOND * 60), "starting up may take a minute");
        assert!(dog.expired(SECOND * 61));
        dog.beat(SECOND * 11);
        assert!(!dog.expired(SECOND * 21));
        assert!(dog.expired(SECOND * 22));
    }

    #[test]
    fn crashes_are_started_again_until_three_in_a_minute() {
        let mut crashes = Crashes::default();
        assert!(crashes.again(SECOND));
        assert!(crashes.again(SECOND * 2));
        assert!(!crashes.again(SECOND * 3), "three in a minute");
        let mut crashes = Crashes::default();
        for minute in 1..10 {
            assert!(crashes.again(SECOND * 61 * minute), "one now and then is started again");
        }
    }

    #[test]
    fn a_crashed_child_ends_the_session() {
        let started = Instant::now();
        assert_eq!(watch(child("kill -SEGV $$"), SECOND * 10), Some(ExitCode::FAILURE));
        assert_eq!(watch(child("exit 0"), SECOND * 10), Some(ExitCode::SUCCESS));
        assert!(started.elapsed() < SECOND * 2);
    }

    #[test]
    fn a_child_that_asks_to_restart_is_started_again() {
        assert_eq!(watch(child(&format!("exit {RESTART}")), SECOND * 10), None);
    }

    #[test]
    fn a_living_child_is_left_alone() {
        let script = "for i in 1 2 3 4 5 6; do echo; sleep 0.2; done";
        assert_eq!(watch(child(script), Duration::from_millis(700)), Some(ExitCode::SUCCESS));
    }

    #[test]
    fn a_hung_child_is_killed_even_if_it_ignores_us() {
        let started = Instant::now();
        let hung = child("trap '' TERM; echo; while :; do sleep 0.1; done");
        assert_eq!(watch(hung, Duration::from_millis(500)), Some(ExitCode::FAILURE));
        assert!(started.elapsed() > GRACE && started.elapsed() < GRACE * 3);
    }
}
