//! What the Files window knows, apart from how it looks: a folder's entries
//! and their order, where it has been, what is selected, how a grid lays out
//! and where a rubber band lands, the line being typed, the search through
//! subfolders. The engine that copies and moves is `crate::fileops`.
//! Nothing here draws, and everything that reads the disk is only ever run
//! off the UI thread.

pub use jelly_ui::files::size_text;

use std::{
    cmp::Ordering,
    collections::{HashSet, VecDeque},
    ops::Range,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Datelike, Days, Local, NaiveDate};
use gpui::SharedString;

use super::pick::{Ask, Filter};
use crate::fileops::trash::TrashItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Text,
    Code,
    Archive,
    Document,
    Pdf,
    Program,
    Other,
}

impl Kind {
    /// By the name's ending: cheap, and right for nearly everything a person keeps.
    pub fn of(name: &str, dir: bool) -> Kind {
        if dir {
            return Kind::Folder;
        }
        let ext = extension(name);
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "tif" | "tiff" | "ico"
            | "avif" | "heic" | "jxl" | "qoi" => Kind::Image,
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" => Kind::Video,
            "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" => Kind::Audio,
            "txt" | "md" | "log" | "csv" | "ini" | "conf" | "cfg" | "org" | "rst" => Kind::Text,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "go"
            | "java" | "kt" | "rb" | "sh" | "fish" | "zsh" | "lua" | "toml" | "json" | "yaml"
            | "yml" | "xml" | "html" | "css" | "scss" | "sql" | "nix" | "zig" | "swift"
            | "lock" | "diff" | "patch" => Kind::Code,
            "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "deb" | "rpm"
            | "iso" => Kind::Archive,
            "doc" | "docx" | "odt" | "rtf" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp"
            | "epub" => Kind::Document,
            "pdf" => Kind::Pdf,
            "appimage" | "exe" | "bin" | "run" | "desktop" => Kind::Program,
            _ => Kind::Other,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Kind::Folder => "Folder",
            Kind::Image => "Image",
            Kind::Video => "Video",
            Kind::Audio => "Audio",
            Kind::Text => "Text",
            Kind::Code => "Code",
            Kind::Archive => "Archive",
            Kind::Document => "Document",
            Kind::Pdf => "PDF",
            Kind::Program => "Program",
            Kind::Other => "File",
        }
    }

    /// What the Kind column says: `PNG image`, `Folder`, `File`.
    pub fn text(self, name: &str) -> String {
        let ext = extension(name).to_uppercase();
        match self {
            Kind::Folder | Kind::Pdf => self.word().into(),
            _ if ext.is_empty() => self.word().into(),
            Kind::Other => format!("{ext} file"),
            _ => format!("{ext} {}", self.word().to_lowercase()),
        }
    }
}

pub fn extension(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_lowercase(),
        _ => String::new(),
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Its name in the folder; for search results and Recent, its path
    /// below the folder shown, which joins onto it all the same.
    pub name: String,
    /// The same as it really is, which need not be UTF-8: what paths are
    /// made from, so an action lands on this file and no other.
    pub real: PathBuf,
    /// The name in lower case, made once per folder for finding and sorting.
    low: String,
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub kind: Kind,
    /// The filesystem it lives on: a drop within one moves, across copies.
    pub dev: u64,
    /// As the views show them, made off the UI thread too.
    pub size_text: SharedString,
    pub date_text: SharedString,
    pub kind_text: SharedString,
    /// Which group it falls in when sorted by date ([`day_of`]).
    pub day: u16,
    /// In the trash view: what it is in the trash.
    pub trashed: Option<Arc<TrashItem>>,
}

impl Entry {
    /// What is shown as its name: the last part of a longer path.
    pub fn shown(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    /// For a search result, the folder it was found in, below the root.
    pub fn within(&self) -> Option<&str> {
        self.name.rsplit_once('/').map(|(within, _)| within)
    }

    /// Where it is, below `dir`.
    pub fn path_in(&self, dir: &Path) -> PathBuf {
        dir.join(&self.real)
    }

    pub fn hidden(&self) -> bool {
        self.shown().starts_with('.')
    }

    fn at(path: &Path, real: PathBuf, now: DateTime<Local>) -> Entry {
        let name = real.to_string_lossy().into_owned();
        // Follows links, so a link to a folder opens like one; a broken link
        // is still listed.
        let meta = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path)).ok();
        let dir = meta.as_ref().is_some_and(|m| m.is_dir());
        // A folder's own size is its listing's, which says nothing.
        let size = meta.as_ref().filter(|_| !dir).map_or(0, |m| m.len());
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let kind = Kind::of(&name, dir);
        Entry {
            low: name.to_lowercase(),
            dir,
            size,
            modified,
            kind,
            dev: meta.as_ref().map_or(0, |m| m.dev()),
            size_text: if dir { SharedString::default() } else { size_text(size).into() },
            date_text: modified.map_or_else(SharedString::default, |m| date_text(m, now).into()),
            kind_text: kind.text(&name).into(),
            day: day_of(modified, now),
            name,
            real,
            trashed: None,
        }
    }
}

/// Everything in a folder, hidden ones too, in no order. Slow: only ever
/// called off the UI thread.
pub fn read(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let now = Local::now();
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| !left_by_the_dead(&e.path()))
        .map(|e| Entry::at(&e.path(), e.file_name().into(), now))
        .collect())
}

/// A half copy from a shell that is gone (ended by an update mid-copy):
/// `.jelly-<pid>-<n>.part` of a pid that no longer runs. Taken away.
fn left_by_the_dead(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    let Some(pid) = part_pid(name) else { return false };
    let gone = pid != std::process::id() && !Path::new(&format!("/proc/{pid}")).exists();
    gone && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && std::fs::remove_file(path).is_ok()
}

/// The pid in a half copy's name, as `fileops` makes it.
fn part_pid(name: &str) -> Option<u32> {
    let (pid, n) = name.strip_prefix(".jelly-")?.strip_suffix(".part")?.split_once('-')?;
    n.parse::<u64>().ok()?;
    pid.parse().ok()
}

/// This year's dates with the time, older ones with the year.
pub fn date_text(time: SystemTime, now: DateTime<Local>) -> String {
    let time: DateTime<Local> = time.into();
    let format = if time.year() == now.year() { "%b %-d %H:%M" } else { "%b %-d %Y" };
    time.format(format).to_string()
}

/// The group a time falls in, newest first: today, yesterday, earlier
/// this week, last week, earlier this month, earlier this year, then a
/// group for each year before (6 is last year). Unknown times come last.
pub fn day_of(time: Option<SystemTime>, now: DateTime<Local>) -> u16 {
    let Some(time) = time else { return u16::MAX };
    let (day, today) = (DateTime::<Local>::from(time).date_naive(), now.date_naive());
    let back = (today - day).num_days();
    let week = today.weekday().num_days_from_monday() as i64;
    match back {
        ..=0 => 0,
        1 => 1,
        _ if back <= week => 2,
        _ if back <= week + 7 => 3,
        _ if day.month() == today.month() && day.year() == today.year() => 4,
        _ if day.year() == today.year() => 5,
        _ => (6 + (today.year() - day.year() - 1).clamp(0, 1000)) as u16,
    }
}

/// What a date group is called, in the year `year`.
pub fn day_word(day: u16, year: i32) -> String {
    match day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2 => "Earlier this week".into(),
        3 => "Last week".into(),
        4 => "Earlier this month".into(),
        5 => "Earlier this year".into(),
        u16::MAX => "No date".into(),
        back => (year - 1 - (back as i32 - 6)).to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Name,
    /// Biggest first.
    Size,
    /// Newest first.
    Date,
    /// Grouped by kind, then by name.
    Kind,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::Name, Sort::Size, Sort::Date, Sort::Kind];

    pub fn word(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Size => "size",
            Sort::Date => "date",
            Sort::Kind => "kind",
        }
    }

    pub fn from_word(word: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|sort| sort.word() == word)
    }
}

