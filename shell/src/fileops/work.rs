//! The work of a job, on its own thread. The rules that keep data safe:
//! nothing is overwritten without asking; a copy is written under a temporary
//! name and renamed into place only when whole, so a cancelled or failed copy
//! never leaves half a file under the real name; a moved file's original is
//! deleted only after its copy is whole; links are copied as links and never
//! followed when deleting.
//!
//! Each file is copied and deleted by GIO, which copies in the kernel (a
//! reflink on btrfs) and keeps modes, times and extended attributes; the
//! walk through folders, the clash questions and the renames are ours.
//! GIO tells progress once a file on fast local copies, so a pause holds
//! between such files, and mid-file only where GIO copies in pieces (to
//! another kind of disk, or through GVfs).

use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs::{self, Metadata},
    io::{self, BufRead, BufReader},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use gio::{FileCopyFlags, IOErrorEnum, glib, prelude::*};

use super::{
    drives,
    job::{Answer, Choice, Clash, Failure, Inner, Job, State, Task, lock},
    mounted_on, remove_tree, rename_new, say,
    trash::{self, TrashItem},
    undo::Done,
};

pub(super) enum Stop {
    Cancelled,
    Fatal(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Copy,
    Move,
}

/// Errors that would fail every file after this one too.
fn fatal(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT | libc::EROFS))
}

/// What GIO says went wrong, without "Error opening file /x: ", which
/// would show a temporary name.
fn said(error: &glib::Error) -> String {
    let text = error.message();
    text.rsplit_once(": ").map_or(text, |(_, why)| why).to_string()
}

/// Copies what GIO copies: modes, times, extended attributes; never through a link.
const METADATA: FileCopyFlags = FileCopyFlags::NOFOLLOW_SYMLINKS.union(FileCopyFlags::ALL_METADATA);

/// Where a file waits while another takes its name. Hidden, and never taken
/// for a dead shell's half copy, which is deleted.
fn aside(from: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    from.with_file_name(format!(".jelly-renaming-{}-{n}", std::process::id()))
}

/// Temporary names are short and plain, whatever the real name is.
fn temporary(target: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".jelly-{}-{n}.part", std::process::id()))
}

/// Where a name's ending begins: its length when it has none.
pub(crate) fn ending_at(name: &[u8], dir: bool) -> usize {
    let dot = if dir { None } else { name.iter().rposition(|&b| b == b'.').filter(|&at| at > 0) };
    let mut at = dot.unwrap_or(name.len());
    // "archive.tar.gz" keeps both of its endings.
    if dot.is_some() && at > 4 && name[..at].ends_with(b".tar") {
        at -= 4;
    }
    at
}

/// A name split into its stem without any " (N)", that N, and its ending.
fn split(name: &[u8], dir: bool) -> (&[u8], Option<u32>, &[u8]) {
    let (stem, ending) = name.split_at(ending_at(name, dir));
    let number = stem.strip_suffix(b")").and_then(|inner| {
        let open = inner.windows(2).rposition(|pair| pair == b" (")?;
        let digits = &inner[open + 2..];
        let all = !digits.is_empty() && digits.iter().all(u8::is_ascii_digit);
        let n = std::str::from_utf8(digits).ok()?.parse().ok().filter(|_| all)?;
        Some((open, n))
    });
    match number {
        Some((open, n)) => (&stem[..open], Some(n), ending),
        None => (stem, None, ending),
    }
}

/// "name (2).txt" for "name.txt", and for "name (5).txt".
pub(crate) fn numbered(name: &OsStr, dir: bool, n: u32) -> OsString {
    let (stem, _, ending) = split(name.as_bytes(), dir);
    OsString::from_vec([stem, format!(" ({n})").as_bytes(), ending].concat())
}

/// The first free "name (N)" beside `target`, counting on from its own N.
pub(crate) fn free_name(target: &Path, dir: bool) -> PathBuf {
    let name = target.file_name().unwrap_or_default();
    let (_, n, _) = split(name.as_bytes(), dir);
    (n.map_or(2, |n| n.saturating_add(1))..)
        .map(|n| target.with_file_name(numbered(name, dir, n)))
        .find(|candidate| fs::symlink_metadata(candidate).is_err())
        .expect("a free number")
}

/// An archive's name without its ending: "photos" of "photos.tar.gz".
fn archive_stem(name: &OsStr) -> OsString {
    let (_, _, ending) = split(name.as_bytes(), false);
    OsStr::from_bytes(&name.as_bytes()[..name.len() - ending.len()]).to_os_string()
}

/// What went wrong, from a line bsdtar said; `None` when it only names the
/// file it came to ("x name", "a name").
fn trouble(line: &str) -> Option<String> {
    if line.contains("Enter passphrase") || line.contains("Passphrase required") {
        return Some("It is locked with a password".into());
    }
    match line.strip_prefix("bsdtar: ") {
        // It says what before that.
        Some("Error exit delayed from previous errors") => None,
        Some(why) => Some(why.to_string()),
        // "x name: why", which a name with ": " in it looks like too: only
        // read once bsdtar has failed.
        None => line.split_once(": ").map(|(_, why)| why.to_string()),
    }
}

