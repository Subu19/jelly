//! What takes the room in home: one walk on a few quiet threads, the index
//! it makes (a tree of folders, bytes by kind, and the things worth looking
//! at), how that is saved for next time, and what is checked again before
//! any of it is deleted. No drawing here, and nothing here is run on the UI
//! thread but [`Ctl`]'s switches.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, Metadata},
    io::{Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    files::model::{Kind, extension},
    theme,
};

/// The saved file's shape; another number is not read.
const VERSION: u32 = 1;
/// The most the saved file may be, to be written or read.
const MOST: u64 = 8 << 20;
/// Folders (and large files) the tree keeps; the rest are in their parent.
const NODES: usize = 3000;
/// Smaller than this is never a node of its own.
const SMALLEST: u64 = 64 << 10;
/// The most folders in one another kept as a tree: reading it back stops at
/// 128 levels of JSON, and a folder is two.
const DEEPEST: usize = 40;
/// A file this large has a node of its own.
const LEAF: u64 = 8 << 20;
/// "Large files".
pub const LARGE: u64 = 500 * 1000 * 1000;
/// Downloads left alone this long are offered.
const OLD: i64 = 90 * 86_400;
/// The most of each sort of find.
const FINDS: usize = 500;
/// Copies are looked for among files at least this large.
const COPY_LEAST: u64 = 1 << 20;
const COPY_GROUPS: usize = 200;

/// What a thing's room is spent on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cat {
    Pictures,
    Films,
    Music,
    Documents,
    Code,
    Apps,
    Caches,
    Other,
}

pub const KINDS: usize = 8;
pub type Bytes = [u64; KINDS];

impl Cat {
    pub const ALL: [Cat; KINDS] = [
        Cat::Pictures,
        Cat::Films,
        Cat::Music,
        Cat::Documents,
        Cat::Code,
        Cat::Apps,
        Cat::Caches,
        Cat::Other,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Cat::Pictures => "Pictures",
            Cat::Films => "Films",
            Cat::Music => "Music",
            Cat::Documents => "Documents",
            Cat::Code => "Code",
            Cat::Apps => "Apps and games",
            Cat::Caches => "Caches",
            Cat::Other => "Other",
        }
    }

    pub fn colour(self) -> [u8; 3] {
        match self {
            Cat::Pictures => theme::LEAF,
            Cat::Films => theme::LILAC,
            Cat::Music => theme::HONEY,
            Cat::Documents => theme::SKY,
            Cat::Code => theme::MINT,
            Cat::Apps => theme::AMBER,
            Cat::Caches => theme::ROSE,
            Cat::Other => theme::SLATE,
        }
    }

    /// By the name's ending.
    pub fn of(name: &str) -> Cat {
        match extension(name).as_str() {
            "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "raf" | "orf" | "xcf" | "psd"
            | "kra" => return Cat::Pictures,
            "flatpak" | "flatpakref" | "snap" | "deb" | "rpm" | "apk" | "msi" | "jar" => {
                return Cat::Apps;
            }
            _ => {}
        }
        match Kind::of(name, false) {
            Kind::Image => Cat::Pictures,
            Kind::Video => Cat::Films,
            Kind::Audio => Cat::Music,
            Kind::Text | Kind::Document | Kind::Pdf => Cat::Documents,
            Kind::Code => Cat::Code,
            Kind::Program => Cat::Apps,
            Kind::Archive | Kind::Folder | Kind::Other => Cat::Other,
        }
    }
}

pub fn sum(kinds: &Bytes) -> u64 {
    kinds.iter().sum()
}

fn add(into: &mut Bytes, from: &Bytes) {
    into.iter_mut().zip(from).for_each(|(a, b)| *a += b);
}

fn take(from: &mut Bytes, what: &Bytes) {
    from.iter_mut().zip(what).for_each(|(a, b)| *a = a.saturating_sub(*b));
}

fn one(cat: Cat, bytes: u64) -> Bytes {
    let mut kinds = Bytes::default();
    kinds[cat as usize] = bytes;
    kinds
}

/// The kind most of it is.
pub fn main_kind(kinds: &Bytes) -> Cat {
    Cat::ALL.into_iter().max_by_key(|c| kinds[*c as usize]).unwrap_or(Cat::Other)
}

/// A folder, or a large file, with all that is below it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    pub kinds: Bytes,
    #[serde(default)]
    pub file: bool,
    /// Largest first. What they do not add up to is in the folder's smaller
    /// things.
    #[serde(default)]
    pub children: Vec<Node>,
}

impl Node {
    pub fn bytes(&self) -> u64 {
        sum(&self.kinds)
    }

    /// The folder these names lead to from here.
    pub fn at(&self, names: &[String]) -> Option<&Node> {
        names.iter().try_fold(self, |node, name| node.children.iter().find(|c| c.name == *name))
    }
}

/// What a thing was when it was found, to know it is still that one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub ino: u64,
    pub len: u64,
    pub mtime: i64,
    pub dir: bool,
}

impl Stamp {
    fn of(meta: &Metadata) -> Stamp {
        Stamp { ino: meta.ino(), len: meta.len(), mtime: meta.mtime(), dir: meta.is_dir() }
    }