/// Which entries show, in what order: folders first, hidden ones only if
/// asked for, and only those whose names hold the filter. `rev` turns the
/// sort around; folders stay first. By date they come in [`day_of`]'s
/// groups, folders first within each.
pub fn arrange(entries: &[Entry], sort: Sort, rev: bool, hidden: bool, filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    let shown = |e: &Entry| (hidden || !e.hidden()) && e.low.contains(&filter);
    let mut order: Vec<usize> = (0..entries.len()).filter(|&i| shown(&entries[i])).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        let by = match sort {
            Sort::Name => Ordering::Equal,
            Sort::Size => b.size.cmp(&a.size),
            Sort::Date => b.modified.cmp(&a.modified),
            Sort::Kind => a.kind_text.cmp(&b.kind_text),
        };
        let by = by.then_with(|| a.low.cmp(&b.low));
        let day = match sort {
            Sort::Date => a.day.cmp(&b.day),
            _ => Ordering::Equal,
        };
        let day = if rev { day.reverse() } else { day };
        day.then(b.dir.cmp(&a.dir)).then(if rev { by.reverse() } else { by })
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

/// The one rule for letters typed on the files: plain h, j, k and l move,
/// like in vim, and every other letter starts a type-ahead. Once one is
/// going, every letter adds to it, those four too; a capital always starts
/// one. So `jelly` is found by typing `J` first, or with `/`.
pub fn letter_moves(letter: &str, shift: bool, ahead_going: bool) -> bool {
    !shift && !ahead_going && matches!(letter, "h" | "j" | "k" | "l")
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

/// What a folder is called where it is the title: Home for the home folder.
pub fn folder_name(path: &Path, home: &Path) -> String {
    segments(path, home).pop().map_or("/".into(), |(name, _)| name)
}

/// A path as one word for the shell.
pub fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// What a typed path means: `~` is home, a relative one is below `here`.
pub fn resolve(typed: &str, here: &Path, home: &Path) -> PathBuf {
    let typed = typed.trim();
    if typed == "~" {
        home.to_path_buf()
    } else if let Some(rest) = typed.strip_prefix("~/") {
        home.join(rest)
    } else {
        here.join(typed)
    }
}

/// Splits a typed path into the folder to list and the start of a name.
pub fn completing(typed: &str) -> (&str, &str) {
    match typed.rfind('/') {
        Some(at) => (&typed[..=at], &typed[at + 1..]),
        None => ("", typed),
    }
}

/// Tab in the path field: the longest start shared by every folder name
/// that begins with what was typed (in any case), with a slash once only
/// one is left. `None` when nothing fits.
pub fn complete(start: &str, folders: &[String]) -> Option<String> {
    let low = start.to_lowercase();
    let fits: Vec<&String> =
        folders.iter().filter(|name| name.to_lowercase().starts_with(&low)).collect();
    let first = fits.first()?;
    if fits.len() == 1 {
        return Some(format!("{first}/"));
    }
    let mut shared = first.chars().count();
    for name in &fits[1..] {
        let same = first.chars().zip(name.chars()).take_while(|(a, b)| a == b).count();
        shared = shared.min(same);
    }
    let shared: String = first.chars().take(shared).collect();
    Some(if shared.chars().count() >= start.chars().count() { shared } else { start.into() })
}

/// Somewhere to be: a folder, or a list such as the trash.
pub type Spot = (PathBuf, Source);

/// Back and forward, like a browser: going somewhere new forgets forward.
#[derive(Clone, Debug, Default)]
pub struct History {
    back: Vec<Spot>,
    forward: Vec<Spot>,
}

impl History {
    /// Leaving `from` for somewhere new.
    pub fn visit(&mut self, from: Spot) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
        }
        self.forward.clear();
    }

    pub fn back(&mut self, here: Spot) -> Option<Spot> {
        let to = self.back.pop()?;
        self.forward.push(here);
        Some(to)
    }

    pub fn forward(&mut self, here: Spot) -> Option<Spot> {
        let to = self.forward.pop()?;
        self.back.push(here);
        Some(to)
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

/// What is selected, by name, so it lives through a sort or a fresh read.
/// The cursor is the folder's `chosen` row; the anchor is where a Shift
/// range starts.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    names: HashSet<String>,
    pub anchor: usize,
}

impl Selection {
    pub fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    #[cfg(test)]
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.names.iter()
    }

    pub fn clear(&mut self) {
        self.names.clear();
        self.anchor = 0;
    }

    /// A plain click or move: only this one.
    pub fn only(&mut self, row: usize, name: &str) {
        self.names.clear();
        self.names.insert(name.into());
        self.anchor = row;
    }

    /// Ctrl and a click: this one in or out, the rest stays.
    pub fn toggle(&mut self, row: usize, name: &str) {
        if !self.names.remove(name) {
            self.names.insert(name.into());
        }
        self.anchor = row;
    }

    /// Shift and a click or a move: every row from the anchor to `row`,
    /// of `count` rows. With Ctrl too, added to what was there; without,
    /// instead of it. An anchor left from a longer list starts at the end.
    pub fn range<'a>(
        &mut self,
        row: usize,
        add: bool,
        count: usize,
        name: impl Fn(usize) -> &'a str,
    ) {
        if !add {
            self.names.clear();
        }
        if count == 0 {
            return;
        }
        let (row, anchor) = (row.min(count - 1), self.anchor.min(count - 1));
        self.anchor = anchor;
        let (from, to) = (anchor.min(row), anchor.max(row));
        self.names.extend((from..=to).map(|row| name(row).to_string()));
    }

    /// Exactly these rows, as a rubber band leaves them; with Ctrl, on top
    /// of what was selected before it started.
    pub fn band<'a>(
        &mut self,
        before: &HashSet<String>,
        rows: &[usize],
        name: impl Fn(usize) -> &'a str,
    ) {
        self.names = before.clone();
        self.names.extend(rows.iter().map(|&row| name(row).to_string()));
    }

    pub fn all<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        self.names = names.map(str::to_string).collect();
    }

    pub fn set(&self) -> HashSet<String> {
        self.names.clone()
    }

    /// Forgets names no longer in the folder.
    pub fn keep_only(&mut self, there: impl Fn(&str) -> bool) {
        self.names.retain(|name| there(name));
    }
}

/// How the icon grid lays out at a width: as many columns as fit, each
/// stretched to fill the row, so the right edge is never ragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub cell_w: f32,
    pub cell_h: f32,
}

impl Grid {
    /// `icon` is the picture's side; the name takes two lines below it, and
    /// a quiet line (its size, or what a folder holds) below that.
    pub fn at(width: f32, icon: f32) -> Grid {
        let least = icon + 56.0;
        let cols = ((width / least).floor() as usize).max(1);
        Grid { cols, cell_w: (width / cols as f32).max(least), cell_h: icon + 82.0 }
    }
}

/// What fits beside the sidebar in a room `main` wide: a tile of a third of
/// a laptop's screen still shows the folder whole, and gives up the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The search as a field; else a button that opens one over the title.
    pub search: bool,
    /// Icons, list and columns side by side; else in "…".
    pub views: bool,
    pub preview: bool,
    /// Both panes of a split; else only the one in use.
    pub split: bool,
}

impl Fit {
    pub fn at(main: f32) -> Fit {
        Fit {
            search: main >= 640.0,
            views: main >= 460.0,
            preview: main >= 720.0,
            split: main >= 600.0,
        }
    }
}

/// The narrowest a name may get in the list before a column gives way.
pub const NAME_LEAST: f32 = 150.0;

/// Which of the list's columns (as `Prefs::widths`: name, size, modified,
/// kind) show in a list `width` wide: kind goes first, then the date, then
/// the size; the name always stays.
pub fn columns_shown(width: f32, widths: [f32; 4]) -> [bool; 4] {
    let mut on = [true; 4];
    for col in [3, 2, 1] {
        let used: f32 = (1..4).filter(|&c| on[c]).map(|c| widths[c]).sum();
        if width - used >= NAME_LEAST {
            break;
        }
        on[col] = false;
    }
    on
}

/// In the columns view, a pane `width` wide: whether the folder above shows,
/// and whether what is chosen (inside it, or its preview) shows beside.
pub fn columns_fit(width: f32) -> (bool, bool) {
    (width >= 640.0, width >= 400.0)
}

/// One line of the icon grid: a group's heading, or a row of items (the
/// items shown from `start` up to `end`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shelf {
    Head { first: usize, count: usize },
    Row { start: usize, end: usize },
}