/// How far into `archive` the process `pid` has read.
fn read_so_far(pid: u32, archive: &Path) -> Option<u64> {
    let open = fs::read_dir(format!("/proc/{pid}/fd")).ok()?.flatten();
    let fd = open.into_iter().find(|fd| fs::read_link(fd.path()).is_ok_and(|to| to == archive))?;
    let name = fd.file_name();
    let info = fs::read_to_string(format!("/proc/{pid}/fdinfo/{}", name.display())).ok()?;
    info.lines().find_map(|line| line.strip_prefix("pos:"))?.trim().parse().ok()
}

/// Is `target` inside the folder `source`, or the folder itself?
fn inside(target: &Path, source: &Path) -> bool {
    let canon = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    canon(target.parent().unwrap_or(target)).starts_with(canon(source))
}

/// The same path given twice is done once. By path, not inode: two hard
/// links are two files to the person who chose them.
fn unique(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    paths.iter().filter(|path| seen.insert(path.as_path())).cloned().collect()
}

fn not_renamed(to: &Path, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AlreadyExists => {
            let name = to.file_name().unwrap_or_default().display();
            format!("There is already a “{name}” here")
        }
        _ => say(error),
    }
}

fn checked_name(name: &OsStr) -> Result<(), String> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." {
        return Err("A name cannot be empty, “.” or “..”".into());
    }
    if bytes.contains(&b'/') || bytes.contains(&0) {
        return Err("A name cannot contain “/”".into());
    }
    Ok(())
}

/// Counts files and bytes in the background, so the job starts at once and
/// its totals firm up while it runs. A root that is only renamed counts as
/// one item and no bytes.
fn count(job: &Job, roots: &[(PathBuf, bool)], bytes: bool) {
    let (mut items, mut size, mut stack) = (0u64, 0u64, Vec::new());
    for (root, walk) in roots {
        if !walk {
            items += 1;
            continue;
        }
        stack.push(root.clone());
        while let Some(path) = stack.pop() {
            if job.cancelled.load(Ordering::Relaxed) {
                return;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            items += 1;
            if meta.is_dir() {
                stack.extend(fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path()));
            } else if meta.is_file() && bytes {
                size += meta.len();
            }
            if items.is_multiple_of(1000) {
                job.set(|info| (info.total_items, info.total_bytes) = (items, size));
            }
        }
    }
    job.set(|info| (info.total_items, info.total_bytes, info.counted) = (items, size, true));
    job.nudge();
}

pub(super) struct Work<'a> {
    inner: &'a Inner,
    job: &'a Arc<Job>,
    /// An answer given for every clash.
    all: Option<Choice>,
    /// Flush each copy to the disk, when its original will be deleted.
    durable: bool,
    /// Where the free space is checked once the total is known.
    dest: Option<PathBuf>,
    last: Instant,
    last_bytes: u64,
    speed: f64,
    /// What happened, for undo.
    copied: Vec<(PathBuf, PathBuf)>,
    moved: Vec<(PathBuf, PathBuf)>,
    trashed: Vec<TrashItem>,
    renamed: Option<(PathBuf, PathBuf)>,
    made: Option<(PathBuf, bool)>,
    packed: Option<PathBuf>,
}

impl<'a> Work<'a> {
    pub fn new(inner: &'a Inner, job: &'a Arc<Job>) -> Self {
        Work {
            inner,
            job,
            all: None,
            durable: false,
            dest: None,
            last: Instant::now(),
            last_bytes: 0,
            speed: 0.0,
            copied: Vec::new(),
            moved: Vec::new(),
            trashed: Vec::new(),
            renamed: None,
            made: None,
            packed: None,
        }
    }

    /// What it did, for undo.
    pub fn record(&mut self) -> Option<Done> {
        let done = match &self.job.task {
            Task::Copy { .. } | Task::CopyTo(_) => Done::Copied(std::mem::take(&mut self.copied)),
            Task::Move { .. } | Task::Relocate(_) => Done::Moved(std::mem::take(&mut self.moved)),
            Task::Trash(_) => Done::Trashed(std::mem::take(&mut self.trashed)),
            Task::RenameMany(_) => Done::RenamedMany(std::mem::take(&mut self.moved)),
            Task::Rename { .. } => {
                let (from, to) = self.renamed.take()?;
                Done::Renamed(from, to)
            }
            Task::NewFolder { .. } | Task::NewFile { .. } => {
                let (path, dir) = self.made.take()?;
                Done::Made(path, dir)
            }
            task @ (Task::Compress(_) | Task::Extract(_)) => {
                Done::Packed(Box::new(task.clone()), self.packed.take()?)
            }
            _ => return None,
        };
        (!done.is_empty()).then_some(done)
    }

