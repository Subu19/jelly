//! Files: a window of its own, on Jelly's glass. One list of the folder,
//! a path bar above it and a status line below, like yazi's middle pane.
//! Everything that touches the disk, sorts or filters runs off the UI
//! thread, and the list builds only the rows on screen, so a folder of fifty
//! thousand is as quick to move through as one of five.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Datelike, Local};
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div, prelude::*,
    px, uniform_list,
};
use jelly_core::desktop::Action;

use crate::{
    copies::Keeper,
    link::Requests,
    theme::{alarm, icon, icons, ink, lit, pressed, quiet},
};

pub const APP_ID: &str = "jelly-files";
/// Asked for on opening; the compositor floats it at a size of its own.
pub const SIZE: (f32, f32) = (960.0, 600.0);
const ROW: f32 = 30.0;
/// Type-ahead starts over after this long without a key.
const AHEAD: Duration = Duration::from_millis(1000);
/// Rows Page Up and Page Down move.
const PAGE: usize = 12;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// The name in lower case, made once per folder for finding and sorting.
    low: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// As the list shows them, made off the UI thread too.
    size_text: SharedString,
    date_text: SharedString,
}

/// Everything in a folder, hidden ones too, in no order. Slow: only ever
/// called off the UI thread.
pub fn read(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let now = Local::now();
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Follows links, so a link to a folder opens like one; a broken
            // link is still listed.
            let meta = std::fs::metadata(e.path()).or_else(|_| e.metadata()).ok();
            let dir = meta.as_ref().is_some_and(|m| m.is_dir());
            // A folder's own size is its listing's, which says nothing.
            let size = meta.as_ref().filter(|_| !dir).map_or(0, |m| m.len());
            let modified = meta.and_then(|m| m.modified().ok());
            Entry {
                low: name.to_lowercase(),
                name,
                dir,
                size,
                modified,
                size_text: if dir { SharedString::default() } else { size_text(size).into() },
                date_text: modified
                    .map_or_else(SharedString::default, |m| date_text(m, now).into()),
            }
        })
        .collect())
}

pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut size, mut unit) = (bytes as f64, 0);
    while size >= 1000.0 && unit < UNITS.len() - 1 {
        (size, unit) = (size / 1000.0, unit + 1);
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if size < 10.0 => format!("{size:.1} {}", UNITS[unit]),
        _ => format!("{size:.0} {}", UNITS[unit]),
    }
}

/// This year's dates with the time, older ones with the year.
fn date_text(time: SystemTime, now: DateTime<Local>) -> String {
    let time: DateTime<Local> = time.into();
    let format = if time.year() == now.year() { "%b %-d %H:%M" } else { "%b %-d %Y" };
    time.format(format).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    /// Biggest first.
    Size,
    /// Newest first.
    Date,
}

impl Sort {
    fn next(self) -> Sort {
        match self {
            Sort::Name => Sort::Size,
            Sort::Size => Sort::Date,
            Sort::Date => Sort::Name,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Size => "size",
            Sort::Date => "date",
        }
    }
}

/// Which entries show, in what order: folders first, hidden ones only if
/// asked for, and only those whose names hold the filter.
pub fn arrange(entries: &[Entry], sort: Sort, hidden: bool, filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    let shown = |e: &Entry| (hidden || !e.name.starts_with('.')) && e.low.contains(&filter);
    let mut order: Vec<usize> = (0..entries.len()).filter(|&i| shown(&entries[i])).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        let by = match sort {
            Sort::Name => Ordering::Equal,
            Sort::Size => b.size.cmp(&a.size),
            Sort::Date => b.modified.cmp(&a.modified),
        };
        b.dir.cmp(&a.dir).then(by).then_with(|| a.low.cmp(&b.low))
    });
    order
}

