//! How the storage page looks and what its keys and presses do: the disks,
//! the map of what takes the room, the ways to free some, and the review of
//! one of them before anything is deleted.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, PoisonError},
};

use chrono::{DateTime, Local, TimeZone};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, ScrollStrategy, SharedString, Window, canvas,
    div, prelude::*, px, uniform_list,
};

use super::{
    Disk, FilesView,
    index::{self, Bytes, Cat, Find, Index, KINDS, Node},
    map::{self, Toward},
    used,
};
use crate::{
    fileops::{Task, trash::TrashItem},
    files::{
        icons::{file_art, folder_art, glyph as g},
        model::{Kind, count_text, size_text},
    },
    theme::{self, CAPTION, HERO, ICON, LABEL, S1, S2, S3, S4, S5, color, ink, quiet, sp, tx},
    ui::{self, PICK_ROW},
};

/// The most items a review lists: the largest.
const LISTED: usize = 200;
/// Over this much of a disk used, it is nearly full.
const NEARLY: f32 = 0.9;

jelly_ui::phosphor! {
    UNCHOSEN = r#"<path d="M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm0,192a88,88,0,1,1,88-88A88.1,88.1,0,0,1,128,216Z"/>"#; // circle
    CHOSEN = r#"<path d="M128,24A104,104,0,1,0,232,128,104.11,104.11,0,0,0,128,24Zm45.66,85.66-56,56a8,8,0,0,1-11.32,0l-24-24a8,8,0,0,1,11.32-11.32L112,148.69l50.34-50.35a8,8,0,0,1,11.32,11.32Z"/>"#; // check-circle
}

/// A way to free room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Trash,
    Caches,
    Builds,
    Downloads,
    Large,
    Copies,
}

impl What {
    const ALL: [What; 6] =
        [What::Trash, What::Caches, What::Builds, What::Downloads, What::Large, What::Copies];

    fn title(self) -> &'static str {
        match self {
            What::Trash => "Trash",
            What::Caches => "App caches",
            What::Builds => "Build leftovers",
            What::Downloads => "Old downloads",
            What::Large => "Large files",
            What::Copies => "Copies of the same file",
        }
    }

    fn plain(self) -> &'static str {
        match self {
            What::Trash => "Deleted files you can still get back",
            What::Caches => "What apps keep to start faster, and make again",
            What::Builds => "What your projects make again when built",
            What::Downloads => "In Downloads, untouched for 90 days",
            What::Large => "Files over 500 MB",
            What::Copies => "Files that are there more than once",
        }
    }

    fn glyph(self) -> &'static [u8] {
        match self {
            What::Trash => g::TRASH,
            What::Caches => g::STORAGE,
            What::Builds => theme::icons::RESTART,
            What::Downloads => g::DOWNLOADS,
            What::Large => theme::icons::FILE,
            What::Copies => theme::icons::COPY,
        }
    }

    /// What deleting its items does, said above them.
    fn promise(self) -> &'static str {
        match self {
            What::Trash => "Deleting from the trash is for good.",
            What::Caches => "Deleted for good, not to the trash. Apps make these again.",
            What::Builds => "Deleted for good, not to the trash. Building the project makes them.",
            What::Downloads | What::Large | What::Copies => {
                "These go to the trash, so they can be put back."
            }
        }
    }

    /// Files of the user's own, which go to the trash.
    fn own(self) -> bool {
        matches!(self, What::Downloads | What::Large | What::Copies)
    }
}

/// The tree on the page.
enum Counted {
    Done(Arc<Index>),
    SoFar(Node),
}

impl Counted {
    fn tree(&self) -> &Node {
        match self {
            Counted::Done(index) => &index.tree,
            Counted::SoFar(tree) => tree,
        }
    }

    /// The folder of it that `inside` names, or all of it once that is gone.
    fn folder(&self, inside: &[String]) -> &Node {
        self.tree().at(inside).unwrap_or(self.tree())
    }
}

/// A review under way.
pub struct Review {
    pub what: What,
    pub chosen: HashSet<PathBuf>,
    pub cursor: usize,
}

/// A line of a review.
#[derive(Clone)]
struct Item {
    /// What choosing it chooses; none for a heading over copies.
    path: Option<PathBuf>,
    name: String,
    note: String,
    bytes: u64,
    dir: bool,
}