    pub fn go(&mut self) -> Result<(), Stop> {
        let world = self.inner.world.clone();
        let task = self.job.task.clone();
        match task {
            Task::Copy { sources, into } => {
                let sources = unique(&sources);
                let roots = sources.iter().map(|s| (s.clone(), true)).collect();
                self.counting(roots, true, Some(into.clone()));
                for source in sources {
                    self.put_in(&source, &into, Mode::Copy)?;
                }
            }
            Task::Move { sources, into } => {
                let sources = unique(&sources);
                let roots =
                    sources.iter().map(|s| (s.clone(), !(world.same_fs)(s, &into))).collect();
                self.counting(roots, true, Some(into.clone()));
                for source in sources {
                    self.put_in(&source, &into, Mode::Move)?;
                }
            }
            Task::CopyTo(pairs) => {
                self.counting(
                    pairs.iter().map(|(from, _)| (from.clone(), true)).collect(),
                    true,
                    None,
                );
                for (from, to) in pairs {
                    self.transfer(&from, to, Mode::Copy)?;
                }
            }
            Task::Relocate(pairs) => self.relocate(&pairs)?,
            Task::Trash(paths) => {
                let paths = unique(&paths);
                self.job.set(|info| (info.total_items, info.counted) = (paths.len() as u64, true));
                for path in paths {
                    self.check()?;
                    self.current(&path);
                    match trash::trash(&world, &path) {
                        Ok(found) => self.trashed.extend(found),
                        Err(why) => self.fail_why(&path, why),
                    }
                    self.done(1, 0);
                }
            }
            Task::Delete(paths) => {
                let paths = unique(&paths);
                self.counting(paths.iter().map(|p| (p.clone(), true)).collect(), false, None);
                self.whole_count();
                for path in paths {
                    self.delete(&path)?;
                }
            }
            Task::Restore(found) => {
                let pairs: Vec<_> =
                    found.iter().map(|f| (f.file.clone(), f.original.clone())).collect();
                self.counting(
                    pairs.iter().map(|(file, _)| (file.clone(), false)).collect(),
                    false,
                    None,
                );
                for found in found {
                    if let Some(parent) = found.original.parent()
                        && let Err(error) = fs::create_dir_all(parent)
                    {
                        self.fail(parent, error)?;
                        continue;
                    }
                    self.transfer(&found.file, found.original.clone(), Mode::Move)?;
                    // Only once nothing of it is left in the trash.
                    if fs::symlink_metadata(&found.file).is_err() {
                        let _ = fs::remove_file(&found.info);
                    }
                }
            }
            Task::Forget(found) => {
                let files = found.iter().map(|f| (f.file.clone(), true)).collect();
                self.counting(files, false, None);
                self.whole_count();
                for found in found {
                    if self.delete(&found.file)? {
                        let _ = fs::remove_file(&found.info);
                    }
                }
            }
            Task::EmptyTrash => {
                let places = trash::places(&world);
                let list = |dir: &Path| -> Vec<PathBuf> {
                    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
                    entries.map(|entry| entry.path()).collect()
                };
                let files: Vec<PathBuf> =
                    places.iter().flat_map(|p| list(&p.dir.join("files"))).collect();
                self.counting(files.iter().map(|f| (f.clone(), true)).collect(), false, None);
                self.whole_count();
                for file in files {
                    self.delete(&file)?;
                }
                for place in &places {
                    for info in list(&place.dir.join("info")) {
                        // An info file stays while its file could not be deleted.
                        let name = info.file_stem().unwrap_or_default();
                        if fs::symlink_metadata(place.dir.join("files").join(name)).is_err() {
                            let _ = fs::remove_file(info);
                        }
                    }
                }
            }
            Task::Size(paths) => {
                let roots: Vec<_> = paths.iter().map(|p| (p.clone(), true)).collect();
                count(self.job, &roots, true);
            }
            Task::NewFolder { inside, name } => self.make(&inside, &name, true)?,
            Task::NewFile { inside, name } => self.make(&inside, &name, false)?,
            Task::Rename { path, name } => self.rename(&path, &name),
            Task::RenameMany(pairs) => self.rename_many(&pairs),
            Task::RemoveEmpty(path) => self.remove_empty(&path),
            Task::Compress(paths) => self.compress(&unique(&paths))?,
            Task::Extract(path) => self.extract(&path)?,
            Task::Mount(id) => {
                let point = drives::mount(&id).map_err(Stop::Fatal)?;
                self.job.set(|info| info.made.push(point));
            }
            Task::Unmount(id) => drives::unmount(&id).map_err(Stop::Fatal)?,
            Task::Eject(id) => drives::eject(&id).map_err(Stop::Fatal)?,
        }
        self.tick(true);
        Ok(())
    }

    fn relocate(&mut self, pairs: &[(PathBuf, PathBuf)]) -> Result<(), Stop> {
        let world = self.inner.world.clone();
        let roots = pairs
            .iter()
            .map(|(from, to)| (from.clone(), !(world.same_fs)(from, to.parent().unwrap_or(to))))
            .collect();
        self.counting(roots, true, None);
        for (from, to) in pairs {
            if fs::symlink_metadata(from).is_err() {
                self.fail_why(from, "It is not there any more".into());
                continue;
            }
            self.transfer(from, to.clone(), Mode::Move)?;
        }
        Ok(())
    }