    /// The same thing: a file unchanged; a folder the same folder, as what
    /// is in a cache changes all the time.
    pub fn same(&self, path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|meta| {
            let now = Stamp::of(&meta);
            !meta.is_symlink()
                && now.ino == self.ino
                && now.dir == self.dir
                && (self.dir || (now.len == self.len && now.mtime == self.mtime))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Build {
    Node,
    Cargo,
    Python,
    Gradle,
}

impl Build {
    fn named(name: &str) -> Option<Build> {
        match name {
            "node_modules" => Some(Build::Node),
            "target" => Some(Build::Cargo),
            "__pycache__" => Some(Build::Python),
            ".gradle" => Some(Build::Gradle),
            _ => None,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Build::Node => "Packages npm fetches again",
            Build::Cargo => "Rust's compiled files",
            Build::Python => "Python's compiled files",
            Build::Gradle => "Gradle's build files",
        }
    }

    /// Whether the project's own file stands beside `dir`, which is what
    /// says these are made again from it.
    pub fn beside(self, dir: &Path) -> bool {
        let Some(parent) = dir.parent() else { return false };
        let has = |names: &[&str]| names.iter().any(|n| parent.join(n).is_file());
        match self {
            Build::Node => has(&["package.json"]),
            Build::Cargo => has(&["Cargo.toml"]) && dir.join("CACHEDIR.TAG").is_file(),
            Build::Python => fs::read_dir(parent).is_ok_and(|items| {
                items.flatten().any(|i| i.path().extension().is_some_and(|e| e == "py"))
            }),
            Build::Gradle => {
                has(&["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"])
            }
        }
    }
}

/// Something worth looking at: a cache, a build's leftovers, an old
/// download, a large file or a copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Find {
    pub path: PathBuf,
    pub bytes: u64,
    pub stamp: Stamp,
    pub cat: Cat,
    /// When it or anything in it last changed, in seconds since 1970.
    pub newest: i64,
    #[serde(default)]
    pub build: Option<Build>,
}

impl Find {
    /// [`Find::still`], and for a folder of the user's own nothing added to
    /// it or taken from it since.
    pub fn untouched(&self) -> bool {
        self.still()
            && (!self.stamp.dir
                || fs::symlink_metadata(&self.path).is_ok_and(|m| m.mtime() == self.stamp.mtime))
    }

    /// Still what was found, and a build's project still beside it.
    pub fn still(&self) -> bool {
        self.stamp.same(&self.path) && self.build.is_none_or(|b| b.beside(&self.path))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub version: u32,
    pub home: PathBuf,
    /// When it was counted, in seconds since 1970.
    pub at: i64,
    /// Free space on home's disk then, or after the last deleting here.
    pub free: u64,
    pub tree: Node,
    pub caches: Vec<Find>,
    pub builds: Vec<Find>,
    pub downloads: Vec<Find>,
    pub large: Vec<Find>,
    /// Folders that could not be read.
    pub denied: u64,
}

/// Whether what was saved is too old to stand: none, over a day old, or the
/// disk's free space has moved by over 2%.
pub fn count_again(saved: Option<&Index>, now: i64, free: u64, total: u64) -> bool {
    let Some(saved) = saved else { return true };
    now - saved.at > 86_400 || free.abs_diff(saved.free).saturating_mul(50) > total
}

impl Index {
    /// Written whole, then renamed into place.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let json = serde_json::to_vec(self)?;
        if json.len() as u64 > MOST {
            return Err(std::io::Error::other("the storage index is too large to keep"));
        }
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        let part = file.with_extension(format!("{}.part", std::process::id()));
        fs::write(&part, json)?;
        fs::rename(&part, file)
    }

    /// What was saved of this home; a broken or other file is none.
    pub fn load(file: &Path, home: &Path) -> Option<Index> {
        if fs::metadata(file).ok()?.len() > MOST {
            return None;
        }
        let index: Index = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        (index.version == VERSION && index.home == home).then_some(index)
    }

    fn finds_mut(&mut self) -> [&mut Vec<Find>; 4] {
        [&mut self.caches, &mut self.builds, &mut self.downloads, &mut self.large]
    }

    fn names(&self, path: &Path) -> Option<Vec<String>> {
        let rel = path.strip_prefix(&self.home).ok()?;
        Some(rel.iter().map(|n| n.to_string_lossy().into_owned()).collect())
    }

    /// Takes `path` out, after it was deleted: from the tree and the finds,
    /// without a walk. Its bytes by kind are given back; `kinds` says what
    /// they were when the index does not know (something in a folded folder).
    pub fn remove(&mut self, path: &Path, kinds: Option<Bytes>) -> Bytes {
        let Some(names) = self.names(path).filter(|n| !n.is_empty()) else {
            return Bytes::default();
        };
        let known = self.tree.at(&names).map(|node| node.kinds).or(kinds).or_else(|| {
            let found = self.finds_mut().into_iter().flat_map(|v| v.iter());
            found.filter(|f| f.path == path).map(|f| one(f.cat, f.bytes)).next()
        });
        for finds in self.finds_mut() {
            finds.retain(|f| !f.path.starts_with(path));
        }
        let Some(known) = known else { return Bytes::default() };
        take(&mut self.tree.kinds, &known);
        let mut node = &mut self.tree;
        for (depth, name) in names.iter().enumerate() {
            let Some(at) = node.children.iter().position(|c| c.name == *name) else { break };
            if depth + 1 == names.len() {
                node.children.remove(at);
                break;
            }
            take(&mut node.children[at].kinds, &known);
            node = &mut node.children[at];
        }
        known
    }

    /// Puts bytes under `path`'s folders: what went to the trash is still
    /// in home.
    pub fn grow(&mut self, path: &Path, bytes: u64) {
        let Some(names) = self.names(path) else { return };
        let more = one(Cat::Other, bytes);
        add(&mut self.tree.kinds, &more);
        let mut node = &mut self.tree;
        for name in &names {
            let Some(at) = node.children.iter().position(|c| c.name == *name) else { break };
            add(&mut node.children[at].kinds, &more);
            node = &mut node.children[at];
        }
    }
}

/// The folders a walk knows by their place.
#[derive(Clone, Debug)]
pub struct Places {
    pub home: PathBuf,
    pub cache: PathBuf,
    pub downloads: PathBuf,
    pub trash: PathBuf,
}

/// The counts of a walk under way, for the page to show as they come.
#[derive(Default, Clone)]
pub struct Found {
    pub files: u64,
    pub kinds: Bytes,
    /// Home's own folders, by name.
    pub tops: Vec<(String, Bytes)>,
}

impl Found {
    /// What has been found so far, as a tree the page draws like any other.
    pub fn tree(&self) -> Node {
        let mut children: Vec<Node> = self
            .tops
            .iter()
            .map(|(name, kinds)| Node { name: name.clone(), kinds: *kinds, ..Node::default() })
            .collect();
        children.sort_by_key(|c| std::cmp::Reverse(c.bytes()));
        Node { kinds: self.kinds, children, ..Node::default() }
    }
}

/// The switches of a walk, and what it tells.
#[derive(Default)]
pub struct Ctl {
    /// Parked while set; [`Ctl::resume`] goes on.
    pub pause: Arc<AtomicBool>,
    /// Parked for good after this many folders: for pictures of a first count.
    pub hold: Option<usize>,
    stop: AtomicBool,
    wake: (Mutex<()>, Condvar),
    pub found: Mutex<Found>,
    /// Called from the walk's threads when there is something new to show.
    tell: Mutex<Option<Box<dyn Fn() + Send>>>,
    dirs: AtomicUsize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ctl {
    pub fn new(hold: Option<usize>) -> Ctl {
        Ctl { hold, ..Ctl::default() }
    }

    pub fn on_news(&self, tell: impl Fn() + Send + 'static) {
        *lock(&self.tell) = Some(Box::new(tell));
    }

    pub fn tell(&self) {
        if let Some(tell) = &*lock(&self.tell) {
            tell();
        }
    }

    pub fn resume(&self) {
        let _held = lock(&self.wake.0);
        self.pause.store(false, Relaxed);
        self.wake.1.notify_all();
    }

    /// Ends a walk for good.
    #[cfg(test)]
    pub fn stop(&self) {
        let _held = lock(&self.wake.0);
        self.stop.store(true, Relaxed);
        self.wake.1.notify_all();
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }

    fn parked(&self) -> bool {
        !self.stopped()
            && (self.pause.load(Relaxed) || self.hold.is_some_and(|n| self.dirs.load(Relaxed) >= n))
    }

    /// Waits out a pause; false once stopped.
    fn go_on(&self) -> bool {
        if self.parked() {
            self.tell();
            let mut held = lock(&self.wake.0);
            while self.parked() {
                held = self.wake.1.wait(held).unwrap_or_else(PoisonError::into_inner);
            }
        }
        !self.stopped()
    }
}

/// A walk's thread gives way to everything else.
fn quiet_thread() {
    // SAFETY: both only lower this thread's own priority; a refusal changes
    // nothing.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        // This thread (who = 0), best effort, the lowest level.
        libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
    }
}

/// Where a folder's files are counted to.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Plain,
    All(Cat),
}

impl Zone {
    /// The zone of a folder `name` in one of this zone. A cache is a cache
    /// wherever it is; else what is above decides.
    fn inside(self, name: &str, project: bool, parent: &str) -> Zone {
        if matches!(
            name,
            ".cache"
                | "cache"
                | "Cache"
                | "Caches"
                | "cache2"
                | "CacheStorage"
                | "Code Cache"
                | "GPUCache"
                | "__pycache__"
                | "_cacache"
        ) {
            return Zone::All(Cat::Caches);
        }
        match self {
            Zone::All(cat) => Zone::All(cat),
            Zone::Plain if matches!(name, "node_modules" | ".cargo" | ".rustup" | ".npm") => {
                Zone::All(Cat::Code)
            }
            Zone::Plain
                if matches!(
                    name,
                    "Steam" | ".steam" | "Games" | "flatpak" | "lutris" | "heroic" | ".wine"
                ) || (name == "app" && parent == ".var") =>
            {
                Zone::All(Cat::Apps)
            }
            Zone::Plain if project => Zone::All(Cat::Code),
            Zone::Plain => Zone::Plain,
        }
    }
}

/// A folder to read.
struct Job {
    id: u32,
    path: PathBuf,
    zone: Zone,
    /// Below a folder whose name begins with a dot.
    hidden: bool,
    /// Inside a cache or a build already offered.
    offered: bool,
    /// Which of home's folders it is under.
    top: Option<u32>,
}

struct Entry {
    parent: u32,
    name: String,
    /// Kept for what becomes a find.
    find: Option<(PathBuf, Stamp, Cat, Option<Build>, Sort)>,
    kinds: Bytes,
    newest: i64,
    file: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Cache,
    Build,
    Download,
    Large,
}

struct Walking {
    todo: Vec<Job>,
    busy: usize,
    entries: Vec<Entry>,
    /// Files with more than one name, counted once.
    linked: HashSet<(u64, u64)>,
    finds: Vec<(Sort, Find)>,
    denied: u64,
    told: Instant,
}

struct Walk<'a> {
    places: &'a Places,
    ctl: &'a Ctl,
    dev: u64,
    state: Mutex<Walking>,
    more: Condvar,
}

