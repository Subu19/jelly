//! Updating Jelly. `jelly-update` writes one line saying what it does now,
//! and holds a lock while it runs; the shell reads both, so Settings and the
//! island show the same thing however the update was started, and after the
//! shell itself starts again.

use std::{
    io::{Read, Seek, SeekFrom},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use crate::{
    link::{News, Teller},
    notices::{Icon, Notice},
    state_path,
};

/// The number of the shell's own notice about it.
pub const NOTICE: u32 = u32::MAX;
/// The notice's action that restarts Jelly.
pub const RESTART: &str = "restart";
const EVERY: Duration = Duration::from_millis(500);
/// Enough of the log's end to hold cargo's last bar.
const TAIL: u64 = 4096;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Update {
    #[default]
    Idle,
    Checking,
    /// How many parts are built, of how many, once cargo says.
    Building(Option<(u32, u32)>),
    /// Waits for the password, then copies the programs.
    Installing,
    Done,
    /// Installed, and the compositor on disk is newer than the one that
    /// runs: it starts when Jelly restarts. The shell is new already.
    Restart,
    /// Nothing new.
    Current,
    /// This many newer changes are waiting.
    Ready(u32),
    Failed(String),
}

impl Update {
    /// From the line the updater wrote, the end of its log, and whether it
    /// still holds its lock.
    pub fn read(line: &str, log: &str, running: bool) -> Update {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let update = match word {
            "checking" => Update::Checking,
            "building" => Update::Building(built(log)),
            "installing" => Update::Installing,
            "done" => Update::Done,
            "current" => Update::Current,
            "failed" => Update::Failed(rest.to_string()),
            _ => Update::Idle,
        };
        // Killed, or the computer went off: it will not go on by itself.
        if update.running() && !running {
            return Update::Failed("it stopped before the end".into());
        }
        update
    }

    pub fn running(&self) -> bool {
        matches!(self, Update::Checking | Update::Building(_) | Update::Installing)
    }

    /// Under "Update Jelly" in the settings.
    pub fn words(&self) -> String {
        match self {
            Update::Idle => "Looks for a new version and installs it".into(),
            Update::Checking => "Looking for something new…".into(),
            Update::Building(Some((done, all))) => format!("Building, {done} of {all} parts"),
            Update::Building(None) => "Building…".into(),
            Update::Installing => "Installing: Jelly asks for your password".into(),
            Update::Done => "Installed, and in use".into(),
            Update::Restart => "Restart Jelly to finish updating".into(),
            Update::Current => "Jelly is up to date".into(),
            Update::Ready(1) => "1 new change: click to update".into(),
            Update::Ready(n) => format!("{n} new changes: click to update"),
            Update::Failed(why) => format!("Did not update: {why}"),
        }
    }

    /// What the island shows, if anything.
    pub fn notice(&self) -> Option<Notice> {
        let title = match self {
            // One title while it runs, so the notice changes in place.
            _ if self.running() => "Updating Jelly",
            Update::Done => "Jelly is updated",
            Update::Restart => "Restart Jelly to finish updating",
            Update::Failed(_) => "Jelly did not update",
            _ => return None,
        };
        let progress = match self {
            Update::Building(Some((done, all))) if *all > 0 => Some((done * 100 / all) as u8),
            _ => None,
        };
        let body = match self {
            Update::Failed(why) => format!("{why}; the log is in Settings, About"),
            Update::Restart => "Open apps are asked to close, so you can save, and come back \
                                where they were."
                .into(),
            _ => self.words(),
        };
        let actions = match self {
            Update::Restart => vec![(RESTART.into(), "Restart now".into())],
            _ => Vec::new(),
        };
        Some(Notice {
            id: NOTICE,
            app: "Jelly".into(),
            title: title.into(),
            body,
            progress,
            actions,
            icon: Some(Icon::Name("system-software-update".into())),
            ..Notice::default()
        })
    }
}

/// The last `N/M` of cargo's bar, which it draws with carriage returns.
fn built(log: &str) -> Option<(u32, u32)> {
    log.rsplit(['\r', '\n']).find_map(|line| {
        let bar = line.trim_start().strip_prefix("Building [")?;
        let (_, count) = bar.split_once("] ")?;
        let (done, all) = count.split(':').next()?.split_once('/')?;
        Some((done.trim().parse().ok()?, all.trim().parse().ok()?))
    })
}

/// Whether the program behind `/proc/PID/exe` was replaced on disk, as an
/// update does: the link then names a file that is gone.
pub fn replaced(exe: &Path) -> bool {
    exe.as_os_str().as_encoded_bytes().ends_with(b" (deleted)")
}

/// What is left to do once the updater is not running: a compositor that
/// was replaced starts only when Jelly restarts. The shell never waits, it
/// was started anew by the update.
pub fn finish(update: Update, compositor_replaced: bool) -> Update {
    match update {
        Update::Done | Update::Current | Update::Idle if compositor_replaced => Update::Restart,
        update => update,
    }
}

/// The compositor is the shell's parent.
fn compositor_replaced() -> bool {
    let exe = format!("/proc/{}/exe", std::os::unix::process::parent_id());
    std::fs::read_link(exe).is_ok_and(|exe| replaced(&exe))
}

pub fn log_path() -> Option<std::path::PathBuf> {
    state_path("update.log")
}

/// How the update is now.
pub fn load() -> Update {
    let read = |name| state_path(name).and_then(|path| std::fs::read_to_string(path).ok());
    let line = read("update").unwrap_or_default();
    let log = match line.starts_with("building") {
        true => log_path().and_then(|path| tail(&path)).unwrap_or_default(),
        false => String::new(),
    };
    let running = state_path("update.lock").is_some_and(|path| held(&path));
    finish(Update::read(&line, &log, running), compositor_replaced())
}

fn tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether an updater holds the lock.
fn held(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    // SAFETY: a lock on a descriptor we own; closing the file lets it go.
    // Shared, so it never keeps an updater out for more than a moment.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) != 0 }
}

/// Tells the model whenever the update moves on, however it was started.
pub fn watch(tell: Teller, mut last: Update) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let now = load();
            if now != last {
                last = now.clone();
                if tell.unbounded_send(News::Update(now)).is_err() {
                    return;
                }
            }
        }
    });
}