    /// Starts counting on another thread and waits a moment for it, so the
    /// free space is known before most jobs write anything.
    fn counting(&mut self, roots: Vec<(PathBuf, bool)>, bytes: bool, dest: Option<PathBuf>) {
        self.dest = dest;
        let job = self.job.clone();
        std::thread::spawn(move || count(&job, &roots, bytes));
        let until = Instant::now() + Duration::from_millis(300);
        let mut ctl = lock(&self.job.ctl);
        while !lock(&self.job.info).counted && Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            // cost: woken by the count; the timeout is only its deadline.
            ctl = self.job.wake.wait_timeout(ctl, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// Deleting while counting would shrink what is counted, so the count
    /// finishes first.
    fn whole_count(&self) {
        let mut ctl = lock(&self.job.ctl);
        while !lock(&self.job.info).counted && !self.job.cancelled.load(Ordering::SeqCst) {
            ctl = self.job.wake.wait(ctl).unwrap_or_else(|p| p.into_inner());
        }
    }

    // ---- progress, pausing, cancelling, asking ----

    fn check(&mut self) -> Result<(), Stop> {
        let cancelled = || self.job.cancelled.load(Ordering::SeqCst);
        if lock(&self.job.ctl).paused && !cancelled() {
            self.inner.emit(self.job.set(|info| info.state = State::Paused));
            let mut ctl = lock(&self.job.ctl);
            while ctl.paused && !cancelled() {
                ctl = self.job.wake.wait(ctl).unwrap_or_else(|p| p.into_inner());
            }
            drop(ctl);
            self.inner.emit(self.job.set(|info| info.state = State::Running));
            (self.last, self.last_bytes) = (Instant::now(), lock(&self.job.info).done_bytes);
        }
        if cancelled() {
            return Err(Stop::Cancelled);
        }
        self.space()?;
        self.tick(false);
        Ok(())
    }

    /// Once the total is known: is there room for what is left?
    fn space(&mut self) -> Result<(), Stop> {
        let Some(dest) = &self.dest else { return Ok(()) };
        let (counted, need) = {
            let info = lock(&self.job.info);
            (info.counted, info.total_bytes.saturating_sub(info.done_bytes))
        };
        if !counted {
            return Ok(());
        }
        let free = (self.inner.world.free_space)(dest);
        self.dest = None;
        match free {
            Some(free) if need > free => Err(Stop::Fatal(format!(
                "Not enough space: {} more is needed, {} is free",
                super::human_size(need),
                super::human_size(free)
            ))),
            _ => Ok(()),
        }
    }

    fn tick(&mut self, now: bool) {
        let elapsed = self.last.elapsed();
        if !now && elapsed < Duration::from_millis(100) {
            return;
        }
        let info = self.job.set(|info| {
            let moved = info.done_bytes.saturating_sub(self.last_bytes) as f64;
            let fresh = moved / elapsed.as_secs_f64().max(0.001);
            self.speed = if self.speed == 0.0 { fresh } else { self.speed * 0.8 + fresh * 0.2 };
            info.speed = self.speed as u64;
            let left = info.total_bytes.saturating_sub(info.done_bytes) as f64;
            info.eta = (info.counted && self.speed >= 1.0)
                .then(|| Duration::from_secs_f64(left / self.speed));
            self.last_bytes = info.done_bytes;
        });
        self.last = Instant::now();
        self.inner.emit(info);
    }

    fn current(&self, path: &Path) {
        self.job.set(|info| info.current = Some(path.to_path_buf()));
    }

    fn done(&self, items: u64, bytes: u64) {
        self.job.set(|info| {
            info.done_items += items;
            info.done_bytes += bytes;
        });
    }

    fn fail_why(&self, path: &Path, reason: String) {
        self.job.set(|info| info.failures.push(Failure { path: path.to_path_buf(), reason }));
    }

    /// Lists the failure and goes on, unless every file after it would fail too.
    fn fail(&self, path: &Path, error: io::Error) -> Result<(), Stop> {
        if fatal(&error) {
            return Err(Stop::Fatal(say(&error)));
        }
        self.fail_why(path, say(&error));
        Ok(())
    }

    /// The same for an error from GIO.
    fn fail_gio(&self, path: &Path, error: &glib::Error) -> Result<(), Stop> {
        if error.matches(IOErrorEnum::NoSpace) || error.matches(IOErrorEnum::ReadOnly) {
            return Err(Stop::Fatal(said(error)));
        }
        self.fail_why(path, said(error));
        Ok(())
    }

    fn ask(
        &mut self,
        source: &Path,
        target: &Path,
        from: &Metadata,
        there: &Metadata,
    ) -> Result<Choice, Stop> {
        // A folder against a file is always asked, and never replaced: that
        // would delete the whole folder (or the file inside it being moved).
        let kinds_differ = from.is_dir() != there.is_dir();
        if let Some(choice) = self.all.filter(|_| !kinds_differ) {
            return Ok(choice);
        }
        let clash = Clash {
            source: source.to_path_buf(),
            target: target.to_path_buf(),
            source_dir: from.is_dir(),
            target_dir: there.is_dir(),
            source_size: from.len(),
            target_size: there.len(),
            source_modified: from.modified().ok(),
            target_modified: there.modified().ok(),
        };
        lock(&self.job.ctl).answer = None;
        self.inner.emit(self.job.set(|info| info.state = State::Asking(clash)));
        let answer: Answer = {
            let mut ctl = lock(&self.job.ctl);
            loop {
                if self.job.cancelled.load(Ordering::SeqCst) {
                    return Err(Stop::Cancelled);
                }
                if let Some(answer) = ctl.answer.take() {
                    break answer;
                }
                ctl = self.job.wake.wait(ctl).unwrap_or_else(|p| p.into_inner());
            }
        };
        self.inner.emit(self.job.set(|info| info.state = State::Running));
        if kinds_differ {
            return Ok(if answer.choice == Choice::Skip { Choice::Skip } else { Choice::KeepBoth });
        }
        if answer.all {
            self.all = Some(answer.choice);
        }
        Ok(answer.choice)
    }

    // ---- copying and moving ----

    fn put_in(&mut self, source: &Path, folder: &Path, mode: Mode) -> Result<(), Stop> {
        match source.file_name() {
            Some(name) => self.transfer(source, folder.join(name), mode).map(drop),
            None => {
                self.fail_why(source, "It has no name to copy".into());
                Ok(())
            }
        }
    }

    /// Puts `source` at `target`, asking first when something is there.
    /// Returns where it ended up.
    fn transfer(
        &mut self,
        source: &Path,
        target: PathBuf,
        mode: Mode,
    ) -> Result<Option<PathBuf>, Stop> {
        self.check()?;
        self.current(source);
        let meta = match fs::symlink_metadata(source) {
            Ok(meta) => meta,
            Err(error) => return self.fail(source, error).map(|()| None),
        };
        if meta.is_dir() && inside(&target, source) {
            self.fail_why(source, "A folder cannot go inside itself".into());
            return Ok(None);
        }
        let (mut target, mut replace) = (target, false);
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return self.fail(&target, error).map(|()| None),
            Ok(there) if (there.dev(), there.ino()) == (meta.dev(), meta.ino()) => {
                if mode == Mode::Move {
                    // Already where it should go.
                    self.done(1, 0);
                    return Ok(None);
                }
                target = free_name(&target, meta.is_dir());
            }
            Ok(there) => match self.ask(source, &target, &meta, &there)? {
                Choice::Skip => {
                    self.done(1, if meta.is_file() { meta.len() } else { 0 });
                    return Ok(None);
                }
                Choice::KeepBoth => target = free_name(&target, meta.is_dir()),
                Choice::Replace if meta.is_dir() && there.is_dir() => {
                    self.merge(source, &target, mode)?;
                    return Ok(Some(target));
                }
                Choice::Replace => replace = true,
            },
        }
        let parent = target.parent().unwrap_or(&target);
        if mode == Mode::Move && (self.inner.world.same_fs)(source, parent) {
            let moved =
                if replace { self.replace(source, &target) } else { rename_new(source, &target) };
            match moved {
                Ok(()) => {
                    self.done(1, 0);
                    self.moved.push((source.to_path_buf(), target.clone()));
                    return Ok(Some(target));
                }
                // Not one disk after all (a bind mount): copy instead.
                Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {}
                Err(error) => return self.fail(source, error).map(|()| None),
            }
        }
        self.durable = mode == Mode::Move;
        let Some(whole) = self.place(source, &meta, &target, replace)? else { return Ok(None) };
        match mode {
            Mode::Copy => self.copied.push((source.to_path_buf(), target.clone())),
            Mode::Move if whole => match remove_tree(source) {
                Ok(()) => self.moved.push((source.to_path_buf(), target.clone())),
                Err(error) => self.fail_why(
                    source,
                    format!("Copied, but the original could not be removed: {}", say(&error)),
                ),
            },
            Mode::Move => {
                self.fail_why(source, "Kept, because not all of it could be copied".into())
            }
        }
        Ok(Some(target))
    }

    /// Replaces what is at `target` with `from`, by a rename on one disk.
    /// Only ever a file over a file (folders merge, kinds that differ are
    /// never replaced), which one rename does at once.
    fn replace(&self, from: &Path, target: &Path) -> io::Result<()> {
        fs::rename(from, target)
    }

    /// Both are folders: what is inside goes inside, each clash asked on its own.
    fn merge(&mut self, source: &Path, target: &Path, mode: Mode) -> Result<(), Stop> {
        self.done(1, 0);
        let entries = match fs::read_dir(source) {
            Ok(entries) => entries,
            Err(error) => return self.fail(source, error),
        };
        for entry in entries {
            match entry {
                Ok(entry) => {
                    self.transfer(&entry.path(), target.join(entry.file_name()), mode)?;
                }
                Err(error) => self.fail(source, error)?,
            }
        }
        if mode == Mode::Move {
            // Fails, rightly, while something skipped is still in it.
            let _ = fs::remove_dir(source);
        }
        Ok(())
    }

    /// Copies under a temporary name, then renames into place. `None` when
    /// nothing was placed; else whether all of it was copied.
    fn place(
        &mut self,
        source: &Path,
        meta: &Metadata,
        target: &Path,
        replace: bool,
    ) -> Result<Option<bool>, Stop> {
        let temp = temporary(target);
        let whole = match self.copy(source, meta, &temp) {
            Ok(whole) => whole,
            Err(stop) => {
                let _ = remove_tree(&temp);
                return Err(stop);
            }
        };
        if fs::symlink_metadata(&temp).is_err() {
            return Ok(None);
        }
        let placed = if replace { self.replace(&temp, target) } else { rename_new(&temp, target) };
        match placed {
            Ok(()) => Ok(Some(whole)),
            Err(error) => {
                let _ = remove_tree(&temp);
                if error.kind() == io::ErrorKind::AlreadyExists {
                    self.fail_why(target, "Something else took its name meanwhile".into());
                    return Ok(None);
                }
                self.fail(target, error).map(|()| None)
            }
        }
    }

    /// Copies one thing to a fresh name. Whether all of it was copied.
    fn copy(&mut self, source: &Path, meta: &Metadata, to: &Path) -> Result<bool, Stop> {
        self.check()?;
        let kind = meta.file_type();
        if kind.is_file() || kind.is_symlink() {
            self.current(source);
            return self.copy_file(source, meta, to);
        }
        if !kind.is_dir() {
            self.fail_why(source, "Pipes, sockets and devices are not copied".into());
            self.done(1, 0);
            return Ok(false);
        }
        if let Err(error) = fs::create_dir(to) {
            return self.fail(to, error).map(|()| false);
        }
        let mut whole = true;
        match fs::read_dir(source) {
            Ok(entries) => {
                for entry in entries {
                    let child = entry.and_then(|entry| {
                        let path = entry.path();
                        Ok((fs::symlink_metadata(&path)?, path, entry.file_name()))
                    });
                    match child {
                        Ok((meta, path, name)) => {
                            whole &= self.copy(&path, &meta, &to.join(name))?
                        }
                        Err(error) => {
                            whole = false;
                            self.fail(source, error)?;
                        }
                    }
                }
            }
            Err(error) => {
                whole = false;
                self.fail(source, error)?;
            }
        }
        // Last, so a read-only folder is filled first and keeps its time.
        let (from, to) = (gio::File::for_path(source), gio::File::for_path(to));
        let _ = from.copy_attributes(&to, METADATA, gio::Cancellable::NONE);
        self.done(1, 0);
        Ok(whole)
    }

    /// A file, or a link as a link.
    fn copy_file(&mut self, source: &Path, meta: &Metadata, to: &Path) -> Result<bool, Stop> {
        let bytes = if meta.is_file() { meta.len() } else { 0 };
        let job = self.job.clone();
        let (mut copied, mut stopped) = (0, None);
        let mut progress = |now: i64, _total: i64| {
            let now = (now.max(0) as u64).min(bytes);
            self.done(0, now.saturating_sub(copied));
            copied = copied.max(now);
            // A pause holds GIO right here; a cancel stops it.
            if stopped.is_none()
                && let Err(stop) = self.check()
            {
                stopped = Some(stop);
                job.cancellable.cancel();
            }
        };
        let (from, file) = (gio::File::for_path(source), gio::File::for_path(to));
        let made = from.copy(&file, METADATA, Some(&job.cancellable), Some(&mut progress));
        if let Some(stop) = stopped {
            return Err(stop);
        }
        if made.as_ref().is_err_and(|error| error.matches(IOErrorEnum::Cancelled)) {
            return Err(Stop::Cancelled);
        }
        let synced = match &made {
            // A moved file's original goes next: its copy must be on the disk first.
            Ok(()) if self.durable && meta.is_file() => {
                fs::File::open(to).and_then(|file| file.sync_all())
            }
            _ => Ok(()),
        };
        if made.is_ok() && synced.is_ok() {
            self.done(1, bytes.saturating_sub(copied));
            return Ok(true);
        }
        let _ = fs::remove_file(to);
        // What it got so far no longer counts.
        self.job.set(|info| info.done_bytes = info.done_bytes.saturating_sub(copied));
        let failed = match made {
            Err(error) => self.fail_gio(source, &error),
            Ok(()) => synced.or_else(|error| self.fail(to, error)),
        };
        failed.map(|()| false)
    }

    // ---- archives ----

    /// Into one zip beside them, named after the one thing in it.
    fn compress(&mut self, paths: &[PathBuf]) -> Result<(), Stop> {
        let Some(folder) = paths.first().and_then(|path| path.parent()) else { return Ok(()) };
        let mut name = match paths {
            [one] => {
                let name = one.file_name().unwrap_or_default();
                match one.is_dir() {
                    true => name.to_os_string(),
                    false => archive_stem(name),
                }
            }
            _ => "Archive".into(),
        };
        name.push(".zip");
        let target = folder.join(name);
        self.counting(paths.iter().map(|p| (p.clone(), true)).collect(), false, None);
        let temp = temporary(&target);
        let mut tar = Command::new("bsdtar");
        tar.args(["--format", "zip", "-cvf"]).arg(&temp).arg("-C").arg(folder).arg("--");
        for path in paths {
            let Some(name) = path.file_name() else { continue };
            // "@name" would mean what is in the archive of that name.
            match name.as_bytes().starts_with(b"@") {
                true => tar.arg(Path::new(".").join(name)),
                false => tar.arg(name),
            };
        }
        let done = self.tar(tar, None).and_then(|()| self.settle(&temp, target, false));
        self.pack(&temp, done)
    }

    /// Into a folder of its name beside it; what holds a single thing gives
    /// just that, not a folder in a folder.
    fn extract(&mut self, archive: &Path) -> Result<(), Stop> {
        let target = archive.with_file_name(archive_stem(archive.file_name().unwrap_or_default()));
        let size = fs::metadata(archive).map_err(|error| Stop::Fatal(say(&error)))?.len();
        self.job.set(|info| (info.total_bytes, info.counted) = (size, true));
        let temp = temporary(&target);
        fs::create_dir(&temp).map_err(|error| Stop::Fatal(say(&error)))?;
        let mut tar = Command::new("bsdtar");
        tar.arg("-xvf").arg(archive).arg("-C").arg(&temp);
        let done = self.tar(tar, Some(archive)).and_then(|()| {
            let mut inside = fs::read_dir(&temp).into_iter().flatten().flatten();
            if let (Some(only), None) = (inside.next(), inside.next()) {
                let dir = only.file_type().is_ok_and(|kind| kind.is_dir());
                let target = archive.with_file_name(only.file_name());
                // One that may not be moved out stays in a folder of its own.
                if let Ok(made) = self.settle(&only.path(), target, dir) {
                    let _ = fs::remove_dir(&temp);
                    return Ok(made);
                }
            }
            self.settle(&temp, target, true)
        });
        self.pack(&temp, done)
    }

    /// Keeps what was made for undo and the view, or takes away the half.
    fn pack(&mut self, temp: &Path, done: Result<PathBuf, Stop>) -> Result<(), Stop> {
        match done {
            Ok(made) => {
                self.packed = Some(made.clone());
                self.job.set(|info| info.made.push(made));
                Ok(())
            }
            Err(stop) => {
                let _ = remove_tree(temp);
                Err(stop)
            }
        }
    }

    /// Renames to `target`, or to the first numbered name that is free.
    fn settle(&self, temp: &Path, target: PathBuf, dir: bool) -> Result<PathBuf, Stop> {
        let mut to = target.clone();
        loop {
            match rename_new(temp, &to) {
                Ok(()) => return Ok(to),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    to = free_name(&target, dir);
                }
                Err(error) => return Err(Stop::Fatal(say(&error))),
            }
        }
    }