/// The grid's lines, top to bottom: rows of `cols`, and when grouped, each
/// group under its heading starting a row of its own. A list is a grid of
/// one column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shelves {
    pub cols: usize,
    pub lines: Vec<Shelf>,
}

impl Shelves {
    /// `count` items in rows of `cols`; `group` says which group each is
    /// in, when they are grouped.
    pub fn new(count: usize, cols: usize, group: Option<&dyn Fn(usize) -> u16>) -> Shelves {
        let cols = cols.max(1);
        let mut lines = Vec::with_capacity(count.div_ceil(cols) + 8);
        let mut first = 0;
        while first < count {
            let end = match group {
                Some(group) => {
                    let g = group(first);
                    (first + 1..count).find(|&i| group(i) != g).unwrap_or(count)
                }
                None => count,
            };
            if group.is_some() {
                lines.push(Shelf::Head { first, count: end - first });
            }
            lines.extend(
                (first..end)
                    .step_by(cols)
                    .map(|start| Shelf::Row { start, end: (start + cols).min(end) }),
            );
            first = end;
        }
        Shelves { cols, lines }
    }

    /// The line an item's row is.
    pub fn line_of(&self, item: usize) -> usize {
        let after = self.lines.partition_point(|line| match *line {
            Shelf::Head { first, .. } => first <= item,
            Shelf::Row { start, .. } => start <= item,
        });
        after.saturating_sub(1)
    }

    /// The item an arrow leads to from `at`: along its row, or to the
    /// same column of the row above or below, the end of a shorter one;
    /// it stays put at an edge.
    pub fn step(&self, at: usize, dx: isize, dy: isize) -> usize {
        let line = self.line_of(at);
        let Some(&Shelf::Row { start, end }) = self.lines.get(line) else { return at };
        if dy == 0 {
            let to = at as isize + dx;
            return if (start as isize..end as isize).contains(&to) { to as usize } else { at };
        }
        let col = at - start;
        let rows = |line: &usize| match self.lines.get(*line) {
            Some(&Shelf::Row { start, end }) => Some((start + col).min(end - 1)),
            _ => None,
        };
        match dy > 0 {
            true => (line + 1..self.lines.len()).find_map(|l| rows(&l)),
            false => (0..line).rev().find_map(|l| rows(&l)),
        }
        .unwrap_or(at)
    }

    /// How tall a line is: a heading `head`, a row `row`.
    pub fn height(&self, line: usize, head: f32, row: f32) -> f32 {
        match self.lines.get(line) {
            Some(Shelf::Head { .. }) => head,
            _ => row,
        }
    }

    /// How far down a line starts.
    pub fn top(&self, line: usize, head: f32, row: f32) -> f32 {
        (0..line.min(self.lines.len())).map(|l| self.height(l, head, row)).sum()
    }

    /// The line `y` down falls on, and how far into it.
    pub fn offset_at(&self, y: f32, head: f32, row: f32) -> gpui::ListOffset {
        let mut top = 0.0;
        for line in 0..self.lines.len() {
            let tall = self.height(line, head, row);
            if top + tall > y {
                return gpui::ListOffset { item_ix: line, offset_in_item: gpui::px(y - top) };
            }
            top += tall;
        }
        gpui::ListOffset { item_ix: self.lines.len(), offset_in_item: gpui::px(0.0) }
    }

    /// The items a rubber band touches, from its corners in the content's
    /// own coordinates (scrolling included), cells `cell` wide and rows
    /// `cell` high, headings `head` high.
    pub fn hits(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        cell: (f32, f32),
        head: f32,
    ) -> Vec<usize> {
        let (x0, x1) = (from.0.min(to.0).max(0.0), from.0.max(to.0));
        let (y0, y1) = (from.1.min(to.1), from.1.max(to.1));
        if x1 < 0.0 || y1 < 0.0 || (x0 / cell.0) as usize >= self.cols {
            return Vec::new();
        }
        let (c0, c1) = ((x0 / cell.0) as usize, ((x1 / cell.0) as usize).min(self.cols - 1));
        let mut hits = Vec::new();
        let mut top = 0.0;
        for line in &self.lines {
            let tall = if matches!(line, Shelf::Head { .. }) { head } else { cell.1 };
            if top > y1 {
                break;
            }
            if let Shelf::Row { start, end } = *line
                && top + tall > y0
            {
                hits.extend((start + c0..=start + c1).filter(|&at| at < end));
            }
            top += tall;
        }
        hits
    }
}

/// A line being typed: the path, the search, a new name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub text: String,
    /// In chars.
    pub cursor: usize,
    /// Where a selection began; it reaches to the cursor.
    anchor: Option<usize>,
}

impl Line {
    pub fn new(text: impl Into<String>) -> Line {
        let text = text.into();
        Line { cursor: text.chars().count(), text, anchor: None }
    }

    /// A name to change: all before its ending is selected, so the first
    /// letter typed replaces it and `.txt` stays. A folder, or a dotfile, is
    /// all name.
    pub fn named(text: impl Into<String>, dir: bool) -> Line {
        let line = Line::new(text);
        let dot = line.text.rfind('.').filter(|&at| at > 0 && !dir);
        let stem = dot.map_or(line.cursor, |at| line.text[..at].chars().count());
        Line { cursor: stem, anchor: Some(0), ..line }
    }

    /// The letters selected, when any are.
    pub fn selected(&self) -> Option<Range<usize>> {
        let from = self.anchor?;
        (from != self.cursor).then(|| from.min(self.cursor)..from.max(self.cursor))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selected().map(|range| &self.text[self.byte(range.start)..self.byte(range.end)])
    }

    fn select_all(&mut self) {
        (self.anchor, self.cursor) = (Some(0), self.text.chars().count());
    }

    fn byte(&self, at: usize) -> usize {
        self.text.char_indices().nth(at).map_or(self.text.len(), |(at, _)| at)
    }

    fn remove(&mut self, range: Range<usize>) {
        let bytes = self.byte(range.start)..self.byte(range.end);
        self.text.replace_range(bytes, "");
        (self.cursor, self.anchor) = (range.start, None);
    }

    /// Typed in place of what is selected.
    pub fn insert(&mut self, typed: &str) {
        if let Some(range) = self.selected() {
            self.remove(range);
        }
        let at = self.byte(self.cursor);
        self.text.insert_str(at, typed);
        (self.cursor, self.anchor) = (self.cursor + typed.chars().count(), None);
    }

    /// Pasted: one line, whatever it was. A whole path takes the place of
    /// the path there (`path`).
    pub fn paste(&mut self, text: &str, path: bool) {
        let text: Vec<&str> =
            text.split(char::is_control).filter(|part| !part.is_empty()).collect();
        let text = text.join(" ");
        let text = text.trim();
        if path && text.starts_with(['/', '~']) {
            self.select_all();
        }
        if !text.is_empty() {
            self.insert(text);
        }
    }

    /// Takes an editing key; says whether it was one.
    pub fn key(&mut self, key: &str, control: bool, shift: bool) -> bool {
        let count = self.text.chars().count();
        let selected = self.selected();
        let to = match (key, &selected) {
            ("left", _) if control => self.word_start(),
            ("right", _) if control => self.word_end(),
            // An arrow lets go of a selection at that end of it.
            ("left", Some(range)) if !shift => range.start,
            ("right", Some(range)) if !shift => range.end,
            ("left", _) => self.cursor.saturating_sub(1),
            ("right", _) => (self.cursor + 1).min(count),
            ("home", _) => 0,
            ("end", _) => count,
            ("a", _) if control => {
                self.select_all();
                return true;
            }
            ("backspace" | "delete", Some(range)) => {
                self.remove(range.clone());
                return true;
            }
            ("backspace", _) => {
                let start = if control { self.word_start() } else { self.cursor.saturating_sub(1) };
                self.remove(start..self.cursor);
                return true;
            }
            ("delete", _) => {
                let end = if control { self.word_end() } else { (self.cursor + 1).min(count) };
                self.remove(self.cursor..end);
                return true;
            }
            ("u", _) if control => {
                self.remove(0..self.cursor);
                return true;
            }
            _ => return false,
        };
        self.anchor = shift.then(|| self.anchor.unwrap_or(self.cursor));
        self.cursor = to;
        true
    }

