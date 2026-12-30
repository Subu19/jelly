//! Storage: how full each disk is and what fills it, what in home takes the
//! room, and the ways to free some. The count of home is saved, so the page
//! opens at once with the last one; home is walked again only when that is
//! old or stands for another disk than now (`index::count_again`), on quiet
//! threads that run only while the page is seen.

mod index;
mod map;
mod page;

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use futures::{
    StreamExt,
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
};
use gpui::{Context, Modifiers, ScrollHandle, UniformListScrollHandle, Window};

use self::{
    index::{Bytes, Cat, Ctl, Find, Index, Places},
    page::{Review, What},
};
use super::{FilesView, Overlay, icons::glyph as g, model::size_text, places::usage};
use crate::fileops::{
    JobInfo, State, Task, World,
    drives::Drive,
    trash::{self, TrashItem},
};

/// A filesystem, as full as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: String,
    pub path: PathBuf,
    pub total: u64,
    pub free: u64,
    /// Home is on it: its bar is split by what the count found.
    pub home: bool,
}

/// Work on threads of its own, kept while the page is closed so that it goes
/// on where it was; parked then, and while unseen.
struct Work<T> {
    ctl: Arc<Ctl>,
    out: Arc<Mutex<Option<T>>>,
    ears: Arc<Mutex<Vec<UnboundedSender<()>>>>,
}

impl<T: Send + Clone + 'static> Work<T> {
    fn begin(hold: Option<usize>, run: impl FnOnce(&Ctl) -> T + Send + 'static) -> Rc<Work<T>> {
        let work =
            Work { ctl: Arc::new(Ctl::new(hold)), out: Arc::default(), ears: Arc::default() };
        let ears: Arc<Mutex<Vec<UnboundedSender<()>>>> = work.ears.clone();
        work.ctl.on_news(move || {
            let mut ears = ears.lock().unwrap_or_else(PoisonError::into_inner);
            ears.retain(|ear| ear.unbounded_send(()).is_ok());
        });
        if !super::shown() {
            work.ctl.pause.store(true, Relaxed);
        }
        super::stop_when_unseen(&work.ctl.pause);
        let (ctl, out) = (work.ctl.clone(), work.out.clone());
        let spawned = std::thread::Builder::new().name("storage".into()).spawn(move || {
            let done = run(&ctl);
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(done);
            ctl.tell();
        });
        if let Err(error) = spawned {
            log::warn!("could not count the storage: {error}");
        }
        Rc::new(work)
    }

    fn listen(&self) -> UnboundedReceiver<()> {
        let (tell, told) = unbounded();
        // What is already there is told at once.
        if self.done().is_some() {
            let _ = tell.unbounded_send(());
        }
        self.ears.lock().unwrap_or_else(PoisonError::into_inner).push(tell);
        told
    }

    fn done(&self) -> Option<T> {
        self.out.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

type Counting = Work<Option<Arc<Index>>>;
type Looking = Work<Option<Arc<Vec<Vec<Find>>>>>;

thread_local! {
    static COUNTING: RefCell<Option<Rc<Counting>>> = const { RefCell::new(None) };
    static LOOKING: RefCell<Option<Rc<Looking>>> = const { RefCell::new(None) };
    /// Pages open: with none, what is under way parks.
    static OPEN: Cell<usize> = const { Cell::new(0) };
}

/// What was moved to the trash, and the count from before it.
type Before = (Vec<PathBuf>, Arc<Index>);

/// The page, while it is shown in a pane.
pub struct Storage {
    id: u64,
    /// The pane it is shown in.
    pub pane: u64,
    /// None while they are read.
    disks: Option<Vec<Disk>>,
    trash: Option<Vec<TrashItem>>,
    /// The last count: the saved one until a new one is ready.
    index: Option<Arc<Index>>,
    /// The saved count has been looked for.
    loaded: bool,
    counting: Option<Rc<Counting>>,
    looking: Option<Rc<Looking>>,
    copies: Option<Arc<Vec<Vec<Find>>>>,
    /// The folder of the map, as names from home.
    inside: Vec<String>,
    review: Option<Review>,
    /// Where the keys are: a block of the map, then the rows.
    cursor: usize,
    /// The keys have been used: the ring shows.
    keyed: bool,
    /// Waiting for the window to be seen again.
    waiting: bool,
    /// What was last moved to the trash, to put back with its count.
    before: Option<Before>,
    /// A deleting for good that has been asked about, with what to check
    /// again when it is agreed to.
    asked: Option<(Task, Vec<Find>)>,
    /// The map's width, as last laid out.
    width: Rc<Cell<f32>>,
    scroll: ScrollHandle,
    list: UniformListScrollHandle,
}

/// Leaving the page parks its work.
impl Drop for Storage {
    fn drop(&mut self) {
        OPEN.set(OPEN.get().saturating_sub(1));
        if OPEN.get() == 0 {
            for ctl in
                [self.counting.as_ref().map(|w| &w.ctl), self.looking.as_ref().map(|w| &w.ctl)]
                    .into_iter()
                    .flatten()
            {
                ctl.pause.store(true, Relaxed);
            }
        }
    }
}

/// Where this filesystem comes from, by the mount table: two subvolumes of
/// one disk have their own device numbers and the same source.
fn source<'a>(mounts: &'a str, path: &Path) -> Option<&'a str> {
    let lines = mounts.lines().filter_map(|line| {
        let (before, after) = line.split_once(" - ")?;
        let point = before.split(' ').nth(4)?;
        Some((point, after.split(' ').nth(1)?))
    });
    let under = lines.filter(|(point, _)| path.starts_with(point));
    under.max_by_key(|(point, _)| point.len()).map(|(_, source)| source)
}