/// Counts everything in home, on up to four quiet threads. Only home's own
/// filesystem, links not followed, a file with two names counted once, and
/// room as the disk gives it (blocks). `None` when stopped, or when home
/// cannot be read at all.
pub fn scan(places: &Places, ctl: &Ctl) -> Option<Index> {
    let meta = fs::symlink_metadata(&places.home).ok()?;
    let at = chrono::Utc::now().timestamp();
    let root = Entry {
        parent: 0,
        name: String::new(),
        find: None,
        kinds: one(Cat::Other, meta.blocks() * 512),
        newest: 0,
        file: false,
    };
    let job = Job {
        id: 0,
        path: places.home.clone(),
        zone: Zone::Plain,
        hidden: false,
        offered: false,
        top: None,
    };
    let walk = Walk {
        places,
        ctl,
        dev: meta.dev(),
        state: Mutex::new(Walking {
            todo: vec![job],
            busy: 0,
            entries: vec![root],
            linked: HashSet::new(),
            finds: Vec::new(),
            denied: 0,
            told: Instant::now(),
        }),
        more: Condvar::new(),
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(4);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                quiet_thread();
                walk.work(at);
            });
        }
    });
    if ctl.stopped() {
        return None;
    }
    let state = walk.state.into_inner().unwrap_or_else(PoisonError::into_inner);
    Some(assemble(state, places, at))
}

