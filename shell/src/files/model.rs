//! What the Files window knows, apart from how it looks: a folder's entries
//! and their order, where it has been, what is selected, how a grid lays out
//! and where a rubber band lands, the line being typed, the search through
//! subfolders, and the small handle to the engine that copies and moves.
//! Nothing here draws, and everything that reads the disk is only ever run
//! off the UI thread.

use std::{
    cmp::Ordering,
    collections::{HashSet, VecDeque},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, SystemTime},
};

use chrono::{DateTime, Datelike, Local};
use futures::channel::mpsc::UnboundedSender;
use gpui::SharedString;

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

    pub fn hidden(&self) -> bool {
        self.shown().starts_with('.')
    }

    fn at(path: &Path, name: String, now: DateTime<Local>) -> Entry {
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
            name,
        }
    }
}

/// Everything in a folder, hidden ones too, in no order. Slow: only ever
/// called off the UI thread.
pub fn read(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let now = Local::now();
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .map(|e| Entry::at(&e.path(), e.file_name().to_string_lossy().into_owned(), now))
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
pub fn date_text(time: SystemTime, now: DateTime<Local>) -> String {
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
/// sort around; folders stay first.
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
        b.dir.cmp(&a.dir).then(if rev { by.reverse() } else { by })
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

/// Back and forward, like a browser: going somewhere new forgets forward.
#[derive(Clone, Debug, Default)]
pub struct History {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl History {
    /// Leaving `from` for somewhere new.
    pub fn visit(&mut self, from: PathBuf) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
        }
        self.forward.clear();
    }

    pub fn back(&mut self, here: PathBuf) -> Option<PathBuf> {
        let to = self.back.pop()?;
        self.forward.push(here);
        Some(to)
    }

    pub fn forward(&mut self, here: PathBuf) -> Option<PathBuf> {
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
    /// `icon` is the picture's side; the name takes two lines below it.
    pub fn at(width: f32, icon: f32) -> Grid {
        let least = icon + 36.0;
        let cols = ((width / least).floor() as usize).max(1);
        Grid { cols, cell_w: (width / cols as f32).max(least), cell_h: icon + 52.0 }
    }

    pub fn rows(&self, count: usize) -> usize {
        count.div_ceil(self.cols)
    }

    /// The item an arrow leads to from `at`; stays put at an edge, except
    /// that down from the last full row lands on the last item.
    pub fn step(&self, at: usize, count: usize, dx: isize, dy: isize) -> usize {
        if count == 0 {
            return 0;
        }
        let (col, row) = ((at % self.cols) as isize, (at / self.cols) as isize);
        let col = col + dx;
        if !(0..self.cols as isize).contains(&col) {
            return at;
        }
        let row = row + dy;
        if row < 0 {
            return at;
        }
        let to = row as usize * self.cols + col as usize;
        if to < count {
            to
        } else if dy > 0 && (row as usize) < self.rows(count) {
            count - 1
        } else {
            at
        }
    }
}

/// The items a rubber band touches, from its corners in the content's own
/// coordinates (scrolling included). A list is a grid of one column.
pub fn band_hits(
    from: (f32, f32),
    to: (f32, f32),
    cols: usize,
    cell: (f32, f32),
    count: usize,
) -> Vec<usize> {
    let (x0, x1) = (from.0.min(to.0).max(0.0), from.0.max(to.0));
    let (y0, y1) = (from.1.min(to.1).max(0.0), from.1.max(to.1));
    if count == 0 || x1 < 0.0 || y1 < 0.0 {
        return Vec::new();
    }
    let rows = count.div_ceil(cols);
    let (c0, r0) = ((x0 / cell.0) as usize, (y0 / cell.1) as usize);
    if c0 >= cols || r0 >= rows {
        return Vec::new();
    }
    let (c1, r1) = (((x1 / cell.0) as usize).min(cols - 1), ((y1 / cell.1) as usize).min(rows - 1));
    (r0..=r1)
        .flat_map(|row| (c0..=c1).map(move |col| row * cols + col))
        .filter(|&at| at < count)
        .collect()
}

/// A line being typed: the path, the search, a new name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub text: String,
    /// In chars.
    pub cursor: usize,
}

impl Line {
    pub fn new(text: impl Into<String>) -> Line {
        let text = text.into();
        Line { cursor: text.chars().count(), text }
    }

    fn byte(&self, at: usize) -> usize {
        self.text.char_indices().nth(at).map_or(self.text.len(), |(at, _)| at)
    }

    pub fn before(&self) -> &str {
        &self.text[..self.byte(self.cursor)]
    }

    pub fn after(&self) -> &str {
        &self.text[self.byte(self.cursor)..]
    }

    pub fn insert(&mut self, typed: &str) {
        let at = self.byte(self.cursor);
        self.text.insert_str(at, typed);
        self.cursor += typed.chars().count();
    }

    /// Takes an editing key; says whether it was one.
    pub fn key(&mut self, key: &str, control: bool) -> bool {
        let count = self.text.chars().count();
        match key {
            "left" if control => self.cursor = self.word_start(),
            "left" => self.cursor = self.cursor.saturating_sub(1),
            "right" => self.cursor = (self.cursor + 1).min(count),
            "home" => self.cursor = 0,
            "end" => self.cursor = count,
            "backspace" if control => {
                let start = self.word_start();
                let (from, to) = (self.byte(start), self.byte(self.cursor));
                self.text.replace_range(from..to, "");
                self.cursor = start;
            }
            "backspace" if self.cursor > 0 => {
                let (from, to) = (self.byte(self.cursor - 1), self.byte(self.cursor));
                self.text.replace_range(from..to, "");
                self.cursor -= 1;
            }
            "delete" if self.cursor < count => {
                let (from, to) = (self.byte(self.cursor), self.byte(self.cursor + 1));
                self.text.replace_range(from..to, "");
            }
            "backspace" | "delete" => {}
            "u" if control => {
                let to = self.byte(self.cursor);
                self.text.replace_range(..to, "");
                self.cursor = 0;
            }
            _ => return false,
        }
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
}

/// Where the entries come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Dir,
    /// Recently used files, from this list of them.
    Recent(PathBuf),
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
    /// The folder read, when it is a real one.
    pub fn dir(&self) -> Option<&Path> {
        (self.source == Source::Dir).then_some(self.dir.as_path())
    }

    pub fn run(self) -> Done {
        let entries = match (self.entries, &self.source) {
            (Some(entries), _) => Ok(entries),
            (None, Source::Dir) => read(&self.dir).map(Arc::new).map_err(|e| trouble(&e)),
            (None, Source::Recent(list)) => Ok(Arc::new(recent(list))),
        };
        let order = entries.as_ref().map_or_else(
            |_| Vec::new(),
            |e| arrange(e, self.sort, self.rev, self.hidden, &self.filter),
        );
        Done { asked: self.asked, entries, order, keep: self.keep }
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
        let name = path.to_string_lossy().trim_start_matches('/').to_string();
        found.push(Entry::at(&path, name, now));
    }
    found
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
                let rel = below.join(&name);
                // Never into a link: it may lead back up and around forever.
                let real_dir = item.file_type().is_ok_and(|t| t.is_dir());
                if real_dir {
                    todo.push_back(rel.clone());
                }
                if name.to_lowercase().contains(&query) {
                    let rel = rel.to_string_lossy().into_owned();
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
        self.order = done.order;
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

    /// Stops a search, and says whether one was shown.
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
        self.entry().map(|e| self.dir.join(&e.name))
    }

    pub fn recent(&self) -> bool {
        matches!(self.source, Source::Recent(_))
    }
}

/// What the window is for. A file chooser is the same window, asked with
/// a title, filters and buttons; only browsing is built so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Browse,
    #[allow(dead_code)] // The file chooser portal will ask for it.
    Pick(Pick),
}

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // The file chooser portal will fill it in.
pub struct Pick {
    pub title: String,
    /// A name and the patterns it lets through, such as `Images`, `*.png`.
    pub filters: Vec<(String, Vec<String>)>,
    pub multiple: bool,
    pub folders: bool,
    /// Saving: the name field, filled with this.
    pub save: Option<String>,
}

