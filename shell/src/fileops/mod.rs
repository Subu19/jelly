//! The engine under Jelly Files: copying, moving, the trash, undo, the file
//! clipboard, drives and small facts about files. No windows here: a view
//! drives it through an [`Engine`] from the UI thread and never waits on it,
//! because every job runs on threads of its own and says how it goes in
//! [`JobInfo`] updates the view polls or awaits.
//!
//! Files are copied, moved, deleted and trashed through GIO, drives come from
//! its volume monitor (GVfs adds phones and network shares), and file types
//! and apps from its shared-mime-info and desktop entries. Undo, the clash
//! questions and the queues are ours.
//!
//! Everything that touches the world outside a folder (where the trash is,
//! which places share a disk, how much space is free) comes in through a
//! [`World`], so tests run in a temporary folder and never see the real trash
//! or the real disks.

// Until the Files window uses all of it.
#![allow(dead_code)]

pub mod clip;
pub mod drives;
mod job;
pub mod kind;
pub mod open;
pub mod thumbs;
pub mod trash;
pub mod undo;
mod work;

#[cfg(test)]
mod tests;

use std::{
    ffi::CString,
    io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};

// What a view codes against; unused until the Files window is wired up.
#[allow(unused_imports)]
pub use job::{Answer, Choice, Clash, Engine, Failure, JobId, JobInfo, State, Task};
pub(crate) use work::ending_at;

type Pair = Arc<dyn Fn(&Path, &Path) -> bool + Send + Sync>;
type Look<T> = Arc<dyn Fn(&Path) -> T + Send + Sync>;

/// What the engine needs to know about the machine.
#[derive(Clone)]
pub struct World {
    /// `$XDG_DATA_HOME/Trash`.
    pub home_trash: PathBuf,
    pub uid: u32,
    /// Whether a file and a folder are on one filesystem, so a rename moves
    /// the one into the other.
    pub same_fs: Pair,
    /// Trash through GIO. Tests cannot point GIO at a trash of their own (it
    /// reads `$XDG_DATA_HOME` once per process and refuses `/tmp`), so they
    /// trash by the specification into their folders instead.
    pub gio_trash: bool,
    /// The top folder (mount point) of the filesystem a file is on, for
    /// trashing without GIO.
    pub top_dir: Look<Option<PathBuf>>,
    /// Top folders of every mounted filesystem, to find their trashes.
    pub tops: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    pub free_space: Look<Option<u64>>,
}

impl World {
    /// This machine and this user.
    pub fn real() -> World {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let data = std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty());
        let data = data.map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
        World {
            home_trash: data.join("Trash"),
            // SAFETY: getuid cannot fail.
            uid: unsafe { libc::getuid() },
            same_fs: Arc::new(|file, folder| {
                let file = std::fs::symlink_metadata(file).map(|meta| meta.dev()).ok();
                file.is_some() && file == device(folder)
            }),
            gio_trash: true,
            // GIO finds it when it trashes.
            top_dir: Arc::new(|_| None),
            tops: Arc::new(|| drives::mounts().into_iter().map(|mount| mount.point).collect()),
            free_space: Arc::new(free_space),
        }
    }
}

/// The device of a place, or of the nearest folder above it that exists.
pub(crate) fn device(path: &Path) -> Option<u64> {
    path.ancestors().find_map(|place| std::fs::metadata(place).ok()).map(|meta| meta.dev())
}

/// Another disk, or a folder from elsewhere, is mounted on `path` itself. The
/// kernel says so, whatever way the path was come by; a device number would
/// miss a folder of the same disk.
pub(crate) fn mounted_on(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: an all-zero statx is valid, and the call only writes into it.
    let mut stat: libc::statx = unsafe { std::mem::zeroed() };
    let flags = libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT;
    // SAFETY: a valid C string and a valid struct.
    let read = unsafe { libc::statx(libc::AT_FDCWD, path.as_ptr(), flags, 0, &mut stat) };
    read == 0 && stat.stx_attributes & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0
}

/// Space this user may still fill on the disk of `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    disk_space(path).map(|(_, free)| free)
}

/// Size and free space of the disk of `path`.
#[allow(clippy::unnecessary_cast)]
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is valid, and the call only writes into it.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a valid struct.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block = stat.f_frsize as u64;
    Some((stat.f_blocks as u64 * block, stat.f_bavail as u64 * block))
}

/// "1.5 GB", as a person reads it.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    if size < 10.0 {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{size:.0} {}", UNITS[unit])
    }
}

/// Renames without ever replacing what is at `to`: that fails with
/// `AlreadyExists` instead.
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let c = |path: &Path| {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    };
    let (old, new): (CString, CString) = (c(from)?, c(to)?);
    // SAFETY: two valid C strings.
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if done == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // Some filesystems (FAT, network ones) cannot promise it: look first.
        Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP) => {
            if std::fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, to)
        }
        _ => Err(error),
    }
}

/// Deletes a file or a whole folder, never following a link out of it.
pub(crate) fn remove_tree(path: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_dir() {
        for entry in std::fs::read_dir(path)? {
            remove_tree(&entry?.path())?;
        }
        std::fs::remove_dir(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// What an error says, without "(os error 13)".
pub(crate) fn say(error: &io::Error) -> String {
    let text = error.to_string();
    match text.find(" (os error") {
        Some(at) => text[..at].to_string(),
        None => text,
    }
}