impl Walk<'_> {
    fn work(&self, now: i64) {
        loop {
            if !self.ctl.go_on() {
                break;
            }
            let job = {
                let mut state = lock(&self.state);
                while state.todo.is_empty() && state.busy > 0 && !self.ctl.stopped() {
                    state = self.more.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                let Some(job) = state.todo.pop() else { break };
                state.busy += 1;
                job
            };
            self.read(job, now);
            self.ctl.dirs.fetch_add(1, Relaxed);
            lock(&self.state).busy -= 1;
            self.more.notify_all();
        }
        self.more.notify_all();
    }

    fn read(&self, job: Job, now: i64) {
        let Ok(items) = fs::read_dir(&job.path) else {
            lock(&self.state).denied += 1;
            return;
        };
        let items: Vec<(std::ffi::OsString, Metadata)> =
            items.flatten().filter_map(|i| Some((i.file_name(), i.metadata().ok()?))).collect();
        let parent_name = job.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Either set to home itself would offer everything in it.
        let at_cache = job.path == self.places.cache && job.path != self.places.home;
        let at_downloads = job.path == self.places.downloads && job.path != self.places.home;
        let in_trash = job.path.starts_with(&self.places.trash);

        let mut kinds = Bytes::default();
        let (mut files, mut newest) = (0u64, 0i64);
        let mut below = Vec::new();
        let mut finds = Vec::new();
        let mut leaves = Vec::new();
        for (name, meta) in items {
            let path = job.path.join(&name);
            let name = name.to_string_lossy().into_owned();
            let room = meta.blocks() * 512;
            let changed = meta.mtime().max(meta.ctime());
            newest = newest.max(changed);
            if meta.is_dir() {
                // Another filesystem is not home's room.
                if meta.dev() != self.dev {
                    continue;
                }
                let project = path.join(".git").exists()
                    || path.join("Cargo.toml").is_file()
                    || path.join("package.json").is_file();
                let zone = job.zone.inside(&name, project, &parent_name);
                let hidden = job.hidden || name.starts_with('.');
                // `.gradle` is itself hidden; only what is above counts.
                let build = Build::named(&name)
                    .filter(|_| !job.hidden && !job.offered)
                    .filter(|_| !matches!(job.zone, Zone::All(Cat::Apps | Cat::Caches)))
                    .filter(|b| b.beside(&path));
                // `.var/app/<app>/cache` is that app's.
                let flatpak =
                    name == "cache" && job.path.parent().is_some_and(|p| p.ends_with(".var/app"));
                let sort = match () {
                    _ if job.offered => None,
                    _ if at_cache || flatpak => Some(Sort::Cache),
                    _ if build.is_some() => Some(Sort::Build),
                    _ if at_downloads && !name.starts_with('.') => Some(Sort::Download),
                    _ => None,
                };
                let offered = job.offered || matches!(sort, Some(Sort::Cache | Sort::Build));
                let cat = match zone {
                    Zone::All(cat) => cat,
                    Zone::Plain => Cat::Other,
                };
                let find = sort.and_then(|sort| {
                    // A path that cannot be saved is counted and not offered.
                    path.to_str()?;
                    Some((path.clone(), Stamp::of(&meta), cat, build, sort))
                });
                below.push((path, name, zone, hidden, offered, find, room, changed));
                continue;
            }
            if meta.nlink() > 1 && !lock(&self.state).linked.insert((meta.dev(), meta.ino())) {
                continue;
            }
            let cat = match job.zone {
                Zone::All(cat) => cat,
                Zone::Plain => Cat::of(&name),
            };
            kinds[cat as usize] += room;
            files += 1;
            if !meta.is_file() {
                continue;
            }
            let found = |sort| {
                path.to_str()?;
                let find = Find {
                    path: path.clone(),
                    bytes: room,
                    stamp: Stamp::of(&meta),
                    cat,
                    newest: changed,
                    build: None,
                };
                Some((sort, find))
            };
            if at_cache && !job.offered {
                finds.extend(found(Sort::Cache));
            }
            let downloaded = at_downloads && !name.starts_with('.') && changed + OLD < now;
            if downloaded {
                finds.extend(found(Sort::Download));
            }
            let games = job.zone == Zone::All(Cat::Apps);
            if room >= LARGE && !job.offered && !in_trash && !games {
                finds.extend(found(Sort::Large));
            }
            if room >= LEAF {
                leaves.push((name, one(cat, room), changed));
            }
        }
        // Leaves are counted by their own node, not their folder's.
        let mine = kinds;
        for (_, leaf, _) in &leaves {
            take(&mut kinds, leaf);
        }

        let mut state = lock(&self.state);
        let mut under = mine;
        add(&mut state.entries[job.id as usize].kinds, &kinds);
        let entry = &mut state.entries[job.id as usize];
        entry.newest = entry.newest.max(newest);
        state.finds.append(&mut finds);
        for (name, kinds, newest) in leaves {
            state.entries.push(Entry {
                parent: job.id,
                name,
                find: None,
                kinds,
                newest,
                file: true,
            });
        }
        let mut tops = Vec::new();
        for (path, name, zone, hidden, offered, find, room, changed) in below {
            let id = state.entries.len() as u32;
            let top = job.top.or_else(|| {
                tops.push(name.clone());
                None
            });
            let own = one(Cat::Other, room);
            add(&mut under, &own);
            state.entries.push(Entry {
                parent: job.id,
                name,
                find,
                kinds: own,
                newest: changed,
                file: false,
            });
            state.todo.push(Job { id, path, zone, hidden, offered, top: top.or(Some(id)) });
        }
        let tell = state.told.elapsed() > Duration::from_millis(150);
        if tell {
            state.told = Instant::now();
        }
        // The names of home's folders, by their entry, for the counts so far.
        let top = job.top.map(|id| state.entries[id as usize].name.clone());
        drop(state);
        {
            let mut found = lock(&self.ctl.found);
            found.files += files;
            add(&mut found.kinds, &under);
            match top {
                Some(top) => {
                    if let Some((_, kinds)) = found.tops.iter_mut().find(|(n, _)| *n == top) {
                        add(kinds, &under);
                    }
                }
                // Home itself: its folders, their own room not yet counted.
                None => found.tops.extend(tops.into_iter().map(|name| (name, Bytes::default()))),
            }
        }
        self.more.notify_all();
        if tell {
            self.ctl.tell();
        }
    }
}