// The engine.

/// Something the window asks the file engine to do. Each runs as a job off
/// the UI thread; the engine answers with [`Heard`] messages.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// Onto the file clipboard, to be pasted as copies or moved.
    Clip {
        paths: Vec<PathBuf>,
        cut: bool,
    },
    Paste {
        into: PathBuf,
    },
    /// A drop, or to the other pane.
    Transfer {
        paths: Vec<PathBuf>,
        into: PathBuf,
        copy: bool,
    },
    Rename {
        path: PathBuf,
        name: String,
    },
    NewFolder {
        path: PathBuf,
    },
    NewFile {
        path: PathBuf,
    },
    Trash {
        paths: Vec<PathBuf>,
    },
    Undo,
    Mount {
        drive: String,
    },
    Eject {
        drive: String,
    },
}

pub type JobId = u64;

/// What the engine tells the window about a job, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    #[allow(dead_code)] // The engine sends it.
    /// `done` of `total` (bytes or items, whichever the engine counts);
    /// `total` is 0 while it is still counting.
    Progress { job: JobId, what: String, done: u64, total: u64 },
    #[allow(dead_code)] // The engine sends it.
    /// This name is taken where it is going; the window asks the person
    /// and replies with [`Actions::answer`].
    Clash { job: JobId, path: PathBuf },
    /// Over: what happened, in a few words, or why it failed. `changed`
    /// are the folders it changed, read again if shown.
    Ended { job: JobId, result: Result<String, String>, changed: Vec<PathBuf> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Replace,
    Skip,
    KeepBoth,
    Cancel,
}