/// Type-ahead: the first row whose name starts with what was typed, else
/// the first that holds it anywhere.
pub fn jump(entries: &[Entry], order: &[usize], typed: &str) -> Option<usize> {
    let typed = typed.to_lowercase();
    let first = |hit: &dyn Fn(&str) -> bool| order.iter().position(|&i| hit(&entries[i].low));
    first(&|name| name.starts_with(&typed)).or_else(|| first(&|name| name.contains(&typed)))
}

/// The path bar: each folder on the way and where clicking it goes. Inside
/// the home folder the way starts at Home.
pub fn segments(path: &Path, home: &Path) -> Vec<(String, PathBuf)> {
    let (first, rest) = match path.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") => (("Home".to_string(), home.to_path_buf()), rest),
        _ => (("/".to_string(), PathBuf::from("/")), path.strip_prefix("/").unwrap_or(path)),
    };
    let mut here = first.1.clone();
    let mut way = vec![first];
    for part in rest.components() {
        here.push(part);
        way.push((part.as_os_str().to_string_lossy().into_owned(), here.clone()));
    }
    way
}

/// A path as one word for the shell.
pub fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// Work for the background: read the folder (unless its entries come
/// along), then sort and filter them.
pub struct Job {
    asked: u64,
    dir: PathBuf,
    entries: Option<Arc<Vec<Entry>>>,
    sort: Sort,
    hidden: bool,
    filter: String,
    /// The name to choose once done.
    keep: Option<String>,
}

pub struct Done {
    asked: u64,
    entries: Result<Arc<Vec<Entry>>, String>,
    order: Vec<usize>,
    keep: Option<String>,
}

impl Job {
    pub fn run(self) -> Done {
        let entries = match self.entries {
            Some(entries) => Ok(entries),
            None => read(&self.dir).map(Arc::new).map_err(|error| error.to_string()),
        };
        let order = entries
            .as_ref()
            .map_or_else(|_| Vec::new(), |e| arrange(e, self.sort, self.hidden, &self.filter));
        Done { asked: self.asked, entries, order, keep: self.keep }
    }
}

/// What the window shows of the folder it is in. Every job carries the
/// number it was asked under; the answer to one that a newer ask overtook,
/// such as a slow folder left before it was read, is dropped.
pub struct Folder {
    pub dir: PathBuf,
    entries: Arc<Vec<Entry>>,
    /// Indices into `entries`, as shown.
    order: Vec<usize>,
    pub chosen: usize,
    sort: Sort,
    hidden: bool,
    filter: String,
    asked: u64,
    /// A read is on its way.
    reading: bool,
    trouble: Option<String>,
}

impl Folder {
    pub fn new(dir: PathBuf) -> Folder {
        Folder {
            dir,
            entries: Arc::default(),
            order: Vec::new(),
            chosen: 0,
            sort: Sort::Name,
            hidden: false,
            filter: String::new(),
            asked: 0,
            reading: false,
            trouble: None,
        }
    }

    fn job(&mut self, read: bool, keep: Option<String>) -> Job {
        (self.asked, self.trouble) = (self.asked + 1, None);
        self.reading = read;
        Job {
            asked: self.asked,
            dir: self.dir.clone(),
            entries: (!read).then(|| self.entries.clone()),
            sort: self.sort,
            hidden: self.hidden,
            filter: self.filter.clone(),
            keep,
        }
    }

    /// Goes to a folder, choosing `keep` in it once it is read.
    pub fn go(&mut self, dir: PathBuf, keep: Option<String>) -> Job {
        (self.dir, self.entries, self.order, self.chosen) = (dir, Arc::default(), Vec::new(), 0);
        (self.filter, self.trouble) = (String::new(), None);
        self.job(true, keep)
    }

    /// Reads the same folder again, staying where it was.
    pub fn reread(&mut self) -> Job {
        self.job(true, None)
    }