    /// Runs bsdtar to its end, pausing and stopping it with the job. It says
    /// each file it comes to; how far it has read `archive` is how far it is.
    fn tar(&mut self, mut tar: Command, archive: Option<&Path>) -> Result<(), Stop> {
        // Names as they are, and errors we can read, in any language.
        tar.env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stdout(Stdio::null());
        // SAFETY: setsid is async-signal-safe. Without a terminal, bsdtar
        // cannot wait there for a password.
        unsafe {
            tar.pre_exec(|| {
                libc::setsid();
                Ok(())
            })
        };
        let mut child = match tar.stderr(Stdio::piped()).spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(Stop::Fatal("Archives need bsdtar (libarchive), not installed".into()));
            }
            Err(error) => return Err(Stop::Fatal(say(&error))),
        };
        let pid = child.id();
        let (tell, lines) = mpsc::channel();
        if let Some(said) = child.stderr.take() {
            std::thread::spawn(move || {
                for line in BufReader::new(said).split(b'\n').map_while(Result::ok) {
                    if tell.send(String::from_utf8_lossy(&line).into_owned()).is_err() {
                        return;
                    }
                }
            });
        }
        let signal = |signal| {
            // SAFETY: our own child, not waited for yet, so the pid is its.
            unsafe { libc::kill(pid as i32, signal) };
        };
        let mut why = None;
        loop {
            // cost: ten wakes a second at most while bsdtar runs, to stop or
            // pause it inside one large file, and to say how far it is.
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => match trouble(&line) {
                    Some(trouble) => why = why.or(Some(trouble)),
                    None if archive.is_none() => self.done(1, 0),
                    None => {}
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let due = self.last.elapsed() >= Duration::from_millis(100);
            if let Some(at) = archive.filter(|_| due).and_then(|from| read_so_far(pid, from)) {
                self.job
                    .set(|info| info.done_bytes = info.done_bytes.max(at.min(info.total_bytes)));
            }
            let paused = lock(&self.job.ctl).paused;
            if paused {
                signal(libc::SIGSTOP);
            }
            let go_on = self.check();
            if paused {
                signal(libc::SIGCONT);
            }
            if let Err(stop) = go_on {
                signal(libc::SIGKILL);
                let _ = child.wait();
                return Err(stop);
            }
        }
        match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(Stop::Fatal(why.unwrap_or_else(|| "It could not be read to its end".into()))),
        }
    }

    // ---- deleting and the rest ----

    /// Deletes for good, never following a link nor going into a disk mounted
    /// in it. Whether all of it went.
    fn delete(&mut self, path: &Path) -> Result<bool, Stop> {
        self.check()?;
        self.current(path);
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) => return self.fail(path, error).map(|()| false),
        };
        if meta.is_dir() && mounted_on(path) {
            self.fail_why(path, "A disk is mounted here: eject it first".into());
            return Ok(false);
        }
        let mut whole = true;
        if meta.is_dir() {
            match fs::read_dir(path) {
                Ok(entries) => {
                    for entry in entries {
                        match entry {
                            Ok(entry) => whole &= self.delete(&entry.path())?,
                            Err(error) => {
                                whole = false;
                                self.fail(path, error)?;
                            }
                        }
                    }
                }
                Err(error) => {
                    whole = false;
                    self.fail(path, error)?;
                }
            }
        }
        if whole && let Err(error) = gio::File::for_path(path).delete(gio::Cancellable::NONE) {
            whole = false;
            self.fail_gio(path, &error)?;
        }
        self.done(1, 0);
        Ok(whole)
    }

    fn make(&mut self, inside: &Path, name: &OsStr, dir: bool) -> Result<(), Stop> {
        if let Err(why) = checked_name(name) {
            return Err(Stop::Fatal(why));
        }
        let mut path = inside.join(name);
        if fs::symlink_metadata(&path).is_ok() {
            path = free_name(&path, dir);
        }
        let made = if dir {
            fs::create_dir(&path)
        } else {
            fs::OpenOptions::new().write(true).create_new(true).open(&path).map(drop)
        };
        made.map_err(|error| Stop::Fatal(say(&error)))?;
        self.done(1, 0);
        self.made = Some((path.clone(), dir));
        self.job.set(|info| info.made.push(path));
        Ok(())
    }

    fn rename(&mut self, path: &Path, name: &OsStr) {
        if let Err(why) = checked_name(name) {
            return self.fail_why(path, why);
        }
        let target = path.with_file_name(name);
        if target == path {
            return;
        }
        match rename_new(path, &target) {
            Ok(()) => {
                self.done(1, 0);
                self.renamed = Some((path.to_path_buf(), target.clone()));
                self.job.set(|info| info.made.push(target));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.fail_why(path, format!("There is already a “{}” here", name.display()));
            }
            Err(error) => self.fail_why(path, say(&error)),
        }
    }

    /// Renames them together, each within its folder. One whose new name
    /// another of them has now waits under a name of its own until that one
    /// has gone, so swaps and chains work; nothing is ever overwritten.
    /// Folders deeper down come first in `pairs`, and are done with first.
    /// Never stopped half way: it is only renames.
    fn rename_many(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        self.job.set(|info| (info.total_items, info.counted) = (pairs.len() as u64, true));
        let depth = |path: &Path| path.components().count();
        for level in pairs.chunk_by(|a, b| depth(&a.0) == depth(&b.0)) {
            let froms: HashSet<&Path> = level.iter().map(|(from, _)| from.as_path()).collect();
            let (mut waiting, mut now) = (Vec::new(), Vec::new());
            for (from, to) in level {
                let name = to.file_name().unwrap_or_default();
                if let Err(why) = checked_name(name) {
                    self.fail_why(from, why);
                } else if froms.contains(to.as_path()) {
                    let temp = aside(from);
                    match rename_new(from, &temp) {
                        Ok(()) => waiting.push((from, to, temp)),
                        Err(error) => self.fail_why(from, say(&error)),
                    }
                } else {
                    now.push((from, to));
                }
            }
            for (from, to) in now {
                match rename_new(from, to) {
                    Ok(()) => self.went(from, to),
                    Err(error) => self.fail_why(from, not_renamed(to, &error)),
                }
            }
            for (from, to, temp) in waiting {
                let Err(error) = rename_new(&temp, to) else {
                    self.went(from, to);
                    continue;
                };
                let why = not_renamed(to, &error);
                // Back where it was, unless one of the others is there now:
                // then beside it, and undo knows.
                if rename_new(&temp, from).is_ok() {
                    self.fail_why(from, why);
                    continue;
                }
                let other = free_name(from, temp.is_dir());
                let at = if rename_new(&temp, &other).is_ok() { other } else { temp };
                let name = at.file_name().unwrap_or_default().display();
                self.fail_why(from, format!("{why}; it is now “{name}”"));
                self.went(from, &at);
            }
        }
    }

    /// One of many is now at `to`.
    fn went(&mut self, from: &Path, to: &Path) {
        self.done(1, 0);
        self.moved.push((from.to_path_buf(), to.to_path_buf()));
        self.job.set(|info| info.made.push(to.to_path_buf()));
    }

    fn remove_empty(&mut self, path: &Path) {
        let gone = match fs::symlink_metadata(path) {
            Err(_) => Err("It is not there any more".to_string()),
            Ok(meta) if meta.is_dir() => fs::remove_dir(path).map_err(|error| {
                if error.raw_os_error() == Some(libc::ENOTEMPTY) {
                    "Something has been put in it since".to_string()
                } else {
                    say(&error)
                }
            }),
            Ok(meta) if meta.len() > 0 => Err("Something has been written in it since".into()),
            Ok(_) => fs::remove_file(path).map_err(|error| say(&error)),
        };
        match gone {
            Ok(()) => self.done(1, 0),
            Err(why) => self.fail_why(path, why),
        }
    }
}