/// Runs the updater, without a terminal, so it asks for the password in
/// Jelly's dialog. Its own group: it outlives the shell if need be.
pub fn start(tell: Teller) {
    std::thread::spawn(move || {
        let ran = Command::new("jelly-update")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .status();
        let now = match ran {
            Err(error) => Update::Failed(format!("jelly-update did not start: {error}")),
            Ok(_) => load(),
        };
        let _ = tell.unbounded_send(News::Update(now));
    });
}

/// Asks whether something newer is waiting, and says so only if it is.
/// `loud`: also says when there is nothing new (the button, not opening).
pub fn check(tell: Teller, loud: bool) {
    std::thread::spawn(move || {
        let said = Command::new("jelly-update")
            .arg("check")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let Ok(said) = said else { return };
        let said = String::from_utf8_lossy(&said.stdout);
        let now = match ready(&said) {
            Some(count) => Update::Ready(count),
            None if loud && said.starts_with("Jelly is up to date") => Update::Current,
            // Offline or broken: what it said before stays.
            None => return,
        };
        let _ = tell.unbounded_send(News::Update(now));
    });
}

/// How many changes `jelly-update check` says are waiting.
fn ready(said: &str) -> Option<u32> {
    said.trim().strip_prefix("A Jelly update is ready: ")?.split(' ').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_update_is_counted() {
        assert_eq!(ready("A Jelly update is ready: 4 new changes\n"), Some(4));
        assert_eq!(ready("Jelly is up to date\n"), None);
    }

    #[test]
    fn the_line_says_where_it_is() {
        assert_eq!(Update::read("", "", false), Update::Idle);
        assert_eq!(Update::read("checking\n", "", true), Update::Checking);
        assert_eq!(Update::read("installing", "", true), Update::Installing);
        assert_eq!(Update::read("done\n", "", false), Update::Done);
        assert_eq!(Update::read("current", "", false), Update::Current);
        let failed = Update::read("failed the build failed\n", "", false);
        assert_eq!(failed, Update::Failed("the build failed".into()));
        assert!(failed.notice().unwrap().body.starts_with("the build failed"));
    }

    #[test]
    fn cargo_says_how_far_the_build_is() {
        let log = "   Compiling a v1\r    Building [====>     ] 12/340: a, b\r    \
                   Building [=====>    ] 13/340: b\r   Compiling c v1\n    Building [=> ] 2/9\r";
        assert_eq!(Update::read("building", log, true), Update::Building(Some((2, 9))));
        let first = log.split("   Compiling c").next().unwrap();
        assert_eq!(built(first), Some((13, 340)));
        // Before cargo draws a bar, or with a broken one.
        assert_eq!(Update::read("building", "Updating crates.io\n", true), Update::Building(None));
        assert_eq!(built("Building [==] x/9: a"), None);
        let notice = Update::Building(Some((170, 340))).notice().unwrap();
        assert_eq!(notice.progress, Some(50));
    }

    #[test]
    fn a_new_compositor_waits_for_a_restart() {
        assert!(replaced(Path::new("/usr/local/bin/jelly (deleted)")));
        assert!(!replaced(Path::new("/usr/local/bin/jelly")));
        assert!(!replaced(Path::new("/opt/my (deleted) things/jelly")));
        // Only the shell changed, or nothing: all is in use already.
        assert_eq!(finish(Update::Done, false), Update::Done);
        assert_eq!(finish(Update::Done, true), Update::Restart);
        // Installed some other way, as by install.sh.
        assert_eq!(finish(Update::Idle, true), Update::Restart);
        // A running or failed update says so first.
        assert_eq!(finish(Update::Installing, true), Update::Installing);
        let failed = Update::Failed("the build failed".into());
        assert_eq!(finish(failed.clone(), true), failed);
        let notice = Update::Restart.notice().unwrap();
        assert_eq!(notice.id, NOTICE);
        assert_eq!(notice.actions, [(RESTART.to_string(), "Restart now".to_string())]);
        assert!(!Update::Restart.running(), "it can be started again");
    }

    #[test]
    fn a_job_without_its_lock_has_stopped() {
        let stopped = Update::Failed("it stopped before the end".into());
        assert_eq!(Update::read("building", "", false), stopped);
        assert_eq!(Update::read("checking", "", false), stopped);
        // Its end stays as it was.
        assert_eq!(Update::read("done", "", false), Update::Done);
    }

    #[test]
    fn one_notice_changes_while_it_runs() {
        let running = [Update::Checking, Update::Building(Some((1, 2))), Update::Installing];
        for update in &running {
            assert!(update.running());
            let notice = update.notice().unwrap();
            assert_eq!((notice.id, notice.title.as_str()), (NOTICE, "Updating Jelly"));
        }
        assert!(!Update::Done.running() && !Update::Failed(String::new()).running());
        assert_eq!(Update::Current.notice(), None);
        assert_eq!(Update::Idle.notice(), None);
    }
}
