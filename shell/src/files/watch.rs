//! Folders shown are watched with inotify, so what other programs change
//! shows up without a refresh. One watch for the window; its thread sleeps
//! in `poll` and goes away once the window has.

use std::{
    collections::HashMap,
    ffi::CString,
    os::unix::ffi::OsStrExt,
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
    fd: i32,
    /// The folders watched, by inotify's number for them.
    watched: Arc<Mutex<HashMap<i32, PathBuf>>>,
}

impl Watch {
    /// The watch, and where the folders that changed come out.
    pub fn new() -> Option<(Watch, UnboundedReceiver<PathBuf>)> {
        // SAFETY: plain syscall; the flags are valid.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let watched: Arc<Mutex<HashMap<i32, PathBuf>>> = Arc::default();
        let (send, heard) = unbounded();
        let names = watched.clone();
        std::thread::Builder::new()
            .name("files-watch".into())
            .spawn(move || {
                let mut buffer = [0u8; 8192];
                loop {
                    let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                    // SAFETY: one valid pollfd.
                    unsafe { libc::poll(&mut poll, 1, 1000) };
                    if send.is_closed() {
                        break;
                    }
                    // SAFETY: reads into a buffer of the given length.
                    let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                    let mut at = 0;
                    let mut changed = Vec::new();
                    while read > 0 && at + 16 <= read as usize {
                        let wd = i32::from_ne_bytes(buffer[at..at + 4].try_into().unwrap());
                        let len = u32::from_ne_bytes(buffer[at + 12..at + 16].try_into().unwrap());
                        if !changed.contains(&wd) {
                            changed.push(wd);
                        }
                        at += 16 + len as usize;
                    }
                    let names = names.lock().unwrap();
                    for dir in changed.iter().filter_map(|wd| names.get(wd)) {
                        let _ = send.unbounded_send(dir.clone());
                    }
                }
                // SAFETY: ours, and nobody uses it any more.
                unsafe { libc::close(fd) };
            })
            .ok()?;
        Some((Watch { fd, watched }, heard))
    }

    /// Watches exactly these folders from now on. Touches the disk, so it
    /// is called off the UI thread: [`Watch::setter`].
    fn set(fd: i32, watched: &Mutex<HashMap<i32, PathBuf>>, dirs: &[PathBuf]) {
        let mut watched = watched.lock().unwrap();
        watched.retain(|&wd, dir| {
            let keep = dirs.contains(dir);
            if !keep {
                // SAFETY: a watch of ours on our descriptor.
                unsafe { libc::inotify_rm_watch(fd, wd) };
            }
            keep
        });
        for dir in dirs {
            if watched.values().any(|d| d == dir) {
                continue;
            }
            let Ok(path) = CString::new(dir.as_os_str().as_bytes()) else { continue };
            // SAFETY: a valid C string.
            let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), CHANGES) };
            if wd >= 0 {
                watched.insert(wd, dir.clone());
            }
        }
    }

    /// The work of watching `dirs`, to hand to a background thread.
    pub fn setter(&self, dirs: Vec<PathBuf>) -> impl FnOnce() + Send + 'static {
        let (fd, watched) = (self.fd, self.watched.clone());
        move || Watch::set(fd, &watched, &dirs)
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
        std::thread::sleep(Duration::from_millis(1300));
        assert!(heard.try_recv().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
