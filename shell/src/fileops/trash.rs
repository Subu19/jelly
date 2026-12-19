//! The trash, as the freedesktop.org Trash specification has it, so files
//! trashed here show in every other file manager's trash and back. The home
//! trash is `$XDG_DATA_HOME/Trash`; a file on another disk goes to that
//! disk's `.Trash/$uid` (when an administrator made `.Trash` safe) or
//! `.Trash-$uid`. A file that cannot be trashed stays; it is never deleted
//! instead.
//!
//! GIO does the trashing. It does not say where a file went, so it is found
//! after by where it came from. Reading the trash, putting back and emptying
//! work on the same folders directly.
// shortcut: lists the trash folders rather than `trash:///`, which needs GVfs
// and reads the same folders; upgrade if the trash must show items GVfs adds.

use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

use gio::prelude::*;

use super::{World, clip, rename_new, say};

/// Something in a trash.
#[derive(Clone, Debug, PartialEq)]
pub struct TrashItem {
    /// Where it was, and where restoring puts it.
    pub original: PathBuf,
    /// When, in local time: "2026-12-18T09:30:00".
    pub deleted: String,
    /// Bytes, all of a folder's.
    pub size: u64,
    pub dir: bool,
    /// The file in the trash's `files`, and its `.trashinfo`.
    pub file: PathBuf,
    pub info: PathBuf,
}

impl TrashItem {
    pub fn name(&self) -> OsString {
        self.original.file_name().unwrap_or_default().to_os_string()
    }
}

/// A trash folder, and the top folder its paths are relative to (none for
/// the home trash, whose paths are absolute).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub dir: PathBuf,
    pub top: Option<PathBuf>,
}

fn make_dir(path: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        made => made,
    }
}

/// A real folder (not a link to one) of this user.
fn own_dir(path: &Path, uid: u32) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
}

/// `$topdir/.Trash`, if an administrator made it as the specification asks:
/// a real folder with the sticky bit.
fn shared_trash_ok(top: &Path) -> bool {
    fs::symlink_metadata(top.join(".Trash"))
        .is_ok_and(|meta| meta.is_dir() && meta.permissions().mode() & 0o1000 != 0)
}

/// The trash for a file on another disk than home, made if it is missing.
fn top_trash(top: &Path, uid: u32) -> Result<PathBuf, String> {
    if shared_trash_ok(top) {
        let dir = top.join(".Trash").join(uid.to_string());
        if make_dir(&dir).is_ok() && own_dir(&dir, uid) {
            return Ok(dir);
        }
    }
    let dir = top.join(format!(".Trash-{uid}"));
    match make_dir(&dir) {
        Ok(()) if own_dir(&dir, uid) => Ok(dir),
        Ok(()) => Err(format!("{} is not a safe trash", dir.display())),
        Err(error) => Err(format!("This drive has no trash: {}", say(&error))),
    }
}

/// The trash a file goes to, and how its path is written there.
fn choose(world: &World, path: &Path) -> Result<(PathBuf, PathBuf), String> {
    if (world.same_fs)(path, &world.home_trash) {
        let parent = world.home_trash.parent().unwrap_or(&world.home_trash);
        fs::create_dir_all(parent).map_err(|error| say(&error))?;
        make_dir(&world.home_trash).map_err(|error| say(&error))?;
        return Ok((world.home_trash.clone(), path.to_path_buf()));
    }
    let top = (world.top_dir)(path).ok_or("This drive has no trash")?;
    let relative = path.strip_prefix(&top).map_err(|_| "This drive has no trash")?;
    Ok((top_trash(&top, world.uid)?, relative.to_path_buf()))
}

/// The contents of a `.trashinfo` file.
pub fn info_text(path: &Path, deleted: &str) -> String {
    format!("[Trash Info]\nPath={}\nDeletionDate={deleted}\n", clip::escape(path))
}

/// The path (still escaped) and date from a `.trashinfo` file.
pub fn parse_info(text: &str) -> Option<(PathBuf, String)> {
    let mut lines = text.lines().map(str::trim).skip_while(|line| *line != "[Trash Info]");
    lines.next()?;
    let (mut path, mut date) = (None, String::new());
    for line in lines.take_while(|line| !line.starts_with('[')) {
        if let Some(value) = line.strip_prefix("Path=") {
            path = clip::unescape(value);
        } else if let Some(value) = line.strip_prefix("DeletionDate=") {
            date = value.to_string();
        }
    }
    Some((path?, date))
}

