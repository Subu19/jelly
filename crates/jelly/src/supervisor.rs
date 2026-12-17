//! Runs the compositor as a child and ends the session if it crashes or
//! hangs, so the login screen or terminal comes back.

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
/// How long it may take to clean up after being told to end.
const GRACE: Duration = Duration::from_secs(2);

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

    fn expired(&self, now: Duration) -> bool {
        now.saturating_sub(self.last) > self.limit
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let start = || {
        Command::new(std::env::current_exe()?)
            .args(["--tty", "--heartbeat"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
    };
    let before = Before::remember();
    match start() {
        Ok(child) => {
            let how = watch(child, LIMIT);
            before.restore();
            how
        }
        Err(error) => {
            error!("could not start: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Waits until the child ends, and makes it end if it goes quiet.
fn watch(mut child: Child, limit: Duration) -> ExitCode {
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
        match beats.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => dog.beat(started.elapsed()),
            Err(RecvTimeoutError::Timeout) => {}
            // Its end of the pipe closed, so it has just ended.
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(50)),
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return ExitCode::SUCCESS,
            Ok(Some(status)) => {
                error!("the compositor crashed: {status}");
                return ExitCode::FAILURE;
            }
            Ok(None) => {}
            Err(error) => {
                error!("lost the compositor: {error}");
                return ExitCode::FAILURE;
            }
        }
        if dog.expired(started.elapsed()) {
            error!("no sign of life for {limit:?}, ending the session");
            end(&mut child);
            return ExitCode::FAILURE;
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
        assert!(!dog.expired(SECOND * 10));
        assert!(dog.expired(SECOND * 11));
        dog.beat(SECOND * 11);
        assert!(!dog.expired(SECOND * 21));
        assert!(dog.expired(SECOND * 22));
    }

    #[test]
    fn a_crashed_child_ends_the_session() {
        let started = Instant::now();
        assert_eq!(watch(child("kill -SEGV $$"), SECOND * 10), ExitCode::FAILURE);
        assert_eq!(watch(child("exit 0"), SECOND * 10), ExitCode::SUCCESS);
        assert!(started.elapsed() < SECOND * 2);
    }

    #[test]
    fn a_living_child_is_left_alone() {
        let script = "for i in 1 2 3 4 5 6; do echo; sleep 0.2; done";
        assert_eq!(watch(child(script), Duration::from_millis(700)), ExitCode::SUCCESS);
    }

    #[test]
    fn a_hung_child_is_killed_even_if_it_ignores_us() {
        let started = Instant::now();
        let hung = child("trap '' TERM; echo; while :; do sleep 0.1; done");
        assert_eq!(watch(hung, Duration::from_millis(500)), ExitCode::FAILURE);
        assert!(started.elapsed() > GRACE && started.elapsed() < GRACE * 3);
    }
}