    /// Sorts and filters again, keeping the same entry chosen. A read on its
    /// way is asked again, or its answer would be dropped for this one.
    pub fn rearrange(&mut self) -> Job {
        let keep = self.entry().map(|e| e.name.clone());
        self.job(self.reading, keep)
    }

    /// Takes an answer, unless a newer ask overtook it.
    pub fn done(&mut self, done: Done) -> bool {
        if done.asked != self.asked {
            return false;
        }
        self.reading = false;
        match done.entries {
            Ok(entries) => self.entries = entries,
            Err(why) => self.trouble = Some(why),
        }
        self.order = done.order;
        let kept = done.keep.and_then(|name| self.row_named(&name));
        self.chosen = kept.unwrap_or(self.chosen.min(self.order.len().saturating_sub(1)));
        true
    }

    fn row_named(&self, name: &str) -> Option<usize> {
        self.order.iter().position(|&i| self.entries[i].name == name)
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.order.get(self.chosen).map(|&i| &self.entries[i])
    }

    fn path(&self) -> Option<PathBuf> {
        self.entry().map(|e| self.dir.join(&e.name))
    }
}

pub struct FilesView {
    requests: Requests,
    keeper: Keeper,
    home: PathBuf,
    folder: Folder,
    /// Type-ahead so far, and when its last key came.
    ahead: (String, Instant),
    /// After `/`, what is typed narrows the list.
    filtering: bool,
    /// A right click: where its menu hangs. It acts on the chosen row.
    menu: Option<Point<Pixels>>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl FilesView {
    pub fn new(
        requests: Requests,
        keeper: Keeper,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        let mut view = FilesView {
            requests,
            keeper,
            folder: Folder::new(home.clone()),
            home: home.clone(),
            ahead: (String::new(), Instant::now()),
            filtering: false,
            menu: None,
            scroll: UniformListScrollHandle::new(),
            focus,
        };
        view.go(home, None, window, cx);
        view
    }

    /// Sends the job to the background; the answer comes back here.
    fn ask(&mut self, job: Job, cx: &mut Context<Self>) {
        let work = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |view, cx| {
            let done = work.await;
            let _ = view.update(cx, |view, cx| {
                if view.folder.done(done) {
                    view.scroll.scroll_to_item(view.folder.chosen, ScrollStrategy::Nearest);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn go(
        &mut self,
        dir: PathBuf,
        keep: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        window.set_window_title(&name);
        (self.ahead.0, self.filtering, self.menu) = (String::new(), false, None);
        let job = self.folder.go(dir, keep);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.ask(job, cx);
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parent) = self.folder.dir.parent().map(Path::to_path_buf) else { return };
        // Coming back up, the folder just left is chosen.
        let left = self.folder.dir.file_name().map(|n| n.to_string_lossy().into_owned());
        self.go(parent, left, window, cx);
    }

    fn choose(&mut self, row: usize, cx: &mut Context<Self>) {
        self.folder.chosen = row.min(self.folder.order.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.folder.chosen, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// A folder opens in place; a file is handed to `activate`.
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(entry), Some(path)) = (self.folder.entry(), self.folder.path()) else { return };
        if entry.dir {
            self.go(path, None, window, cx);
        } else {
            self.activate(&path);
        }
    }

    /// What opening a file does. A picker would hand the path back here.
    fn activate(&self, path: &Path) {
        self.requests.act(Action::Spawn(format!("xdg-open {}", quote(path))));
    }

    fn terminal_here(&mut self) {
        let Some(path) = self.folder.path() else { return };
        let dir = if self.folder.entry().is_some_and(|e| e.dir) { &path } else { &self.folder.dir };
        self.requests.act(Action::Spawn(format!("cd {} && $JELLY_TERMINAL", quote(dir))));
    }

    fn copy_path(&mut self) {
        if let Some(path) = self.folder.path() {
            self.keeper.keep(crate::copies::Copy::Text(path.to_string_lossy().into()));
        }
    }

    /// Off the UI thread. The trash keeps it, so it can be put back; when
    /// that fails the window says so, and nothing is ever deleted instead.
    fn trash(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.folder.path() else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = self.folder.dir.clone();
        let work = cx.background_executor().spawn(async move {
            let output = std::process::Command::new("gio").arg("trash").arg(&path).output();
            match output {
                Ok(output) if output.status.success() => Ok(()),
                Ok(output) => Err(String::from_utf8_lossy(&output.stderr).trim().to_string()),
                Err(error) => Err(format!("gio: {error}")),
            }
        });
        cx.spawn(async move |view, cx| {
            let trashed = work.await;
            let _ = view.update(cx, |view, cx| {
                match trashed {
                    Err(why) => {
                        view.folder.trouble =
                            Some(format!("{name} stays: not moved to the trash. {why}"));
                    }
                    Ok(()) if view.folder.dir == dir => {
                        let job = view.folder.reread();
                        view.ask(job, cx);
                    }
                    Ok(()) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rearrange(&mut self, cx: &mut Context<Self>) {
        let job = self.folder.rearrange();
        self.ask(job, cx);
    }

    fn set_filter(&mut self, filter: String, cx: &mut Context<Self>) {
        self.folder.filter = filter;
        self.folder.chosen = 0;
        let job = self.folder.job(self.folder.reading, None);
        self.ask(job, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let (key, held) = (stroke.key.as_str(), stroke.modifiers);
        let plain = !held.control && !held.alt && !held.platform;
        let typed = stroke
            .key_char
            .as_deref()
            .filter(|c| plain && !c.is_empty() && !c.chars().any(char::is_control));
        self.menu = None;
        if self.filtering {
            match key {
                "escape" => {
                    self.filtering = false;
                    return self.set_filter(String::new(), cx);
                }
                "enter" => {
                    self.filtering = false;
                    return cx.notify();
                }
                "backspace" => {
                    let mut filter = self.folder.filter.clone();
                    filter.pop();
                    return self.set_filter(filter, cx);
                }
                _ => {
                    if let Some(typed) = typed {
                        let filter = self.folder.filter.clone() + typed;
                        return self.set_filter(filter, cx);
                    }
                }
            }
        }
        let count = self.folder.order.len();
        let at = self.folder.chosen;
        // Plain h, j, k and l move, unless a type-ahead is going: then they
        // are letters. Capitals always start one.
        let ahead = !self.ahead.0.is_empty() && self.ahead.1.elapsed() < AHEAD;
        let moves = plain && !held.shift && !ahead;
        match key {
            "h" if held.control => {
                self.folder.hidden = !self.folder.hidden;
                self.rearrange(cx);
            }
            "s" if held.control => {
                self.folder.sort = self.folder.sort.next();
                self.rearrange(cx);
            }
            "c" if held.control => self.copy_path(),
            "t" if held.control => self.terminal_here(),
            _ if !plain => return,
            "down" => self.choose(at + 1, cx),
            "j" if moves => self.choose(at + 1, cx),
            "up" => self.choose(at.saturating_sub(1), cx),
            "k" if moves => self.choose(at.saturating_sub(1), cx),
            "pagedown" => self.choose(at + PAGE, cx),
            "pageup" => self.choose(at.saturating_sub(PAGE), cx),
            "end" => self.choose(count.saturating_sub(1), cx),
            "enter" | "right" => self.open(window, cx),
            "l" if moves => self.open(window, cx),
            "backspace" | "left" => self.up(window, cx),
            "h" if moves => self.up(window, cx),
            "home" => self.go(self.home.clone(), None, window, cx),
            "delete" => self.trash(cx),
            "escape" if !self.folder.filter.is_empty() => self.set_filter(String::new(), cx),
            "escape" => self.ahead.0.clear(),
            _ => match typed {
                Some("~") if !ahead => self.go(self.home.clone(), None, window, cx),
                Some("/") if !ahead => self.filtering = true,
                Some(typed) => {
                    if !ahead {
                        self.ahead.0.clear();
                    }
                    self.ahead = (self.ahead.0.clone() + typed, Instant::now());
                    let (entries, order) = (&self.folder.entries, &self.folder.order);
                    if let Some(row) = jump(entries, order, &self.ahead.0) {
                        self.choose(row, cx);
                    }
                    // The echo below the list goes once the time is up.
                    cx.spawn(async move |view, cx| {
                        cx.background_executor().timer(AHEAD).await;
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                }
                None => return,
            },
        }
        cx.notify();
    }

    fn row(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let entry = &self.folder.entries[self.folder.order[row]];
        let here = row == self.folder.chosen;
        let color = if here { ink() } else { quiet() };
        div()
            .id(("row", row))
            .h(px(ROW))
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .rounded(px(10.0))
            .cursor_pointer()
            .text_color(color)
            .when(here, |b| b.bg(gpui::white().opacity(0.1)))
            .hover(|b| b.bg(lit()))
            .active(|b| b.bg(pressed()))
            .child(icon(if entry.dir { icons::FOLDER } else { icons::FILE }, 16.0, color))
            .child(div().flex_1().truncate().child(SharedString::from(entry.name.clone())))
            .child(
                div()
                    .w(px(130.0))
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .child(entry.date_text.clone()),
            )
            .child(
                div()
                    .w(px(72.0))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .child(entry.size_text.clone()),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.menu = None;
                view.choose(row, cx);
                if event.click_count() >= 2 {
                    view.open(window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.choose(row, cx);
                    view.menu = Some(event.position);
                }),
            )
            .into_any_element()
    }

    fn path_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let way = segments(&self.folder.dir, &self.home);
        let last = way.len() - 1;
        let mut bar = div().flex().items_center().gap(px(2.0)).min_w_0().overflow_hidden();
        for (at, (name, path)) in way.into_iter().enumerate() {
            if at > 0 {
                bar = bar.child(div().text_color(quiet()).child("›"));
            }
            bar = bar.child(
                div()
                    .id(("way", at))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded_full()
                    .cursor_pointer()
                    .flex_none()
                    .text_color(if at == last { ink() } else { quiet() })
                    .hover(|b| b.bg(lit()))
                    .active(|b| b.bg(pressed()))
                    .child(name)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.go(path.clone(), None, window, cx);
                    })),
            );
        }
        bar.into_any_element()
    }

    fn status(&self) -> impl IntoElement {
        let folder = &self.folder;
        let mut left = format!("{} items · by {}", folder.order.len(), folder.sort.word());
        if folder.hidden {
            left += " · hidden shown";
        }
        if self.filtering || !folder.filter.is_empty() {
            left += &format!(" · filter “{}”", folder.filter);
        }
        if !self.ahead.0.is_empty() && self.ahead.1.elapsed() < AHEAD {
            left += &format!(" · “{}”", self.ahead.0);
        }
        let chosen = folder.entry().map(|e| match e.dir {
            true => e.name.clone(),
            false => format!("{}  {}", e.name, e.size_text),
        });
        let (right, warn) = match &folder.trouble {
            Some(trouble) => (trouble.clone(), true),
            None if folder.reading => ("reading…".to_string(), false),
            None => (chosen.unwrap_or_default(), false),
        };
        div()
            .flex()
            .gap(px(16.0))
            .px(px(12.0))
            .text_size(px(12.0))
            .text_color(quiet())
            .child(div().flex_none().child(left))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_end()
                    .min_w_0()
                    .truncate()
                    .when(warn, |b| b.text_color(alarm()))
                    .child(right),
            )
    }

    fn menu(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let item = |id: &'static str, words: &'static str| {
            div()
                .id(id)
                .px(px(12.0))
                .py(px(7.0))
                .rounded_full()
                .cursor_pointer()
                .hover(|b| b.bg(lit()))
                .active(|b| b.bg(pressed()))
                .child(words)
        };
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(200.0))
            .p(px(5.0))
            // Or the window's own press closes the menu before an item hears it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .rounded(px(14.0))
            .bg(gpui::black().opacity(0.72))
            .border_1()
            .border_color(gpui::white().opacity(0.12))
            .child(item("open", "Open").on_click(cx.listener(|view, _, window, cx| {
                view.menu = None;
                view.open(window, cx);
            })))
            .child(item("term", "Terminal here   Ctrl+T").on_click(cx.listener(
                |view, _, _, cx| {
                    view.menu = None;
                    view.terminal_here();
                    cx.notify();
                },
            )))
            .child(item("copy", "Copy path   Ctrl+C").on_click(cx.listener(|view, _, _, cx| {
                view.menu = None;
                view.copy_path();
                cx.notify();
            })))
            .child(item("trash", "Move to trash   Delete").on_click(cx.listener(
                |view, _, _, cx| {
                    view.menu = None;
                    view.trash(cx);
                    cx.notify();
                },
            )))
            .into_any_element()
    }
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.folder.order.len();
        let list: AnyElement = if count == 0 {
            let note = if self.folder.reading {
                ""
            } else if !self.folder.filter.is_empty() {
                "nothing matches"
            } else {
                "empty"
            };
            div().flex_1().p(px(14.0)).text_color(quiet()).child(note).into_any_element()
        } else {
            uniform_list(
                "rows",
                count,
                cx.processor(|view, range: std::ops::Range<usize>, _, cx| {
                    range.map(|row| view.row(row, cx)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let menu = self.menu.map(|at| self.menu(at, cx));
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    if view.menu.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .p(px(10.0))
            .gap(px(6.0))
            .text_size(px(14.0))
            .text_color(ink())
            // Smoke over the glass, so names read on any wallpaper, and
            // without glass (the plain look) on any window behind.
            .bg(gpui::Hsla::from(gpui::rgb(0x0f1113)).opacity(0.5))
            .child(self.path_bar(cx))
            .child(list)
            .child(self.status())
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, dir: bool, size: u64, age: u64) -> Entry {
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age);
        let (size_text, date_text) = Default::default();
        Entry {
            low: name.to_lowercase(),
            name: name.into(),
            dir,
            size,
            modified: Some(modified),
            size_text,
            date_text,
        }
    }

    fn names<'a>(entries: &'a [Entry], order: &[usize]) -> Vec<&'a str> {
        order.iter().map(|&i| entries[i].name.as_str()).collect()
    }

    /// A folder of its own under the temporary one: never the real home.
    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jelly-files-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn folders_come_first_then_the_sort_then_the_name() {
        let all = [
            entry("b.txt", false, 300, 5),
            entry("A.txt", false, 10, 2),
            entry("zdir", true, 0, 1),
            entry(".hid", false, 1, 0),
            entry("adir", true, 0, 9),
        ];
        let by = |sort, hidden| names(&all, &arrange(&all, sort, hidden, ""));
        assert_eq!(by(Sort::Name, false), ["adir", "zdir", "A.txt", "b.txt"]);
        assert_eq!(by(Sort::Name, true), ["adir", "zdir", ".hid", "A.txt", "b.txt"]);
        assert_eq!(by(Sort::Size, false), ["adir", "zdir", "b.txt", "A.txt"], "biggest first");
        assert_eq!(by(Sort::Date, false), ["zdir", "adir", "A.txt", "b.txt"], "newest first");
        assert_eq!(by(Sort::Date, true), ["zdir", "adir", ".hid", "A.txt", "b.txt"]);
    }

    #[test]
    fn the_filter_keeps_names_holding_it_in_any_case() {
        let all = [
            entry("Notes.md", false, 0, 0),
            entry("photo.png", false, 0, 0),
            entry("NOTICE", false, 0, 0),
        ];
        assert_eq!(names(&all, &arrange(&all, Sort::Name, false, "not")), ["Notes.md", "NOTICE"]);
    }

    #[test]
    fn type_ahead_finds_the_start_of_a_name_before_its_middle() {
        let all = [
            entry("apple", false, 0, 0),
            entry("pineapple", false, 0, 0),
            entry("Pear", false, 0, 0),
        ];
        let order = arrange(&all, Sort::Name, false, "");
        assert_eq!(jump(&all, &order, "P"), Some(1), "pear, not pineapple, by name");
        assert_eq!(jump(&all, &order, "pi"), Some(2));
        assert_eq!(jump(&all, &order, "ppl"), Some(0), "else anywhere in the name");
        assert_eq!(jump(&all, &order, "x"), None);
    }

    #[test]
    fn the_path_bar_starts_at_home_inside_it() {
        let home = Path::new("/home/a");
        let way = segments(Path::new("/home/a/Music/old"), home);
        let names: Vec<_> = way.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Home", "Music", "old"]);
        assert_eq!(way[1].1, Path::new("/home/a/Music"));
        let way = segments(Path::new("/usr/lib"), home);
        let names: Vec<_> = way.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["/", "usr", "lib"]);
        assert_eq!(way[2].1, Path::new("/usr/lib"));
        assert_eq!(segments(Path::new("/"), home).len(), 1);
    }

    #[test]
    fn sizes_read_short() {
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1_500), "1.5 KB");
        assert_eq!(size_text(42_000_000), "42 MB");
    }

    #[test]
    fn a_late_answer_for_a_folder_left_is_dropped() {
        let dir = scratch("late");
        std::fs::create_dir_all(dir.join("slow/inner")).unwrap();
        std::fs::create_dir_all(dir.join("fast")).unwrap();
        std::fs::write(dir.join("fast/f.txt"), "").unwrap();
        let mut folder = Folder::new(dir.clone());
        let slow = folder.go(dir.join("slow"), None);
        let fast = folder.go(dir.join("fast"), None);
        assert!(folder.done(fast.run()));
        assert!(!folder.done(slow.run()), "the slow one came last, and is not shown");
        assert_eq!(folder.entry().unwrap().name, "f.txt");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rearranging_while_a_read_is_out_reads_again() {
        let dir = scratch("rearrange");
        std::fs::write(dir.join("a"), "").unwrap();
        std::fs::write(dir.join(".b"), "").unwrap();
        let mut folder = Folder::new(dir.clone());
        let first = folder.go(dir.clone(), None);
        folder.hidden = true;
        let again = folder.rearrange();
        assert!(!folder.done(first.run()));
        assert!(folder.done(again.run()));
        assert_eq!(folder.order.len(), 2, "both, the hidden one too");
        // Going up chooses the folder it came from.
        let up = folder
            .go(dir.parent().unwrap().into(), dir.file_name().map(|n| n.to_string_lossy().into()));
        assert!(folder.done(up.run()));
        assert_eq!(folder.path().unwrap(), dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fifty_thousand_entries_are_listed_off_the_ui_thread_in_time() {
        let dir = scratch("many");
        for i in 0..50_000 {
            std::fs::File::create(dir.join(format!("file-{i:05}"))).unwrap();
        }
        let mut folder = Folder::new(dir.clone());
        let job = folder.go(dir.clone(), None);
        let started = Instant::now();
        let reading = std::thread::spawn(move || job.run());
        assert!(started.elapsed() < Duration::from_millis(50), "asking does not wait");
        assert!(folder.done(reading.join().unwrap()));
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        assert_eq!(folder.order.len(), 50_000);
        assert_eq!(folder.entry().unwrap().name, "file-00000");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn odd_names_stay_one_word() {
        assert_eq!(quote(Path::new("/home/a/it's here")), r"'/home/a/it'\''s here'");
    }
}