    fn word_start(&self) -> usize {
        let chars: Vec<char> = self.text.chars().take(self.cursor).collect();
        let mut at = chars.len();
        while at > 0 && !chars[at - 1].is_alphanumeric() {
            at -= 1;
        }
        while at > 0 && chars[at - 1].is_alphanumeric() {
            at -= 1;
        }
        at
    }

    fn word_end(&self) -> usize {
        let rest = self.text.chars().skip(self.cursor);
        let mut in_word = false;
        let left = rest.take_while(|c| {
            in_word |= c.is_alphanumeric();
            !in_word || c.is_alphanumeric()
        });
        self.cursor + left.count()
    }
}

/// What a search is narrowed to, by kind.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sorts {
    #[default]
    Any,
    Folders,
    Pictures,
    Films,
    Music,
    Documents,
    Archives,
}

impl Sorts {
    pub const ALL: [Sorts; 7] = [
        Sorts::Any,
        Sorts::Folders,
        Sorts::Pictures,
        Sorts::Films,
        Sorts::Music,
        Sorts::Documents,
        Sorts::Archives,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Sorts::Any => "Any kind",
            Sorts::Folders => "Folders",
            Sorts::Pictures => "Pictures",
            Sorts::Films => "Films",
            Sorts::Music => "Music",
            Sorts::Documents => "Documents",
            Sorts::Archives => "Archives",
        }
    }

    /// By the kind the picture and the Kind column already show.
    fn lets(self, entry: &Entry) -> bool {
        match self {
            Sorts::Any => true,
            Sorts::Folders => entry.dir,
            Sorts::Pictures => entry.kind == Kind::Image,
            Sorts::Films => entry.kind == Kind::Video,
            Sorts::Music => entry.kind == Kind::Audio,
            Sorts::Documents => matches!(entry.kind, Kind::Document | Kind::Pdf | Kind::Text),
            Sorts::Archives => entry.kind == Kind::Archive,
        }
    }
}

/// And by when it was last changed: by the calendar, weeks from Monday.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum When {
    #[default]
    Any,
    Today,
    Week,
    Month,
    Year,
}

impl When {
    pub const ALL: [When; 5] = [When::Any, When::Today, When::Week, When::Month, When::Year];

    pub fn word(self) -> &'static str {
        match self {
            When::Any => "Any time",
            When::Today => "Today",
            When::Week => "This week",
            When::Month => "This month",
            When::Year => "This year",
        }
    }

    /// The first day it takes, seen on `today`.
    fn since(self, today: NaiveDate) -> Option<NaiveDate> {
        let back = match self {
            When::Any => return None,
            When::Today => 0,
            When::Week => today.weekday().num_days_from_monday(),
            When::Month => today.day0(),
            When::Year => today.ordinal0(),
        };
        today.checked_sub_days(Days::new(back.into()))
    }
}

/// The two groups of chips under a search, one of each on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Narrow {
    pub kind: Sorts,
    pub when: When,
}

impl Narrow {
    pub fn off(self) -> bool {
        self == Narrow::default()
    }

    pub fn lets(self, entry: &Entry, today: NaiveDate) -> bool {
        self.kind.lets(entry)
            && self.when.since(today).is_none_or(|since| {
                entry.modified.is_some_and(|at| DateTime::<Local>::from(at).date_naive() >= since)
            })
    }

    /// What is chosen, for the words that say what hides things.
    pub fn words(self) -> String {
        let kind = (self.kind != Sorts::Any).then(|| self.kind.word());
        let when = (self.when != When::Any).then(|| self.when.word());
        kind.into_iter().chain(when).map(|w| format!("“{w}”")).collect::<Vec<_>>().join(" and ")
    }
}

/// Where the entries come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Dir,
    /// Recently used files, from this list of them.
    Recent(PathBuf),
    /// Everything in every trash, under its old path below `/`.
    Trash,
}

/// Work for the background: read the folder (unless its entries come
/// along), then sort and filter them.
pub struct Job {
    asked: u64,
    dir: PathBuf,
    source: Source,
    entries: Option<Arc<Vec<Entry>>>,
    sort: Sort,
    rev: bool,
    hidden: bool,
    filter: String,
    narrow: Narrow,
    /// A file chooser's filter: only files it lets through show.
    only: Option<Arc<Filter>>,
    /// The name to choose once done.
    keep: Option<String>,
}

pub struct Done {
    asked: u64,
    entries: Result<Arc<Vec<Entry>>, String>,
    order: Vec<usize>,
    narrowed: usize,
    keep: Option<String>,
}

impl Job {
    /// The folder read, when it is a real one.
    pub fn dir(&self) -> Option<&Path> {
        (self.source == Source::Dir).then_some(self.dir.as_path())
    }

    pub fn run(self) -> Done {
        let entries = match (self.entries, &self.source) {
            (Some(entries), _) => Ok(entries),
            (None, Source::Dir) => read(&self.dir).map(Arc::new).map_err(|e| trouble(&e)),
            (None, Source::Recent(list)) => Ok(Arc::new(recent(list))),
            (None, Source::Trash) => {
                Ok(Arc::new(trashed(&crate::fileops::trash::list(&crate::fileops::World::real()))))
            }
        };
        let mut order = entries.as_ref().map_or_else(
            |_| Vec::new(),
            |e| arrange(e, self.sort, self.rev, self.hidden, &self.filter),
        );
        if let (Some(only), Ok(entries)) = (&self.only, &entries) {
            order.retain(|&i| entries[i].dir || only.lets(&entries[i].name));
        }
        let mut narrowed = 0;
        if let (false, Ok(entries)) = (self.narrow.off(), &entries) {
            let (today, all) = (Local::now().date_naive(), order.len());
            order.retain(|&i| self.narrow.lets(&entries[i], today));
            narrowed = all - order.len();
        }
        Done { asked: self.asked, entries, order, narrowed, keep: self.keep }
    }
}

/// An error as a person would say it.
pub fn trouble(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => "You may not look in here.".into(),
        std::io::ErrorKind::NotFound => "This folder is gone.".into(),
        _ => error.to_string(),
    }
}

/// Files recently used, newest first, from the freedesktop list
/// (`recently-used.xbel`). Names are their paths without the first slash,
/// shown below `/`.
pub fn recent(list: &Path) -> Vec<Entry> {
    let now = Local::now();
    let text = std::fs::read_to_string(list).unwrap_or_default();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for part in text.split("href=\"file://").skip(1).collect::<Vec<_>>().into_iter().rev() {
        let Some(path) = part.split('"').next().map(unescape) else { continue };
        let path = PathBuf::from(path);
        if found.len() >= 100 || !seen.insert(path.clone()) || !path.exists() {
            continue;
        }
        let below = path.strip_prefix("/").unwrap_or(&path).to_path_buf();
        found.push(Entry::at(&path, below, now));
    }
    found
}

/// The trash as entries: named by the path they came from, without its
/// first slash, so they show where they were; read from where they are now.
pub fn trashed(items: &[TrashItem]) -> Vec<Entry> {
    let now = Local::now();
    let entries = items.iter().map(|item| {
        let below = item.original.strip_prefix("/").unwrap_or(&item.original).to_path_buf();
        let mut entry = Entry::at(&item.file, below, now);
        entry.kind_text = format!("Deleted {}", item.deleted.replace('T', " ")).into();
        entry.trashed = Some(Arc::new(item.clone()));
        entry
    });
    entries.collect()
}

/// Percent escapes and the XML ones, as a file URI in XML has them.
pub fn unescape(uri: &str) -> String {
    let uri = uri.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"");
    let bytes = uri.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[at], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Looking through every folder below one for names that hold the query.
pub struct Search {
    asked: u64,
    root: PathBuf,
    query: String,
    hidden: bool,
    pub stop: Arc<AtomicBool>,
}

/// Results are sent in batches this big, so the list grows smoothly.
const BATCH: usize = 200;
/// A search stops after this many: more is never read, and each batch
/// sorts them all again.
pub const MOST_FOUND: usize = 5000;