/// Each filesystem once: the system's, home's when it is apart, and every
/// drive mounted, by name. Those that cannot be read are left out.
fn disks(home: &Path, drives: Vec<(String, PathBuf)>, mounts: &str) -> Vec<Disk> {
    let places = [("This computer".to_string(), PathBuf::from("/")), ("Home".into(), home.into())];
    // A disk's source is its own only if it names one: tmpfs and the like
    // all say their own kind.
    let key = |path: &Path, dev: u64| match source(mounts, path) {
        Some(source) if source.starts_with("/dev/") => source.to_string(),
        _ => dev.to_string(),
    };
    let home_key = std::fs::metadata(home).map(|m| key(home, m.dev())).ok();
    let mut seen = HashSet::new();
    let mut disks = Vec::new();
    for (name, path) in places.into_iter().chain(drives) {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        let Some((total, free)) = usage(&path).filter(|(total, _)| *total > 0) else { continue };
        let key = key(&path, meta.dev());
        if !seen.insert(key.clone()) {
            continue;
        }
        let home = home_key.as_ref() == Some(&key);
        disks.push(Disk { name, path, total, free, home });
    }
    disks
}

/// A drive's name in words, as the sidebar says it.
pub fn drive_name(drive: &Drive) -> String {
    match (drive.label.is_empty(), drive.size) {
        (false, _) => drive.label.clone(),
        (true, 0) => drive.device.display().to_string(),
        (true, size) => format!("{} drive", size_text(size)),
    }
}

/// The share of a disk in use, 0 to 1.
pub fn used(total: u64, free: u64) -> f32 {
    match total {
        0 => 0.0,
        _ => (total.saturating_sub(free) as f64 / total as f64) as f32,
    }
}

/// Where the count is saved.
fn saved_at(cache: &Path) -> PathBuf {
    cache.join("jelly/storage.json")
}

/// What opening the page finds: the saved count, and whether to walk home
/// again.
fn opening(saved: &Path, home: &Path, now: i64) -> (Option<Index>, bool) {
    let index = Index::load(saved, home);
    let (total, free) = usage(home).unwrap_or_default();
    let again = index::count_again(index.as_ref(), now, free, total);
    (index, again)
}

