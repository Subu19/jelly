//! Jobs: what was asked, how far it got, and the queues they wait in. One job
//! at a time per destination disk, so two copies to one disk do not fight
//! over it; jobs to different disks run side by side.

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gio::prelude::*;

use super::{
    World,
    trash::TrashItem,
    undo::{Done, History},
    work::{Stop, Work},
};

pub type JobId = u64;

/// Something to do to files.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    Copy {
        sources: Vec<PathBuf>,
        into: PathBuf,
    },
    /// A rename when on one disk, else a copy and then the delete.
    Move {
        sources: Vec<PathBuf>,
        into: PathBuf,
    },
    Trash(Vec<PathBuf>),
    /// Deletes for good. Never the result of anything but asking for it.
    Delete(Vec<PathBuf>),
    /// Numbered "name (2)" when the name is taken.
    NewFolder {
        inside: PathBuf,
        name: OsString,
    },
    NewFile {
        inside: PathBuf,
        name: OsString,
    },
    Rename {
        path: PathBuf,
        name: OsString,
    },
    /// Many at once, each from and to, in one folder each. See
    /// `rename::pairs` for their order.
    RenameMany(Vec<(PathBuf, PathBuf)>),
    /// Back where they were deleted from.
    Restore(Vec<TrashItem>),
    /// Deletes these from the trash for good.
    Forget(Vec<TrashItem>),
    EmptyTrash,
    /// Counts what is inside, into `total_items` and `total_bytes`.
    Size(Vec<PathBuf>),
    /// Drive ids from [`super::drives::Drive`].
    Mount(String),
    Unmount(String),
    Eject(String),
    /// For undo and redo: each from exactly here to exactly there.
    Relocate(Vec<(PathBuf, PathBuf)>),
    CopyTo(Vec<(PathBuf, PathBuf)>),
    /// Undoes a new folder or file, only while it is still empty.
    RemoveEmpty(PathBuf),
    /// Things of one folder into a zip beside them.
    Compress(Vec<PathBuf>),
    /// An archive's things beside it: the one thing in it, or a folder of
    /// its name with them all.
    Extract(PathBuf),
}