impl Search {
    /// Walks breadth first, nearest folders first; sends what it finds in
    /// batches tagged with its number, and stops as soon as it is told to.
    pub fn run(self, mut send: impl FnMut(u64, Vec<Entry>, bool)) {
        let (now, query) = (Local::now(), self.query.to_lowercase());
        let mut todo = VecDeque::from([PathBuf::new()]);
        let (mut batch, mut found) = (Vec::new(), 0);
        while let Some(below) = todo.pop_front() {
            if self.stop.load(Relaxed) {
                return;
            }
            let Ok(list) = std::fs::read_dir(self.root.join(&below)) else { continue };
            for item in list.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if !self.hidden && name.starts_with('.') {
                    continue;
                }
                let rel = below.join(item.file_name());
                // Never into a link: it may lead back up and around forever.
                let real_dir = item.file_type().is_ok_and(|t| t.is_dir());
                if real_dir {
                    todo.push_back(rel.clone());
                }
                if name.to_lowercase().contains(&query) {
                    batch.push(Entry::at(&item.path(), rel, now));
                    found += 1;
                    if found >= MOST_FOUND {
                        send(self.asked, std::mem::take(&mut batch), true);
                        return;
                    }
                    if batch.len() >= BATCH {
                        send(self.asked, std::mem::take(&mut batch), false);
                    }
                }
            }
        }
        if !self.stop.load(Relaxed) {
            send(self.asked, batch, true);
        }
    }
}

/// What the window shows of the folder it is in. Every job carries the
/// number it was asked under; the answer to one that a newer ask overtook,
/// such as a slow folder left before it was read, is dropped.
pub struct Folder {
    pub dir: PathBuf,
    pub source: Source,
    pub entries: Arc<Vec<Entry>>,
    /// Indices into `entries`, as shown.
    pub order: Vec<usize>,
    pub chosen: usize,
    pub sort: Sort,
    pub rev: bool,
    pub hidden: bool,
    pub filter: String,
    pub narrow: Narrow,
    /// How many the narrowing hides of what would show.
    pub narrowed: usize,
    /// A file chooser's filter: only files it lets through show.
    pub only: Option<Arc<Filter>>,
    asked: u64,
    /// A read is on its way.
    pub reading: bool,
    pub trouble: Option<String>,
    /// Searching every folder below for this.
    pub search: Option<String>,
    searched: u64,
    stop: Arc<AtomicBool>,
    /// The search has not reached its end yet.
    pub searching: bool,
}

/// Its pane, tab or window gone: a search still walking the disk stops.
impl Drop for Folder {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Folder {
    pub fn new(dir: PathBuf) -> Folder {
        Folder {
            dir,
            source: Source::Dir,
            entries: Arc::default(),
            order: Vec::new(),
            chosen: 0,
            sort: Sort::Name,
            rev: false,
            hidden: false,
            filter: String::new(),
            narrow: Narrow::default(),
            narrowed: 0,
            only: None,
            asked: 0,
            reading: false,
            trouble: None,
            search: None,
            searched: 0,
            stop: Arc::default(),
            searching: false,
        }
    }

    pub fn job(&mut self, read: bool, keep: Option<String>) -> Job {
        (self.asked, self.trouble) = (self.asked + 1, None);
        // A search's entries come from it, never from reading the folder.
        self.reading = read && self.search.is_none();
        Job {
            asked: self.asked,
            dir: self.dir.clone(),
            source: self.source.clone(),
            entries: (!self.reading).then(|| self.entries.clone()),
            sort: self.sort,
            rev: self.rev,
            hidden: self.hidden,
            filter: self.filter.clone(),
            narrow: self.narrow,
            only: self.only.clone(),
            keep,
        }
    }

    /// Goes to a folder, choosing `keep` in it once it is read.
    pub fn go(&mut self, dir: PathBuf, keep: Option<String>) -> Job {
        self.go_to(dir, Source::Dir, keep)
    }

    pub fn go_to(&mut self, dir: PathBuf, source: Source, keep: Option<String>) -> Job {
        self.end_search();
        (self.dir, self.source, self.entries) = (dir, source, Arc::default());
        (self.order, self.chosen, self.filter) = (Vec::new(), 0, String::new());
        (self.narrow, self.narrowed) = (Narrow::default(), 0);
        self.job(true, keep)
    }

    /// Reads the same folder again, staying where it was.
    pub fn reread(&mut self) -> Job {
        let keep = self.entry().map(|e| e.name.clone());
        self.job(true, keep)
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
        (self.order, self.narrowed) = (done.order, done.narrowed);
        let kept = done.keep.and_then(|name| self.row_named(&name));
        self.chosen = kept.unwrap_or(self.chosen.min(self.order.len().saturating_sub(1)));
        true
    }

    /// Starts looking through every folder below for `query`; whatever was
    /// looked for before stops.
    pub fn search(&mut self, query: String) -> Search {
        self.end_search();
        self.stop = Arc::default();
        self.searched += 1;
        // A filter or a read still on its way would bring the folder back
        // among what is found.
        (self.asked, self.reading) = (self.asked + 1, false);
        (self.entries, self.order, self.chosen) = (Arc::default(), Vec::new(), 0);
        (self.search, self.searching, self.filter) = (Some(query.clone()), true, String::new());
        Search {
            asked: self.searched,
            root: self.dir.clone(),
            query,
            hidden: self.hidden,
            stop: self.stop.clone(),
        }
    }

    /// Takes a batch of results, unless it is from a search since stopped;
    /// then the list is arranged again with them.
    pub fn found(&mut self, asked: u64, batch: Vec<Entry>, last: bool) -> Option<Job> {
        if asked != self.searched || self.search.is_none() {
            return None;
        }
        self.searching = !last;
        Arc::make_mut(&mut self.entries).extend(batch);
        Some(self.rearrange())
    }

    /// Stops a search, and says whether one was shown. Also when the
    /// folder goes with its pane, tab or window: see `Drop`.
    pub fn end_search(&mut self) -> bool {
        self.stop.store(true, Relaxed);
        self.searching = false;
        self.search.take().is_some()
    }

    pub fn row_named(&self, name: &str) -> Option<usize> {
        self.order.iter().position(|&i| self.entries[i].name == name)
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.order.get(self.chosen).map(|&i| &self.entries[i])
    }

    pub fn at(&self, row: usize) -> &Entry {
        &self.entries[self.order[row]]
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.entry().map(|e| e.path_in(&self.dir))
    }

    /// Not a folder on disk but a list: Recent or the trash.
    pub fn listed(&self) -> bool {
        self.source != Source::Dir
    }

    /// What a list is called, where a folder shows its name.
    pub fn label(&self) -> Option<&'static str> {
        match self.source {
            Source::Dir => None,
            Source::Recent(_) => Some("Recent"),
            Source::Trash => Some("Trash"),
        }
    }

    pub fn trash(&self) -> bool {
        self.source == Source::Trash
    }
}

/// What the window is for: browsing, or answering an app that asked for
/// a file (see `pick`).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Browse,
    Pick(Box<Ask>),
}

pub fn count_text(count: usize) -> String {
    match count {
        1 => "1 item".into(),
        n => format!("{n} items"),
    }
}