/// Walks home and saves what it finds.
fn count(places: &Places, saved: &Path, ctl: &Ctl) -> Option<Arc<Index>> {
    let mut index = index::scan(places, ctl)?;
    index.free = usage(&places.home).map_or(0, |(_, free)| free);
    if let Err(error) = index.save(saved) {
        log::warn!("could not save the storage count: {error}");
    }
    Some(Arc::new(index))
}

impl FilesView {
    /// Whether the pane in use shows the storage page.
    pub(super) fn storage_shown(&self) -> bool {
        self.storage.as_ref().is_some_and(|s| s.pane == self.pane().id)
    }

    pub(super) fn open_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked().is_some() || self.storage_shown() {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.field = None;
        self.band = None;
        self.close_menu(cx);
        OPEN.set(OPEN.get() + 1);
        self.storage = Some(Storage {
            id: NEXT.fetch_add(1, Relaxed),
            pane: self.pane().id,
            disks: None,
            trash: None,
            index: None,
            loaded: false,
            // A count that ended while the page was closed is in the saved file.
            counting: COUNTING.with_borrow(Clone::clone).filter(|w| w.done().is_none()),
            looking: LOOKING.with_borrow(Clone::clone),
            copies: None,
            inside: Vec::new(),
            review: None,
            cursor: 0,
            keyed: false,
            waiting: false,
            before: None,
            asked: None,
            width: Rc::default(),
            scroll: ScrollHandle::new(),
            list: UniformListScrollHandle::new(),
        });
        window.set_window_title("Storage");
        self.storage_listen(cx);
        self.storage_disks(cx);
        let id = self.storage.as_ref().map_or(0, |s| s.id);
        let (saved, home) = (saved_at(&self.dirs.cache), self.dirs.home.clone());
        let work = cx
            .background_executor()
            .spawn(async move { opening(&saved, &home, chrono::Utc::now().timestamp()) });
        cx.spawn(async move |view, cx| {
            let (index, again) = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) else { return };
                storage.loaded = true;
                if storage.index.is_none() {
                    storage.index = index.map(Arc::new);
                }
                if again && storage.counting.is_none() {
                    view.storage_count(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Leaves the page; a count under way parks until it is opened again.
    pub(super) fn close_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.storage.take().is_some() {
            self.went(window, cx);
        }
    }

    /// One step back: out of a review, up the map, then off the page.
    pub(super) fn storage_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.as_mut() else { return };
        if storage.review.take().is_some() {
            cx.notify();
        } else if storage.inside.pop().is_some() {
            storage.cursor = 0;
            cx.notify();
        } else {
            self.close_storage(window, cx);
        }
    }

    /// The disks and the trash, read off the UI thread.
    fn storage_disks(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.storage.as_ref().map(|s| s.id) else { return };
        let home = self.dirs.home.clone();
        let drives: Vec<(String, PathBuf)> =
            self.drives.iter().filter_map(|d| Some((drive_name(d), d.mount.clone()?))).collect();
        let work = cx.background_executor().spawn(async move {
            let mut trash = trash::list(&World::real());
            trash.sort_by_key(|item| std::cmp::Reverse(item.size));
            let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            (disks(&home, drives, &mounts), trash)
        });
        cx.spawn(async move |view, cx| {
            let (disks, trash) = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) else { return };
                storage.disks = Some(disks);
                storage.trash = Some(trash);
                cx.notify();
            });
        })
        .detach();
    }

    fn storage_places(&self) -> Places {
        let home = self.dirs.home.clone();
        let downloads = self.places.iter().find(|p| p.icon == g::DOWNLOADS);
        Places {
            cache: self.dirs.cache.clone(),
            downloads: downloads.map_or_else(|| home.join("Downloads"), |p| p.path.clone()),
            trash: World::real().home_trash,
            home,
        }
    }

    /// Walks home again; what is on the page stays until it is done.
    fn storage_count(&mut self, cx: &mut Context<Self>) {
        let places = self.storage_places();
        let saved = saved_at(&self.dirs.cache);
        let Some(storage) = self.storage.as_mut() else { return };
        if storage.counting.is_some() {
            return;
        }
        // For pictures of a first count: parked after so many folders.
        let hold = std::env::var_os("JELLY_TEST")
            .and(std::env::var("JELLY_TEST_STORAGE_HOLD").ok())
            .and_then(|n| n.parse().ok());
        let work = Work::begin(hold, move |ctl| count(&places, &saved, ctl));
        COUNTING.set(Some(work.clone()));
        storage.counting = Some(work.clone());
        self.storage_hear(work.listen(), cx);
        cx.notify();
    }

    /// Looks for files that are there more than once: only when asked.
    fn storage_look(&mut self, cx: &mut Context<Self>) {
        let home = self.dirs.home.clone();
        let Some(storage) = self.storage.as_mut() else { return };
        if storage.looking.is_some() {
            return;
        }
        let work = Work::begin(None, move |ctl| index::copies(&home, ctl).map(Arc::new));
        LOOKING.set(Some(work.clone()));
        storage.looking = Some(work.clone());
        self.storage_hear(work.listen(), cx);
        cx.notify();
    }

    /// Hears work begun on an earlier opening.
    fn storage_listen(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = &self.storage else { return };
        let ears: Vec<_> = [
            storage.counting.as_ref().map(|w| w.listen()),
            storage.looking.as_ref().map(|w| w.listen()),
        ]
        .into_iter()
        .flatten()
        .collect();
        for ear in ears {
            self.storage_hear(ear, cx);
        }
    }

    fn storage_hear(&mut self, mut ear: UnboundedReceiver<()>, cx: &mut Context<Self>) {
        let Some(id) = self.storage.as_ref().map(|s| s.id) else { return };
        cx.spawn(async move |view, cx| {
            while ear.next().await.is_some() {
                // What piled up is one piece of news.
                while ear.try_recv().is_ok() {}
                let on = view.update(cx, |view, cx| view.storage_news(id, cx));
                if !on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Something to show from the threads; false once there is no one to
    /// show it to.
    fn storage_news(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(storage) = self.storage.as_mut().filter(|s| s.id == id) else { return false };
        if let Some(done) = storage.counting.as_ref().and_then(|w| w.done()) {
            storage.counting = None;
            COUNTING.set(None);
            if done.is_some() {
                storage.index = done;
                storage.loaded = true;
                storage.before = None;
            }
            self.storage_disks(cx);
        }
        let Some(storage) = self.storage.as_mut() else { return false };
        if let Some(done) = storage.looking.as_ref().and_then(|w| w.done()) {
            storage.looking = None;
            LOOKING.set(None);
            storage.copies = done;
        }
        self.storage_go_on(cx);
        cx.notify();
        true
    }

    /// Parked work goes on once the window is seen.
    fn storage_go_on(&mut self, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.as_mut() else { return };
        let ctls: Vec<Arc<Ctl>> = [
            storage.counting.as_ref().map(|w| w.ctl.clone()),
            storage.looking.as_ref().map(|w| w.ctl.clone()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let parked: Vec<_> = ctls.into_iter().filter(|c| c.pause.load(Relaxed)).collect();
        if parked.is_empty() {
            return;
        }
        if super::shown() {
            for ctl in parked {
                super::stop_when_unseen(&ctl.pause);
                ctl.resume();
            }
        } else if !storage.waiting {
            storage.waiting = true;
            let id = storage.id;
            let seen = super::when_shown();
            cx.spawn(async move |view, cx| {
                let _ = seen.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) {
                        storage.waiting = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// A job ended: what it deleted comes out of the count without a walk,
    /// whether or not the page is still open.
    pub(super) fn storage_job(&mut self, info: &JobInfo, cx: &mut Context<Self>) {
        let ended = matches!(info.state, State::Done | State::Failed(_) | State::Cancelled);
        let deletes = matches!(
            info.task,
            Task::Trash(_)
                | Task::Delete(_)
                | Task::Forget(_)
                | Task::EmptyTrash
                | Task::Restore(_)
        );
        if !ended || !deletes {
            return;
        }
        let task = info.task.clone();
        let (home, saved) = (self.dirs.home.clone(), saved_at(&self.dirs.cache));
        let open = self.storage.as_ref().is_some_and(|s| s.index.is_some());
        let work = cx.background_executor().spawn(async move {
            let loaded = if open { None } else { Index::load(&saved, &home).map(Arc::new) };
            (went(&task), usage(&home).map(|(_, free)| free), loaded, saved)
        });
        cx.spawn(async move |view, cx| {
            let (task, free, loaded, saved) = work.await;
            let _ = view.update(cx, |view, cx| {
                // On this thread, so that two jobs ending together both come out.
                let storage = view.storage.as_mut();
                let index = storage.as_ref().and_then(|s| s.index.clone()).or(loaded);
                let Some(index) = index else { return };
                let trash = World::real().home_trash;
                let (copies, before) = match storage {
                    Some(s) => (s.copies.clone(), s.before.take()),
                    None => (None, None),
                };
                let known: Vec<&Find> = copies.iter().flat_map(|c| c.iter().flatten()).collect();
                let (mut new, before) = after(&task, index.clone(), before, &known, &trash);
                if new != index {
                    let mut counted = (*new).clone();
                    counted.free = free.unwrap_or(counted.free);
                    new = Arc::new(counted);
                    let new = new.clone();
                    cx.background_executor()
                        .spawn(async move {
                            if let Err(error) = new.save(&saved) {
                                log::warn!("could not save the storage count: {error}");
                            }
                        })
                        .detach();
                }
                let Some(storage) = view.storage.as_mut() else { return };
                storage.index = Some(new);
                storage.before = before;
                if let Some(copies) = &storage.copies {
                    storage.copies = Some(Arc::new(left(copies, &task)));
                }
                if let Some(review) = &mut storage.review {
                    review.chosen.clear();
                }
                view.storage_disks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks before deleting for good; [`Self::storage_confirmed`] checks
    /// what was found again when the answer is yes.
    fn storage_ask(&mut self, words: String, task: Task, finds: Vec<Find>, cx: &mut Context<Self>) {
        let Some(storage) = self.storage.as_mut() else { return };
        storage.asked = Some((task.clone(), finds));
        self.confirm(words, task, cx);
    }

    /// The answer was yes: true when the question was this page's, which
    /// then starts it itself, after checking each thing once more.
    pub(super) fn storage_confirmed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(storage) = self.storage.as_mut() else { return false };
        let ours = matches!((&self.overlay, &storage.asked),
            (Some(Overlay::Confirm(_, now)), Some((asked, _))) if now == asked);
        if !ours {
            return false;
        }
        let Some((task, finds)) = storage.asked.take() else { return false };
        self.overlay = None;
        // Its surface goes now, not at the next frame: drawn once with no
        // card it would ask for a height of 0, which ends the shell.
        self.pour_dialog(window, cx);
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            match task {
                Task::Forget(items) => {
                    let now = trash::list(&World::real());
                    let all = items.len();
                    let still: Vec<TrashItem> =
                        items.into_iter().filter(|i| now.contains(i)).collect();
                    (all - still.len(), (!still.is_empty()).then_some(Task::Forget(still)))
                }
                _ => {
                    let all = finds.len();
                    let still: Vec<PathBuf> =
                        finds.into_iter().filter(Find::still).map(|f| f.path).collect();
                    (all - still.len(), (!still.is_empty()).then_some(Task::Delete(still)))
                }
            }
        });
        cx.spawn(async move |view, cx| {
            let (changed, task) = work.await;
            let _ = view.update(cx, |view, cx| {
                view.storage_skipped(changed);
                if let Some(task) = task {
                    view.start(task, None, cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn storage_skipped(&mut self, changed: usize) {
        if changed > 0 {
            let words =
                format!("{} changed since counted, and stays", super::model::count_text(changed));
            self.say(words, true);
        }
    }

    /// Moves files of the user's own to the trash, each checked again, as a
    /// job that can be undone.
    fn storage_trash(&mut self, finds: Vec<Find>, cx: &mut Context<Self>) {
        let copies = self.storage.as_ref().and_then(|s| {
            let review = s.review.as_ref().filter(|r| r.what == What::Copies)?;
            Some((s.copies.clone()?, review.chosen.clone()))
        });
        let work = cx.background_executor().spawn(async move {
            let all = finds.len();
            let still: Vec<PathBuf> = match copies {
                // One of each group must still be there to stay.
                Some((groups, chosen)) => index::copies_to_go(&groups, &chosen),
                None => finds.into_iter().filter(Find::untouched).map(|f| f.path).collect(),
            };
            (all.saturating_sub(still.len()), still)
        });
        cx.spawn(async move |view, cx| {
            let (changed, paths) = work.await;
            let _ = view.update(cx, |view, cx| {
                view.storage_skipped(changed);
                if !paths.is_empty() {
                    view.start(Task::Trash(paths), None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The keys on the page; true when one was used.
    pub(super) fn storage_key(
        &mut self,
        key: &str,
        held: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if held.control && key == "z" {
            self.undo(held.shift, cx);
            return true;
        }
        if matches!(key, "escape" | "backspace") || (held.alt && matches!(key, "left" | "up")) {
            self.storage_back(window, cx);
            return true;
        }
        if key == "f5" {
            self.storage_count(cx);
            return true;
        }
        if held.control && key == "a" {
            self.storage_choose_all(cx);
            return true;
        }
        if held.control || held.alt || held.platform {
            return false;
        }
        match self.storage.as_ref().is_some_and(|s| s.review.is_some()) {
            true => self.review_key(key, cx),
            false => self.main_key(key, held.shift, window, cx),
        }
    }
}

/// What a job did delete: of the paths it was given, those now gone.
fn went(task: &Task) -> Task {
    let gone = |path: &Path| path.symlink_metadata().is_err();
    let left = |paths: &[PathBuf]| paths.iter().filter(|p| gone(p)).cloned().collect();
    match task {
        Task::Trash(paths) => Task::Trash(left(paths)),
        Task::Delete(paths) => Task::Delete(left(paths)),
        Task::Forget(items) => {
            Task::Forget(items.iter().filter(|i| gone(&i.file)).cloned().collect())
        }
        other => other.clone(),
    }
}

/// The copies still there, in groups that still have two.
fn left(copies: &[Vec<Find>], task: &Task) -> Vec<Vec<Find>> {
    let (Task::Trash(paths) | Task::Delete(paths)) = task else { return copies.to_vec() };
    copies
        .iter()
        .map(|g| g.iter().filter(|f| !paths.contains(&f.path)).cloned().collect::<Vec<_>>())
        .filter(|g| g.len() > 1)
        .collect()
}

/// The count after a job that [`went`], and what puts it back after a
/// trashing. `copies` says what a copy took, which the index does not keep;
/// `trash` is home's.
fn after(
    task: &Task,
    index: Arc<Index>,
    before: Option<Before>,
    copies: &[&Find],
    trash: &Path,
) -> (Arc<Index>, Option<Before>) {
    let known = |path: &Path| {
        let copy = copies.iter().find(|f| f.path == path)?;
        let mut kinds = Bytes::default();
        kinds[copy.cat as usize] = copy.bytes;
        Some(kinds)
    };
    let mut new = (*index).clone();
    let mut keep = None;
    match task {
        Task::Trash(paths) => {
            for path in paths {
                let kinds: Bytes = new.remove(path, known(path));
                // Still on the disk, and in home.
                new.grow(&trash.join("files/it"), index::sum(&kinds));
            }
            keep = (!paths.is_empty()).then(|| (paths.clone(), index.clone()));
        }
        Task::Delete(paths) => {
            for path in paths {
                new.remove(path, known(path));
            }
        }
        Task::Forget(items) => {
            for item in items {
                let mut kinds = Bytes::default();
                kinds[Cat::Other as usize] = item.size;
                new.remove(&item.file, Some(kinds));
            }
        }
        Task::EmptyTrash => {
            new.remove(&trash.join("files"), None);
        }
        // An undo of the trashing: the count from before it.
        Task::Restore(items) => match before {
            Some((paths, old)) if items.iter().all(|i| paths.contains(&i.original)) => {
                new = (*old).clone();
            }
            other => return (index, other),
        },
        _ => return (index, before),
    }
    (Arc::new(new), keep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn disks_are_each_listed_once_and_measured() {
        let home = scratch("storage-disks");
        // Home, and a "drive" that is the same filesystem: listed once.
        let list = disks(&home, vec![("Stick".into(), home.clone())], "");
        assert!(!list.is_empty() && list.len() <= 2, "{list:?}");
        assert!(list.iter().all(|d| d.free <= d.total));
        assert!(!list.iter().any(|d| d.name == "Stick"), "the same disk again is left out");
        assert_eq!(list.iter().filter(|d| d.home).count(), 1);
        assert!(disks(&home, vec![("Gone".into(), "/no/such/place".into())], "").len() <= 2);
        // Two subvolumes of one disk are one disk.
        let mounts = "1 0 0:1 /@ / rw - btrfs /dev/sda rw\n\
                      2 1 0:2 /@home /home rw - btrfs /dev/sda rw\n";
        assert_eq!(source(mounts, Path::new("/home/me")), Some("/dev/sda"));
        assert_eq!(source(mounts, Path::new("/etc")), Some("/dev/sda"));
        let one = format!("2 1 0:2 /a {} rw - btrfs /dev/sdz rw\n", home.display())
            + "1 0 0:1 /@ / rw - btrfs /dev/sdz rw\n";
        let list = disks(&home, Vec::new(), &one);
        assert_eq!(list.len(), 1, "{list:?}");
        assert!(list[0].home);
        assert_eq!(used(100, 25), 0.75);
        assert_eq!(used(0, 0), 0.0);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_second_opening_does_not_walk() {
        let home = scratch("storage-second");
        index::tests::file(&home.join("Music/a.mp3"), 100_000, 1);
        let places = index::tests::places(&home);
        let saved = saved_at(&places.cache);
        let now = chrono::Utc::now().timestamp();
        let (first, walk) = opening(&saved, &home, now);
        assert!(first.is_none() && walk, "nothing saved: it counts");
        let counted = count(&places, &saved, &Ctl::default()).unwrap();
        let (again, walk) = opening(&saved, &home, now);
        assert_eq!(again.as_ref(), Some(&*counted));
        // Other tests write to the same disk as this one: far less than 2% of
        // any disk they run on.
        assert!(!walk, "the saved count stands");
        assert!(opening(&saved, &home, now + 90_000).1, "a day later it counts again");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_job_comes_out_of_the_count_and_undoing_it_puts_it_back() {
        let home = scratch("storage-after");
        index::tests::file(&home.join("Videos/a.mkv"), 9 << 20, 1);
        let places = index::tests::places(&home);
        let saved = saved_at(&places.cache);
        let index = count(&places, &saved, &Ctl::default()).unwrap();
        let film = home.join("Videos/a.mkv");
        std::fs::remove_file(&film).unwrap();
        let trash = home.join(".local/share/Trash");
        let task = went(&Task::Delete(vec![film.clone(), home.join("Videos")]));
        assert_eq!(task, Task::Delete(vec![film.clone()]), "only what is gone");
        let (now, _) = after(&task, index.clone(), None, &[], &trash);
        assert!(index.tree.bytes() - now.tree.bytes() >= 9 << 20);
        let item = TrashItem {
            original: film.clone(),
            deleted: String::new(),
            size: 200_000,
            dir: false,
            file: home.join("x"),
            info: home.join("y"),
        };
        let kept = Some((vec![film], index.clone()));
        let (back, _) = after(&Task::Restore(vec![item]), now, kept, &[], &trash);
        assert_eq!(back.tree, index.tree);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