/// "~/Videos" for a folder in home.
fn folder_words(path: &Path, home: &Path) -> String {
    let parent = path.parent().unwrap_or(path);
    match parent.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "Home".into(),
        Ok(rest) => format!("In {}", rest.display()),
        Err(_) => format!("In {}", parent.display()),
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// "today", "yesterday" or the day, and the time it was counted.
fn counted_words(at: i64, now: DateTime<Local>) -> String {
    let Some(at) = Local.timestamp_opt(at, 0).single() else { return "Counted".into() };
    let time = at.format("%H:%M");
    match (now.date_naive() - at.date_naive()).num_days() {
        ..=0 => format!("Counted today at {time}"),
        1 => format!("Counted yesterday at {time}"),
        _ => format!("Counted on {} at {time}", at.format("%b %-d")),
    }
}

/// A disk's bar: what home's count found of each kind, the rest in use, and
/// what is free. A compressing disk may hold more than it says: the kinds
/// are then fitted into what is in use.
fn bar_parts(disk: &Disk, kinds: Option<&Bytes>) -> Vec<(&'static str, Option<Cat>, u64)> {
    let in_use = disk.total.saturating_sub(disk.free);
    let mut parts = Vec::new();
    let mut counted = 0;
    if let Some(kinds) = kinds.filter(|_| disk.home) {
        let all = index::sum(kinds);
        let fit = if all > in_use { in_use as f64 / all as f64 } else { 1.0 };
        for cat in Cat::ALL {
            let bytes = (kinds[cat as usize] as f64 * fit) as u64;
            // Too little to say anything about is left with the rest.
            if bytes >= 1_000_000 {
                parts.push((cat.word(), Some(cat), bytes));
                counted += bytes;
            }
        }
    }
    let rest = in_use.saturating_sub(counted);
    let name = match () {
        _ if disk.path == Path::new("/") || disk.home => "System",
        _ => "In use",
    };
    if rest > 0 {
        parts.push((name, None, rest));
    }
    parts.push(("Free", None, disk.free));
    parts
}

fn words(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(tx(CAPTION)).text_color(quiet()).child(text.into())
}

fn heading(text: &'static str) -> gpui::Div {
    div()
        .px(sp(S1))
        .text_size(tx(LABEL))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink())
        .child(text)
}

impl FilesView {
    /// The count the map draws: the last one, or on a first count what is
    /// found so far.
    fn storage_counted(&self) -> Option<Counted> {
        let s = self.storage.as_ref()?;
        match (&s.index, &s.counting) {
            (Some(index), _) => Some(Counted::Done(index.clone())),
            (None, Some(counting)) => {
                let found = counting.ctl.found.lock().unwrap_or_else(PoisonError::into_inner);
                Some(Counted::SoFar(found.tree()))
            }
            _ => None,
        }
    }

    fn map_size(&self) -> (f32, f32) {
        let width = self.storage.as_ref().map_or(0.0, |s| s.width.get());
        let width = if width > 1.0 { width } else { self.last_width };
        // Below the first disk, as much as the window has room for.
        let tall = f32::from(self.window_size.height) - 440.0;
        (width.floor(), tall.clamp(240.0, 400.0).floor())
    }

    fn review_items(&self, what: What) -> Vec<Item> {
        let Some(s) = &self.storage else { return Vec::new() };
        let home = self.dirs.home.clone();
        let of = |f: &Find, name: String, note: String| Item {
            path: Some(f.path.clone()),
            name,
            note,
            bytes: f.bytes,
            dir: f.stamp.dir,
        };
        let index = s.index.as_deref();
        match what {
            What::Trash => s
                .trash
                .iter()
                .flatten()
                .take(LISTED)
                .map(|item| Item {
                    path: Some(item.file.clone()),
                    name: name_of(&item.original),
                    note: format!("Was {}", folder_words(&item.original, &home).to_lowercase()),
                    bytes: item.size,
                    dir: item.dir,
                })
                .collect(),
            What::Caches => index
                .iter()
                .flat_map(|i| &i.caches)
                .take(LISTED)
                .map(|f| of(f, name_of(&app_of(&f.path)), folder_words(&f.path, &home)))
                .collect(),
            What::Builds => index
                .iter()
                .flat_map(|i| &i.builds)
                .take(LISTED)
                .map(|f| {
                    let project = f.path.parent().map(name_of).unwrap_or_default();
                    let what = f.build.map_or("", |b| b.words());
                    of(f, format!("{project} · {}", name_of(&f.path)), what.into())
                })
                .collect(),
            What::Downloads | What::Large => index
                .iter()
                .flat_map(|i| if what == What::Downloads { &i.downloads } else { &i.large })
                .take(LISTED)
                .map(|f| of(f, name_of(&f.path), folder_words(&f.path, &home)))
                .collect(),
            What::Copies => {
                let mut out = Vec::new();
                for group in s.copies.iter().flat_map(|c| c.iter()) {
                    if out.len() + group.len() >= LISTED {
                        break;
                    }
                    let name = name_of(&group[0].path);
                    out.push(Item {
                        path: None,
                        name: format!("{} copies of {name}", group.len()),
                        note: format!("{} each", size_text(group[0].bytes)),
                        bytes: 0,
                        dir: false,
                    });
                    out.extend(
                        group.iter().map(|f| of(f, name_of(&f.path), folder_words(&f.path, &home))),
                    );
                }
                out
            }
        }
    }