/// Folds each folder into the one above it and keeps the largest as a tree.
fn assemble(state: Walking, places: &Places, at: i64) -> Index {
    let Walking { mut entries, finds, denied, .. } = state;
    // A folder is pushed after the one above it, so backwards sums it all.
    for id in (1..entries.len()).rev() {
        let (kinds, newest, parent) =
            (entries[id].kinds, entries[id].newest, entries[id].parent as usize);
        add(&mut entries[parent].kinds, &kinds);
        entries[parent].newest = entries[parent].newest.max(newest);
    }
    let mut index =
        Index { version: VERSION, home: places.home.clone(), at, denied, ..Index::default() };
    let mut all: Vec<(Sort, Find)> = finds;
    for entry in &entries {
        let Some((path, stamp, cat, build, sort)) = &entry.find else { continue };
        if *sort == Sort::Download && entry.newest + OLD >= at {
            continue;
        }
        let find = Find {
            path: path.clone(),
            bytes: sum(&entry.kinds),
            stamp: *stamp,
            cat: *cat,
            newest: entry.newest,
            build: *build,
        };
        all.push((*sort, find));
    }
    all.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.1.path.cmp(&b.1.path)));
    for (sort, find) in all {
        let list = match sort {
            Sort::Cache => &mut index.caches,
            Sort::Build => &mut index.builds,
            Sort::Download => &mut index.downloads,
            Sort::Large => &mut index.large,
        };
        if list.len() < FINDS {
            list.push(find);
        }
    }

    // The largest: a folder is never smaller than what is in it and comes
    // before it, so what is kept is always joined to home.
    let mut kept: Vec<usize> =
        (1..entries.len()).filter(|&id| sum(&entries[id].kinds) >= SMALLEST).collect();
    kept.sort_by_key(|&id| (std::cmp::Reverse(sum(&entries[id].kinds)), id));
    kept.truncate(NODES);
    let mut under: HashMap<usize, Vec<usize>> = HashMap::new();
    for id in kept {
        under.entry(entries[id].parent as usize).or_default().push(id);
    }
    fn node(id: usize, deep: usize, entries: &[Entry], under: &HashMap<usize, Vec<usize>>) -> Node {
        let inside = under.get(&id).filter(|_| deep < DEEPEST);
        let children = inside.map_or_else(Vec::new, |ids| {
            ids.iter().map(|&child| node(child, deep + 1, entries, under)).collect()
        });
        let entry = &entries[id];
        Node { name: entry.name.clone(), kinds: entry.kinds, file: entry.file, children }
    }
    index.tree = node(0, 0, &entries, &under);
    index
}

/// Files that are there more than once, the most room to win first: the same
/// size, then the same ends, then the same all through. Only home's own
/// files: hidden folders, builds, caches and games are left alone.
pub fn copies(home: &Path, ctl: &Ctl) -> Option<Vec<Vec<Find>>> {
    quiet_thread();
    let dev = fs::symlink_metadata(home).ok()?.dev();
    let mut sizes: HashMap<u64, Vec<Find>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut todo = vec![home.to_path_buf()];
    while let Some(dir) = todo.pop() {
        if !ctl.go_on() {
            return None;
        }
        for item in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(meta) = item.metadata() else { continue };
            let (path, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            if meta.is_dir() {
                let skip = name.starts_with('.')
                    || meta.dev() != dev
                    || Zone::Plain.inside(&name, false, "") != Zone::Plain
                    || Build::named(&name).is_some_and(|b| b.beside(&path));
                if !skip {
                    todo.push(path);
                }
                continue;
            }
            if !meta.is_file()
                || meta.len() < COPY_LEAST
                || path.to_str().is_none()
                || !seen.insert((meta.dev(), meta.ino()))
            {
                continue;
            }
            sizes.entry(meta.len()).or_default().push(Find {
                bytes: meta.blocks() * 512,
                stamp: Stamp::of(&meta),
                cat: Cat::of(&name),
                newest: meta.mtime(),
                build: None,
                path,
            });
        }
        lock(&ctl.found).files += 1;
    }
    let mut groups = Vec::new();
    let mut told = Instant::now();
    for same_size in sizes.into_values().filter(|v| v.len() > 1) {
        for same_ends in alike(same_size, ctl, false)? {
            groups.extend(alike(same_ends, ctl, true)?);
        }
        if told.elapsed() > Duration::from_millis(150) {
            told = Instant::now();
            ctl.tell();
        }
    }
    for group in &mut groups {
        // The oldest first: the one kept when all are chosen.
        group.sort_by(|a, b| a.newest.cmp(&b.newest).then_with(|| a.path.cmp(&b.path)));
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g[0].bytes.saturating_mul(g.len() as u64 - 1)));
    groups.truncate(COPY_GROUPS);
    Some(groups)
}