fn items(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

impl Task {
    /// The words a list of jobs shows.
    pub fn title(&self) -> String {
        let what = |paths: &[PathBuf]| match paths {
            [one] => format!("“{}”", name(one)),
            _ => items(paths.len()),
        };
        match self {
            Task::Copy { sources, into } => format!("Copying {} to {}", what(sources), name(into)),
            Task::Move { sources, into } => format!("Moving {} to {}", what(sources), name(into)),
            Task::Trash(paths) => format!("Moving {} to the trash", what(paths)),
            Task::Delete(paths) => format!("Deleting {}", what(paths)),
            Task::NewFolder { .. } => "Making a folder".into(),
            Task::NewFile { .. } => "Making a file".into(),
            Task::Rename { path, name } => {
                format!("Renaming {} to “{}”", what(std::slice::from_ref(path)), name.display())
            }
            Task::RenameMany(pairs) => format!("Renaming {}", items(pairs.len())),
            Task::Restore(found) => format!("Putting back {}", items(found.len())),
            Task::Forget(found) => format!("Deleting {} from the trash", items(found.len())),
            Task::EmptyTrash => "Emptying the trash".into(),
            Task::Size(paths) => format!("Measuring {}", what(paths)),
            Task::Mount(_) => "Opening a drive".into(),
            Task::Unmount(_) => "Closing a drive".into(),
            Task::Eject(_) => "Ejecting a drive".into(),
            Task::Relocate(pairs) => format!("Moving back {}", items(pairs.len())),
            Task::CopyTo(pairs) => format!("Copying {}", items(pairs.len())),
            Task::RemoveEmpty(path) => format!("Removing {}", what(std::slice::from_ref(path))),
            Task::Compress(paths) => format!("Compressing {}", what(paths)),
            Task::Extract(path) => format!("Extracting {}", what(std::slice::from_ref(path))),
        }
    }

    /// Small jobs that never wait behind a long copy.
    fn quick(&self) -> bool {
        matches!(
            self,
            Task::NewFolder { .. }
                | Task::NewFile { .. }
                | Task::Rename { .. }
                | Task::RenameMany(_)
                | Task::Size(_)
                | Task::Mount(_)
                | Task::Unmount(_)
                | Task::Eject(_)
                | Task::RemoveEmpty(_)
        )
    }

    /// A place on the disk the job writes to, which picks its queue.
    fn place(&self) -> Option<PathBuf> {
        match self {
            Task::Copy { into, .. } | Task::Move { into, .. } => Some(into.clone()),
            Task::Trash(paths) | Task::Delete(paths) | Task::Compress(paths) => {
                paths.first().cloned()
            }
            Task::Extract(path) => Some(path.clone()),
            Task::Restore(found) | Task::Forget(found) => found.first().map(|f| f.file.clone()),
            Task::Relocate(pairs) | Task::CopyTo(pairs) => pairs.first().map(|(_, to)| to.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Running,
    Paused,
    /// Waiting for [`Engine::answer`].
    Asking(Clash),
    /// Finished; what failed on the way is in `failures`.
    Done,
    /// Stopped before the end, with why (the disk is full, say).
    Failed(String),
    Cancelled,
}

/// Something is already where a file is going.
#[derive(Clone, Debug, PartialEq)]
pub struct Clash {
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_dir: bool,
    pub target_dir: bool,
    pub source_size: u64,
    pub target_size: u64,
    pub source_modified: Option<SystemTime>,
    pub target_modified: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Over a file; into a folder when both are folders (each clash inside
    /// asks again).
    Replace,
    Skip,
    /// The new one gets "name (2)".
    KeepBoth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub choice: Choice,
    /// The same answer for every clash after this one.
    pub all: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub path: PathBuf,
    pub reason: String,
}

/// How a job is going; sent on every change, at most ten times a second.
#[derive(Clone, Debug, PartialEq)]
pub struct JobInfo {
    pub id: JobId,
    pub task: Task,
    pub state: State,
    /// Grows while the job counts in the background; firm once `counted`.
    pub total_items: u64,
    pub total_bytes: u64,
    pub counted: bool,
    pub done_items: u64,
    pub done_bytes: u64,
    pub current: Option<PathBuf>,
    /// Bytes a second.
    pub speed: u64,
    pub eta: Option<Duration>,
    pub failures: Vec<Failure>,
    /// What the job made: new folders, copies, where a drive was mounted.
    pub made: Vec<PathBuf>,
    /// Where each thing it moved or renamed was, and is. Told at the end.
    pub moved: Vec<(PathBuf, PathBuf)>,
}

impl JobInfo {
    pub fn finished(&self) -> bool {
        matches!(self.state, State::Done | State::Failed(_) | State::Cancelled)
    }

    /// How far it is, 0 to 1; none until it is known how much there is.
    pub fn part(&self) -> Option<f32> {
        let (done, total) = match self.total_bytes {
            0 => (self.done_items, self.total_items),
            bytes => (self.done_bytes, bytes),
        };
        (self.counted && total > 0).then(|| (done as f32 / total as f32).clamp(0.0, 1.0))
    }
}

/// Why a job runs, which says where its record goes when it ends.
#[derive(Clone, Debug)]
pub(super) enum Purpose {
    Do,
    Undo(Done),
    Redo,
}

pub(super) struct Job {
    pub task: Task,
    purpose: Purpose,
    pub info: Mutex<JobInfo>,
    pub ctl: Mutex<Ctl>,
    /// Wakes a paused job, one waiting for an answer, or one waiting for its count.
    pub wake: Condvar,
    pub cancelled: AtomicBool,
    /// Stops what GIO is doing for the job, as `cancelled` stops ours.
    pub cancellable: gio::Cancellable,
}

#[derive(Default)]
pub(super) struct Ctl {
    pub paused: bool,
    pub answer: Option<Answer>,
}

/// A lock that a panicking job cannot poison for everyone else.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Job {
    pub fn set(&self, change: impl FnOnce(&mut JobInfo)) -> JobInfo {
        let mut info = lock(&self.info);
        change(&mut info);
        info.clone()
    }

    pub fn snapshot(&self) -> JobInfo {
        lock(&self.info).clone()
    }

    /// Wakes whatever the job waits on, under its lock so no wake is lost.
    pub fn nudge(&self) {
        let _ctl = lock(&self.ctl);
        self.wake.notify_all();
    }
}

pub(super) struct Inner {
    pub world: World,
    next: AtomicU64,
    jobs: Mutex<Vec<Arc<Job>>>,
    lanes: Mutex<HashMap<u64, mpsc::Sender<Arc<Job>>>>,
    listeners: Mutex<Vec<UnboundedSender<JobInfo>>>,
    history: Mutex<History>,
}

impl Inner {
    pub fn emit(&self, info: JobInfo) {
        lock(&self.listeners).retain(|listener| listener.unbounded_send(info.clone()).is_ok());
    }
}

/// The handle a view keeps. Cheap to clone, and nothing on it blocks.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

impl Engine {
    pub fn new(world: World) -> Engine {
        Engine(Arc::new(Inner {
            world,
            next: AtomicU64::new(1),
            jobs: Mutex::default(),
            lanes: Mutex::default(),
            listeners: Mutex::default(),
            history: Mutex::default(),
        }))
    }

    pub fn world(&self) -> &World {
        &self.0.world
    }

    /// Every update of every job from now on.
    pub fn subscribe(&self) -> UnboundedReceiver<JobInfo> {
        let (tell, told) = unbounded();
        lock(&self.0.listeners).push(tell);
        told
    }

    /// Queues the task; it starts at once unless its disk is busy.
    pub fn start(&self, task: Task) -> JobId {
        self.launch(task, Purpose::Do)
    }

    fn launch(&self, task: Task, purpose: Purpose) -> JobId {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let info = JobInfo {
            id,
            task: task.clone(),
            state: State::Queued,
            total_items: 0,
            total_bytes: 0,
            counted: false,
            done_items: 0,
            done_bytes: 0,
            current: None,
            speed: 0,
            eta: None,
            failures: Vec::new(),
            made: Vec::new(),
            moved: Vec::new(),
        };
        let job = Arc::new(Job {
            task,
            purpose,
            info: Mutex::new(info.clone()),
            ctl: Mutex::default(),
            wake: Condvar::new(),
            cancelled: AtomicBool::new(false),
            cancellable: gio::Cancellable::new(),
        });
        lock(&self.0.jobs).push(job.clone());
        self.0.emit(info);
        let inner = Arc::downgrade(&self.0);
        // Finding the disk may wait on a slow drive, so not on the caller's thread.
        spawn(move || {
            let Some(inner) = inner.upgrade() else { return };
            if job.task.quick() {
                return run(&inner, &job);
            }
            let disk = job.task.place().and_then(|place| super::device(&place)).unwrap_or(0);
            let mut lanes = lock(&inner.lanes);
            let lane = lanes.entry(disk).or_insert_with(|| lane(Arc::downgrade(&inner)));
            if let Err(mpsc::SendError(job)) = lane.send(job) {
                lanes.remove(&disk);
                drop(lanes);
                run(&inner, &job);
            }
        });
        id
    }

    fn find(&self, id: JobId) -> Option<Arc<Job>> {
        lock(&self.0.jobs).iter().find(|job| lock(&job.info).id == id).cloned()
    }

    pub fn job(&self, id: JobId) -> Option<JobInfo> {
        self.find(id).map(|job| job.snapshot())
    }

    /// Every job, oldest first, finished ones too until [`Engine::clear_finished`].
    pub fn jobs(&self) -> Vec<JobInfo> {
        lock(&self.0.jobs).iter().map(|job| job.snapshot()).collect()
    }

    pub fn clear_finished(&self) {
        lock(&self.0.jobs).retain(|job| !lock(&job.info).finished());
    }

    pub fn pause(&self, id: JobId, paused: bool) {
        if let Some(job) = self.find(id) {
            lock(&job.ctl).paused = paused;
            job.wake.notify_all();
        }
    }

    /// Stops it soon; what it half made is taken away.
    pub fn cancel(&self, id: JobId) {
        if let Some(job) = self.find(id) {
            job.cancelled.store(true, Ordering::SeqCst);
            job.cancellable.cancel();
            job.nudge();
        }
    }

    /// The answer to the clash about `target`; dropped if the job asks
    /// about something else by now, as when another window answered first.
    pub fn answer(&self, id: JobId, target: &Path, answer: Answer) {
        let Some(job) = self.find(id) else { return };
        if matches!(&job.snapshot().state, State::Asking(clash) if clash.target == target) {
            lock(&job.ctl).answer = Some(answer);
            job.wake.notify_all();
        }
    }

    /// What undo would undo, in words.
    pub fn undo_label(&self) -> Option<String> {
        lock(&self.0.history).next_undo().map(Done::title)
    }

    pub fn redo_label(&self) -> Option<String> {
        lock(&self.0.history).next_redo().map(Done::title)
    }

    /// Starts undoing the last thing done. If it can no longer be undone, the
    /// job's failures say why.
    pub fn undo(&self) -> Result<JobId, String> {
        let done = lock(&self.0.history).take_undo().ok_or("Nothing to undo")?;
        Ok(self.launch(done.undo(), Purpose::Undo(done)))
    }

    pub fn redo(&self) -> Result<JobId, String> {
        let done = lock(&self.0.history).take_redo().ok_or("Nothing to redo")?;
        Ok(self.launch(done.redo(), Purpose::Redo))
    }
}

/// Deep folders mean deep recursion, so jobs get a big stack.
fn spawn(work: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().name("files job".into()).stack_size(16 << 20);
    if let Err(error) = thread.spawn(work) {
        log::warn!("no thread for a file job: {error}");
    }
}

/// One disk's queue: its jobs one after another.
fn lane(inner: Weak<Inner>) -> mpsc::Sender<Arc<Job>> {
    let (send, jobs) = mpsc::channel::<Arc<Job>>();
    spawn(move || {
        while let Ok(job) = jobs.recv() {
            let Some(inner) = inner.upgrade() else { return };
            run(&inner, &job);
        }
    });
    send
}

fn run(inner: &Inner, job: &Arc<Job>) {
    let (state, done) = if job.cancelled.load(Ordering::SeqCst) {
        (State::Cancelled, None)
    } else {
        inner.emit(job.set(|info| info.state = State::Running));
        let mut work = Work::new(inner, job);
        let state = match work.go() {
            Ok(()) => State::Done,
            Err(Stop::Cancelled) => State::Cancelled,
            Err(Stop::Fatal(why)) => State::Failed(why),
        };
        (state, work.record())
    };
    // Stops the count too, if it still runs.
    job.cancelled.store(true, Ordering::SeqCst);
    let info = job.set(|info| {
        info.state = state;
        info.current = None;
        info.speed = 0;
        info.eta = None;
        info.moved = done.as_ref().map(Done::moved).unwrap_or_default();
    });
    let clean = info.state == State::Done && info.failures.is_empty();
    {
        let mut history = lock(&inner.history);
        match (&job.purpose, done) {
            (Purpose::Do, Some(done)) => history.push(done),
            (Purpose::Undo(undone), _) if clean => history.undone(undone.clone()),
            (Purpose::Undo(undone), _) => {
                let (gone, left) = undone.parted(&info.moved);
                gone.into_iter().for_each(|done| history.undone(done));
                left.into_iter().for_each(|done| history.redone(done));
            }
            (Purpose::Redo, Some(done)) => history.redone(done),
            _ => {}
        }
    }
    inner.emit(info);
}

// The handle is used from the UI thread and moved into background tasks.
const _: fn() = || {
    fn sendable<T: Clone + Send + Sync + 'static>() {}
    sendable::<Engine>();
};