    /// What a way to free room would free, and how many things that is.
    fn free_total(&self, what: What) -> (u64, usize) {
        let Some(s) = &self.storage else { return (0, 0) };
        let finds = |list: &[Find]| (list.iter().map(|f| f.bytes).sum(), list.len());
        let index = s.index.as_deref();
        match what {
            What::Trash => {
                let trash = s.trash.iter().flatten();
                trash.fold((0, 0), |(b, n), item| (b + item.size, n + 1))
            }
            What::Caches => index.map_or((0, 0), |i| finds(&i.caches)),
            What::Builds => index.map_or((0, 0), |i| finds(&i.builds)),
            What::Downloads => index.map_or((0, 0), |i| finds(&i.downloads)),
            What::Large => index.map_or((0, 0), |i| finds(&i.large)),
            What::Copies => {
                let groups = s.copies.iter().flat_map(|c| c.iter());
                groups.fold((0, 0), |(b, n), g| {
                    (b + g[0].bytes * (g.len() as u64 - 1), n + g.len() - 1)
                })
            }
        }
    }

    /// The rows of "Free up room": what holds something, and the copies,
    /// which are only counted when asked.
    fn free_rows(&self) -> Vec<What> {
        let Some(s) = &self.storage else { return Vec::new() };
        let asks = s.index.is_some();
        What::ALL
            .into_iter()
            .filter(|&w| self.free_total(w).1 > 0 || (w == What::Copies && asks))
            .collect()
    }

    fn storage_review(&mut self, what: What, cx: &mut Context<Self>) {
        let Some(s) = self.storage.as_ref() else { return };
        if what == What::Copies && s.copies.is_none() {
            return self.storage_look(cx);
        }
        if let Some(s) = self.storage.as_mut() {
            s.review = Some(Review { what, chosen: HashSet::new(), cursor: 0 });
        }
        cx.notify();
    }

    fn storage_toggle(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(s) = self.storage.as_mut() else { return };
        let Some(review) = &mut s.review else { return };
        match (review.what, &s.copies) {
            (What::Copies, Some(groups)) => index::choose_copy(groups, &mut review.chosen, path),
            _ => {
                if !review.chosen.remove(path) {
                    review.chosen.insert(path.to_path_buf());
                }
            }
        }
        cx.notify();
    }

    /// Every item, or none when all already are; of copies all but one.
    pub(super) fn storage_choose_all(&mut self, cx: &mut Context<Self>) {
        let Some(what) = self.storage.as_ref().and_then(|s| Some(s.review.as_ref()?.what)) else {
            return;
        };
        let listed: HashSet<PathBuf> =
            self.review_items(what).into_iter().filter_map(|i| i.path).collect();
        let Some(s) = self.storage.as_mut() else { return };
        let all = match (what, &s.copies) {
            (What::Copies, Some(groups)) => {
                index::all_but_one(groups).into_iter().filter(|p| listed.contains(p)).collect()
            }
            _ => listed,
        };
        if let Some(review) = &mut s.review {
            review.chosen = if review.chosen == all { HashSet::new() } else { all };
        }
        cx.notify();
    }