/// The sets of two or more of `files` that hash alike.
fn alike(files: Vec<Find>, ctl: &Ctl, whole: bool) -> Option<Vec<Vec<Find>>> {
    let mut by: HashMap<[u8; 32], Vec<Find>> = HashMap::new();
    for file in files {
        if !ctl.go_on() {
            return None;
        }
        if let Some(digest) = digest(&file.path, whole, ctl) {
            by.entry(digest).or_default().push(file);
        }
    }
    Some(by.into_values().filter(|v| v.len() > 1).collect())
}

fn digest(path: &Path, whole: bool, ctl: &Ctl) -> Option<[u8; 32]> {
    const END: u64 = 64 << 10;
    let mut file = fs::File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; END as usize];
    if whole {
        loop {
            if !ctl.go_on() {
                return None;
            }
            match file.read(&mut buffer).ok()? {
                0 => break,
                n => hash.update(&buffer[..n]),
            }
        }
    } else {
        let len = file.metadata().ok()?.len();
        for from in [0, len.saturating_sub(END)] {
            file.seek(SeekFrom::Start(from)).ok()?;
            let n = file.read(&mut buffer).ok()?;
            hash.update(&buffer[..n]);
        }
    }
    Some(hash.finalize().into())
}

/// Chooses or lets go of a copy, never leaving its group with none unchosen.
pub fn choose_copy(groups: &[Vec<Find>], chosen: &mut HashSet<PathBuf>, path: &Path) {
    if chosen.remove(path) {
        return;
    }
    let group = groups.iter().find(|g| g.iter().any(|f| f.path == path));
    let spare =
        group.is_some_and(|g| g.iter().any(|f| f.path != path && !chosen.contains(&f.path)));
    if spare {
        chosen.insert(path.to_path_buf());
    }
}

/// All but one of each group: what "choose all" chooses.
pub fn all_but_one(groups: &[Vec<Find>]) -> HashSet<PathBuf> {
    groups.iter().flat_map(|g| g.iter().skip(1)).map(|f| f.path.clone()).collect()
}