/// A disk the sidebar lists under Devices.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub id: String,
    pub name: String,
    pub mount: Option<PathBuf>,
    pub removable: bool,
}

/// The file engine, as the window sees it. Every call returns at once.
pub trait Actions: Send + Sync {
    fn start(&self, ask: Ask) -> JobId;
    fn answer(&self, job: JobId, answer: Answer);
    fn cancel(&self, job: JobId);
    /// Something is on the file clipboard.
    fn can_paste(&self) -> bool;
    fn drives(&self) -> Vec<Drive>;
}

/// Until the engine lands: the trash goes through `gio`, new folders and
/// files and renames are made here (never over anything), and the rest
/// says it is not there yet.
pub struct Stub {
    heard: UnboundedSender<Heard>,
    next: std::sync::atomic::AtomicU64,
}

impl Stub {
    pub fn new(heard: UnboundedSender<Heard>) -> Stub {
        Stub { heard, next: 1.into() }
    }
}

/// Runs a small change on a thread of its own and says how it went.
fn small(heard: UnboundedSender<Heard>, job: JobId, work: impl FnOnce() -> Ended + Send + 'static) {
    std::thread::spawn(move || {
        let (result, changed) = work();
        let _ = heard.unbounded_send(Heard::Ended { job, result, changed });
    });
}

type Ended = (Result<String, String>, Vec<PathBuf>);

fn parent(path: &Path) -> Vec<PathBuf> {
    path.parent().map(Path::to_path_buf).into_iter().collect()
}

impl Actions for Stub {
    fn start(&self, ask: Ask) -> JobId {
        let job = self.next.fetch_add(1, Relaxed);
        let heard = self.heard.clone();
        match ask {
            Ask::Trash { paths } => small(heard, job, move || {
                let changed: Vec<PathBuf> = paths.iter().flat_map(|p| parent(p)).collect();
                for path in &paths {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let output = std::process::Command::new("gio").arg("trash").arg(path).output();
                    let why = match output {
                        Ok(output) if output.status.success() => continue,
                        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_string(),
                        Err(error) => format!("gio: {error}"),
                    };
                    return (Err(format!("{name} stays: not moved to the trash. {why}")), changed);
                }
                (Ok(format!("{} moved to the trash", count_text(paths.len()))), changed)
            }),
            Ask::Rename { path, name } => small(heard, job, move || {
                let to = path.with_file_name(&name);
                let result = if name.contains('/') || name.is_empty() {
                    Err("A name cannot hold a slash.".into())
                } else if to.symlink_metadata().is_ok() {
                    Err(format!("{name} is already there."))
                } else {
                    std::fs::rename(&path, &to)
                        .map(|_| format!("Renamed to {name}"))
                        .map_err(|e| trouble(&e))
                };
                (result, parent(&path))
            }),
            Ask::NewFolder { path } => small(heard, job, move || {
                let made = std::fs::create_dir(&path).map(|_| "New folder".into());
                (made.map_err(|e| trouble(&e)), parent(&path))
            }),
            Ask::NewFile { path } => small(heard, job, move || {
                let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&path);
                (made.map(|_| "New file".into()).map_err(|e| trouble(&e)), parent(&path))
            }),
            _ => {
                let result = Err("Copying, moving and undo are not here yet.".into());
                let _ = heard.unbounded_send(Heard::Ended { job, result, changed: Vec::new() });
            }
        }
        job
    }

    fn answer(&self, _: JobId, _: Answer) {}

    fn cancel(&self, _: JobId) {}

    fn can_paste(&self) -> bool {
        false
    }

    fn drives(&self) -> Vec<Drive> {
        Vec::new()
    }
}