    /// The review's one button: the trash for the user's own files, else
    /// gone for good, asked first.
    fn storage_act(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.storage.as_ref() else { return };
        let Some(review) = &s.review else { return };
        let (what, chosen) = (review.what, review.chosen.clone());
        if chosen.is_empty() {
            return;
        }
        let n = count_text(chosen.len());
        if what == What::Trash {
            let items: Vec<TrashItem> =
                s.trash.iter().flatten().filter(|i| chosen.contains(&i.file)).cloned().collect();
            let words = format!("Delete {n} in the trash for good?");
            return self.storage_ask(words, Task::Forget(items), Vec::new(), cx);
        }
        let finds: Vec<Find> = match what {
            What::Copies => s
                .copies
                .iter()
                .flat_map(|c| c.iter().flatten())
                .filter(|f| chosen.contains(&f.path))
                .cloned()
                .collect(),
            _ => {
                let Some(index) = &s.index else { return };
                let list = match what {
                    What::Caches => &index.caches,
                    What::Builds => &index.builds,
                    What::Downloads => &index.downloads,
                    _ => &index.large,
                };
                list.iter().filter(|f| chosen.contains(&f.path)).cloned().collect()
            }
        };
        if what.own() {
            self.storage_trash(finds, cx);
        } else {
            let words = format!("Delete {n} for good? They do not go to the trash.");
            let paths = finds.iter().map(|f| f.path.clone()).collect();
            self.storage_ask(words, Task::Delete(paths), finds, cx);
        }
    }

    /// Goes to where a block is in Files; a folder's smaller things are in
    /// the folder itself.
    fn storage_show(&mut self, block: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(counted) = self.storage_counted() else { return };
        let Some(inside) = self.storage.as_ref().map(|s| s.inside.clone()) else { return };
        let blocks = map::blocks(counted.folder(&inside));
        let Some(name) = blocks.get(block).map(|b| b.node.map(|n| n.name.clone())) else { return };
        let dir = inside.iter().fold(self.dirs.home.clone(), |dir, n| dir.join(n));
        self.storage = None;
        self.go(dir, name, window, cx);
    }

    fn storage_open(&mut self, block: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(counted) = self.storage_counted() else { return };
        let Some(s) = self.storage.as_ref() else { return };
        let into = map::blocks(counted.folder(&s.inside))
            .get(block)
            .and_then(|b| b.node)
            .filter(|node| !node.file && !node.children.is_empty())
            .map(|node| node.name.clone());
        match into {
            Some(name) => {
                if let Some(s) = self.storage.as_mut() {
                    s.inside.push(name);
                    s.cursor = 0;
                }
                cx.notify();
            }
            None => self.storage_show(block, window, cx),
        }
    }