/// Of the chosen copies, those still what they were, in a group that still
/// has one of the same left behind.
pub fn copies_to_go(groups: &[Vec<Find>], chosen: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let mut go = Vec::new();
    for group in groups {
        if group.iter().any(|f| !chosen.contains(&f.path) && f.still()) {
            let found = group.iter().filter(|f| chosen.contains(&f.path) && f.still());
            go.extend(found.map(|f| f.path.clone()));
        }
    }
    go
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    pub fn places(home: &Path) -> Places {
        Places {
            home: home.into(),
            cache: home.join(".cache"),
            downloads: home.join("Downloads"),
            trash: home.join(".local/share/Trash"),
        }
    }

    /// A file of `len` bytes that really takes its room.
    pub fn file(path: &Path, len: usize, fill: u8) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![fill; len]).unwrap();
    }

    fn count(home: &Path) -> Index {
        scan(&places(home), &Ctl::default()).unwrap()
    }

    fn names(finds: &[Find], home: &Path) -> Vec<String> {
        let mut names: Vec<String> = finds
            .iter()
            .map(|f| f.path.strip_prefix(home).unwrap().display().to_string())
            .collect();
        names.sort();
        names
    }

    fn of(kinds: &Bytes, cat: Cat) -> u64 {
        kinds[cat as usize]
    }

    #[test]
    fn a_walk_counts_blocks_once_and_follows_no_link() {
        let home = scratch("storage-walk");
        file(&home.join("Pictures/a.png"), 200_000, 1);
        file(&home.join("Videos/film.mkv"), 300_000, 2);
        fs::hard_link(home.join("Pictures/a.png"), home.join("Pictures/again.png")).unwrap();
        std::os::unix::fs::symlink(home.join("Videos"), home.join("link")).unwrap();
        let index = count(&home);
        let pictures = of(&index.tree.kinds, Cat::Pictures);
        assert!((200_000..300_000).contains(&pictures), "once, not twice: {pictures}");
        let films = of(&index.tree.kinds, Cat::Films);
        assert!((300_000..400_000).contains(&films), "not through the link: {films}");
        // `du` says the same, to the block.
        let du = std::process::Command::new("du").args(["-s", "-B1"]).arg(&home).output().unwrap();
        let du: u64 =
            String::from_utf8_lossy(&du.stdout).split_whitespace().next().unwrap().parse().unwrap();
        assert_eq!(index.tree.bytes(), du);
        assert_eq!(index.tree.children.iter().filter(|c| c.name == "Videos").count(), 1);
        let sorted = index.tree.children.windows(2).all(|w| w[0].bytes() >= w[1].bytes());
        assert!(sorted, "largest first");
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_very_deep_folder_is_counted_and_still_read_back() {
        let home = scratch("storage-deep");
        let deep: PathBuf = std::iter::repeat_n("d", 100).collect();
        file(&home.join(deep).join("film.mkv"), 300_000, 1);
        let index = count(&home);
        assert!(index.tree.bytes() >= 300_000);
        let kept = home.join("index.json");
        index.save(&kept).unwrap();
        assert!(Index::load(&kept, &home).is_some_and(|read| read.tree == index.tree));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn kinds_go_by_ending_and_by_where_it_is() {
        assert_eq!(Cat::of("a.JPG"), Cat::Pictures);
        assert_eq!(Cat::of("a.nef"), Cat::Pictures);
        assert_eq!(Cat::of("a.mp4"), Cat::Films);
        assert_eq!(Cat::of("a.flac"), Cat::Music);
        assert_eq!(Cat::of("a.pdf"), Cat::Documents);
        assert_eq!(Cat::of("a.rs"), Cat::Code);
        assert_eq!(Cat::of("a.AppImage"), Cat::Apps);
        assert_eq!(Cat::of("a.zip"), Cat::Other);
        let home = scratch("storage-kinds");
        file(&home.join(".cache/app/x.png"), 100_000, 1);
        file(&home.join("work/.git/HEAD"), 10, 1);
        file(&home.join("work/logo.png"), 100_000, 1);
        file(&home.join(".local/share/Steam/game.mp4"), 100_000, 1);
        let kinds = count(&home).tree.kinds;
        assert_eq!(of(&kinds, Cat::Pictures), 0);
        assert!(of(&kinds, Cat::Caches) >= 100_000);
        assert!(of(&kinds, Cat::Code) >= 100_000);
        assert!(of(&kinds, Cat::Apps) >= 100_000);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn leftovers_are_found_only_beside_their_project() {
        let home = scratch("storage-finds");
        let p = |s: &str| home.join(s);
        file(&p("web/package.json"), 2, 1);
        file(&p("web/node_modules/lib/x.js"), 90_000, 1);
        file(&p("web/node_modules/lib/node_modules/y.js"), 100, 1);
        file(&p("loose/node_modules/x.js"), 100, 1);
        file(&p("rust/Cargo.toml"), 2, 1);
        file(&p("rust/target/CACHEDIR.TAG"), 2, 1);
        file(&p("other/Cargo.toml"), 2, 1);
        file(&p("other/target/out"), 2, 1);
        file(&p("py/a.py"), 2, 1);
        file(&p("py/__pycache__/a.pyc"), 200, 1);
        file(&p("java/build.gradle"), 2, 1);
        file(&p("java/.gradle/x"), 200, 1);
        // An app's own packages, under a hidden folder, are not offered.
        file(&p(".config/editor/ext/package.json"), 2, 1);
        file(&p(".config/editor/ext/node_modules/z.js"), 200, 1);
        file(&p(".cache/mozilla/a"), 200, 1);
        file(&p(".cache/loose-file"), 200, 1);
        file(&p(".var/app/org.x.App/cache/b"), 200, 1);
        file(&p("Downloads/old.zip"), 200, 1);
        file(&p("Downloads/folder/inside"), 200, 1);
        let fresh = count(&home);
        assert_eq!(
            names(&fresh.builds, &home),
            ["java/.gradle", "py/__pycache__", "rust/target", "web/node_modules"]
        );
        assert_eq!(
            names(&fresh.caches, &home),
            [".cache/loose-file", ".cache/mozilla", ".var/app/org.x.App/cache"]
        );
        assert!(fresh.downloads.is_empty(), "nothing is 90 days old yet");
        assert!(fresh.large.is_empty());
        assert!(fresh.builds.iter().all(Find::still));
        // A project's file gone: its leftovers are no longer offered.
        let node = fresh.builds.iter().find(|f| f.path.ends_with("node_modules")).unwrap();
        fs::remove_file(p("web/package.json")).unwrap();
        assert!(!node.still());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn downloads_left_alone_are_the_ones_nothing_has_touched() {
        let home = scratch("storage-old");
        file(&home.join("Downloads/old.zip"), 100, 1);
        file(&home.join("Downloads/set/inside"), 100, 1);
        let places = places(&home);
        let walk = |later: i64| {
            let ctl = Ctl::default();
            let now = chrono::Utc::now().timestamp() + later;
            let root = fs::symlink_metadata(&home).unwrap();
            let walk = Walk {
                places: &places,
                ctl: &ctl,
                dev: root.dev(),
                state: Mutex::new(Walking {
                    todo: vec![Job {
                        id: 0,
                        path: home.clone(),
                        zone: Zone::Plain,
                        hidden: false,
                        offered: false,
                        top: None,
                    }],
                    busy: 0,
                    entries: vec![Entry {
                        parent: 0,
                        name: String::new(),
                        find: None,
                        kinds: Bytes::default(),
                        newest: 0,
                        file: false,
                    }],
                    linked: HashSet::new(),
                    finds: Vec::new(),
                    denied: 0,
                    told: Instant::now(),
                }),
                more: Condvar::new(),
            };
            walk.work(now);
            assemble(walk.state.into_inner().unwrap(), &places, now)
        };
        assert!(walk(0).downloads.is_empty());
        assert_eq!(names(&walk(OLD + 60).downloads, &home), ["Downloads/old.zip", "Downloads/set"]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn downloads_or_cache_set_to_home_offer_nothing() {
        let home = scratch("storage-home-is-all");
        file(&home.join("keep/me"), 100, 1);
        let all = Places { cache: home.clone(), downloads: home.clone(), ..places(&home) };
        let index = scan(&all, &Ctl::default()).unwrap();
        assert!(index.caches.is_empty() && index.downloads.is_empty());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn it_counts_again_when_old_or_the_disk_has_moved() {
        let index = Index { at: 1000, free: 500, ..Index::default() };
        assert!(count_again(None, 1000, 500, 1000));
        assert!(!count_again(Some(&index), 1000 + 86_400, 500, 1000));
        assert!(count_again(Some(&index), 1001 + 86_400, 500, 1000));
        assert!(!count_again(Some(&index), 1000, 520, 1000), "2% is not over 2%");
        assert!(count_again(Some(&index), 1000, 521, 1000));
        assert!(count_again(Some(&index), 1000, 479, 1000));
    }

    #[test]
    fn a_saved_index_comes_back_and_a_broken_one_is_none() {
        let home = scratch("storage-save");
        file(&home.join("Music/a.mp3"), 100_000, 1);
        let index = count(&home);
        let saved = home.join(".cache/jelly/storage.json");
        index.save(&saved).unwrap();
        assert_eq!(Index::load(&saved, &home), Some(index.clone()));
        assert_eq!(Index::load(&saved, Path::new("/elsewhere")), None);
        let other = Index { version: 99, ..index };
        other.save(&saved).unwrap();
        assert_eq!(Index::load(&saved, &home), None);
        fs::write(&saved, "{\"version\":1,").unwrap();
        assert_eq!(Index::load(&saved, &home), None);
        assert!(
            !fs::read_dir(saved.parent().unwrap())
                .unwrap()
                .flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "part"))
        );
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn deleting_takes_its_room_out_without_a_walk() {
        let home = scratch("storage-remove");
        file(&home.join("Videos/trip/a.mkv"), 200_000, 1);
        file(&home.join("Videos/b.mkv"), 100_000, 1);
        file(&home.join("web/package.json"), 2, 1);
        file(&home.join("web/node_modules/x.js"), 100_000, 1);
        let mut index = count(&home);
        let (all, films) = (index.tree.bytes(), of(&index.tree.kinds, Cat::Films));
        let gone = index.remove(&home.join("Videos/trip"), None);
        assert!(sum(&gone) >= 200_000);
        assert_eq!(index.tree.bytes(), all - sum(&gone));
        assert_eq!(of(&index.tree.kinds, Cat::Films), films - of(&gone, Cat::Films));
        let videos = index.tree.at(&["Videos".into()]).unwrap();
        assert!(videos.at(&["trip".into()]).is_none());
        let build = index.builds[0].path.clone();
        index.remove(&build, None);
        assert!(index.builds.is_empty());
        let before = index.tree.bytes();
        index.grow(&home.join(".local/share/Trash/files/x"), 50);
        assert_eq!(index.tree.bytes(), before + 50);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn copies_are_the_same_all_through_and_one_always_stays() {
        let home = scratch("storage-copies");
        let big = COPY_LEAST as usize + 100;
        file(&home.join("a/one.bin"), big, 7);
        file(&home.join("b/two.bin"), big, 7);
        file(&home.join("three.bin"), big, 7);
        // Same size and ends, another middle.
        let mut middle = vec![7u8; big];
        middle[big / 2] = 8;
        fs::write(home.join("middle.bin"), middle).unwrap();
        // Hidden, a build, a hard link and small files are left alone.
        file(&home.join(".hidden/four.bin"), big, 7);
        fs::hard_link(home.join("a/one.bin"), home.join("a/linked.bin")).unwrap();
        file(&home.join("small"), 10, 1);
        file(&home.join("small too"), 10, 1);
        let groups = copies(&home, &Ctl::default()).unwrap();
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].len(), 3);
        let mut chosen = HashSet::new();
        for file in &groups[0] {
            choose_copy(&groups, &mut chosen, &file.path);
        }
        assert_eq!(chosen.len(), 2, "the last cannot be chosen");
        choose_copy(&groups, &mut chosen, &groups[0][0].path);
        assert_eq!(chosen.len(), 1, "but any can be let go");
        let all = all_but_one(&groups);
        assert_eq!(all.len(), 2);
        assert_eq!(copies_to_go(&groups, &all).len(), 2);
        // The one that would stay is gone: none of the others may go.
        fs::remove_file(&groups[0][0].path).unwrap();
        assert!(copies_to_go(&groups, &all).is_empty());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_thing_that_changed_is_no_longer_the_one_found() {
        let home = scratch("storage-stamp");
        file(&home.join("a"), 10, 1);
        let stamp = Stamp::of(&fs::symlink_metadata(home.join("a")).unwrap());
        assert!(stamp.same(&home.join("a")));
        fs::write(home.join("a"), "something else").unwrap();
        assert!(!stamp.same(&home.join("a")));
        fs::remove_file(home.join("a")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", home.join("a")).unwrap();
        assert!(!stamp.same(&home.join("a")));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_stopped_walk_gives_nothing_and_a_held_one_shows_what_it_has() {
        let home = scratch("storage-stop");
        for n in 0..20 {
            file(&home.join(format!("d{n}/f.png")), 5000, 1);
        }
        let stopped = Ctl::default();
        stopped.stop();
        assert!(scan(&places(&home), &stopped).is_none());
        let ctl = Arc::new(Ctl { hold: Some(3), ..Ctl::default() });
        let (tell, told) = std::sync::mpsc::channel();
        ctl.on_news(move || {
            let _ = tell.send(());
        });
        let (walking, places) = (ctl.clone(), places(&home));
        let walk = std::thread::spawn(move || scan(&places, &walking));
        told.recv().unwrap();
        while ctl.dirs.load(Relaxed) < 3 {
            std::thread::yield_now();
        }
        let so_far = ctl.found.lock().unwrap().clone();
        assert!(so_far.files > 0 && !so_far.tree().children.is_empty());
        ctl.stop();
        assert!(walk.join().unwrap().is_none());
        fs::remove_dir_all(&home).unwrap();
    }

    /// Prints how long a walk of 200,000 files takes, the old way (one
    /// thread, folder by folder) and this one:
    /// `cargo test --release walk_of_200k -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn walk_of_200k() {
        let home = scratch("storage-200k");
        for dir in 0..2000 {
            let dir = home.join(format!("d{}/s{}", dir % 40, dir));
            fs::create_dir_all(&dir).unwrap();
            for n in 0..100 {
                fs::write(dir.join(format!("{n}.txt")), "x").unwrap();
            }
        }
        // Once to warm the cache, then each.
        count(&home);
        let stop = AtomicBool::new(false);
        let old = Instant::now();
        for item in fs::read_dir(&home).unwrap().flatten() {
            crate::files::preview::count(&item.path(), &stop, |_, _| {});
        }
        let old = old.elapsed();
        let new = Instant::now();
        let index = count(&home);
        println!("200k files: before {old:?}, after {:?}", new.elapsed());
        assert!(index.tree.bytes() > 0);
        fs::remove_dir_all(&home).unwrap();
    }
}