/// The time a kept-alive answer, such as the type-ahead, lasts.
pub const AHEAD: Duration = Duration::from_millis(1000);

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::time::Instant;

    pub fn entry(name: &str, dir: bool, size: u64, age: u64) -> Entry {
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age);
        let kind = Kind::of(name, dir);
        Entry {
            low: name.to_lowercase(),
            name: name.into(),
            real: name.into(),
            dir,
            size,
            modified: Some(modified),
            kind,
            dev: 0,
            size_text: Default::default(),
            date_text: Default::default(),
            kind_text: kind.text(name).into(),
            day: 0,
            trashed: None,
        }
    }

    fn names<'a>(entries: &'a [Entry], order: &[usize]) -> Vec<&'a str> {
        order.iter().map(|&i| entries[i].name.as_str()).collect()
    }

    /// A folder of its own under the temporary one: never the real home.
    pub fn scratch(what: &str) -> PathBuf {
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
            entry("c.png", false, 5, 3),
        ];
        let by = |sort, rev, hidden| names(&all, &arrange(&all, sort, rev, hidden, ""));
        assert_eq!(by(Sort::Name, false, false), ["adir", "zdir", "A.txt", "b.txt", "c.png"]);
        assert_eq!(by(Sort::Name, true, false), ["zdir", "adir", "c.png", "b.txt", "A.txt"]);
        assert_eq!(
            by(Sort::Name, false, true),
            ["adir", "zdir", ".hid", "A.txt", "b.txt", "c.png"]
        );
        assert_eq!(by(Sort::Size, false, false), ["adir", "zdir", "b.txt", "A.txt", "c.png"]);
        assert_eq!(by(Sort::Size, true, false)[2..], ["c.png", "A.txt", "b.txt"], "smallest first");
        assert_eq!(by(Sort::Date, false, false), ["zdir", "adir", "A.txt", "c.png", "b.txt"]);
        assert_eq!(by(Sort::Kind, false, false)[2..], ["c.png", "A.txt", "b.txt"], "PNG < TXT");
    }

    #[test]
    fn the_filter_keeps_names_holding_it_in_any_case() {
        let all = [
            entry("Notes.md", false, 0, 0),
            entry("photo.png", false, 0, 0),
            entry("NOTICE", false, 0, 0),
        ];
        let shown = arrange(&all, Sort::Name, false, false, "not");
        assert_eq!(names(&all, &shown), ["Notes.md", "NOTICE"]);
    }

    #[test]
    fn kinds_read_like_a_person_says_them() {
        assert_eq!(Kind::of("a.PNG", false).text("a.PNG"), "PNG image");
        assert_eq!(Kind::of("x", true).text("x"), "Folder");
        assert_eq!(Kind::of("Makefile", false).text("Makefile"), "File");
        assert_eq!(Kind::of("a.weird", false).text("a.weird"), "WEIRD file");
        assert_eq!(Kind::of(".bashrc", false), Kind::Other, "a dot file has no ending");
        assert_eq!(Kind::of("deep/a.rs", false), Kind::Code);
    }

    #[test]
    fn type_ahead_finds_the_start_of_a_name_before_its_middle() {
        let all = [
            entry("apple", false, 0, 0),
            entry("pineapple", false, 0, 0),
            entry("Pear", false, 0, 0),
        ];
        let order = arrange(&all, Sort::Name, false, false, "");
        assert_eq!(jump(&all, &order, "P"), Some(1), "pear, not pineapple, by name");
        assert_eq!(jump(&all, &order, "pi"), Some(2));
        assert_eq!(jump(&all, &order, "ppl"), Some(0), "else anywhere in the name");
        assert_eq!(jump(&all, &order, "x"), None);
    }

    #[test]
    fn hjkl_move_until_a_type_ahead_is_going() {
        assert!(letter_moves("j", false, false));
        assert!(!letter_moves("j", false, true), "inside a type-ahead it is a letter");
        assert!(!letter_moves("j", true, false), "a capital always types");
        assert!(!letter_moves("a", false, false));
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
        assert_eq!(folder_name(home, home), "Home");
        assert_eq!(folder_name(Path::new("/"), home), "/");
        assert_eq!(folder_name(Path::new("/usr/lib"), home), "lib");
    }

    #[test]
    fn typed_paths_complete_and_resolve() {
        let home = Path::new("/home/a");
        assert_eq!(resolve("~/Music", Path::new("/x"), home), Path::new("/home/a/Music"));
        assert_eq!(resolve("/etc", Path::new("/x"), home), Path::new("/etc"));
        assert_eq!(resolve("sub", Path::new("/x"), home), Path::new("/x/sub"));
        assert_eq!(completing("/usr/sh"), ("/usr/", "sh"));
        assert_eq!(completing("sh"), ("", "sh"));
        let folders = ["Documents".to_string(), "Downloads".into(), "Desktop".into()];
        assert_eq!(complete("do", &folders).as_deref(), Some("Do"), "shared start, their case");
        assert_eq!(complete("Doc", &folders).as_deref(), Some("Documents/"));
        assert_eq!(complete("x", &folders), None);
    }

    #[test]
    fn history_goes_back_and_forward_and_a_new_way_forgets_forward() {
        let p = |s: &str| (PathBuf::from(s), Source::Dir);
        let mut h = History::default();
        h.visit(p("/a"));
        h.visit(p("/b"));
        assert_eq!(h.back(p("/c")), Some(p("/b")));
        assert_eq!(h.back(p("/b")), Some(p("/a")));
        assert_eq!(h.back(p("/a")), None);
        assert_eq!(h.forward(p("/a")), Some(p("/b")));
        assert!(h.can_forward());
        h.visit(p("/b"));
        assert!(!h.can_forward(), "somewhere new forgets forward");
        assert_eq!(h.back(p("/d")), Some(p("/b")));
        // The trash is gone back to as the trash, not as the folder "/".
        let trash = (PathBuf::from("/"), Source::Trash);
        h.visit(trash.clone());
        assert_eq!(h.back(p("/")), Some(trash));
    }

    #[test]
    fn selection_clicks_ctrl_clicks_and_shift_ranges() {
        let rows = ["a", "b", "c", "d", "e"];
        let name = |row: usize| rows[row];
        let mut s = Selection::default();
        s.only(1, "b");
        s.range(3, false, 5, name);
        let mut got: Vec<_> = s.names().cloned().collect();
        got.sort();
        assert_eq!(got, ["b", "c", "d"]);
        s.toggle(0, "a");
        assert!(s.has("a") && s.len() == 4, "ctrl adds one");
        s.toggle(0, "a");
        assert!(!s.has("a"), "and takes it away again");
        // Shift from the new anchor (0) replaces; ctrl+shift adds.
        s.range(1, false, 5, name);
        assert_eq!(s.len(), 2);
        s.anchor = 4;
        s.range(3, true, 5, name);
        assert!(s.has("a") && s.has("b") && s.has("d") && s.has("e") && !s.has("c"));
        // An anchor from a longer folder never reaches past this one.
        s.anchor = 40;
        s.range(3, false, 5, name);
        assert_eq!((s.len(), s.anchor), (2, 4));
        s.range(9, false, 0, name);
        assert!(s.is_empty(), "nothing in an empty folder");
        s.keep_only(|n| n != "e");
        assert!(!s.has("e"));
    }

    #[test]
    fn the_grid_fills_the_width_and_arrows_walk_it() {
        let g = Grid::at(500.0, 64.0);
        assert_eq!(g.cols, 4, "120 a cell fits four");
        assert_eq!(g.cell_w, 125.0);
        assert_eq!(Grid::at(10.0, 64.0).cols, 1, "never none");
        let s = Shelves::new(11, 5, None);
        assert_eq!(s.step(0, 1, 0), 1);
        assert_eq!(s.step(4, 1, 0), 4, "the right edge holds");
        assert_eq!(s.step(1, 0, 1), 6);
        assert_eq!(s.step(7, 0, 1), 10, "down to a short last row lands on its end");
        assert_eq!(s.step(10, 0, 1), 10);
        assert_eq!(s.step(2, 0, -1), 2);
    }

    #[test]
    fn a_narrow_tile_keeps_the_folder_and_gives_up_the_rest() {
        let wide = Fit::at(1300.0);
        assert!(wide.search && wide.views && wide.preview && wide.split);
        // Half a laptop's screen.
        let half = Fit::at(500.0);
        assert!(!half.search && half.views && !half.preview && !half.split);
        // A third, or a small screen: everything waits in "…".
        assert_eq!(
            Fit::at(300.0),
            Fit { search: false, views: false, preview: false, split: false }
        );
        let widths = [320.0, 90.0, 150.0, 130.0];
        assert_eq!(columns_shown(900.0, widths), [true; 4]);
        assert_eq!(columns_shown(450.0, widths), [true, true, true, false], "kind goes first");
        assert_eq!(columns_shown(330.0, widths), [true, true, false, false], "then the date");
        assert_eq!(columns_shown(200.0, widths), [true, false, false, false], "the name stays");
        assert_eq!(columns_fit(1000.0), (true, true));
        assert_eq!(columns_fit(500.0), (false, true));
        assert_eq!(columns_fit(300.0), (false, false));
    }

    #[test]
    fn grouped_rows_start_under_their_heading_and_arrows_skip_it() {
        // Groups of 3, 1 and 4 in rows of 2.
        let groups = [0, 0, 0, 1, 2, 2, 2, 2];
        let s = Shelves::new(8, 2, Some(&|i| groups[i]));
        use Shelf::*;
        assert_eq!(
            s.lines,
            [
                Head { first: 0, count: 3 },
                Row { start: 0, end: 2 },
                Row { start: 2, end: 3 },
                Head { first: 3, count: 1 },
                Row { start: 3, end: 4 },
                Head { first: 4, count: 4 },
                Row { start: 4, end: 6 },
                Row { start: 6, end: 8 },
            ]
        );
        assert_eq!((s.line_of(0), s.line_of(2), s.line_of(3), s.line_of(7)), (1, 2, 4, 7));
        assert_eq!(s.step(1, 0, 1), 2, "down to a shorter row lands on its end");
        assert_eq!(s.step(2, 0, 1), 3, "over the heading");
        assert_eq!(s.step(3, 0, -1), 2);
        assert_eq!(s.step(2, 1, 0), 2, "a group's row ends early");
        assert_eq!(s.step(5, 0, -1), 3);
        assert_eq!(s.top(4, 40.0, 100.0), 280.0, "two headings and two rows above");
        assert!(Shelves::new(0, 3, Some(&|_| 0)).lines.is_empty());
    }

    #[test]
    fn a_rubber_band_hits_what_it_crosses() {
        // Five columns of 100 by 120; twelve items.
        let s = Shelves::new(12, 5, None);
        let hits = |a, b| s.hits(a, b, (100.0, 120.0), 0.0);
        assert_eq!(hits((150.0, 10.0), (250.0, 130.0)), [1, 2, 6, 7]);
        assert_eq!(hits((250.0, 130.0), (150.0, 10.0)), [1, 2, 6, 7], "either way round");
        assert_eq!(hits((0.0, 250.0), (499.0, 300.0)), [10, 11], "past the end is nothing");
        assert_eq!(hits((-50.0, -50.0), (10.0, 10.0)), [0]);
        // A list is one column.
        let list = Shelves::new(3, 1, None);
        assert_eq!(list.hits((5.0, 35.0), (5.0, 95.0), (400.0, 30.0), 0.0), [1, 2]);
        // Headings take room and are never hit.
        let groups = [0, 0, 1];
        let g = Shelves::new(3, 5, Some(&|i| groups[i]));
        assert_eq!(g.hits((0.0, 0.0), (500.0, 30.0), (100.0, 120.0), 40.0), Vec::<usize>::new());
        assert_eq!(g.hits((0.0, 0.0), (500.0, 50.0), (100.0, 120.0), 40.0), [0, 1]);
        assert_eq!(g.hits((0.0, 170.0), (50.0, 210.0), (100.0, 120.0), 40.0), [2]);
    }

    #[test]
    fn dates_fall_in_groups_from_today_back() {
        use chrono::TimeZone;
        // A Thursday.
        let now = Local.with_ymd_and_hms(2026, 12, 17, 15, 0, 0).unwrap();
        let at =
            |y, m, d| Some(SystemTime::from(Local.with_ymd_and_hms(y, m, d, 9, 0, 0).unwrap()));
        let day = |y, m, d| day_of(at(y, m, d), now);
        assert_eq!(day(2026, 12, 17), 0);
        assert_eq!(day(2026, 12, 18), 0, "a time ahead of the clock is today");
        assert_eq!(day(2026, 12, 16), 1);
        assert_eq!(day(2026, 12, 14), 2, "Monday");
        assert_eq!(day(2026, 12, 13), 3, "Sunday is last week");
        assert_eq!(day(2026, 12, 7), 3);
        assert_eq!(day(2026, 12, 2), 4);
        assert_eq!(day(2026, 3, 2), 5);
        assert_eq!((day(2025, 12, 30), day(2023, 1, 1)), (6, 8));
        assert_eq!(day_of(None, now), u16::MAX);
        let words: Vec<String> =
            [0, 2, 6, 8, u16::MAX].iter().map(|&d| day_word(d, 2026)).collect();
        assert_eq!(words, ["Today", "Earlier this week", "2025", "2023", "No date"]);
    }

    #[test]
    fn by_date_folders_lead_each_day_not_the_whole_folder() {
        let mut all = [
            entry("old.txt", false, 1, 9),
            entry("olddir", true, 0, 8),
            entry("new.txt", false, 1, 1),
            entry("newdir", true, 0, 2),
        ];
        (all[0].day, all[1].day, all[2].day, all[3].day) = (3, 3, 0, 0);
        let by = |rev| names(&all, &arrange(&all, Sort::Date, rev, false, ""));
        assert_eq!(by(false), ["newdir", "new.txt", "olddir", "old.txt"]);
        assert_eq!(by(true), ["olddir", "old.txt", "newdir", "new.txt"]);
    }

    #[test]
    fn a_line_edits_like_any_field() {
        let mut l = Line::new("hello wörld");
        assert!(l.key("backspace", false, false));
        assert_eq!(l.text, "hello wörl");
        assert!(l.key("left", true, false));
        assert_eq!(l.cursor, 6, "a word back");
        l.insert("big ");
        assert_eq!(l.text, "hello big wörl");
        assert!(l.key("backspace", true, false));
        assert_eq!(l.text, "hello wörl");
        assert!(l.key("home", false, false) && l.key("delete", false, false));
        assert_eq!(l.text, "ello wörl");
        assert!(l.key("right", true, false));
        assert_eq!(l.cursor, 4, "to the end of the word");
        assert!(l.key("delete", true, false));
        assert_eq!(l.text, "ello", "and the next word gone");
        assert!(!l.key("x", false, false), "letters are typed, not keys");
    }

    #[test]
    fn a_line_selects_and_what_is_typed_or_pasted_takes_its_place() {
        let mut l = Line::new("one twö");
        assert!(l.key("left", true, true));
        assert_eq!(l.selected_text(), Some("twö"));
        l.insert("2");
        assert_eq!((l.text.as_str(), l.selected()), ("one 2", None));
        assert!(l.key("home", false, true) && l.key("right", false, true));
        assert_eq!(l.selected_text(), Some("ne 2"), "it shrinks from where the cursor is");
        assert!(l.key("left", false, false));
        assert_eq!((l.cursor, l.selected()), (1, None), "an arrow lets go at its end");
        assert!(l.key("a", true, false) && l.key("delete", false, false));
        assert_eq!(l.text, "");
        l.paste("  a\tb\r\nc\n", false);
        assert_eq!(l.text, "a b c", "one line, whatever was copied");
        let mut path = Line::new("/home/u/");
        path.paste("Docs", true);
        assert_eq!(path.text, "/home/u/Docs");
        path.paste("/etc\n", true);
        assert_eq!(path.text, "/etc", "a whole path takes the old one's place");
    }

    #[test]
    fn a_name_is_typed_over_but_keeps_its_ending() {
        let mut name = Line::named("report.final.pdf", false);
        assert_eq!(name.selected_text(), Some("report.final"));
        name.insert("x");
        name.insert("y");
        assert_eq!(name.text, "xy.pdf", "only the first letter replaces");
        let mut name = Line::named("notes.txt", false);
        assert!(name.key("backspace", false, false));
        assert_eq!(name.text, ".txt");
        let mut name = Line::named("notes.txt", false);
        assert!(name.key("end", false, false));
        name.insert("s");
        assert_eq!(name.text, "notes.txts", "moved first: typed where the caret is");
        assert_eq!(Line::named(".bashrc", false).selected(), Some(0..7), "a dotfile is all name");
        assert_eq!(Line::named("v1.2", true).selected(), Some(0..4), "and so is a folder");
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
    fn a_chooser_shows_folders_and_only_the_files_its_filter_lets_through() {
        let dir = scratch("only");
        std::fs::create_dir_all(dir.join("Holiday")).unwrap();
        for name in ["sea.PNG", "notes.txt", "cat.jpg"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let mut folder = Folder::new(dir.clone());
        let pictures = Filter::globs("Pictures", &["*.png", "*.jpg"]);
        folder.only = Some(Arc::new(pictures));
        let read = folder.go(dir.clone(), None);
        assert!(folder.done(read.run()));
        assert_eq!(names(&folder.entries, &folder.order), ["Holiday", "cat.jpg", "sea.PNG"]);
        // Another filter chosen: the same entries, sorted and filtered again.
        folder.only = Some(Arc::new(Filter::globs("Text", &["*.txt"])));
        let again = folder.rearrange();
        assert!(folder.done(again.run()));
        assert_eq!(names(&folder.entries, &folder.order), ["Holiday", "notes.txt"]);
        // Choosing a folder: no file at all.
        folder.only = Some(Arc::new(Filter::folders()));
        let again = folder.rearrange();
        assert!(folder.done(again.run()));
        assert_eq!(names(&folder.entries, &folder.order), ["Holiday"]);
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
    fn a_search_stops_when_its_folder_goes() {
        let mut folder = Folder::new(std::env::temp_dir());
        let stop = folder.search("x".into()).stop.clone();
        assert!(!stop.load(Relaxed));
        drop(folder);
        assert!(stop.load(Relaxed), "the window closed: the walk stops");
    }

    #[test]
    fn search_streams_results_from_below_and_a_stopped_one_is_dropped() {
        let dir = scratch("search");
        std::fs::create_dir_all(dir.join("a/b/.secret")).unwrap();
        std::fs::write(dir.join("a/b/Report.txt"), "").unwrap();
        std::fs::write(dir.join("a/report-old.md"), "").unwrap();
        std::fs::write(dir.join("a/b/.secret/report"), "").unwrap();
        std::fs::write(dir.join("other.txt"), "").unwrap();
        let mut folder = Folder::new(dir.clone());
        let old = folder.search("rep".into());
        let stopped = old.stop.clone();
        let new = folder.search("report".into());
        assert!(stopped.load(Relaxed), "a new search stops the old one");
        let mut batches = Vec::new();
        new.run(|asked, batch, _| batches.push((asked, batch)));
        let (asked, batch) = batches.pop().unwrap();
        // The old one, had it sent anything, is dropped.
        assert!(folder.found(asked - 1, Vec::new(), true).is_none());
        let job = folder.found(asked, batch, true).unwrap();
        assert!(folder.done(job.run()));
        let mut found: Vec<_> =
            folder.order.iter().map(|&i| folder.entries[i].name.clone()).collect();
        found.sort();
        assert_eq!(found, ["a/b/Report.txt", "a/report-old.md"], "not inside hidden folders");
        assert_eq!(folder.dir.join(&found[0]), dir.join("a/b/Report.txt"));
        assert!(!folder.searching);
        // Leaving the search shows the folder again, and late results are dropped.
        assert!(folder.end_search());
        assert!(folder.found(asked, Vec::new(), true).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn half_copies_of_a_shell_that_is_gone_are_taken_away() {
        assert_eq!(part_pid(".jelly-123-4.part"), Some(123));
        assert_eq!(part_pid(".jelly-x-4.part"), None);
        assert_eq!(part_pid("jelly-1-2.part"), None);
        let dir = scratch("dead-parts");
        // No pid is this high on Linux: it never runs.
        let dead = dir.join(".jelly-4294967294-0.part");
        let mine = dir.join(format!(".jelly-{}-0.part", std::process::id()));
        std::fs::write(&dead, b"half").unwrap();
        std::fs::write(&mine, b"half").unwrap();
        let names: Vec<_> = read(&dir).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, [mine.file_name().unwrap().to_str().unwrap()]);
        assert!(!dead.exists() && mine.exists());
    }

    #[test]
    fn a_name_that_is_not_utf8_still_leads_to_its_file() {
        use std::os::unix::ffi::OsStrExt;
        let dir = scratch("not-utf8");
        let odd = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        std::fs::write(dir.join(odd), b"x").unwrap();
        let entries = read(&dir).unwrap();
        assert_eq!(entries[0].name, "caf\u{fffd}.txt");
        assert_eq!(entries[0].path_in(&dir), dir.join(odd));
        assert!(entries[0].path_in(&dir).exists());
    }

    #[test]
    fn narrowing_takes_kinds_and_dates_without_reading_again() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 4).unwrap(); // a Wednesday
        let since = |when: When| when.since(today).map(|d| d.to_string());
        assert_eq!(since(When::Any), None);
        assert_eq!(since(When::Today).unwrap(), "2026-03-04");
        assert_eq!(since(When::Week).unwrap(), "2026-03-02");
        assert_eq!(since(When::Month).unwrap(), "2026-03-01");
        assert_eq!(since(When::Year).unwrap(), "2026-01-01");

        let now = SystemTime::now();
        let aged = |name: &str, dir: bool, days: u64| Entry {
            modified: Some(now - Duration::from_secs(days * 86_400)),
            ..entry(name, dir, 1, 0)
        };
        let mut folder = Folder::new("/x".into());
        let late = folder.job(true, None);
        folder.search("o".into());
        assert!(!folder.done(late.run()), "what was asked before the search is dropped");
        let batch = vec![
            aged("photos", true, 0),
            aged("boat.jpg", false, 0),
            aged("old.png", false, 800),
            aged("song.flac", false, 0),
            aged("notes.txt", false, 0),
        ];
        let job = folder.found(1, batch, false).unwrap();
        folder.done(job.run());
        assert_eq!(folder.order.len(), 5);
        folder.narrow = Narrow { kind: Sorts::Pictures, when: When::Year };
        let job = folder.rearrange();
        assert!(!folder.reading, "nothing is read again");
        folder.done(job.run());
        let shown =
            |f: &Folder| (0..f.order.len()).map(|r| f.at(r).name.clone()).collect::<Vec<_>>();
        assert_eq!(shown(&folder), ["boat.jpg"]);
        assert_eq!(folder.narrowed, 4);
        // What still streams in obeys it too.
        let job = folder.found(1, vec![aged("moon.jpg", false, 0)], true).unwrap();
        folder.done(job.run());
        assert_eq!(shown(&folder), ["boat.jpg", "moon.jpg"]);
        folder.narrow = Narrow { kind: Sorts::Folders, when: When::Any };
        let job = folder.rearrange();
        folder.done(job.run());
        assert_eq!(shown(&folder), ["photos"]);
        assert_eq!(folder.narrow.words(), "“Folders”");
        // Going somewhere takes the narrowing with the search.
        folder.go("/y".into(), None);
        assert!(folder.narrow.off());
    }

    #[test]
    fn recent_files_come_from_the_list_newest_first() {
        let dir = scratch("recent");
        std::fs::write(dir.join("a b.txt"), "").unwrap();
        std::fs::write(dir.join("c.txt"), "").unwrap();
        let uri = |name: &str| format!("file://{}/{}", dir.display(), name.replace(' ', "%20"));
        let list = dir.join("recently-used.xbel");
        let text = format!(
            "<xbel><bookmark href=\"{}\"/><bookmark href=\"{}\"/><bookmark href=\"{}\"/></xbel>",
            uri("a b.txt"),
            uri("c.txt"),
            uri("gone.txt")
        );
        std::fs::write(&list, text).unwrap();
        let found = recent(&list);
        let names: Vec<_> = found.iter().map(|e| e.shown().to_string()).collect();
        assert_eq!(names, ["c.txt", "a b.txt"], "the gone one is left out");
        assert_eq!(Path::new("/").join(&found[1].name), dir.join("a b.txt"));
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

    #[test]
    fn the_trash_shows_where_things_were_and_reads_them_where_they_are() {
        let dir = scratch("trashed");
        std::fs::write(dir.join("note.txt.2"), "hi").unwrap();
        let item = TrashItem {
            original: PathBuf::from("/home/a/Docs/note.txt"),
            deleted: "2026-12-01T10:20:00".into(),
            size: 2,
            dir: false,
            file: dir.join("note.txt.2"),
            info: dir.join("note.txt.2.trashinfo"),
        };
        let entries = trashed(std::slice::from_ref(&item));
        let entry = &entries[0];
        assert_eq!((entry.shown(), entry.within()), ("note.txt", Some("home/a/Docs")));
        assert_eq!((entry.size, entry.kind), (2, Kind::Text), "from the file in the trash");
        assert_eq!(entry.kind_text, "Deleted 2026-12-01 10:20:00");
        assert_eq!(entry.trashed.as_deref(), Some(&item));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
