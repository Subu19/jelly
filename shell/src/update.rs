//! Updating Jelly. `jelly-update` writes one line saying what it does now,
//! and holds a lock while it runs; the shell reads both, so Settings and the
//! island show the same thing however the update was started, and after the
//! shell itself starts again.

use std::{
    ffi::CString,
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, process::CommandExt},
    },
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
/// How long a burst of writes is let settle before a look.
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Update {
    #[default]
    Idle,
    Checking,
    Downloading,
    /// Waits for the password, then copies the programs.
    Installing,
    Done,
    /// Installed, and the compositor on disk is newer than the one that
    /// runs: it starts when Jelly restarts. The shell is new already.
    Restart,
    /// Nothing new.
    Current,
    /// This newer version is waiting.
    Ready(String),
    Failed(String),
}

impl Update {
    /// From the line the updater wrote, and whether it still holds its lock.
    pub fn read(line: &str, running: bool) -> Update {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let update = match word {
            "checking" => Update::Checking,
            "downloading" => Update::Downloading,
            "installing" => Update::Installing,
            "done" => Update::Done,
            "current" => Update::Current,
            "failed" => Update::Failed(rest.to_string()),
            _ => Update::Idle,
        };
        // Killed, or the computer went off: it will not go on by itself.
        if update.running() && !running {
            return Update::Failed("it stopped before the end: try again".into());
        }
        update
    }

    pub fn running(&self) -> bool {
        matches!(self, Update::Checking | Update::Downloading | Update::Installing)
    }

    /// Under "Update Jelly" in the settings.
    pub fn words(&self) -> String {
        match self {
            Update::Idle => "Looks for a new version and installs it".into(),
            Update::Checking => "Looking for something new…".into(),
            Update::Downloading => "Downloading…".into(),
            Update::Installing => "Installing: Jelly asks for your password".into(),
            Update::Done => "Installed, and in use".into(),
            Update::Restart => "Restart Jelly to finish updating".into(),
            Update::Current => "Jelly is up to date".into(),
            Update::Ready(version) => format!("{version} is out: click to update"),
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
            actions,
            icon: Some(Icon::Name("system-software-update".into())),
            ..Notice::default()
        })
    }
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
    let running = state_path("update.lock").is_some_and(|path| held(&path));
    finish(Update::read(&line, running), compositor_replaced())
}

/// Whether an updater holds the lock.
fn held(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    // SAFETY: a lock on a descriptor we own; closing the file lets it go.
    // Shared, so it never keeps an updater out for more than a moment.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) != 0 }
}

/// Tells the model whenever the update moves on, however it was started.
/// Sleeps in inotify on the state folder until the updater writes its line
/// or its log, or lets go of its lock (also when killed): nothing runs
/// while no update does.
pub fn watch(tell: Teller, mut last: Update) {
    let Some(dir) = state_path("") else { return };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(dir) = CString::new(dir.as_os_str().as_bytes()) else { return };
    std::thread::spawn(move || {
        // SAFETY: plain syscalls on a descriptor of our own and a C string.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        // Not opening or reading: load() does both, and would wake itself.
        let changes = libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_MODIFY;
        if fd < 0 || unsafe { libc::inotify_add_watch(fd, dir.as_ptr(), changes) } < 0 {
            return;
        }
        let mut events = [0u8; 4096];
        loop {
            let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd; waits for as long as it takes.
            if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
                continue;
            }
            // Only while an updater writes; while none runs it sleeps in poll.
            // cost: one look per burst of writes, at most about 3 a second.
            std::thread::sleep(SETTLE);
            let mut ours = false;
            loop {
                // SAFETY: reads into a buffer of the given length.
                let read = unsafe { libc::read(fd, events.as_mut_ptr().cast(), events.len()) };
                if read <= 0 {
                    break;
                }
                ours |= names(&events[..read as usize])
                    .any(|name| matches!(name, b"update" | b"update.lock" | b"installed"));
            }
            let now = if ours { load() } else { continue };
            if now != last {
                last = now.clone();
                if tell.unbounded_send(News::Update(now)).is_err() {
                    break;
                }
            }
        }
        // SAFETY: ours, and nobody uses it any more.
        unsafe { libc::close(fd) };
    });
}

/// The names in a buffer of inotify events.
fn names(events: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let head = events.get(at..at + 16)?;
        let len = u32::from_ne_bytes(head[12..16].try_into().ok()?) as usize;
        let name = events.get(at + 16..at + 16 + len)?;
        at += 16 + len;
        // Padded with zeros to a whole number of words.
        Some(name.split(|b| *b == 0).next().unwrap_or_default())
    })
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
            Some(version) => Update::Ready(version),
            None if loud && said.starts_with("Jelly is up to date") => Update::Current,
            // Offline or broken: what it said before stays.
            None => return,
        };
        let _ = tell.unbounded_send(News::Update(now));
    });
}

/// The version `jelly-update check` says is waiting.
fn ready(said: &str) -> Option<String> {
    said.trim().strip_prefix("A Jelly update is ready: ").map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_version_is_named() {
        assert_eq!(ready("A Jelly update is ready: v1.2.0\n").as_deref(), Some("v1.2.0"));
        assert_eq!(ready("Jelly is up to date\n"), None);
    }

    #[test]
    fn the_line_says_where_it_is() {
        assert_eq!(Update::read("", false), Update::Idle);
        assert_eq!(Update::read("checking\n", true), Update::Checking);
        assert_eq!(Update::read("installing", true), Update::Installing);
        assert_eq!(Update::read("done\n", false), Update::Done);
        assert_eq!(Update::read("current", false), Update::Current);
        let failed = Update::read("failed the build failed\n", false);
        assert_eq!(failed, Update::Failed("the build failed".into()));
        assert!(failed.notice().unwrap().body.starts_with("the build failed"));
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
        let stopped = Update::Failed("it stopped before the end: try again".into());
        assert_eq!(Update::read("downloading", false), stopped);
        assert_eq!(Update::read("checking", false), stopped);
        // Its end stays as it was.
        assert_eq!(Update::read("done", false), Update::Done);
    }

    #[test]
    fn one_notice_changes_while_it_runs() {
        let running = [Update::Checking, Update::Downloading, Update::Installing];
        for update in &running {
            assert!(update.running());
            let notice = update.notice().unwrap();
            assert_eq!((notice.id, notice.title.as_str()), (NOTICE, "Updating Jelly"));
        }
        assert!(!Update::Done.running() && !Update::Failed(String::new()).running());
        assert_eq!(Update::Current.notice(), None);
        assert_eq!(Update::Idle.notice(), None);
    }

    #[test]
    fn inotify_names_are_read_without_their_padding() {
        let event = |name: &[u8]| {
            let len = name.len().div_ceil(16) * 16;
            let mut bytes = vec![0u8; 16 + len];
            bytes[12..16].copy_from_slice(&(len as u32).to_ne_bytes());
            bytes[16..16 + name.len()].copy_from_slice(name);
            bytes
        };
        let events = [event(b"update.log"), event(b"apps.json")].concat();
        let read: Vec<&[u8]> = names(&events).collect();
        assert_eq!(read, [&b"update.log"[..], b"apps.json"]);
        assert_eq!(names(&events[..20]).count(), 0, "a cut event is not read");
    }
}