/// Moves one file or folder to its trash: what undo needs, if it is known.
pub fn trash(world: &World, path: &Path) -> Result<Option<TrashItem>, String> {
    let path = std::path::absolute(path).map_err(|error| say(&error))?;
    if world.gio_trash {
        let trashed = gio::File::for_path(&path).trash(gio::Cancellable::NONE);
        trashed.map_err(|error| error.message().to_string())?;
        // Trashed all the same, also when gio put it where it cannot be undone.
        return Ok(find(world, &path));
    }
    let meta = fs::symlink_metadata(&path).map_err(|error| say(&error))?;
    let (dir, written) = choose(world, &path)?;
    if path.starts_with(&dir) || dir.starts_with(&path) {
        return Err("The trash cannot go in the trash".into());
    }
    let (files, infos) = (dir.join("files"), dir.join("info"));
    make_dir(&files).and_then(|()| make_dir(&infos)).map_err(|error| say(&error))?;
    let name = path.file_name().ok_or("It has no name")?.as_bytes();
    let deleted = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    for n in 1u32.. {
        let mut claim = name.to_vec();
        if n > 1 {
            claim.extend(format!(".{n}").as_bytes());
        }
        let claim = OsString::from_vec(claim);
        let mut info_name = claim.clone();
        info_name.push(".trashinfo");
        let info = infos.join(info_name);
        // Making the info file first, and only if it is new, claims the name.
        let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(&info) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(say(&error)),
        };
        let trashed = files.join(&claim);
        let moved = file
            .write_all(info_text(&written, &deleted).as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| rename_new(&path, &trashed));
        match moved {
            Ok(()) => {
                return Ok(Some(TrashItem {
                    original: path,
                    deleted,
                    size: size(&trashed),
                    dir: meta.is_dir(),
                    file: trashed,
                    info,
                }));
            }
            Err(error) => {
                let _ = fs::remove_file(&info);
                // A file left in the trash without its info: try the next name.
                if error.kind() == io::ErrorKind::AlreadyExists {
                    continue;
                }
                if error.raw_os_error() == Some(libc::EXDEV) {
                    return Err("It is on a drive this trash is not on".into());
                }
                return Err(say(&error));
            }
        }
    }
    unreachable!("names run out")
}

/// Bytes in a file, or in everything in a folder.
pub fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    entries.map(|entry| size(&entry.path())).sum()
}

/// Every trash folder there is now: home's and those on mounted disks.
pub fn places(world: &World) -> Vec<Place> {
    let mut places = vec![Place { dir: world.home_trash.clone(), top: None }];
    for top in (world.tops)() {
        let mut dirs = vec![top.join(format!(".Trash-{}", world.uid))];
        if shared_trash_ok(&top) {
            dirs.push(top.join(".Trash").join(world.uid.to_string()));
        }
        for dir in dirs {
            let known = places.iter().any(|place| place.dir == dir);
            if !known && own_dir(&dir, world.uid) {
                places.push(Place { dir, top: Some(top.clone()) });
            }
        }
    }
    places
}

/// What a trash holds, of the names and then the places it came from that
/// `keep` lets through; read in that order, so the rest are never sized.
fn items(
    place: &Place,
    name_ok: impl Fn(&[u8]) -> bool,
    from_ok: impl Fn(&Path) -> bool,
) -> Vec<TrashItem> {
    let mut found = Vec::new();
    let infos = fs::read_dir(place.dir.join("info")).into_iter().flatten().flatten();
    for entry in infos {
        let info = entry.path();
        let Some(name) = info.file_name().and_then(|n| n.as_bytes().strip_suffix(b".trashinfo"))
        else {
            continue;
        };
        if !name_ok(name) {
            continue;
        }
        let file = place.dir.join("files").join(OsString::from_vec(name.to_vec()));
        let Ok(meta) = fs::symlink_metadata(&file) else { continue };
        let Some((path, deleted)) =
            fs::read(&info).ok().and_then(|text| parse_info(&String::from_utf8_lossy(&text)))
        else {
            continue;
        };
        let original = match &place.top {
            Some(top) if path.is_relative() => top.join(path),
            _ => path,
        };
        if from_ok(&original) {
            let size = size(&file);
            found.push(TrashItem { original, deleted, size, dir: meta.is_dir(), file, info });
        }
    }
    found
}

/// Everything in every trash, newest first. Reads the disks: not for the UI thread.
pub fn list(world: &World) -> Vec<TrashItem> {
    let places = places(world);
    let mut found: Vec<TrashItem> =
        places.iter().flat_map(|place| items(place, |_| true, |_| true)).collect();
    found.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    found
}

/// Whether GIO could have named a file `name` in the trash: "a.txt", or
/// "a.2.txt" when that was taken (".2.bashrc" for ".bashrc").
fn gio_name(name: &[u8], trashed: &[u8]) -> bool {
    let (stem, rest) = name.split_at(name.iter().position(|&b| b == b'.').unwrap_or(name.len()));
    let number = trashed.strip_prefix(stem).and_then(|n| n.strip_prefix(b"."));
    let number = number.and_then(|n| n.strip_suffix(rest));
    trashed == name || number.is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit))
}

/// The newest thing trashed from `path`.
fn find(world: &World, path: &Path) -> Option<TrashItem> {
    let name = path.file_name()?.as_bytes();
    let found = places(world)
        .into_iter()
        .flat_map(|place| items(&place, |trashed| gio_name(name, trashed), |from| from == path));
    found.max_by(|a, b| a.deleted.cmp(&b.deleted))
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_gio_gives_in_the_trash() {
        let yes = |name: &str, trashed: &str| super::gio_name(name.as_ref(), trashed.as_ref());
        assert!(yes("a.txt", "a.txt") && yes("a.txt", "a.2.txt") && yes("a.tar.gz", "a.3.tar.gz"));
        assert!(yes("notes", "notes.12") && yes(".bashrc", ".2.bashrc"));
        assert!(!yes("a.txt", "a.txt.2") && !yes("a.txt", "ab.txt") && !yes("a.txt", "a..txt"));
        assert!(!yes(".bashrc", ".profile"));
    }
}
