//! Files: a window of its own, on Jelly's glass. Finder's calm and
//! Explorer's reach: a sidebar of places, a toolbar with history, the
//! folder's name (click it for the way up, Ctrl+L to type a path) and a
//! search, the folder as a grid (in date groups when sorted by date), a
//! details list or columns, a preview beside it and Quick Look on Space;
//! tabs and a split. Everything that touches the disk runs off the UI thread and every
//! view builds only what is on screen, so a folder of fifty thousand is as
//! quick as one of five.

pub mod bus;
mod chrome;
pub mod icons;
pub mod model;
pub mod pick;
pub mod places;
mod preview;
pub mod rename;
mod storage;
mod view;
mod watch;

pub use chrome::eta_text;
pub use model::size_text;
pub use preview::DragView;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::{
    Context, FocusHandle, Hsla, KeyDownEvent, ListAlignment, ListOffset, ListState, Pixels, Point,
    ScrollStrategy, UniformListScrollHandle, Window, prelude::*, px,
};
use jelly_core::desktop::Action;

use self::{
    model::{
        AHEAD, Fit, Folder, Grid, History, Line, Mode, Narrow, Selection, Shelves, Sort, Sorts,
        Source, When, count_text, folder_name, jump, letter_moves, quote, resolve,
    },
    places::{Dirs, ICON_SIZES, Place, Prefs, View, favourites},
    watch::Watch,
};
use crate::{
    appimage::{self, Offer},
    apps::AppEntry,
    copies::{Copy, Keeper},
    fileops::{
        Answer, Choice, Clash, Engine, Failure, JobId, JobInfo, State, Task, clip::FileCopy,
        drives::Drive, thumbs, trash::TrashItem,
    },
    link::Requests,
    theme::color,
    ui,
};

pub const APP_ID: &str = "jelly-files";
/// Asked for on opening; the compositor floats it at a size of its own.
pub const SIZE: (f32, f32) = (1100.0, 680.0);
/// The search's chips: the kinds, then the times.
const CHIPS: usize = Sorts::ALL.len() + When::ALL.len();
/// Rows Page Up and Page Down move.
const PAGE: usize = 12;
/// Work shorter than this is only told of when it is done.
const LONG: Duration = Duration::from_millis(400);
/// `ui::sidebar`'s width.
pub const SIDEBAR: f32 = 236.0;
pub const PREVIEW: f32 = 290.0;
/// A row of the list.
pub const ROW: f32 = 36.0;
/// A date group's heading in the grid.
pub const HEAD: f32 = 56.0;
/// The window's edge to the sidebar, and the sidebar to the content.
pub const INSET: f32 = 10.0;
pub const GUTTER: f32 = 22.0;

/// The sidebar to the content: less in a narrow window, where room is short.
fn gutter(window: &Window) -> f32 {
    if ui::narrow(window) { crate::theme::S3 } else { GUTTER }
}

/// Which of a pane's folders an answer is for: the one shown, or in the
/// columns view the one above it or the one chosen inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Which {
    Main,
    Above,
    Inside,
}

pub struct Pane {
    id: u64,
    folder: Folder,
    history: History,
    sel: Selection,
    scroll: UniformListScrollHandle,
    /// The grid, whose lines are of two heights (headings and rows), and
    /// what its lines were last laid out as: how many, how many headings,
    /// how tall a row.
    shelf: ListState,
    shelf_key: std::cell::Cell<(usize, usize, u32)>,
    free: Option<u64>,
    /// The filesystem the folder is on, for what a drop does.
    dev: u64,
    above: Folder,
    inside: Folder,
    above_scroll: UniformListScrollHandle,
}

impl Pane {
    fn new(id: u64, dir: PathBuf) -> Pane {
        Pane {
            id,
            folder: Folder::new(dir.clone()),
            history: History::default(),
            sel: Selection::default(),
            scroll: UniformListScrollHandle::new(),
            shelf: ListState::new(0, ListAlignment::Top, px(300.0)),
            shelf_key: Default::default(),
            free: None,
            dev: 0,
            above: Folder::new(PathBuf::new()),
            inside: Folder::new(PathBuf::new()),
            above_scroll: UniformListScrollHandle::new(),
        }
    }

    fn folder(&mut self, which: Which) -> &mut Folder {
        match which {
            Which::Main => &mut self.folder,
            Which::Above => &mut self.above,
            Which::Inside => &mut self.inside,
        }
    }

    /// The paths selected, or the one under the cursor when none are.
    fn chosen_paths(&self) -> Vec<PathBuf> {
        self.chosen_entries().into_iter().map(|(path, _)| path).collect()
    }

    /// The same, with whether each is a folder.
    fn chosen_entries(&self) -> Vec<(PathBuf, bool)> {
        let f = &self.folder;
        // What is in the trash is where the trash keeps it.
        let path = |e: &model::Entry| match &e.trashed {
            Some(item) => (item.file.clone(), e.dir),
            None => (e.path_in(&f.dir), e.dir),
        };
        if self.sel.is_empty() {
            return f.entry().map(path).into_iter().collect();
        }
        f.order.iter().map(|&i| &f.entries[i]).filter(|e| self.sel.has(&e.name)).map(path).collect()
    }

    /// In the trash view, what is chosen as the engine knows it.
    fn chosen_trashed(&self) -> Vec<TrashItem> {
        let f = &self.folder;
        let entries = f.order.iter().map(|&i| &f.entries[i]).enumerate();
        let chosen = entries.filter(|(row, e)| match self.sel.is_empty() {
            true => *row == f.chosen,
            false => self.sel.has(&e.name),
        });
        chosen.filter_map(|(_, e)| e.trashed.as_deref().cloned()).collect()
    }
}

struct Tab {
    panes: Vec<Pane>,
    active: usize,
}

/// A line being typed, and what it is for.
enum Field {
    Path(Line),
    Search(Line),
    /// A new name for the entry of this name, in place.
    /// What is renamed, as `Entry::real`.
    Rename(PathBuf, Line),
    /// The name to save under, in a file chooser; kept in `FilesView::name`.
    Name,
}

/// What covers the folder for a moment.
enum Overlay {
    Look,
    Props(preview::Props),
    Keys,
    /// A job asks what to do; and whether the answer is for every clash.
    Clash(JobId, Clash, bool),
    /// What a finished job could not do.
    Failures(String, Vec<Failure>),
    /// Something that cannot be undone, asked first.
    Confirm(String, Task),
    /// A file chooser saving over these, asked first.
    Replace(String, Vec<PathBuf>),
    Rename(Box<Many>),
}

/// Where the keys are in the rename dialog.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Slot {
    How,
    Find,
    With,
    Add,
    Side,
    Name,
    Start,
    Endings,
    Cancel,
    Go,
}

impl Slot {
    /// The line typed into here, among [`Many::lines`].
    fn line(self) -> Option<usize> {
        match self {
            Slot::Find => Some(0),
            Slot::With => Some(1),
            Slot::Add => Some(2),
            Slot::Name => Some(3),
            Slot::Start => Some(4),
            _ => None,
        }
    }

    fn order(how: rename::How) -> &'static [Slot] {
        use Slot::*;
        match how {
            rename::How::Replace => &[How, Find, With, Endings, Cancel, Go],
            rename::How::Add => &[How, Add, Side, Endings, Cancel, Go],
            rename::How::Number => &[How, Name, Start, Cancel, Go],
        }
    }
}

/// The dialog that renames many: what was chosen, what was asked of them
/// and what that makes.
struct Many {
    /// Each path and whether it is a folder, as the view shows them.
    items: Vec<(PathBuf, bool)>,
    rule: rename::Rule,
    lines: [Line; 5],
    at: Slot,
    /// All that is in their folders, once read.
    taken: Option<HashSet<PathBuf>>,
    rows: Arc<Vec<rename::Row>>,
}

impl Many {
    fn new(items: Vec<(PathBuf, bool)>) -> Many {
        let mut many = Many {
            items,
            rule: rename::Rule { start: "1".into(), ..Default::default() },
            lines: Default::default(),
            at: Slot::Find,
            taken: None,
            rows: Arc::default(),
        };
        many.lines[4] = Line::new("1");
        many.plan();
        many
    }

    /// Works out the names again from what is typed.
    fn plan(&mut self) {
        let [find, with, add, name, start] = self.lines.each_ref().map(|line| line.text.clone());
        self.rule = rename::Rule { find, with, add, name, start, ..self.rule.clone() };
        let none = HashSet::new();
        let taken = self.taken.as_ref().unwrap_or(&none);
        self.rows = Arc::new(rename::plan(&self.rule, &self.items, taken));
    }

    fn how(&mut self, how: rename::How) {
        self.rule.how = how;
        self.plan();
    }

    /// What would be renamed now, if it may be.
    fn ready(&self) -> Option<Vec<(PathBuf, PathBuf)>> {
        self.taken.as_ref()?;
        rename::pairs(&self.rows)
    }
}

/// What to do once a job is done.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// Choose what it made, and start renaming it.
    Choose { rename: bool },
    /// Go to what it made: a drive just mounted.
    Go,
}

#[derive(Clone, Debug, PartialEq)]
enum MenuOn {
    Files,
    Empty,
    Place(PathBuf, bool),
    Trash,
    /// The toolbar's "…": everything not worth a button of its own.
    More,
    /// The folders on the way here, from the title.
    Way,
}

/// A word in the status bar.
struct Note {
    words: String,
    /// Something went wrong: it stays until it is read and dismissed.
    warn: bool,
    /// It tells of a job of this window that can be undone, and offers to.
    undo: bool,
    at: Instant,
}

impl Note {
    fn shown(&self) -> bool {
        self.warn || self.at.elapsed().as_secs() < if self.undo { 20 } else { 8 }
    }
}

/// A rubber band being drawn over a pane: its corners in the content's own
/// coordinates, and what was selected before it, kept with Ctrl.
struct Band {
    from: (f32, f32),
    to: (f32, f32),
    before: HashSet<String>,
}

/// What is dragged: an item of a pane, and with it the pane's selection
/// if it is in it, worked out on dropping.
#[derive(Clone, Debug)]
pub struct Dragged {
    pane: u64,
    name: String,
    /// Where it really is: `name` may not be.
    path: PathBuf,
    dev: u64,
    from: PathBuf,
}

/// A pin dragged to another place in the sidebar.
#[derive(Clone, Debug)]
pub struct PinDrag(PathBuf);

/// A column edge being dragged in the details list.
#[derive(Clone, Debug)]
struct Resize(usize);

/// A thumbnail: on its way, made, or there is none.
#[derive(Clone, Debug, PartialEq)]
enum Thumb {
    Coming,
    Ready(PathBuf),
    None,
}