    pub(super) fn main_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (w, h) = self.map_size();
        let rects = self
            .storage_counted()
            .zip(self.storage.as_ref())
            .map_or_else(Vec::new, |(counted, s)| map::rects(counted.folder(&s.inside), w, h));
        let rows = self.free_rows();
        let n = rects.len();
        let last = (n + rows.len()).saturating_sub(1);
        let Some(s) = self.storage.as_ref() else { return false };
        let at = s.cursor.min(last);
        let toward = match key {
            "left" => Some(Toward::Left),
            "right" => Some(Toward::Right),
            "up" => Some(Toward::Up),
            "down" => Some(Toward::Down),
            _ => None,
        };
        let to = match key {
            "enter" | "space" => {
                if at < n {
                    self.storage_open(at, window, cx);
                } else if let Some(&what) = rows.get(at - n) {
                    self.storage_review(what, cx);
                }
                return true;
            }
            "f10" if shift && at < n => {
                self.storage_show(at, window, cx);
                return true;
            }
            "menu" if at < n => {
                self.storage_show(at, window, cx);
                return true;
            }
            "home" => 0,
            "end" => last,
            _ => match toward {
                Some(toward) if at < n => {
                    map::neighbour(&rects, at, toward).unwrap_or(match toward {
                        Toward::Down if !rows.is_empty() => n,
                        _ => at,
                    })
                }
                Some(Toward::Up) if at == n && n > 0 => 0,
                Some(Toward::Up) => at.saturating_sub(1),
                Some(Toward::Down) => (at + 1).min(last),
                Some(_) => at,
                None => return false,
            },
        };
        if let Some(s) = self.storage.as_mut() {
            s.cursor = to;
            s.keyed = true;
            // The page follows the keys: to the map, or to the rows below it.
            let children = s.disks.as_ref().map_or(0, Vec::len) + 3;
            s.scroll.scroll_to_item(if to < n { children - 2 } else { children - 1 });
        }
        true
    }

    pub(super) fn review_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(what) = self.storage.as_ref().and_then(|s| Some(s.review.as_ref()?.what)) else {
            return false;
        };
        let items = self.review_items(what);
        let last = items.len().saturating_sub(1);
        let Some(s) = self.storage.as_mut() else { return false };
        let Some(review) = &mut s.review else { return false };
        let at = review.cursor.min(last);
        let to = match key {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(last),
            "pageup" => at.saturating_sub(10),
            "pagedown" => (at + 10).min(last),
            "home" => 0,
            "end" => last,
            "space" | "enter" => {
                let chosen = !review.chosen.is_empty();
                if key == "enter" && chosen {
                    self.storage_act(cx);
                } else if let Some(path) = items.get(at).and_then(|i| i.path.clone()) {
                    self.storage_toggle(&path, cx);
                }
                return true;
            }
            "a" => {
                self.storage_choose_all(cx);
                return true;
            }
            _ => return matches!(key, "left" | "right"),
        };
        review.cursor = to;
        s.keyed = true;
        s.list.scroll_to_item(to, ScrollStrategy::Center);
        true
    }

    /// When the home was counted and the way to count it again.
    fn status_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let line = div().flex().items_center().gap(sp(S3)).min_h(px(theme::SMALL)).px(sp(S1));
        let so_far = s.counting.as_ref().map(|c| {
            let found = c.ctl.found.lock().unwrap_or_else(PoisonError::into_inner);
            (index::sum(&found.kinds), found.files)
        });
        let say = |text: String| words(text).flex_1().min_w_0().truncate();
        match (&s.index, so_far) {
            (None, Some((bytes, files))) => {
                let text = format!(
                    "Counting your home folder: {} in {files} files so far",
                    size_text(bytes)
                );
                line.child(ui::Progress::ring(None).glyph()).child(say(text)).into_any_element()
            }
            (Some(index), counting) => {
                let mut text = counted_words(index.at, Local::now());
                if index.denied > 0 {
                    let folders = match index.denied {
                        1 => "1 folder".into(),
                        n => format!("{n} folders"),
                    };
                    text += &format!(" · {folders} could not be opened and are left out");
                }
                if let Some((_, files)) = counting {
                    text += &format!(" · counting again, {files} files");
                }
                let again = ui::Button::new("storage-refresh", "Refresh")
                    .size(ui::Size::Small)
                    .disabled(counting.is_some())
                    .key("F5")
                    .on_click(cx.listener(|view, _, _, cx| view.storage_count(cx)));
                let ring = counting.map(|_| ui::Progress::ring(None).glyph());
                line.children(ring).child(say(text)).child(again).into_any_element()
            }
            _ if !s.loaded => line.child(say("Reading the last count…".into())).into_any_element(),
            _ => {
                let again = ui::Button::new("storage-refresh", "Try again")
                    .size(ui::Size::Small)
                    .on_click(cx.listener(|view, _, _, cx| view.storage_count(cx)));
                line.child(say("Your home folder could not be read".into()))
                    .child(again)
                    .into_any_element()
            }
        }
    }

    fn disk_card(&self, at: usize, disk: &Disk, kinds: Option<&Bytes>) -> AnyElement {
        let part = used(disk.total, disk.free);
        let nearly = part > NEARLY;
        let free = format!("{} free of {}", size_text(disk.free), size_text(disk.total));
        let free = match nearly {
            true => format!("Nearly full · {free}"),
            false => free,
        };
        let head = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_baseline()
            .gap_x(sp(S3))
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink())
                    .child(disk.name.clone()),
            )
            .child(
                div()
                    .text_size(tx(LABEL))
                    .text_color(if nearly { theme::alarm() } else { quiet() })
                    .font_features(theme::tabular())
                    .child(free),
            );
        let parts = bar_parts(disk, kinds)
            .into_iter()
            .map(|(name, cat, bytes)| ui::SplitPart {
                name: name.into(),
                size: size_text(bytes).into(),
                colour: match (cat, name) {
                    (Some(cat), _) => color(cat.colour()),
                    (None, "Free") => theme::well(),
                    _ => ink().opacity(0.3),
                },
                value: if name == "Free" { 0 } else { bytes },
            })
            .collect();
        ui::Card::new()
            .inset()
            .child(head)
            .child(ui::Split::new(("disk", at), disk.total, parts))
            .into_any_element()
    }

    /// The path above the map, each folder on it a way back.
    fn crumbs(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let mut names = vec!["Home".to_string()];
        names.extend(s.inside.clone());
        let last = names.len() - 1;
        let mut row = div().flex().flex_wrap().items_center().min_h(px(theme::SMALL));
        for (depth, name) in names.into_iter().enumerate() {
            if depth == last {
                row =
                    row.child(div().px(sp(S2)).text_size(tx(LABEL)).text_color(ink()).child(name));
            } else {
                let link = ui::Link::new(("storage-crumb", depth), name).on_click(cx.listener(
                    move |view, _, _, cx| {
                        if let Some(s) = view.storage.as_mut() {
                            s.inside.truncate(depth);
                            s.cursor = 0;
                        }
                        cx.notify();
                    },
                ));
                row = row.child(link);
            }
        }
        row.into_any_element()
    }

    fn map_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let (w, h) = self.map_size();
        let width = s.width.clone();
        let view = cx.entity().downgrade();
        // Measures the room the map has, and draws again when it changed.
        let measure = canvas(
            move |bounds, _, cx| {
                let wide = f32::from(bounds.size.width);
                if (width.get() - wide).abs() > 0.5 {
                    width.set(wide);
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .w_full()
        .h_0();
        let focus = s.keyed.then_some(s.cursor);
        let counted = self.storage_counted();
        let folder = counted.as_ref().map(|c| c.folder(&s.inside));
        let body: AnyElement = match folder {
            Some(folder) if !map::blocks(folder).is_empty() => {
                let open: map::Pick = Rc::new({
                    let view = cx.entity().downgrade();
                    move |&at: &usize, window: &mut Window, cx: &mut gpui::App| {
                        let _ = view.update(cx, |view, cx| view.storage_open(at, window, cx));
                    }
                });
                let show: map::Pick = Rc::new({
                    let view = cx.entity().downgrade();
                    move |&at: &usize, window: &mut Window, cx: &mut gpui::App| {
                        let _ = view.update(cx, |view, cx| view.storage_show(at, window, cx));
                    }
                });
                map::element(folder, w, h, focus, open, show).into_any_element()
            }
            _ => words(match (folder, s.loaded) {
                (Some(_), _) => "Nothing here takes room yet",
                (None, false) => "Reading the last count…",
                (None, true) => "Nothing to show",
            })
            .px(sp(S1))
            .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(sp(S2))
            .child(heading("What takes the room"))
            .child(self.crumbs(cx))
            .child(measure)
            .child(body)
            .into_any_element()
    }

    fn free_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let n = self.storage_counted().map_or(0, |c| map::blocks(c.folder(&s.inside)).len());
        let rows = self.free_rows();
        let body: AnyElement = if rows.is_empty() {
            let text = match s.index {
                Some(_) => "Nothing to free right now",
                None => "Looked for once home is counted",
            };
            words(text).px(sp(S1)).into_any_element()
        } else {
            let list = rows.into_iter().enumerate().map(|(i, what)| {
                let (bytes, count) = self.free_total(what);
                let looking = what == What::Copies && s.looking.is_some();
                let asks = what == What::Copies && s.copies.is_none();
                let nothing = what == What::Copies && s.copies.is_some() && count == 0;
                let explain = match () {
                    _ if looking => "Looking through your files…".to_string(),
                    _ if nothing => "No file is there twice".to_string(),
                    _ => what.plain().to_string(),
                };
                let size = (count > 0).then(|| {
                    div()
                        .text_size(tx(LABEL))
                        .text_color(ink())
                        .font_features(theme::tabular())
                        .child(size_text(bytes))
                });
                let end = div().flex().items_center().gap(sp(S3)).children(size);
                let end = match () {
                    _ if looking => end.child(ui::Progress::ring(None).glyph()),
                    _ if nothing => end,
                    _ => end.child(
                        ui::Button::new(
                            ("storage-review", i),
                            if asks { "Look" } else { "Review" },
                        )
                        .size(ui::Size::Small)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.storage_review(what, cx);
                        })),
                    ),
                };
                let mut row = ui::Row::new(("storage-free", i), what.title())
                    .icon(what.glyph())
                    .explain(explain)
                    .end(end)
                    .focused(s.keyed && s.cursor == n + i);
                if !looking && !nothing {
                    row = row
                        .on_click(cx.listener(move |view, _, _, cx| view.storage_review(what, cx)));
                }
                row
            });
            ui::List::new(list).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(sp(S2))
            .child(heading("Free up room"))
            .child(body)
            .into_any_element()
    }

    fn review_row(&self, i: usize, item: Item, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let Some(review) = &s.review else { return div().into_any_element() };
        let focused = s.keyed && review.cursor == i;
        let Some(path) = item.path.clone() else {
            // A heading over one group of copies.
            return div()
                .h(px(PICK_ROW))
                .flex()
                .items_end()
                // The first has no group above it to stand apart from.
                .when(i == 0, |d| d.items_center())
                .gap(sp(S3))
                .px(sp(S4))
                .pb(sp(S1))
                .text_size(tx(LABEL))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child(item.name),
                )
                .child(div().flex_none().text_color(quiet()).child(item.note))
                .into_any_element();
        };
        let chosen = review.chosen.contains(&path);
        let end = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(S3))
            .text_size(tx(LABEL))
            .text_color(ink())
            .font_features(theme::tabular())
            .child(size_text(item.bytes))
            .child(theme::icon(if chosen { CHOSEN } else { UNCHOSEN }, ICON, quiet()));
        // What it is called on disk says what to draw it as.
        let on_disk = name_of(&path);
        let art = match item.dir {
            true => folder_art(32.0, &on_disk, Vec::new()),
            false => file_art(32.0, &on_disk, Kind::of(&on_disk, false)),
        };
        let toggled = path.clone();
        let row = ui::Row::pick(("storage-item", i), art, item.name, chosen)
            .explain(item.note)
            .end(end)
            .focused(focused)
            .on_click(cx.listener(move |view, _, _, cx| view.storage_toggle(&toggled, cx)));
        div()
            .px(sp(S1))
            .child(
                div()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, _, window, cx| {
                            let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
                            let name = name_of(&path);
                            view.storage = None;
                            view.go(dir, Some(name), window, cx);
                        }),
                    )
                    .child(row),
            )
            .into_any_element()
    }

    fn review_view(&self, what: What, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let Some(review) = &s.review else { return div().into_any_element() };
        let items = self.review_items(what);
        let (all, count) = self.free_total(what);
        let chosen: u64 = items
            .iter()
            .filter(|i| i.path.as_ref().is_some_and(|p| review.chosen.contains(p)))
            .map(|i| i.bytes)
            .sum();
        let back = ui::Button::icon("storage-review-back", g::BACK, "Back")
            .key("Backspace")
            .on_click(cx.listener(|view, _, window, cx| view.storage_back(window, cx)));
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .text_size(tx(HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink())
                    .child(what.title()),
            )
            .child(words(what.promise()).truncate());
        let head = div().flex().items_center().gap(sp(S3)).child(back).child(title);
        let listed = items.iter().filter(|i| i.path.is_some()).count();
        let total = match () {
            _ if !review.chosen.is_empty() => {
                format!("{} chosen · {}", review.chosen.len(), size_text(chosen))
            }
            _ if what != What::Copies && count > listed => {
                format!("The {listed} largest of {count} · {} in all", size_text(all))
            }
            _ if what == What::Copies => {
                let spare = if count == 1 { "spare copy" } else { "spare copies" };
                format!("{count} {spare} · {}", size_text(all))
            }
            _ => format!("{} · {}", count_text(count), size_text(all)),
        };
        let choose = ui::Button::new("storage-choose-all", "Choose all")
            .key("Ctrl+A")
            .disabled(listed == 0)
            .on_click(cx.listener(|view, _, _, cx| view.storage_choose_all(cx)));
        let verb = if what.own() { "Move to trash" } else { "Delete for good" };
        let act = match what.own() {
            true => ui::Button::primary("storage-act", verb),
            false => ui::Button::danger("storage-act", verb),
        }
        .disabled(review.chosen.is_empty())
        .on_click(cx.listener(|view, _, _, cx| view.storage_act(cx)));
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(sp(S2))
            .px(sp(S1))
            .child(
                div()
                    .flex_1()
                    .min_w(px(150.0))
                    .text_size(tx(LABEL))
                    .text_color(ink())
                    .font_features(theme::tabular())
                    .child(total),
            )
            .child(choose)
            .child(act);
        let body: AnyElement = if items.is_empty() {
            words("Nothing left here").px(sp(S1)).into_any_element()
        } else {
            let count = items.len();
            let list = uniform_list(
                "storage-items",
                count,
                cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| Some(view.review_row(i, items.get(i)?.clone(), cx)))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&s.list)
            // Inside the list, or it cuts the keys' ring of the end rows.
            .py(sp(S1))
            .size_full();
            let height = (count as f32 * PICK_ROW + 2.0 * S1).min(4000.0);
            // As tall as its rows, and no taller than its room.
            ui::Card::new().child(div().h(px(height)).min_h_0().child(list)).into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .p(sp(S2))
            .child(head)
            .child(bar)
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .into_any_element()
    }

    /// The page itself, in the pane.
    pub(in crate::files) fn storage_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.storage_go_on(cx);
        let Some(s) = &self.storage else { return div().into_any_element() };
        if let Some(review) = &s.review {
            return self.review_view(review.what, cx);
        }
        let kinds: Option<Bytes> = self.storage_counted().map(|c| c.tree().kinds);
        let mut page = div()
            .id("storage")
            .track_scroll(&s.scroll)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(sp(S5))
            .p(sp(S2))
            .pb(sp(S5))
            .overflow_y_scroll()
            .font_weight(FontWeight::NORMAL)
            .child(self.status_line(cx));
        match &s.disks {
            None => page = page.child(words("Reading the disks…").px(sp(S1))),
            Some(disks) if disks.is_empty() => {
                page = page.child(words("No disk could be read").px(sp(S1)));
            }
            Some(disks) => {
                for (at, disk) in disks.iter().enumerate() {
                    let kinds = kinds.as_ref().filter(|k| **k != [0; KINDS]);
                    page = page.child(div().flex_none().child(self.disk_card(at, disk, kinds)));
                }
            }
        }
        page.child(div().flex_none().child(self.map_section(cx)))
            .child(div().flex_none().child(self.free_section(cx)))
            .into_any_element()
    }
}