pub fn count_text(count: usize) -> String {
    match count {
        1 => "1 item".into(),
        n => format!("{n} items"),
    }
}

/// A name not yet in the folder: `New folder`, then `New folder 2`, ...
pub fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (base, String::new()),
    };
    (1..)
        .map(|n| if n == 1 { base.to_string() } else { format!("{stem} {n}{ext}") })
        .find(|name| !taken(name))
        .unwrap_or_default()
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
            dir,
            size,
            modified: Some(modified),
            kind,
            dev: 0,
            size_text: Default::default(),
            date_text: Default::default(),
            kind_text: kind.text(name).into(),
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
        let p = |s: &str| PathBuf::from(s);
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
        assert_eq!(g.cols, 5, "100 a cell fits five");
        assert_eq!(g.cell_w, 100.0);
        assert_eq!(Grid::at(10.0, 64.0).cols, 1, "never none");
        assert_eq!(g.rows(11), 3);
        assert_eq!(g.step(0, 11, 1, 0), 1);
        assert_eq!(g.step(4, 11, 1, 0), 4, "the right edge holds");
        assert_eq!(g.step(1, 11, 0, 1), 6);
        assert_eq!(g.step(7, 11, 0, 1), 10, "down to a short last row lands on its end");
        assert_eq!(g.step(10, 11, 0, 1), 10);
        assert_eq!(g.step(2, 11, 0, -1), 2);
    }

    #[test]
    fn a_rubber_band_hits_what_it_crosses() {
        // Five columns of 100 by 120; twelve items.
        let hits = |a, b| band_hits(a, b, 5, (100.0, 120.0), 12);
        assert_eq!(hits((150.0, 10.0), (250.0, 130.0)), [1, 2, 6, 7]);
        assert_eq!(hits((250.0, 130.0), (150.0, 10.0)), [1, 2, 6, 7], "either way round");
        assert_eq!(hits((0.0, 250.0), (499.0, 300.0)), [10, 11], "past the end is nothing");
        assert_eq!(hits((-50.0, -50.0), (10.0, 10.0)), [0]);
        // A list is one column.
        assert_eq!(band_hits((5.0, 35.0), (5.0, 95.0), 1, (400.0, 30.0), 3), [1, 2]);
    }

    #[test]
    fn a_line_edits_like_any_field() {
        let mut l = Line::new("hello wörld");
        assert!(l.key("backspace", false));
        assert_eq!(l.text, "hello wörl");
        assert!(l.key("left", true));
        assert_eq!(l.before(), "hello ");
        l.insert("big ");
        assert_eq!(l.text, "hello big wörl");
        assert!(l.key("backspace", true));
        assert_eq!(l.text, "hello wörl");
        assert!(l.key("home", false) && l.key("delete", false));
        assert_eq!(l.text, "ello wörl");
        assert!(!l.key("x", false), "letters are typed, not keys");
    }

    #[test]
    fn new_names_never_take_one_in_use() {
        let taken = ["New folder", "New folder 2", "a.txt"];
        assert_eq!(free_name("New folder", |n| taken.contains(&n)), "New folder 3");
        assert_eq!(free_name("a.txt", |n| taken.contains(&n)), "a 2.txt");
        assert_eq!(free_name("b", |n| taken.contains(&n)), "b");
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
    fn the_stub_renames_and_makes_folders_but_never_over_anything() {
        let dir = scratch("stub");
        std::fs::write(dir.join("a"), "").unwrap();
        std::fs::write(dir.join("b"), "").unwrap();
        let (send, mut heard) = futures::channel::mpsc::unbounded();
        let stub = Stub::new(send);
        let mut next = || loop {
            if let Ok(heard) = heard.try_recv() {
                return heard;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        stub.start(Ask::Rename { path: dir.join("a"), name: "b".into() });
        assert!(matches!(next(), Heard::Ended { result: Err(_), .. }), "b is taken");
        stub.start(Ask::Rename { path: dir.join("a"), name: "c".into() });
        assert!(matches!(next(), Heard::Ended { result: Ok(_), .. }));
        assert!(dir.join("c").exists() && !dir.join("a").exists());
        stub.start(Ask::NewFolder { path: dir.join("new") });
        let Heard::Ended { changed, .. } = next() else { panic!() };
        assert!(dir.join("new").is_dir());
        assert_eq!(changed, [dir.clone()]);
        stub.start(Ask::Paste { into: dir.clone() });
        assert!(matches!(next(), Heard::Ended { result: Err(_), .. }), "not yet");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