/// What the preview shows of a file, read off the UI thread.
#[derive(Clone, Debug)]
enum Peek {
    Coming,
    Text(Arc<str>),
    /// The first few things in a folder, as the folder shows them, and how
    /// many it holds.
    Folder(Arc<[model::Entry]>, usize),
    /// A picture's size, a film's length and the like.
    Facts(Vec<(&'static str, String)>),
    Nothing,
}

/// What a folder on screen holds.
#[derive(Clone, Debug, Default)]
struct Holds {
    count: Option<usize>,
    /// Which things look out of it, newest last.
    peeks: Arc<Vec<icons::Peeking>>,
    /// `peeks` are read, not only the count.
    looked: bool,
    /// A read is on its way.
    asked: bool,
    /// It changed since it was read; shown as it was until read again.
    stale: bool,
}

pub struct FilesView {
    requests: Requests,
    keeper: Keeper,
    accent: Hsla,
    dirs: Dirs,
    mode: Mode,
    /// A file chooser's answer, until it is given.
    answer: Option<pick::Answer>,
    /// A file chooser waits for something from a device near.
    from_near: Option<gpui::Task<()>>,
    /// A file chooser's name to save under.
    name: Line,
    engine: Engine,
    drives: Vec<Drive>,
    prefs: Prefs,
    places: Vec<Place>,
    /// What each folder on screen holds, read in the background.
    counts: HashMap<PathBuf, Holds>,
    apps: Arc<Vec<AppEntry>>,
    tabs: Vec<Tab>,
    tab: usize,
    next_pane: u64,
    field: Option<Field>,
    /// The chip the keys are on, under a search.
    chip: Option<usize>,
    /// A drag of files resting on a folder that is about to open.
    hover: Option<view::Hover>,
    /// Some folder has the pointer of this move, and a drag of files is on.
    hovered: bool,
    files_drag: bool,
    /// What the drag under way carries, as it was when it began: the pane
    /// it began in may show another folder by the time it ends.
    carried: Vec<PathBuf>,
    overlay: Option<Overlay>,
    /// The popup the dialog is in, where dialogs pour; what it pours out of,
    /// and the window it belongs to.
    poured: Option<crate::ui::Poured>,
    /// The dialog under the island.
    under: Option<crate::under::Under>,
    title_place: crate::ui::Place,
    more_place: crate::ui::Place,
    /// The preview's "…".
    preview_place: crate::ui::Place,
    /// The keys have moved the place since the last click: their ring shows.
    keyed: bool,
    window_size: gpui::Size<Pixels>,
    handle: Option<gpui::AnyWindowHandle>,
    /// The menu last opened, gone once it closes.
    menu: Option<crate::ui::Open>,
    band: Option<Band>,
    /// An item was pressed, so the press is not the start of a band.
    pressed_item: bool,
    /// Type-ahead so far, and when its last key came.
    ahead: (String, Instant),
    /// Jobs not finished, oldest first, as the engine last told.
    jobs: Vec<JobInfo>,
    /// Since when there has been one.
    busy: Option<Instant>,
    /// The jobs this window started, and what follows each.
    then: HashMap<JobId, Option<Then>>,
    /// Paths cut onto the clipboard and still there, shown faded, and
    /// which change of the clipboard that was.
    cut: HashSet<PathBuf>,
    clip_seen: u64,
    note: Option<Note>,
    /// The filesystems the sidebar's folders are on, looked up once
    /// something is dragged; `None` until known.
    devs: HashMap<PathBuf, Option<u64>>,
    thumbs: HashMap<PathBuf, Thumb>,
    thumb_queue: Vec<PathBuf>,
    thumbs_running: usize,
    /// Films and songs waiting for a thumbnail, and whether one is being
    /// made: one at a time, being slow and heavy.
    media_queue: Vec<PathBuf>,
    media_running: bool,
    /// Thumbnails wait for a Files window to be seen.
    thumbs_wait: bool,
    peek: Option<(PathBuf, Peek)>,
    /// What `peek` shows has changed on disk.
    peek_stale: bool,
    look_zoom: f32,
    watch: Option<Watch>,
    watched: Vec<PathBuf>,
    /// Folders changed on disk, read again shortly.
    stale: HashSet<PathBuf>,
    /// Where the pointer last was, for a menu opened from the keyboard.
    pointer: Point<Pixels>,
    /// The content's width at the last frame, for the grid's columns.
    last_width: f32,
    /// What fit beside the sidebar at the last frame.
    room: Fit,
    /// The storage page, while a pane shows it.
    storage: Option<storage::Storage>,
    /// How large home's disk is and how much is free, for the sidebar.
    home_use: Option<(u64, u64)>,
    /// A column was sized, to be remembered once the drag ends.
    resized: bool,
    /// `bsdtar` is there, so archives can be made and opened.
    archiver: bool,
    /// After a job: the name to choose once its folder is read, and
    /// whether to start renaming it.
    after: Option<(String, bool)>,
    /// Hearing the watch and the engine; dropped with the window, which
    /// lets the watch's thread end.
    _listening: Vec<gpui::Task<()>>,
    _near: gpui::Subscription,
    focus: FocusHandle,
}

impl FilesView {
    pub fn new(
        requests: Requests,
        keeper: Keeper,
        engine: Engine,
        accent: [u8; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let dirs = Dirs::from_env();
        let mut listening = Vec::new();
        let watch = Watch::new().map(|(watch, mut changed)| {
            listening.push(cx.spawn_in(window, async move |view, cx| {
                while let Some(dir) = changed.next().await {
                    let alive = view
                        .update_in(cx, |view, window, cx| view.changed_on_disk(dir, window, cx));
                    if alive.is_err() {
                        break;
                    }
                }
            }));
            watch
        });
        let mut news = engine.subscribe();
        listening.push(cx.spawn_in(window, async move |view, cx| {
            while let Some(info) = news.next().await {
                let alive = view.update_in(cx, |view, window, cx| view.job_news(info, window, cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
        let (tell, mut drives) = unbounded();
        // shortcut: the watch's thread ends at the next change after the
        // window closes, not at once; one thread a window, fine as it is.
        crate::fileops::drives::watch(move |list| tell.unbounded_send(list).is_ok());
        listening.push(cx.spawn(async move |view, cx| {
            while let Some(list) = drives.next().await {
                let shown = view.update(cx, |view, cx| {
                    view.drives = list;
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        }));
        let jobs: Vec<JobInfo> = engine.jobs().into_iter().filter(|job| !job.finished()).collect();
        let mut view = FilesView {
            requests,
            keeper,
            accent: color(accent),
            prefs: Prefs::default(),
            places: Vec::new(),
            counts: HashMap::new(),
            apps: Arc::default(),
            mode: Mode::Browse,
            answer: None,
            from_near: None,
            name: Line::default(),
            engine,
            drives: Vec::new(),
            tabs: Vec::new(),
            tab: 0,
            next_pane: 0,
            field: None,
            chip: None,
            hover: None,
            hovered: false,
            files_drag: false,
            carried: Vec::new(),
            overlay: None,
            poured: None,
            under: None,
            title_place: Default::default(),
            more_place: Default::default(),
            preview_place: Default::default(),
            keyed: false,
            window_size: Default::default(),
            handle: None,
            menu: None,
            band: None,
            pressed_item: false,
            ahead: (String::new(), Instant::now()),
            busy: (!jobs.is_empty()).then(Instant::now),
            jobs,
            then: HashMap::new(),
            cut: HashSet::new(),
            clip_seen: u64::MAX,
            note: None,
            devs: HashMap::new(),
            thumbs: HashMap::new(),
            thumb_queue: Vec::new(),
            thumbs_running: 0,
            media_queue: Vec::new(),
            media_running: false,
            thumbs_wait: false,
            peek: None,
            peek_stale: false,
            look_zoom: 1.0,
            watch,
            watched: Vec::new(),
            stale: HashSet::new(),
            pointer: Point::default(),
            last_width: SIZE.0 - SIDEBAR - 2.0 * (INSET + GUTTER),
            room: Fit::at(SIZE.0 - SIDEBAR - 2.0 * (INSET + GUTTER)),
            storage: None,
            home_use: None,
            resized: false,
            archiver: false,
            after: None,
            _listening: listening,
            // The devices of the sidebar come and go.
            _near: cx.observe_global::<crate::nearby::Known>(|_, cx| cx.notify()),
            focus,
            dirs: dirs.clone(),
        };
        crate::nearby::look(cx);
        view.load_everything(cx);
        view.new_tab(dirs.home.clone(), window, cx);
        // A job that asked while no window was open has waited for one:
        // its question comes first, or later jobs to that disk queue behind it.
        let asking = view.jobs.iter().find_map(|job| match &job.state {
            State::Asking(clash) => Some(Overlay::Clash(job.id, clash.clone(), false)),
            _ => None,
        });
        if asking.is_some() {
            view.overlay = asking;
        }
        view
    }

    /// The places, the apps and what was remembered, all
    /// read in the background; the window shows at once without them.
    fn load_everything(&mut self, cx: &mut Context<Self>) {
        let dirs = self.dirs.clone();
        let work = cx.background_executor().spawn(async move {
            let prefs = Prefs::load(&dirs.prefs());
            let places = favourites(&dirs.config, &dirs.home);
            let apps = crate::apps::load();
            let paths = std::env::var_os("PATH").unwrap_or_default();
            let archiver = std::env::split_paths(&paths).any(|d| d.join("bsdtar").exists());
            (prefs, places, apps, archiver)
        });
        cx.spawn(async move |view, cx| {
            let (prefs, places, apps, archiver) = work.await;
            let _ = view.update(cx, |view, cx| {
                let changed = prefs.hidden != view.prefs.hidden
                    || prefs.sort != view.prefs.sort
                    || prefs.rev != view.prefs.rev;
                (view.prefs, view.archiver) = (prefs, archiver);
                (view.places, view.apps) = (places, Arc::new(apps));
                if changed {
                    view.rearrange_all(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_prefs(&self, cx: &mut Context<Self>) {
        let (prefs, file) = (self.prefs.clone(), self.dirs.prefs());
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = prefs.save(&file) {
                    log::warn!("could not remember the Files settings: {error}");
                }
            })
            .detach();
    }

    // Panes and tabs.

    fn pane(&self) -> &Pane {
        let tab = &self.tabs[self.tab];
        &tab.panes[tab.active]
    }

    fn pane_mut(&mut self) -> &mut Pane {
        let tab = &mut self.tabs[self.tab];
        &mut tab.panes[tab.active]
    }

    fn pane_by_id(&mut self, id: u64) -> Option<&mut Pane> {
        self.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()).find(|p| p.id == id)
    }

    fn make_pane(&mut self, dir: PathBuf, cx: &mut Context<Self>) -> Pane {
        self.next_pane += 1;
        let mut pane = Pane::new(self.next_pane, dir.clone());
        (pane.folder.sort, pane.folder.rev, pane.folder.hidden) =
            (self.prefs.sort, self.prefs.rev, self.prefs.hidden);
        pane.folder.only = self.asked().and_then(pick::Ask::only);
        let job = pane.folder.go(dir, None);
        self.ask(pane.id, Which::Main, job, cx);
        pane
    }

    fn new_tab(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.make_pane(dir, cx);
        self.tabs.insert((self.tab + 1).min(self.tabs.len()), Tab { panes: vec![pane], active: 0 });
        self.tab = (self.tab + 1).min(self.tabs.len() - 1);
        if self.tabs.len() == 1 {
            self.tab = 0;
        }
        self.went(window, cx);
    }

    fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 {
            return window.remove_window();
        }
        for pane in &mut self.tabs[at].panes {
            pane.folder.end_search();
        }
        self.tabs.remove(at);
        // One before the one in use went: it is the same one still.
        self.tab = (self.tab - usize::from(at < self.tab)).min(self.tabs.len() - 1);
        self.went(window, cx);
    }

    /// F3: a second pane beside the first, in the same folder, or back to one.
    fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[self.tab].panes.len() == 2 {
            let tab = &mut self.tabs[self.tab];
            let keep = tab.panes.remove(tab.active);
            tab.panes = vec![keep];
            tab.active = 0;
        } else {
            let dir = self.pane().folder.dir.clone();
            let pane = self.make_pane(dir, cx);
            let tab = &mut self.tabs[self.tab];
            tab.panes.push(pane);
            tab.active = 1;
            if !self.room.split {
                self.say("Split in two: Tab shows the other half".into(), false);
            }
        }
        self.went(window, cx);
    }

    /// The other pane's folder, where copying and moving go by default.
    fn other_dir(&self) -> Option<PathBuf> {
        let tab = &self.tabs[self.tab];
        (tab.panes.len() == 2).then(|| tab.panes[1 - tab.active].folder.dir.clone())
    }

    // Asking the background.

    /// Sends a folder job to the background; the answer comes back to the
    /// pane that asked, if it is still there.
    fn ask(&mut self, pane: u64, which: Which, job: model::Job, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async move {
            let dir_dev = job_dir_dev(&job);
            (job.run(), dir_dev)
        });
        cx.spawn(async move |view, cx| {
            let (done, dev) = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(p) = view.pane_by_id(pane) else { return };
                if p.folder(which).done(done) {
                    if which == Which::Main {
                        p.dev = dev.unwrap_or(p.dev);
                        if !p.sel.is_empty() {
                            let f = &p.folder;
                            let shown: HashSet<&str> =
                                f.order.iter().map(|&i| f.entries[i].name.as_str()).collect();
                            p.sel.keep_only(|name| shown.contains(name));
                        }
                        let chosen = p.folder.chosen;
                        if let Some(p) =
                            view.tabs.iter().flat_map(|t| &t.panes).find(|p| p.id == pane)
                        {
                            view.reveal(p, chosen, false);
                        }
                        view.choose_after(pane, cx);
                    } else if which == Which::Above {
                        p.above_scroll.scroll_to_item(p.above.chosen, ScrollStrategy::Center);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The grid groups by date when sorted by date.
    fn grouped(&self) -> bool {
        self.prefs.view == View::Grid && self.prefs.sort == Sort::Date
    }

    /// How a pane's items lie: the grid's rows and headings, else a list
    /// of one column.
    fn shelves(&self, p: &Pane) -> Shelves {
        let f = &p.folder;
        let count = f.order.len();
        if self.prefs.view != View::Grid {
            return Shelves::new(count, 1, None);
        }
        let day = |i: usize| f.entries[f.order[i]].day;
        let group: Option<&dyn Fn(usize) -> u16> = self.grouped().then_some(&day);
        Shelves::new(count, self.grid(self.last_width).cols, group)
    }

    /// Scrolls a pane so an item is in sight: to the middle, or as little
    /// as it takes.
    fn reveal(&self, p: &Pane, item: usize, middle: bool) {
        let how = if middle { ScrollStrategy::Center } else { ScrollStrategy::Nearest };
        if self.prefs.view != View::Grid {
            return p.scroll.scroll_to_item(item, how);
        }
        let shelves = self.shelves(p);
        let row = self.grid(self.last_width).cell_h;
        self.sync_shelf(p, &shelves);
        let line = shelves.line_of(item);
        // A row just under its heading brings the heading along.
        let first = match line {
            1.. if matches!(shelves.lines[line - 1], model::Shelf::Head { .. }) => line - 1,
            _ => line,
        };
        let (top, bottom) = (shelves.top(first, HEAD, row), shelves.top(line + 1, HEAD, row));
        let seen = f32::from(p.shelf.viewport_bounds().size.height);
        let now = self.shelf_scrolled(p, &shelves);
        // Not laid out yet, the grid's height is unknown: the item goes on top.
        let to = if middle && seen > 0.0 {
            (top + bottom - seen) / 2.0
        } else if middle || top < now {
            top
        } else if bottom > now + seen && seen > 0.0 {
            bottom - seen
        } else {
            return;
        };
        p.shelf.scroll_to(shelves.offset_at(to.max(0.0), HEAD, row));
    }

    /// How far the grid is scrolled down.
    fn shelf_scrolled(&self, p: &Pane, shelves: &Shelves) -> f32 {
        let top = p.shelf.logical_scroll_top();
        let row = self.grid(self.last_width).cell_h;
        shelves.top(top.item_ix, HEAD, row) + f32::from(top.offset_in_item)
    }

    /// Tells the grid's list how many lines there are now, keeping its
    /// place, when they changed.
    fn sync_shelf(&self, p: &Pane, shelves: &Shelves) {
        let heads = shelves.lines.iter().filter(|l| matches!(l, model::Shelf::Head { .. })).count();
        let key = (shelves.lines.len(), heads, self.grid(self.last_width).cell_h as u32);
        if p.shelf_key.get() == key {
            return;
        }
        p.shelf_key.set(key);
        let top = p.shelf.logical_scroll_top();
        p.shelf.reset(key.0);
        let item_ix = top.item_ix.min(key.0.saturating_sub(1));
        p.shelf.scroll_to(ListOffset { item_ix, ..top });
    }

    /// What a folder holds, and where `look` what looks out of it: one read
    /// in the background, kept until it changes. What is known so far.
    fn want_holds(&mut self, path: &Path, look: bool, cx: &mut Context<Self>) -> Holds {
        let known = self.counts.get(path);
        if let Some(holds) = known
            && (holds.asked || (!holds.stale && (holds.looked || !look)))
        {
            return holds.clone();
        }
        // Nothing is read while no Files window can be seen.
        if !shown() {
            return known.cloned().unwrap_or_default();
        }
        if self.counts.len() > 2000 {
            self.counts.clear();
        }
        let holds = self.counts.entry(path.to_path_buf()).or_default();
        (holds.asked, holds.stale) = (true, false);
        let now = holds.clone();
        let (dir, cache, large) =
            (path.to_path_buf(), self.dirs.cache.clone(), self.prefs.icon > 128.0);
        let work =
            cx.background_executor().spawn(async move { icons::holds(&dir, &cache, large, look) });
        let path = path.to_path_buf();
        cx.spawn(async move |view, cx| {
            let read = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(holds) = view.counts.get_mut(&path) else { return };
                (holds.asked, holds.looked) = (false, look);
                if let Some((count, peeks)) = read {
                    holds.count = Some(count);
                    if look {
                        holds.peeks = Arc::new(peeks);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        now
    }

    /// A folder's colour and the glyph on its front.
    fn wears(&self, path: &Path) -> (jelly_ui::art::Rgb, Option<&'static [u8]>) {
        icons::wears(&self.places, self.prefs.colour(path), path)
    }

    /// What looks out of a folder, as its picture is to draw it. A picture
    /// or film shows as itself once it has a thumbnail; they are
    /// made for that; a text shows its lines.
    fn inside(&mut self, path: &Path, cx: &mut Context<Self>) -> Vec<ui::Inside> {
        let peeks = self.want_holds(path, true, cx).peeks;
        peeks
            .iter()
            .map(|peek| {
                if peek.dir {
                    return ui::Inside::Sheet(self.wears(&peek.path).0);
                }
                let made = match self.thumbs.get(&peek.path) {
                    Some(Thumb::Ready(thumb)) => Some(thumb.clone()),
                    _ => peek.thumb.clone(),
                };
                if let Some(thumb) = made {
                    return ui::Inside::Picture(thumb);
                }
                if peek.make {
                    self.want_thumb(peek.path.clone(), cx);
                    // On its way: as the picture's own stand-in, so it does
                    // not change colour twice.
                    if self.thumbs.get(&peek.path) == Some(&Thumb::Coming) {
                        return ui::Inside::Sheet(crate::theme::SLATE);
                    }
                }
                match peek.lines.is_empty() {
                    true => ui::Inside::Sheet(peek.colour),
                    false => ui::Inside::Page(peek.colour, peek.lines.clone()),
                }
            })
            .collect()
    }

    /// A job renamed or moved something: folders' colours and pins go with
    /// what really got there.
    fn follow(&mut self, job: &JobInfo, cx: &mut Context<Self>) {
        // ponytail: swapped folders keep their own colours; follow them by
        // the order of the renames if anyone swaps painted folders.
        let mut moved = job.moved.clone();
        // One that went into a folder of its name there: only what was in it
        // is told.
        if let Task::Move { sources, into } = &job.task {
            for from in sources.iter().filter(|from| self.prefs.keeps(from)) {
                if let Some(name) = from.file_name()
                    && !job.moved.iter().any(|(was, _)| was == from)
                {
                    moved.push((from.clone(), into.join(name)));
                }
            }
        }
        moved.retain(|(from, to)| from != to && self.prefs.keeps(from));
        if moved.is_empty() {
            return;
        }
        // One skipped or failed is still where it was.
        let work = cx.background_executor().spawn(async move {
            let there = |path: &Path| std::fs::symlink_metadata(path).is_ok();
            moved.retain(|(from, to)| !there(from) && there(to));
            moved
        });
        cx.spawn(async move |view, cx| {
            let moved = work.await;
            let _ = view.update(cx, |view, cx| {
                for (from, to) in &moved {
                    view.prefs.follow(from, to);
                }
                if !moved.is_empty() {
                    view.save_prefs(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Gives the folders chosen a colour, or back the one they had.
    fn paint(&mut self, colour: Option<usize>, cx: &mut Context<Self>) {
        let folders: Vec<PathBuf> = self
            .pane()
            .chosen_entries()
            .into_iter()
            .filter_map(|(path, dir)| dir.then_some(path))
            .collect();
        self.prefs.paint(&folders, colour);
        self.save_prefs(cx);
        cx.notify();
    }

    /// The filesystem a folder is on, once known: looked up in the
    /// background, for what a drop on it would do.
    fn want_dev(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<u64> {
        if let Some(dev) = self.devs.get(path) {
            return *dev;
        }
        self.devs.insert(path.to_path_buf(), None);
        let path = path.to_path_buf();
        cx.spawn(async move |view, cx| {
            let of = path.clone();
            let work = cx.background_executor().spawn(async move {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata(of).map(|m| m.dev()).ok()
            });
            let dev = work.await;
            let _ = view.update(cx, |view, cx| {
                view.devs.insert(path, dev);
                cx.notify();
            });
        })
        .detach();
        None
    }

    fn rearrange_all(&mut self, cx: &mut Context<Self>) {
        let (sort, rev, hidden) = (self.prefs.sort, self.prefs.rev, self.prefs.hidden);
        let mut jobs = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
            let id = pane.id;
            for which in [Which::Main, Which::Above, Which::Inside] {
                let folder = pane.folder(which);
                if folder.dir.as_os_str().is_empty() {
                    continue;
                }
                (folder.sort, folder.rev, folder.hidden) = (sort, rev, hidden);
                jobs.push((id, which, folder.rearrange()));
            }
        }
        for (pane, which, job) in jobs {
            self.ask(pane, which, job, cx);
        }
    }

    // Going places.

    /// Goes somewhere in the active pane, remembering where it was.
    fn go(
        &mut self,
        dir: PathBuf,
        keep: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_source(dir, Source::Dir, keep, window, cx);
    }

    fn go_source(
        &mut self,
        dir: PathBuf,
        source: Source,
        keep: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.here();
        if here != (dir.clone(), source.clone()) {
            self.pane_mut().history.visit(here);
        }
        self.jump_to(dir, source, keep, window, cx);
    }

    /// Where the active pane is, as its history keeps it.
    fn here(&self) -> model::Spot {
        let folder = &self.pane().folder;
        (folder.dir.clone(), folder.source.clone())
    }

    /// Goes without touching history: what back and forward use.
    fn jump_to(
        &mut self,
        dir: PathBuf,
        source: Source,
        keep: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chip = None;
        // The name to save under stays, wherever it goes.
        self.field = self.field.take().filter(|field| matches!(field, Field::Name));
        self.storage = None;
        self.close_menu(cx);
        self.band = None;
        self.ahead.0.clear();
        let pane = self.pane_mut();
        pane.sel.clear();
        pane.free = None;
        let job = pane.folder.go_to(dir, source, keep);
        pane.scroll.scroll_to_item(0, ScrollStrategy::Top);
        pane.shelf.scroll_to(ListOffset::default());
        let id = pane.id;
        // What folders hold is read afresh wherever it goes.
        self.counts.values_mut().for_each(|holds| holds.stale = true);
        self.ask(id, Which::Main, job, cx);
        self.went(window, cx);
    }

    /// After going anywhere: the title, the free space and the watch.
    fn went(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The storage page stays only in the pane it is in, while in use.
        if self.storage.as_ref().is_some_and(|s| s.pane != self.pane().id) {
            self.storage = None;
        }
        let folder = &self.pane().folder;
        let title = if self.storage_shown() {
            "Storage".to_string()
        } else if let Some(ask) = self.asked() {
            ask.title.clone()
        } else if let Some(label) = folder.label() {
            label.to_string()
        } else {
            folder_name(&folder.dir, &self.dirs.home)
        };
        window.set_window_title(&title);
        let (dir, id, home) = (folder.dir.clone(), self.pane().id, self.dirs.home.clone());
        let work = cx
            .background_executor()
            .spawn(async move { (places::free_space(&dir), places::usage(&home)) });
        cx.spawn(async move |view, cx| {
            let (free, home_use) = work.await;
            let _ = view.update(cx, |view, cx| {
                view.home_use = home_use;
                if let Some(pane) = view.pane_by_id(id) {
                    pane.free = free;
                }
                cx.notify();
            });
        })
        .detach();
        self.rewatch(cx);
        cx.notify();
    }

    fn rewatch(&mut self, cx: &mut Context<Self>) {
        let mut dirs: Vec<PathBuf> = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter())
            .filter(|p| p.folder.source == Source::Dir)
            .map(|p| p.folder.dir.clone())
            .collect();
        dirs.sort();
        dirs.dedup();
        if dirs == self.watched {
            return;
        }
        if let Some(watch) = &self.watch {
            let set = watch.setter(dirs.clone());
            cx.background_executor().spawn(async move { set() }).detach();
        }
        self.watched = dirs;
    }

    /// Another program changed a folder shown: read it again in a moment,
    /// once, however many changes come meanwhile; not while no Files window
    /// can be seen (another workspace, covered, dark, locked). A window
    /// without the keys waits longer.
    fn changed_on_disk(&mut self, dir: PathBuf, window: &Window, cx: &mut Context<Self>) {
        if !self.stale.insert(dir) || self.stale.len() > 1 {
            return;
        }
        let wait = Duration::from_millis(if window.is_window_active() { 300 } else { 2000 });
        cx.spawn(async move |view, cx| {
            // cost: once per burst of changes to a folder shown: 300 ms in
            // the window in use, 2 s in another; none while unseen.
            cx.background_executor().timer(wait).await;
            let _ = when_shown().await;
            let _ = view.update(cx, |view, cx| {
                let stale = std::mem::take(&mut view.stale);
                for dir in stale {
                    view.reread(&dir, cx);
                }
            });
        })
        .detach();
    }

    /// Reads every pane showing `dir` again.
    fn reread(&mut self, dir: &Path, cx: &mut Context<Self>) {
        // What it holds, and what is in it, may no longer be right.
        for (path, holds) in &mut self.counts {
            holds.stale |= path == dir || path.parent() == Some(dir);
        }
        let peeked = self.peek.as_ref().map(|(path, _)| path);
        self.peek_stale |= peeked.is_some_and(|p| p == dir || p.parent() == Some(dir));
        let mut jobs = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
            let id = pane.id;
            for which in [Which::Main, Which::Above, Which::Inside] {
                let folder = pane.folder(which);
                if folder.dir == dir && folder.search.is_none() && !folder.listed() {
                    jobs.push((id, which, folder.reread()));
                }
            }
        }
        for (pane, which, job) in jobs {
            self.ask(pane, which, job, cx);
        }
    }

    /// Reads every trash view again.
    fn reread_trash(&mut self, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
            if pane.folder.trash() && pane.folder.search.is_none() {
                jobs.push((pane.id, pane.folder.reread()));
            }
        }
        for (pane, job) in jobs {
            self.ask(pane, Which::Main, job, cx);
        }
    }

    fn show_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_source(PathBuf::from("/"), Source::Trash, None, window, cx);
    }

    /// Asked from outside, such as a browser's "Show in folder": each
    /// folder in a tab, each file chosen in its folder. A window just
    /// opened for it shows the first in its own tab.
    pub fn show(
        &mut self,
        paths: Vec<PathBuf>,
        items: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            let (dir, keep) = match (items, path.parent()) {
                (true, Some(parent)) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    (parent.to_path_buf(), name)
                }
                _ => (path, None),
            };
            let fresh = self.tabs.len() == 1 && !self.pane().history.can_back();
            if fresh {
                self.go(dir, keep, window, cx);
            } else {
                // Chosen once the new tab has read its folder.
                self.after = keep.map(|name| (name, false));
                self.new_tab(dir, window, cx);
            }
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = &self.pane().folder;
        if folder.search.is_some() {
            return self.end_search(cx);
        }
        if folder.listed() {
            return self.go(self.dirs.home.clone(), None, window, cx);
        }
        let Some(parent) = folder.dir.parent().map(Path::to_path_buf) else { return };
        // Coming back up, the folder just left is chosen.
        let left = folder.dir.file_name().map(|n| n.to_string_lossy().into_owned());
        self.go(parent, left, window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // From the storage page, back to the folder under it.
        if self.storage_shown() {
            return self.storage_back(window, cx);
        }
        let here = self.here();
        if let Some((dir, source)) = self.pane_mut().history.back(here) {
            self.jump_to(dir, source, None, window, cx);
        }
    }

    fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.here();
        if let Some((dir, source)) = self.pane_mut().history.forward(here) {
            self.jump_to(dir, source, None, window, cx);
        }
    }

    fn recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.dirs.recent();
        self.go_source(PathBuf::from("/"), Source::Recent(list), None, window, cx);
    }

    // The cursor and the selection.

    fn count(&self) -> usize {
        self.pane().folder.order.len()
    }

    /// Moves the cursor; with Shift the selection follows as a range, with
    /// Ctrl it stays as it is, else it is only the new one.
    fn choose(&mut self, row: usize, shift: bool, ctrl: bool, cx: &mut Context<Self>) {
        let count = self.count();
        if count == 0 {
            return;
        }
        let row = row.min(count - 1);
        let pane = self.pane_mut();
        pane.folder.chosen = row;
        let folder = &pane.folder;
        if shift {
            pane.sel.range(row, ctrl, count, |r| folder.at(r).name.as_str());
        } else if !ctrl {
            pane.sel.only(row, &folder.at(row).name);
        }
        self.reveal(self.pane(), row, false);
        cx.notify();
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        let folder = &pane.folder;
        pane.sel.all(folder.order.iter().map(|&i| folder.entries[i].name.as_str()));
        cx.notify();
    }

    /// The press of an item: select as the modifiers say.
    fn press_item(
        &mut self,
        pane: usize,
        row: usize,
        ctrl: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        self.pressed_item = true;
        self.close_menu(cx);
        self.focus_pane(pane);
        if let Some(Field::Rename(..)) = &self.field {
            self.commit_rename(cx);
        }
        let count = self.count();
        let selected = {
            let p = self.pane();
            p.sel.has(&p.folder.at(row).name)
        };
        if !shift && !ctrl {
            // Chosen first, so a file's name is the one to save under.
            self.pane_mut().folder.chosen = row;
            self.pick_pressed();
        }
        if shift || ctrl {
            let p = self.pane_mut();
            p.folder.chosen = row;
            let folder = &p.folder;
            if shift {
                p.sel.range(row, ctrl, count, |r| folder.at(r).name.as_str());
            } else {
                p.sel.toggle(row, &folder.at(row).name);
            }
            cx.notify();
        } else if !selected {
            self.choose(row, false, false, cx);
        } else {
            self.pane_mut().folder.chosen = row;
            cx.notify();
        }
    }

    fn focus_pane(&mut self, at: usize) {
        let tab = &mut self.tabs[self.tab];
        if at < tab.panes.len() {
            tab.active = at;
        }
    }

    // Opening.

    /// A folder opens in place; a file opens in its app.
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked().is_some() {
            return self.pick_accept(false, window, cx);
        }
        let pane = self.pane();
        let Some(entry) = pane.folder.entry() else { return };
        if pane.folder.trash() {
            return self.say("Put it back to open it.".into(), false);
        }
        let path = entry.path_in(&pane.folder.dir);
        if entry.dir {
            self.go(path, None, window, cx);
        } else {
            let paths = pane.chosen_paths();
            // One not yet installed is asked about rather than opened.
            let new = |p: &Path| appimage::named(p) && !appimage::Dirs::user().installed(p);
            if self.mode == Mode::Browse && new(&path) {
                return crate::install::offer(path, Offer::Install, cx);
            }
            for path in paths.iter().filter(|p| !self.is_dir_shown(p)) {
                self.activate(path);
            }
        }
    }

    fn is_dir_shown(&self, path: &Path) -> bool {
        let f = &self.pane().folder;
        f.order.iter().map(|&i| &f.entries[i]).any(|e| e.dir && e.path_in(&f.dir) == path)
    }

    /// What opening a file does. A file chooser hands the path back here.
    fn activate(&self, path: &Path) {
        if self.mode == Mode::Browse {
            self.requests.act(Action::Spawn(format!("xdg-open {}", quote(path))));
        }
    }

    fn open_with(&self, app: &AppEntry, paths: &[PathBuf]) {
        let files: Vec<String> = paths.iter().map(|p| quote(p)).collect();
        let command = format!("{} {}", app.command, files.join(" "));
        let command = if app.terminal { format!("$JELLY_TERMINAL -e {command}") } else { command };
        self.requests.act(Action::Spawn(command));
    }

    /// Apps whose desktop file says they open this kind of file.
    fn apps_for(&self, path: &Path) -> Vec<AppEntry> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mime = icons::mime(&name, false);
        let mut apps: Vec<AppEntry> = self
            .apps
            .iter()
            .filter(|app| !mime.is_empty() && app.mimes.iter().any(|m| m == mime))
            .cloned()
            .collect();
        apps.truncate(12);
        apps
    }

    fn terminal_here(&mut self) {
        let pane = self.pane();
        let dir = match pane.folder.entry() {
            Some(e) if e.dir && pane.sel.len() == 1 => e.path_in(&pane.folder.dir),
            _ => pane.folder.dir.clone(),
        };
        self.requests.act(Action::Spawn(format!("cd {} && $JELLY_TERMINAL", quote(&dir))));
    }

    fn copy_path(&mut self) {
        let paths = self.pane().chosen_paths();
        if paths.is_empty() {
            return;
        }
        let text: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        self.keeper.keep(crate::copies::Copy::Text(text.join("\n")));
        self.say(format!("Copied the path of {}", count_text(paths.len())), false);
    }

    // The engine.

    fn start(&mut self, task: Task, then: Option<Then>, cx: &mut Context<Self>) {
        let job = self.engine.start(task);
        self.then.insert(job, then);
        cx.notify();
    }

    /// Whether work has gone on long enough to be worth showing: what is done
    /// in a blink says so when it is done, and nothing flashes by.
    fn long_job(&self) -> bool {
        self.busy.is_some_and(|since| since.elapsed() >= LONG)
    }

    /// News of a job from the engine: how far it is, a question, or its end.
    fn job_news(&mut self, info: JobInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.jobs.retain(|job| job.id != info.id);
        if !info.finished() {
            // Answered elsewhere (a chooser shares the engine): the question goes.
            let asked = matches!(&info.state, State::Asking(now)
                if matches!(&self.overlay, Some(Overlay::Clash(_, shown, _)) if shown.target == now.target));
            if !asked && matches!(self.overlay, Some(Overlay::Clash(job, ..)) if job == info.id) {
                self.overlay = None;
            }
            if let State::Asking(clash) = &info.state
                && !matches!(self.overlay, Some(Overlay::Clash(..)))
            {
                self.close_overlay();
                self.overlay = Some(Overlay::Clash(info.id, clash.clone(), false));
            }
            self.jobs.push(info);
            if self.busy.is_none() {
                self.busy = Some(Instant::now());
                cx.spawn(async move |view, cx| {
                    // cost: one wake as a job begins, for one that says nothing more until then.
                    cx.background_executor().timer(LONG).await;
                    let _ = view.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            return cx.notify();
        }
        if self.jobs.is_empty() {
            self.busy = None;
        }
        self.engine.clear_finished();
        if matches!(self.overlay, Some(Overlay::Clash(job, ..)) if job == info.id) {
            self.overlay = None;
        }
        // Undo undoes the last job: what a note offers to is no longer it.
        if let Some(note) = &mut self.note {
            note.undo = false;
        }
        let mine = self.then.remove(&info.id);
        match &info.state {
            State::Failed(why) => self.say(why.clone(), true),
            State::Cancelled => self.say(format!("Stopped: {}", info.task.title()), false),
            _ if !info.failures.is_empty() => {
                let (n, first) = (info.failures.len(), &info.failures[0]);
                let name = first.path.file_name().unwrap_or_default().to_string_lossy();
                let more = if n > 1 { format!(" and {} more", n - 1) } else { String::new() };
                self.say(format!("“{name}”{more}: {}", first.reason), true);
                if n > 1 && !matches!(self.overlay, Some(Overlay::Clash(..))) {
                    self.close_overlay();
                    self.overlay =
                        Some(Overlay::Failures(info.task.title(), info.failures.clone()));
                }
            }
            _ => {
                let made = info.made.first().cloned();
                match (mine.flatten(), made) {
                    (Some(Then::Choose { rename }), Some(made)) => {
                        let name = made.file_name().unwrap_or_default().to_string_lossy();
                        self.after = Some((name.into_owned(), rename));
                    }
                    (Some(Then::Go), Some(made)) => self.go(made, None, window, cx),
                    _ => {}
                }
                if let Some(words) = done_words(&info.task) {
                    self.say(words, false);
                    if let Some(note) = &mut self.note {
                        note.undo = mine.is_some() && can_undo(&info.task);
                    }
                }
            }
        }
        for dir in touched(&info.task) {
            self.reread(&dir, cx);
        }
        self.follow(&info, cx);
        if matches!(
            info.task,
            Task::Trash(_)
                | Task::Restore(_)
                | Task::Forget(_)
                | Task::EmptyTrash
                | Task::Relocate(_)
        ) {
            self.reread_trash(cx);
        }
        // What a job did shows on the storage page: room freed or taken.
        self.storage_job(&info, cx);
        self.read_home_use(cx);
        cx.notify();
    }

    /// How full home's disk is, read again: a job freed or took room.
    fn read_home_use(&mut self, cx: &mut Context<Self>) {
        let home = self.dirs.home.clone();
        let work = cx.background_executor().spawn(async move { places::usage(&home) });
        cx.spawn(async move |view, cx| {
            let home_use = work.await;
            let _ = view.update(cx, |view, cx| {
                view.home_use = home_use;
                cx.notify();
            });
        })
        .detach();
    }

    /// The answer to a clash; `None` stops the job.
    fn answer(&mut self, choice: Option<Choice>, cx: &mut Context<Self>) {
        let Some(Overlay::Clash(job, clash, all)) = self.overlay.take() else { return };
        match choice {
            Some(choice) => self.engine.answer(job, &clash.target, Answer { choice, all }),
            None => self.engine.cancel(job),
        }
        // Another job may be waiting with a question of its own.
        let next = self.jobs.iter().find_map(|other| match &other.state {
            State::Asking(clash) if other.id != job => Some((other.id, clash.clone())),
            _ => None,
        });
        if let Some((other, clash)) = next {
            self.overlay = Some(Overlay::Clash(other, clash, false));
        }
        cx.notify();
    }

    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        let started = if redo { self.engine.redo() } else { self.engine.undo() };
        match started {
            Ok(_) => cx.notify(),
            Err(why) => self.say(why, false),
        }
    }

    /// Asks before something that cannot be undone.
    fn confirm(&mut self, words: String, task: Task, cx: &mut Context<Self>) {
        self.close_overlay();
        self.overlay = Some(Overlay::Confirm(words, task));
        cx.notify();
    }

    fn confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.storage_confirmed(window, cx) {
            return;
        }
        match self.overlay.take() {
            Some(Overlay::Confirm(_, task)) => self.start(task, None, cx),
            Some(Overlay::Replace(_, paths)) => self.finish(paths, window, cx),
            other => self.overlay = other,
        }
    }

    /// A job made or renamed something: once the active pane has read it,
    /// it is chosen, and a new one is named at once.
    fn choose_after(&mut self, pane: u64, cx: &mut Context<Self>) {
        if self.pane().id != pane {
            return;
        }
        let Some((name, rename)) = self.after.clone() else { return };
        let Some(row) = self.pane().folder.row_named(&name) else { return };
        self.after = None;
        self.choose(row, false, false, cx);
        if rename {
            self.start_rename(cx);
        }
    }

    fn say(&mut self, words: String, warn: bool) {
        self.note = Some(Note { words, warn, undo: false, at: Instant::now() });
    }

    /// Delete: to the trash. Shift+Delete, or Delete in the trash: gone for
    /// good, asked first.
    fn trash(&mut self, forever: bool, cx: &mut Context<Self>) {
        let pane = self.pane();
        if pane.folder.trash() {
            let items = pane.chosen_trashed();
            if !items.is_empty() {
                let words = format!("Delete {} for good?", count_text(items.len()));
                self.confirm(words, Task::Forget(items), cx);
            }
            return;
        }
        let paths = pane.chosen_paths();
        if paths.is_empty() || pane.folder.listed() {
            return;
        }
        if forever {
            let words = format!(
                "Delete {} for good? It does not go to the trash.",
                count_text(paths.len())
            );
            self.confirm(words, Task::Delete(paths), cx);
        } else {
            self.start(Task::Trash(paths), None, cx);
        }
    }

    /// Back where they were deleted from.
    fn restore(&mut self, cx: &mut Context<Self>) {
        let items = self.pane().chosen_trashed();
        if !items.is_empty() {
            self.start(Task::Restore(items), None, cx);
        }
    }

    fn empty_trash(&mut self, cx: &mut Context<Self>) {
        let words = "Empty the trash? Everything in it is deleted for good.".to_string();
        self.confirm(words, Task::EmptyTrash, cx);
    }

    /// Onto the clipboard, where any file manager can paste them.
    fn clip(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths = self.pane().chosen_paths();
        // Moved out of the trash, they would leave their record behind.
        if paths.is_empty() || (cut && self.pane().folder.trash()) {
            return;
        }
        let words = format!("{} {}", if cut { "Cut" } else { "Copied" }, count_text(paths.len()));
        self.keeper.keep(Copy::Files(FileCopy { paths, cut }));
        self.say(words, false);
        cx.notify();
    }

    /// What the clipboard holds now. A cut moves only while it is still
    /// there; whatever replaced it is what gets pasted. Into the folder
    /// shown, or the one given.
    fn paste(&mut self, into: Option<PathBuf>, cx: &mut Context<Self>) {
        let folder = &self.pane().folder;
        let into = match into {
            Some(into) => into,
            None if folder.listed() || folder.search.is_some() => return,
            None => folder.dir.clone(),
        };
        let Some(Copy::Files(files)) = self.keeper.now() else {
            return self.say("No files to paste".into(), false);
        };
        let sources = files.paths;
        let task =
            if files.cut { Task::Move { sources, into } } else { Task::Copy { sources, into } };
        self.start(task, None, cx);
    }

    fn can_paste(&self) -> bool {
        matches!(self.keeper.now(), Some(Copy::Files(_)))
    }

    /// The cut files, while they are still on the clipboard.
    fn sync_cut(&mut self) {
        let Some((seen, now)) = self.keeper.now_since(self.clip_seen) else { return };
        self.clip_seen = seen;
        self.cut = match now {
            Some(Copy::Files(FileCopy { paths, cut: true })) => paths.into_iter().collect(),
            _ => HashSet::new(),
        };
    }

    fn transfer(
        &mut self,
        sources: Vec<PathBuf>,
        into: PathBuf,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        let task = if copy { Task::Copy { sources, into } } else { Task::Move { sources, into } };
        self.start(task, None, cx);
    }

    /// F5 and F6 in a split: the selection to the other pane.
    fn to_other(&mut self, copy: bool, cx: &mut Context<Self>) {
        let (Some(into), paths) = (self.other_dir(), self.pane().chosen_paths()) else { return };
        if !paths.is_empty() {
            self.transfer(paths, into, copy, cx);
        }
    }

    /// Ctrl+D: a copy of each beside it, numbered by the engine.
    fn duplicate(&mut self, cx: &mut Context<Self>) {
        let folder = &self.pane().folder;
        let paths = self.pane().chosen_paths();
        if folder.search.is_some() || folder.listed() || paths.is_empty() {
            return;
        }
        let into = folder.dir.clone();
        self.transfer(paths, into, true, cx);
    }

    /// From recent files or what a search found, to where it lives.
    fn show_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.pane().chosen_paths().into_iter().next() else { return };
        let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self.go(dir, name, window, cx);
    }

    /// A drop: Ctrl copies, Shift moves; else within one filesystem it
    /// moves and across them it copies, as everywhere else.
    /// Where the target's filesystem is not known yet, it is looked up
    /// off the UI thread first.
    fn drop_paths(
        &mut self,
        paths: Vec<PathBuf>,
        from_dev: Option<u64>,
        into: PathBuf,
        into_dev: Option<u64>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = crate::nearby::marked(&paths) {
            return crate::nearby::accept_into(id, into, cx);
        }
        let held = window.modifiers();
        let paths: Vec<PathBuf> =
            paths.into_iter().filter(|p| *p != into && p.parent() != Some(&into)).collect();
        if paths.is_empty() {
            return;
        }
        let (ctrl, shift) = (held.control, held.shift);
        if let Some(into_dev) = into_dev {
            let copy = drop_copies(ctrl, shift, from_dev, into_dev);
            return self.transfer(paths, into, copy, cx);
        }
        let target = into.clone();
        let work = cx.background_executor().spawn(async move {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(target).map_or(0, |m| m.dev())
        });
        cx.spawn(async move |view, cx| {
            let into_dev = work.await;
            let _ = view.update(cx, |view, cx| {
                let copy = drop_copies(ctrl, shift, from_dev, into_dev);
                view.transfer(paths, into, copy, cx);
            });
        })
        .detach();
    }

    fn new_folder(&mut self, file: bool, cx: &mut Context<Self>) {
        let folder = &self.pane().folder;
        if folder.search.is_some() || folder.listed() {
            return;
        }
        let inside = folder.dir.clone();
        // A name taken is numbered by the engine.
        let task = match file {
            true => Task::NewFile { inside, name: "New file.txt".into() },
            false => Task::NewFolder { inside, name: "New folder".into() },
        };
        // Once it is there, it is chosen with its name ready to type over.
        self.start(task, Some(Then::Choose { rename: true }), cx);
    }

    fn start_rename(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.pane().folder.entry() else { return };
        if self.pane().folder.listed() {
            return;
        }
        let chosen = self.pane().chosen_entries();
        if chosen.len() > 1 {
            return self.rename_many(chosen, cx);
        }
        let name = entry.real.clone();
        let line = Line::named(entry.shown(), entry.dir);
        self.field = Some(Field::Rename(name, line));
        cx.notify();
    }

    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(Field::Rename(name, line)) = self.field.take() else { return };
        let path = self.pane().folder.dir.join(&name);
        let new = line.text.trim().to_string();
        if !new.is_empty() && new != path.file_name().unwrap_or_default().to_string_lossy() {
            let task = Task::Rename { path, name: new.into() };
            self.start(task, Some(Then::Choose { rename: false }), cx);
        }
        cx.notify();
    }

    /// The dialog that renames all of these.
    fn rename_many(&mut self, items: Vec<(PathBuf, bool)>, cx: &mut Context<Self>) {
        self.close_overlay();
        self.field = None;
        let mut folders: Vec<PathBuf> =
            items.iter().filter_map(|(path, _)| path.parent().map(Path::to_path_buf)).collect();
        folders.sort();
        folders.dedup();
        self.overlay = Some(Overlay::Rename(Box::new(Many::new(items.clone()))));
        let work = cx.background_executor().spawn(async move {
            folders
                .iter()
                .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
                .map(|entry| entry.path())
                .collect::<HashSet<_>>()
        });
        cx.spawn(async move |view, cx| {
            let taken = work.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(Overlay::Rename(many)) = &mut view.overlay
                    && many.items == items
                {
                    many.taken = Some(taken);
                    many.plan();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Renames as the dialog says, if it may.
    fn apply_rename(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Rename(many)) = &self.overlay else { return };
        let Some(pairs) = many.ready() else { return };
        self.overlay = None;
        self.start(Task::RenameMany(pairs), None, cx);
    }

    fn many_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        typed: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        cx.notify();
        let Some(Overlay::Rename(many)) = &mut self.overlay else { return };
        let order = Slot::order(many.rule.how);
        let at = order.iter().position(|slot| *slot == many.at).unwrap_or(0);
        let step = |by: usize| order[(at + by) % order.len()];
        match key {
            "escape" => self.overlay = None,
            "tab" if shift => many.at = step(order.len() - 1),
            "up" => many.at = step(order.len() - 1),
            "tab" | "down" => many.at = step(1),
            "enter" if many.at == Slot::Cancel => self.overlay = None,
            "enter" => self.apply_rename(cx),
            "left" | "right" if many.at == Slot::How => {
                use rename::How::*;
                let all = [Replace, Add, Number];
                let now = all.iter().position(|how| *how == many.rule.how).unwrap_or(0);
                many.how(all[(now + if key == "right" { 1 } else { 2 }) % 3]);
            }
            "left" | "right" | "space" if many.at == Slot::Side => {
                many.rule.before = !many.rule.before;
                many.plan();
            }
            "space" if many.at == Slot::Endings => {
                many.rule.endings = !many.rule.endings;
                many.plan();
            }
            "space" if many.at == Slot::Cancel => self.overlay = None,
            "space" if many.at == Slot::Go => self.apply_rename(cx),
            _ => {
                let Some(n) = many.at.line() else { return };
                let line = &mut many.lines[n];
                // The first number is a number.
                let fits = |text: &str| many.at != Slot::Start || text.parse::<u32>().is_ok();
                if !line.key(key, ctrl, shift)
                    && !(ctrl && clip_line(&self.keeper, line, key, false))
                    && let Some(typed) = typed.filter(|typed| fits(typed))
                {
                    line.insert(typed);
                }
                many.plan();
            }
        }
    }

    // Searching.

    /// Whether a search is on or being typed, or something is narrowed.
    fn finding(&self) -> bool {
        let folder = &self.pane().folder;
        matches!(self.field, Some(Field::Search(_)))
            || folder.search.is_some()
            || !folder.filter.is_empty()
            || !folder.narrow.off()
    }

    /// Narrows what is already found: nothing is read again.
    fn narrow(&mut self, narrow: Narrow, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        pane.folder.narrow = narrow;
        pane.folder.chosen = 0;
        let job = pane.folder.rearrange();
        let id = pane.id;
        self.ask(id, Which::Main, job, cx);
        cx.notify();
    }

    /// The chip at `at` among the kinds and then the times.
    fn choose_chip(&mut self, at: usize, cx: &mut Context<Self>) {
        let mut narrow = self.pane().folder.narrow;
        match Sorts::ALL.get(at) {
            Some(&kind) => narrow.kind = kind,
            None => narrow.when = When::ALL[(at - Sorts::ALL.len()).min(When::ALL.len() - 1)],
        }
        self.narrow(narrow, cx);
    }

    /// A key while they are on the chips; `false` leaves it to what is
    /// typed into.
    fn chip_key(&mut self, key: &str, shift: bool, at: usize, cx: &mut Context<Self>) -> bool {
        match key {
            "left" => self.chip = Some((at + CHIPS - 1) % CHIPS),
            "right" => self.chip = Some((at + 1) % CHIPS),
            "enter" | "space" => self.choose_chip(at, cx),
            "up" | "escape" => self.chip = None,
            "tab" if shift => self.chip = None,
            // On to what was found.
            "tab" | "down" => (self.chip, self.field) = (None, None),
            _ => {
                self.chip = None;
                return false;
            }
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn set_filter(&mut self, filter: String, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        if pane.folder.search.is_some() {
            return;
        }
        pane.folder.filter = filter;
        pane.folder.chosen = 0;
        let job = pane.folder.job(pane.folder.reading, None);
        let id = pane.id;
        self.ask(id, Which::Main, job, cx);
    }

    /// Looks through every folder below for the query, results coming in
    /// as they are found.
    fn search_below(&mut self, query: String, cx: &mut Context<Self>) {
        if query.is_empty() || self.pane().folder.listed() {
            return;
        }
        let pane = self.pane_mut();
        pane.sel.clear();
        let search = pane.folder.search(query);
        let id = pane.id;
        let (send, mut found) = unbounded();
        cx.background_executor()
            .spawn(async move {
                search.run(|asked, batch, last| {
                    let _ = send.unbounded_send((asked, batch, last));
                });
            })
            .detach();
        cx.spawn(async move |view, cx| {
            while let Some((asked, batch, last)) = found.next().await {
                let alive = view.update(cx, |view, cx| {
                    let Some(pane) = view.pane_by_id(id) else { return };
                    if let Some(job) = pane.folder.found(asked, batch, last) {
                        view.ask(id, Which::Main, job, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn end_search(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane_mut();
        if pane.folder.end_search() {
            let job = pane.folder.go(pane.folder.dir.clone(), None);
            let id = pane.id;
            self.ask(id, Which::Main, job, cx);
        }
        if let Some(Field::Search(_)) = self.field {
            self.field = None;
        }
        self.chip = None;
        self.pane_mut().folder.narrow = Narrow::default();
        self.set_filter(String::new(), cx);
    }

    // Prefs.

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.prefs.view = view;
        self.save_prefs(cx);
        self.reveal(self.pane(), self.pane().folder.chosen, true);
        cx.notify();
    }

    fn zoom(&mut self, bigger: bool, cx: &mut Context<Self>) {
        let at = ICON_SIZES.iter().position(|&s| s >= self.prefs.icon).unwrap_or(1);
        let at = if bigger { (at + 1).min(ICON_SIZES.len() - 1) } else { at.saturating_sub(1) };
        if ICON_SIZES[at] != self.prefs.icon {
            self.prefs.icon = ICON_SIZES[at];
            self.save_prefs(cx);
            cx.notify();
        }
    }

    fn set_sort(&mut self, sort: model::Sort, cx: &mut Context<Self>) {
        if self.prefs.sort == sort {
            self.prefs.rev = !self.prefs.rev;
        } else {
            (self.prefs.sort, self.prefs.rev) = (sort, false);
        }
        self.save_prefs(cx);
        self.rearrange_all(cx);
    }

    fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.prefs.hidden = !self.prefs.hidden;
        self.save_prefs(cx);
        self.rearrange_all(cx);
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.prefs.preview = !self.prefs.preview;
        if self.prefs.preview && !self.room.preview {
            self.say("The preview shows when the window is wider".into(), false);
        }
        self.save_prefs(cx);
        cx.notify();
    }

    fn pin(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.prefs.pins.contains(&path) {
            self.prefs.pins.push(path);
            self.save_prefs(cx);
            cx.notify();
        }
    }

    fn unpin(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.prefs.pins.retain(|p| p != path);
        self.save_prefs(cx);
        cx.notify();
    }

    /// Dragging a pin onto another puts it there.
    fn move_pin(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let pins = &mut self.prefs.pins;
        let (Some(a), Some(b)) =
            (pins.iter().position(|p| p == from), pins.iter().position(|p| p == to))
        else {
            return;
        };
        let pin = pins.remove(a);
        pins.insert(b, pin);
        self.save_prefs(cx);
        cx.notify();
    }

    // Keys.

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let (key, held) = (stroke.key.as_str(), stroke.modifiers);
        let ctrl = held.control;
        let plain = !held.control && !held.alt && !held.platform;
        let typed = stroke
            .key_char
            .as_deref()
            .filter(|c| plain && !c.is_empty() && !c.chars().any(char::is_control));
        if self.menu_key(key, cx) {
            return cx.stop_propagation();
        }
        if let Some(at) = self.chip
            && self.chip_key(key, held.shift, at, cx)
        {
            return;
        }
        if self.field.is_some() {
            return self.field_key(key, ctrl, held.shift, typed, window, cx);
        }
        // The keys' ring under a dialog stays where it is.
        if self.overlay.as_ref().is_some_and(|o| !matches!(o, Overlay::Rename(_))) && key == "tab" {
            return cx.stop_propagation();
        }
        // On a control: Enter, Space, Tab and Esc are the ring's, arrows go
        // to the next one, and any other key is the folder's again.
        if ui::ringed(window, cx) {
            match key {
                "tab" if !ctrl => return,
                "enter" | "space" | "escape" if plain => return,
                "down" | "right" if plain => window.focus_next(cx),
                "up" | "left" if plain => window.focus_prev(cx),
                _ => window.focus(&self.focus, cx),
            }
            if plain && matches!(key, "down" | "right" | "up" | "left") {
                return cx.stop_propagation();
            }
        }
        if let Some(overlay) = &self.overlay {
            match overlay {
                Overlay::Look => return self.look_key(key, ctrl, window, cx),
                Overlay::Rename(_) => return self.many_key(key, ctrl, held.shift, typed, cx),
                Overlay::Clash(..) => {
                    let answer = match key {
                        "r" => Some(Choice::Replace),
                        "s" => Some(Choice::Skip),
                        "k" | "enter" => Some(Choice::KeepBoth),
                        "escape" => None,
                        "a" => {
                            if let Some(Overlay::Clash(_, _, all)) = &mut self.overlay {
                                *all = !*all;
                            }
                            return cx.notify();
                        }
                        _ => return,
                    };
                    return self.answer(answer, cx);
                }
                Overlay::Confirm(..) | Overlay::Replace(..) if key == "enter" => {
                    return self.confirmed(window, cx);
                }
                _ if key == "escape" || key == "enter" || typed == Some("?") => {
                    self.close_overlay();
                    return cx.notify();
                }
                _ => return,
            }
        }
        // The storage page takes the keys it uses, and those of the window;
        // the folder under it takes none.
        if self.storage_shown() {
            if self.storage_key(key, held, window, cx) {
                cx.stop_propagation();
                return cx.notify();
            }
            let window_key = ctrl && matches!(key, "t" | "w" | "tab" | "n" | "l");
            if !window_key && typed != Some("?") {
                return;
            }
        }
        let count = self.count();
        let at = self.pane().folder.chosen;
        let ahead_going = !self.ahead.0.is_empty() && self.ahead.1.elapsed() < AHEAD;
        let grid = self.prefs.view == View::Grid;
        let shelves = self.shelves(self.pane());
        let cols = shelves.cols;
        let shift = held.shift;
        let step = |dx: isize, dy: isize| shelves.step(at, dx, dy);
        let moves =
            |letter: &str| typed == Some(letter) && letter_moves(letter, shift, ahead_going);
        // Moving: Shift takes along what is between, Ctrl moves the ring
        // alone, for Ctrl+Space to add what it is on.
        let to = match key {
            "down" => Some(step(0, 1)),
            "up" => Some(step(0, -1)),
            "left" if grid => Some(step(-1, 0)),
            "right" if grid => Some(step(1, 0)),
            "pagedown" => Some(at + PAGE * cols),
            "pageup" => Some(at.saturating_sub(PAGE * cols)),
            "home" => Some(0),
            "end" => Some(count.saturating_sub(1)),
            _ => None,
        };
        if let Some(to) = to.filter(|_| !held.alt && !held.platform) {
            self.keyed = true;
            self.choose(to, shift, ctrl, cx);
            return cx.stop_propagation();
        }
        match key {
            // The window, tabs and panes.
            "t" if ctrl => self.new_tab(self.pane().folder.dir.clone(), window, cx),
            "w" if ctrl => self.close_tab(self.tab, window, cx),
            "tab" if ctrl => {
                let n = self.tabs.len();
                self.tab = if shift { (self.tab + n - 1) % n } else { (self.tab + 1) % n };
                self.went(window, cx);
            }
            // Saving: Tab goes back to the name.
            "tab" if !ctrl && !shift && self.asked().is_some_and(|ask| ask.save.is_some()) => {
                self.field = Some(Field::Name);
            }
            "tab" if !ctrl && !shift && self.tabs[self.tab].panes.len() == 2 => {
                self.keyed = true;
                let tab = &mut self.tabs[self.tab];
                tab.active = 1 - tab.active;
                self.went(window, cx);
            }
            "n" if ctrl && shift => self.new_folder(false, cx),
            // Files is one window; a new one is a new tab in it.
            "n" if ctrl => self.new_tab(self.pane().folder.dir.clone(), window, cx),
            "f3" => self.toggle_split(window, cx),
            "f5" if self.other_dir().is_some() => self.to_other(true, cx),
            "f6" if self.other_dir().is_some() => self.to_other(false, cx),
            "f5" | "r" if key == "f5" || ctrl => {
                let dir = self.pane().folder.dir.clone();
                self.reread(&dir, cx);
            }
            // Views.
            "1" if ctrl => self.set_view(View::Grid, cx),
            "2" if ctrl => self.set_view(View::List, cx),
            "3" if ctrl => self.set_view(View::Columns, cx),
            "=" | "+" if ctrl => self.zoom(true, cx),
            "-" if ctrl => self.zoom(false, cx),
            "h" if ctrl => self.toggle_hidden(cx),
            "i" if ctrl => self.toggle_preview(cx),
            "l" if ctrl => self.start_path(cx),
            "f" if ctrl => self.start_search(cx),
            "a" if ctrl => self.select_all(cx),
            "d" if ctrl => self.duplicate(cx),
            // Files.
            "c" if ctrl && shift => self.copy_path(),
            "c" if ctrl => self.clip(false, cx),
            "x" if ctrl => self.clip(true, cx),
            "v" if ctrl => self.paste(None, cx),
            "z" if ctrl => self.undo(shift, cx),
            "y" if ctrl => self.undo(true, cx),
            "f2" => self.start_rename(cx),
            "delete" => self.trash(shift, cx),
            "f4" => self.terminal_here(),
            "menu" | "f10" if key == "menu" || shift => {
                let any = self.pane().folder.entry().is_some();
                let on = if any { MenuOn::Files } else { MenuOn::Empty };
                self.open_menu(on, None, window, cx)
            }
            "f10" => {
                let over = self.more_place.over(icons::glyph::DOTS);
                self.open_menu(MenuOn::More, Some(over), window, cx)
            }
            "space" if ctrl && count > 0 => {
                self.keyed = true;
                let pane = self.pane_mut();
                pane.sel.toggle(at, &pane.folder.at(at).name);
            }
            "enter" if held.alt => self.open_props(cx),
            "up" if held.alt => self.up(window, cx),
            "left" if held.alt => self.back(window, cx),
            "right" if held.alt => self.forward(window, cx),
            _ if !plain && !(shift && !ctrl && !held.alt) => return,
            // Moving.
            "j" if moves("j") => self.key_to(step(0, 1), cx),
            "k" if moves("k") => self.key_to(step(0, -1), cx),
            "h" if moves("h") && grid => self.key_to(step(-1, 0), cx),
            "l" if moves("l") && grid => self.key_to(step(1, 0), cx),
            "enter" => self.open(window, cx),
            "right" => self.open_folder_only(window, cx),
            "l" if moves("l") => self.open_folder_only(window, cx),
            "backspace" | "left" => self.up(window, cx),
            "h" if moves("h") => self.up(window, cx),
            "space" if !ahead_going => self.toggle_look(cx),
            "escape" if self.finding() => self.end_search(cx),
            "escape" if self.asked().is_some() => return self.pick_cancel(window),
            "escape" => {
                self.ahead.0.clear();
                self.note = self.note.take().filter(|note| !note.warn);
                self.pane_mut().sel.clear();
            }
            _ => match typed {
                Some("?") if !ahead_going => self.overlay = Some(Overlay::Keys),
                Some("/") if !ahead_going => self.start_search(cx),
                Some("~") if !ahead_going => self.go(self.dirs.home.clone(), None, window, cx),
                Some(typed) => self.type_ahead(typed, ahead_going, cx),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// A letter that moves the place.
    fn key_to(&mut self, row: usize, cx: &mut Context<Self>) {
        self.keyed = true;
        self.choose(row, false, false, cx);
    }

    /// Right and l open a folder, never a file: browsing never starts an app.
    fn open_folder_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane().folder.entry().is_some_and(|e| e.dir) {
            self.open(window, cx);
        }
    }

    fn type_ahead(&mut self, typed: &str, going: bool, cx: &mut Context<Self>) {
        if !going {
            self.ahead.0.clear();
        }
        self.ahead = (self.ahead.0.clone() + typed, Instant::now());
        let folder = &self.pane().folder;
        if let Some(row) = jump(&folder.entries, &folder.order, &self.ahead.0) {
            self.key_to(row, cx);
        }
        // The echo in the status bar goes once the time is up.
        cx.spawn(async move |view, cx| {
            // cost: one wake per message shown.
            cx.background_executor().timer(AHEAD).await;
            let _ = view.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn start_path(&mut self, cx: &mut Context<Self>) {
        let dir = self.pane().folder.dir.to_string_lossy().into_owned();
        let dir = if dir.ends_with('/') { dir } else { dir + "/" };
        self.field = Some(Field::Path(Line::new(dir)));
        cx.notify();
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        let now =
            self.pane().folder.search.clone().unwrap_or_else(|| self.pane().folder.filter.clone());
        self.field = Some(Field::Search(Line::new(now)));
        cx.notify();
    }

    fn field_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(field) = &mut self.field else { return };
        let path = matches!(field, Field::Path(_));
        let line = match field {
            Field::Path(line) | Field::Search(line) | Field::Rename(_, line) => line,
            Field::Name => &mut self.name,
        };
        let edited =
            if line.key(key, ctrl, shift) || (ctrl && clip_line(&self.keeper, line, key, path)) {
                true
            } else if let Some(typed) =
                typed.filter(|_| key != "enter" && key != "escape" && key != "tab")
            {
                line.insert(typed);
                true
            } else {
                false
            };
        if edited {
            if let Some(Field::Search(line)) = &self.field {
                let text = line.text.clone();
                // Moving in it or copying from it changes nothing.
                let folder = &self.pane().folder;
                if folder.search.is_none() && folder.filter != text {
                    self.set_filter(text, cx);
                }
            }
            return cx.notify();
        }
        if matches!(self.field, Some(Field::Name)) {
            return self.name_key(key, ctrl, window, cx);
        }
        match (key, self.field.take()) {
            ("escape", Some(Field::Search(_))) => self.end_search(cx),
            ("escape", _) => {}
            ("enter", Some(Field::Path(line))) => self.go_typed(line.text, window, cx),
            ("enter", Some(Field::Search(line))) => {
                let query = line.text.clone();
                self.field = Some(Field::Search(line));
                self.search_below(query, cx);
            }
            ("enter", Some(rename @ Field::Rename(..))) => {
                self.field = Some(rename);
                self.commit_rename(cx);
            }
            ("tab", Some(Field::Path(line))) => {
                self.field = Some(Field::Path(line));
                self.complete_path(cx);
            }
            // Tab to the chips that narrow it, the field kept.
            ("tab", Some(search @ Field::Search(_))) if !shift => {
                self.field = Some(search);
                let kind = self.pane().folder.narrow.kind;
                self.chip = Sorts::ALL.iter().position(|k| *k == kind);
            }
            ("down" | "tab", Some(Field::Search(_))) => {
                // Down leaves the field for the results, keeping them.
                window.focus(&self.focus, cx);
            }
            (_, field) => self.field = field,
        }
        cx.notify();
    }

    /// Enter in the path field: a folder opens, a file's folder opens with
    /// it chosen. Checked off the UI thread.
    fn go_typed(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let path = resolve(&typed, &self.pane().folder.dir, &self.dirs.home);
        let work = cx.background_executor().spawn(async move {
            let meta = std::fs::metadata(&path);
            (path, meta.map(|m| m.is_dir()))
        });
        cx.spawn_in(window, async move |view, cx| {
            let (path, is_dir) = work.await;
            let _ = view.update_in(cx, |view, window, cx| match is_dir {
                Ok(true) => view.go(path, None, window, cx),
                Ok(false) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    // A file typed into a chooser that opens is the answer.
                    if view.asked().is_some_and(|ask| !ask.saving() && !ask.folders) {
                        return view.finish(vec![path], window, cx);
                    }
                    if let Some(parent) = path.parent() {
                        view.go(parent.to_path_buf(), name.clone(), window, cx);
                    }
                    if let (Some(name), true) =
                        (name, view.asked().is_some_and(|a| a.save.is_some()))
                    {
                        view.name = Line::named(name, false);
                    }
                }
                Err(error) => {
                    view.say(format!("{}: {}", path.display(), model::trouble(&error)), true);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Tab in the path field fills in as much of a folder name as is sure.
    fn complete_path(&mut self, cx: &mut Context<Self>) {
        let Some(Field::Path(line)) = &self.field else { return };
        let typed = line.text.clone();
        let (dir, start) = model::completing(&typed);
        let (dir, start) = (dir.to_string(), start.to_string());
        let list = resolve(
            if dir.is_empty() { "." } else { &dir },
            &self.pane().folder.dir,
            &self.dirs.home,
        );
        let hidden = self.prefs.hidden || start.starts_with('.');
        let work = cx.background_executor().spawn(async move {
            let folders: Vec<String> = std::fs::read_dir(list)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| hidden || !n.starts_with('.'))
                .collect();
            model::complete(&start, &folders)
        });
        cx.spawn(async move |view, cx| {
            let Some(done) = work.await else { return };
            let _ = view.update(cx, |view, cx| {
                if let Some(Field::Path(line)) = &mut view.field
                    && line.text == typed
                {
                    *line = Line::new(format!("{dir}{done}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_overlay(&mut self) {
        if let Some(Overlay::Props(props)) = self.overlay.take() {
            props.stop.store(true, Relaxed);
        }
    }

    fn toggle_look(&mut self, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(Overlay::Look)) {
            self.overlay = None;
        } else if self.pane().folder.entry().is_some() {
            (self.overlay, self.look_zoom) = (Some(Overlay::Look), 1.0);
        }
        cx.notify();
    }

    fn look_key(&mut self, key: &str, ctrl: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let count = self.count();
        let at = self.pane().folder.chosen;
        match key {
            "space" | "escape" => self.overlay = None,
            "right" | "down" | "j" | "l" => self.key_to((at + 1).min(count.saturating_sub(1)), cx),
            "left" | "up" | "k" | "h" => self.key_to(at.saturating_sub(1), cx),
            "=" | "+" => self.look_zoom = (self.look_zoom * 1.25).min(8.0),
            "-" => self.look_zoom = (self.look_zoom / 1.25).max(1.0),
            "0" => self.look_zoom = 1.0,
            "enter" => {
                self.overlay = None;
                self.open(window, cx);
            }
            _ if ctrl => {}
            _ => return,
        }
        cx.notify();
    }

    fn open_props(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.pane().folder.path() else { return };
        let props = preview::Props::start(path, cx);
        self.overlay = Some(Overlay::Props(props));
        cx.notify();
    }

    // Thumbnails.

    /// Asks for a picture's, film's or song's thumbnail; at most three
    /// pictures and one film or song are made at once, the most recently
    /// asked for first, which is what is on screen now.
    fn want_thumb(&mut self, path: PathBuf, cx: &mut Context<Self>) -> Option<PathBuf> {
        match self.thumbs.get(&path) {
            Some(Thumb::Ready(thumb)) => return Some(thumb.clone()),
            Some(_) => return None,
            None => {}
        }
        self.thumbs.insert(path.clone(), Thumb::Coming);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Films wait few: those scrolled past are dropped, and asked for
        // again if they come back on screen.
        let (queue, most) = match thumbs::media(&name) {
            Some(_) => (&mut self.media_queue, 64),
            None => (&mut self.thumb_queue, 300),
        };
        queue.push(path);
        if queue.len() > most {
            let old = queue.len() - most * 2 / 3;
            for old in queue.drain(..old) {
                self.thumbs.remove(&old);
            }
        }
        self.pump_thumbs(cx);
        None
    }

    /// The next thumbnail to make, and whether it is a film's or song's.
    /// One from a folder no longer shown is dropped, to be asked again.
    fn next_thumb(&mut self) -> Option<(PathBuf, bool)> {
        if self.thumbs_running < 3
            && let Some(path) = self.thumb_queue.pop()
        {
            return Some((path, false));
        }
        if self.media_running {
            return None;
        }
        while let Some(path) = self.media_queue.pop() {
            let shown = self.tabs[self.tab].panes.iter().any(|pane| {
                pane.folder.listed()
                    || [&pane.folder, &pane.above, &pane.inside].iter().any(|folder| {
                        // In it, or looking out of one of its folders.
                        let shown = Some(folder.dir.as_path());
                        path.parent() == shown || path.parent().and_then(Path::parent) == shown
                    })
            });
            if shown {
                return Some((path, true));
            }
            self.thumbs.remove(&path);
        }
        None
    }

    /// None is begun while no Files window can be seen: the rest wait.
    fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        if !shown() {
            if !std::mem::replace(&mut self.thumbs_wait, true) {
                cx.spawn(async move |view, cx| {
                    let _ = when_shown().await;
                    let _ = view.update(cx, |view, cx| {
                        view.thumbs_wait = false;
                        view.pump_thumbs(cx);
                    });
                })
                .detach();
            }
            return;
        }
        while let Some((path, media)) = self.next_thumb() {
            if media {
                self.media_running = true;
            } else {
                self.thumbs_running += 1;
            }
            let (cache, large) = (self.dirs.cache.clone(), self.prefs.icon > 128.0);
            let source = path.clone();
            let work = cx.background_executor().spawn(async move {
                match media {
                    true => thumbs::get_soon(cache, source, large),
                    false => thumbs::get(&cache, &source, large),
                }
            });
            cx.spawn(async move |view, cx| {
                let thumb = work.await;
                let _ = view.update(cx, |view, cx| {
                    if media {
                        view.media_running = false;
                    } else {
                        view.thumbs_running -= 1;
                    }
                    view.thumbs.insert(path, thumb.map_or(Thumb::None, Thumb::Ready));
                    view.pump_thumbs(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // Widths.

    /// The room between the sidebar and the window's edge.
    fn main_width(&self, window: &Window) -> f32 {
        let width = f32::from(window.viewport_size().width);
        width - ui::sidebar_width(window) - 2.0 * (INSET + gutter(window))
    }

    /// The panes drawn: both of a split where they fit, else the one in use.
    fn panes_shown(&self, fit: Fit) -> std::ops::Range<usize> {
        let tab = &self.tabs[self.tab];
        match fit.split {
            true => 0..tab.panes.len(),
            false => tab.active..tab.active + 1,
        }
    }

    /// The preview beside the folder, when asked for and there is room.
    fn preview_shown(&self, fit: Fit) -> bool {
        self.prefs.preview && self.prefs.view != View::Columns && fit.preview
    }

    fn content_width(&self, window: &Window) -> f32 {
        let fit = self.room;
        let mut width = self.main_width(window);
        if self.preview_shown(fit) {
            width -= PREVIEW + crate::theme::S3;
        }
        let panes = self.panes_shown(fit).len() as f32;
        (width - crate::theme::S3 * (panes - 1.0)) / panes
    }

    fn grid(&self, width: f32) -> Grid {
        Grid::at(width.max(1.0), self.prefs.icon)
    }
}

/// The folder's own filesystem, read with it, off the UI thread.
fn job_dir_dev(job: &model::Job) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    job.dir().and_then(|dir| std::fs::metadata(dir).ok()).map(|m| m.dev())
}

/// Ctrl+C, X and V in a line being typed (`path`: in the path field); says
/// whether it was one of them.
fn clip_line(keeper: &Keeper, line: &mut Line, key: &str, path: bool) -> bool {
    match key {
        "c" | "x" => {
            if let Some(text) = line.selected_text() {
                keeper.keep(Copy::Text(text.to_string()));
                if key == "x" {
                    line.insert("");
                }
            }
        }
        "v" => match keeper.now() {
            Some(Copy::Text(text)) => line.paste(&text, path),
            // Files are pasted as where they are.
            Some(Copy::Files(files)) => {
                let paths: Vec<_> = files.paths.iter().map(|p| p.to_string_lossy()).collect();
                line.paste(&paths.join(" "), path);
            }
            _ => {}
        },
        _ => return false,
    }
    true
}

/// Ctrl copies and Shift moves; with neither, a drop moves within one
/// filesystem and copies across, and what comes from another app copies.
pub fn drop_copies(ctrl: bool, shift: bool, from: Option<u64>, into: u64) -> bool {
    if ctrl {
        true
    } else if shift {
        false
    } else {
        from.is_none_or(|from| from != into)
    }
}

impl Render for FilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.room = Fit::at(self.main_width(window));
        self.last_width = self.content_width(window);
        self.sync(cx);
        self.root(window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_moves_within_a_disk_and_copies_across_unless_told() {
        assert!(!drop_copies(false, false, Some(1), 1), "same disk: move");
        assert!(drop_copies(false, false, Some(1), 2), "another disk: copy");
        assert!(drop_copies(false, false, None, 2), "from another app: copy");
        assert!(drop_copies(true, false, Some(1), 1), "ctrl copies");
        assert!(!drop_copies(false, true, Some(1), 2), "shift moves");
    }
}

/// The folders a job changed, to read again if shown.
fn touched(task: &Task) -> Vec<PathBuf> {
    let parent = |p: &PathBuf| p.parent().map(Path::to_path_buf);
    let mut dirs: Vec<PathBuf> = match task {
        Task::Copy { into, .. } => vec![into.clone()],
        Task::Move { sources, into } => {
            sources.iter().filter_map(parent).chain([into.clone()]).collect()
        }
        Task::Trash(paths) | Task::Delete(paths) => paths.iter().filter_map(parent).collect(),
        Task::Compress(paths) => paths.first().and_then(parent).into_iter().collect(),
        Task::Extract(path) => parent(path).into_iter().collect(),
        Task::NewFolder { inside, .. } | Task::NewFile { inside, .. } => vec![inside.clone()],
        Task::Rename { path, .. } | Task::RemoveEmpty(path) => parent(path).into_iter().collect(),
        Task::Restore(items) => items.iter().filter_map(|i| parent(&i.original)).collect(),
        Task::Relocate(pairs) | Task::CopyTo(pairs) | Task::RenameMany(pairs) => {
            pairs.iter().flat_map(|(from, to)| [parent(from), parent(to)]).flatten().collect()
        }
        _ => Vec::new(),
    };
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Whether the status bar offers to undo a job: one whose result may be out
/// of sight. What it made or named here shows for itself.
fn can_undo(task: &Task) -> bool {
    matches!(
        task,
        Task::Copy { .. }
            | Task::Move { .. }
            | Task::Trash(_)
            | Task::RenameMany(_)
            | Task::Compress(_)
            | Task::Extract(_)
    )
}

/// What the status bar says when a job is done; small ones say nothing,
/// what they made shows for itself.
fn done_words(task: &Task) -> Option<String> {
    let n = |count: usize| count_text(count);
    Some(match task {
        Task::Copy { sources, .. } => format!("Copied {}", n(sources.len())),
        Task::Move { sources, .. } => format!("Moved {}", n(sources.len())),
        Task::RenameMany(pairs) => format!("Renamed {}", n(pairs.len())),
        Task::Trash(paths) => format!("Moved {} to the trash", n(paths.len())),
        Task::Delete(paths) => format!("Deleted {} for good", n(paths.len())),
        Task::Restore(items) => format!("Put back {}", n(items.len())),
        Task::Forget(items) => format!("Deleted {} for good", n(items.len())),
        Task::Compress(paths) => format!("Compressed {}", n(paths.len())),
        Task::Extract(path) => {
            format!("Extracted “{}”", path.file_name().unwrap_or_default().to_string_lossy())
        }
        Task::EmptyTrash => "The trash is empty".into(),
        Task::Unmount(_) | Task::Eject(_) => "Safe to remove".into(),
        Task::Relocate(_) | Task::CopyTo(_) | Task::RemoveEmpty(_) => "Done".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod engine_tests {
    use super::*;

    #[test]
    fn a_job_reads_again_the_folders_it_changed_once_each() {
        let p = PathBuf::from;
        let moved = Task::Move { sources: vec![p("/a/x"), p("/a/y")], into: p("/b") };
        assert_eq!(touched(&moved), [p("/a"), p("/b")]);
        let back = Task::Relocate(vec![(p("/t/files/x"), p("/a/x"))]);
        assert_eq!(touched(&back), [p("/a"), p("/t/files")]);
        let made = Task::NewFolder { inside: p("/c"), name: "New folder".into() };
        assert_eq!(touched(&made), [p("/c")]);
        assert!(touched(&Task::Mount("sdb1".into())).is_empty());
    }
}

thread_local! {
    static SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// Who waits for a Files window to be seen.
    static WAITING: std::cell::RefCell<Vec<futures::channel::oneshot::Sender<()>>> =
        Default::default();
    /// What stops while no Files window can be seen.
    static UNSEEN: std::cell::RefCell<Vec<std::sync::Weak<std::sync::atomic::AtomicBool>>> =
        Default::default();
}

/// Whether a Files window or a file chooser can be seen now, as the
/// compositor says. Told on the UI thread, where it is read.
pub fn set_shown(shown: bool) {
    SHOWN.set(shown);
    if shown {
        for waiting in WAITING.take() {
            let _ = waiting.send(());
        }
    } else {
        for stop in UNSEEN.take().iter().filter_map(std::sync::Weak::upgrade) {
            stop.store(true, Relaxed);
        }
    }
}

/// Work off the UI thread that stops once no Files window can be seen;
/// it is begun again when one is.
fn stop_when_unseen(stop: &Arc<std::sync::atomic::AtomicBool>) {
    UNSEEN.with_borrow_mut(|stops| {
        stops.retain(|stop| stop.strong_count() > 0);
        stops.push(Arc::downgrade(stop));
    });
}

fn shown() -> bool {
    SHOWN.get()
}

/// Ends once a Files window can be seen: at once if one is.
fn when_shown() -> futures::channel::oneshot::Receiver<()> {
    let (tell, told) = futures::channel::oneshot::channel();
    match shown() {
        true => drop(tell.send(())),
        false => WAITING.with_borrow_mut(|waiting| waiting.push(tell)),
    }
    told
}

#[cfg(test)]
mod shown_tests {
    use super::*;

    #[test]
    fn what_waits_goes_on_once_files_is_seen() {
        assert_eq!(when_shown().try_recv(), Ok(Some(())), "seen: no wait");
        set_shown(false);
        let mut wait = when_shown();
        assert_eq!(wait.try_recv(), Ok(None));
        set_shown(true);
        assert_eq!(wait.try_recv(), Ok(Some(())));
        // A count under way stops when the window goes unseen.
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        stop_when_unseen(&stop);
        set_shown(false);
        assert!(stop.load(Relaxed));
        set_shown(true);
    }
}