/// The folder a cache is named by: a sandboxed app's is its app's.
fn app_of(path: &Path) -> PathBuf {
    match path.parent().filter(|p| p.parent().is_some_and(|p| p.ends_with(".var/app"))) {
        Some(app) => app.into(),
        None => path.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    #[test]
    fn a_disks_bar_names_each_kind_and_never_holds_more_than_is_used() {
        let disk = Disk {
            name: "x".into(),
            path: "/".into(),
            total: 1000 * MB,
            free: 400 * MB,
            home: true,
        };
        let mut kinds = Bytes::default();
        kinds[Cat::Films as usize] = 300 * MB;
        kinds[Cat::Music as usize] = 100 * MB;
        let parts = bar_parts(&disk, Some(&kinds));
        let names: Vec<_> = parts.iter().map(|p| p.0).collect();
        assert_eq!(names, ["Films", "Music", "System", "Free"]);
        assert_eq!(parts.iter().map(|p| p.2).sum::<u64>(), 1000 * MB);
        // A compressing disk: more counted than used is fitted in.
        kinds[Cat::Films as usize] = 3000 * MB;
        let parts = bar_parts(&disk, Some(&kinds));
        assert!(parts.iter().map(|p| p.2).sum::<u64>() <= 1000 * MB);
        // Another disk than home's says only what is in use.
        let other = Disk { home: false, path: "/mnt/x".into(), ..disk };
        let names: Vec<_> = bar_parts(&other, Some(&kinds)).iter().map(|p| p.0).collect();
        assert_eq!(names, ["In use", "Free"]);
    }

    #[test]
    fn a_count_says_when_it_was() {
        let now = Local.with_ymd_and_hms(2026, 12, 30, 15, 0, 0).unwrap();
        let at = |d, h| Local.with_ymd_and_hms(2026, 12, d, h, 2, 0).unwrap().timestamp();
        assert_eq!(counted_words(at(30, 14), now), "Counted today at 14:02");
        assert_eq!(counted_words(at(29, 23), now), "Counted yesterday at 23:02");
        assert_eq!(counted_words(at(12, 9), now), "Counted on Dec 12 at 09:02");
    }
}
