//! Folders shown are watched with inotify, so what other programs change
//! shows up without a refresh. One watch for the window; its thread sleeps
//! in `poll` until a folder changes, and is woken to end when the window goes.

use std::{
    collections::HashMap,
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::PathBuf,
    sync::{Arc, Mutex},
};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};

/// What counts as a change worth reading again for. Writing a file counts
/// once it is closed, not on every block.
const CHANGES: u32 = libc::IN_CREATE
    | libc::IN_DELETE
    | libc::IN_MOVED_FROM
    | libc::IN_MOVED_TO
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF;

pub struct Watch {
    /// inotify's descriptor, closed when the last of the thread, the
    /// window and any setter still running lets go of it.
    fd: Arc<OwnedFd>,
    /// Written once when the window goes: the thread wakes and ends.
    gone: Arc<OwnedFd>,
    /// The folders watched, by inotify's number for them.
    watched: Arc<Mutex<HashMap<i32, PathBuf>>>,
}

impl Watch {
    /// The watch, and where the folders that changed come out.
    pub fn new() -> Option<(Watch, UnboundedReceiver<PathBuf>)> {
        // SAFETY: plain syscalls with valid flags; each result is checked
        // before it is owned.
        let (fd, gone) = unsafe {
            let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
            let gone = libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC);
            if fd < 0 || gone < 0 {
                for owned in [fd, gone].into_iter().filter(|fd| *fd >= 0) {
                    libc::close(owned);
                }
                return None;
            }
            (Arc::new(OwnedFd::from_raw_fd(fd)), Arc::new(OwnedFd::from_raw_fd(gone)))
        };
        let watched: Arc<Mutex<HashMap<i32, PathBuf>>> = Arc::default();
        let (send, heard) = unbounded();
        let (names, inotify, ended) = (watched.clone(), fd.clone(), gone.clone());
        std::thread::Builder::new()
            .name("files-watch".into())
            .spawn(move || {
                let mut buffer = [0u8; 8192];
                loop {
                    let mut polls = [
                        libc::pollfd { fd: inotify.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                        libc::pollfd { fd: ended.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                    ];
                    // Sleeps until a folder changes or the window goes.
                    // SAFETY: two valid pollfds.
                    unsafe { libc::poll(polls.as_mut_ptr(), 2, -1) };
                    if polls[1].revents != 0 || send.is_closed() {
                        break;
                    }
                    // SAFETY: reads into a buffer of the given length.
                    let read = unsafe {
                        libc::read(inotify.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len())
                    };
                    let mut at = 0;
                    let mut changed = Vec::new();
                    while read > 0 && at + 16 <= read as usize {
                        let word = |from: usize| [0, 1, 2, 3].map(|i| buffer[from + i]);
                        let wd = i32::from_ne_bytes(word(at));
                        let len = u32::from_ne_bytes(word(at + 12));
                        if !changed.contains(&wd) {
                            changed.push(wd);
                        }
                        at += 16 + len as usize;
                    }
                    let names = names.lock().unwrap_or_else(|e| e.into_inner());
                    for dir in changed.iter().filter_map(|wd| names.get(wd)) {
                        let _ = send.unbounded_send(dir.clone());
                    }
                }
            })
            .ok()?;
        Some((Watch { fd, gone, watched }, heard))
    }

    /// Watches exactly these folders from now on. Touches the disk, so it
    /// is called off the UI thread: [`Watch::setter`].
    fn set(fd: &OwnedFd, watched: &Mutex<HashMap<i32, PathBuf>>, dirs: &[PathBuf]) {
        let fd = fd.as_raw_fd();
        let mut watched = watched.lock().unwrap_or_else(|e| e.into_inner());
        watched.retain(|&wd, dir| {
            let keep = dirs.contains(dir);
            if !keep {
                // SAFETY: a watch of ours on our descriptor, still open.
                unsafe { libc::inotify_rm_watch(fd, wd) };
            }
            keep
        });
        for dir in dirs {
            if watched.values().any(|d| d == dir) {
                continue;
            }
            let Ok(path) = CString::new(dir.as_os_str().as_bytes()) else { continue };
            // SAFETY: a valid C string, on our descriptor, still open.
            let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), CHANGES) };
            if wd >= 0 {
                watched.insert(wd, dir.clone());
            }
        }
    }

    /// The work of watching `dirs`, to hand to a background thread.
    pub fn setter(&self, dirs: Vec<PathBuf>) -> impl FnOnce() + Send + 'static {
        let (fd, watched) = (self.fd.clone(), self.watched.clone());
        move || Watch::set(&fd, &watched, &dirs)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let one = 1u64.to_ne_bytes();
        // SAFETY: writes 8 bytes from a buffer of 8 to our eventfd.
        unsafe { libc::write(self.gone.as_raw_fd(), one.as_ptr().cast(), one.len()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;
    use std::time::{Duration, Instant};

    #[test]
    fn a_change_in_a_watched_folder_is_heard() {
        let dir = scratch("watch");
        let (watch, mut heard) = Watch::new().unwrap();
        watch.setter(vec![dir.clone()])();
        std::fs::write(dir.join("new"), "").unwrap();
        let started = Instant::now();
        let got = loop {
            if let Ok(dir) = heard.try_recv() {
                break dir;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "nothing heard");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(got, dir);
        // Not watched any more: quiet.
        watch.setter(Vec::new())();
        while heard.try_recv().is_ok() {}
        std::fs::write(dir.join("other"), "").unwrap();
        // cost: a test, waiting to hear nothing.
        std::thread::sleep(Duration::from_millis(300));
        assert!(heard.try_recv().is_err());
        // The window goes: its thread wakes at once and ends, closing the line.
        drop(watch);
        let started = Instant::now();
        // try_recv cannot tell an empty line from a closed one in this futures.
        #[allow(deprecated)]
        while !matches!(heard.try_next(), Ok(None)) {
            assert!(started.elapsed() < Duration::from_secs(1), "the thread is still there");
            // cost: a test, for at most a second.
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
