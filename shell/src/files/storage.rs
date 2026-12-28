//! Storage: how full each disk is, what in home takes the room, and the
//! trash with a way to empty it. Home's folders are counted on a thread one
//! at a time, only while this page is seen: leaving it, or the window going
//! unseen, stops the count, and it goes on from the folder it stopped in.

use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use futures::StreamExt;
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};

use super::{
    FilesView,
    icons::{folder_art, folder_colour, glyph as g},
    model::size_text,
    places::usage,
};
use crate::{
    fileops::drives::Drive,
    theme::{self, CAPTION, LABEL, S2, S3, S5, color, ink, quiet, sp, tx},
    ui,
};

/// A filesystem, as full as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: String,
    pub path: PathBuf,
    pub total: u64,
    pub free: u64,
}

/// The page, while it is shown in a pane.
pub struct Storage {
    id: u64,
    /// The pane it is shown in.
    pub pane: u64,
    /// None while they are read.
    disks: Option<Vec<Disk>>,
    trash: Option<u64>,
    /// Home's folders counted, largest first.
    folders: Vec<(PathBuf, u64)>,
    /// Still to count, and the one being counted with its bytes so far.
    todo: Vec<PathBuf>,
    counting: Option<(PathBuf, u64)>,
    /// Stops the count under way.
    stop: Option<Arc<AtomicBool>>,
    /// Waiting for the window to be seen again.
    waiting: bool,
    /// The row the keys are on: disks, then folders, then the trash.
    cursor: usize,
}

/// Leaving the page stops its count.
impl Drop for Storage {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            stop.store(true, Relaxed);
        }
    }
}

/// Whether home's folders are counted now: while the page is shown, in a
/// window that can be seen, with a folder left to count.
pub fn wanted(shown: bool, seen: bool, left: usize) -> bool {
    shown && seen && left > 0
}

/// Each filesystem once: the system's, home's when it is apart, and every
/// drive mounted, by name. Those that cannot be read are left out.
fn disks(home: &Path, drives: Vec<(String, PathBuf)>) -> Vec<Disk> {
    let places = [("This computer".to_string(), PathBuf::from("/")), ("Home".into(), home.into())];
    let mut seen = Vec::new();
    let mut disks = Vec::new();
    for (name, path) in places.into_iter().chain(drives) {
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        let Some((total, free)) = usage(&path).filter(|(total, _)| *total > 0) else { continue };
        if seen.contains(&meta.dev()) {
            continue;
        }
        seen.push(meta.dev());
        disks.push(Disk { name, path, total, free });
    }
    disks
}

/// Home's folders, hidden ones too, to count; links are not followed.
fn home_folders(home: &Path) -> Vec<PathBuf> {
    let items = std::fs::read_dir(home).into_iter().flatten().flatten();
    let mut dirs: Vec<PathBuf> =
        items.filter(|item| item.file_type().is_ok_and(|t| t.is_dir())).map(|i| i.path()).collect();
    dirs.sort();
    dirs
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

impl FilesView {
    /// Whether the pane in use shows the storage page.
    pub(super) fn storage_shown(&self) -> bool {
        self.storage.as_ref().is_some_and(|s| s.pane == self.pane().id)
    }

    pub(super) fn open_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asked().is_some() {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.field = None;
        self.band = None;
        self.close_menu(cx);
        self.storage = Some(Storage {
            id: NEXT.fetch_add(1, Relaxed),
            pane: self.pane().id,
            disks: None,
            trash: None,
            folders: Vec::new(),
            todo: Vec::new(),
            counting: None,
            stop: None,
            waiting: false,
            cursor: 0,
        });
        window.set_window_title("Storage");
        self.read_storage(true, cx);
    }

    /// Leaves the page; what it counted is let go.
    pub(super) fn close_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.storage.take().is_some() {
            self.went(window, cx);
        }
    }

    /// Reads the disks and the trash again, and with `folders` home's list
    /// of folders to count; then the count goes on.
    pub(super) fn read_storage(&mut self, folders: bool, cx: &mut Context<Self>) {
        let Some(id) = self.storage.as_ref().map(|s| s.id) else { return };
        let home = self.dirs.home.clone();
        let drives: Vec<(String, PathBuf)> =
            self.drives.iter().filter_map(|d| Some((drive_name(d), d.mount.clone()?))).collect();
        let work = cx.background_executor().spawn(async move {
            let world = crate::fileops::World::real();
            let trash = crate::fileops::trash::list(&world).iter().map(|i| i.size).sum::<u64>();
            let list = folders.then(|| home_folders(&home));
            (disks(&home, drives), trash, list)
        });
        cx.spawn(async move |view, cx| {
            let (disks, trash, list) = work.await;
            let _ = view.update(cx, |view, cx| {
                let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) else { return };
                storage.disks = Some(disks);
                storage.trash = Some(trash);
                if let Some(list) = list {
                    storage.todo = list;
                }
                view.count_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Counts the next of home's folders, if it is wanted now; when the
    /// window cannot be seen, waits until it is.
    fn count_next(&mut self, cx: &mut Context<Self>) {
        let shown = self.storage_shown();
        let Some(storage) = self.storage.as_mut() else { return };
        if storage.stop.is_some() || storage.waiting {
            return;
        }
        if !wanted(shown, super::shown(), storage.todo.len()) {
            if shown && !storage.todo.is_empty() {
                storage.waiting = true;
                let id = storage.id;
                let seen = super::when_shown();
                cx.spawn(async move |view, cx| {
                    let _ = seen.await;
                    let _ = view.update(cx, |view, cx| {
                        if let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) {
                            storage.waiting = false;
                            view.count_next(cx);
                        }
                    });
                })
                .detach();
            }
            return;
        }
        let dir = storage.todo.remove(0);
        let stop = Arc::new(AtomicBool::new(false));
        super::stop_when_unseen(&stop);
        storage.stop = Some(stop.clone());
        storage.counting = Some((dir.clone(), 0));
        let id = storage.id;
        let (tell, mut heard) = futures::channel::mpsc::unbounded();
        let counted = dir.clone();
        cx.background_executor()
            .spawn(async move {
                let (bytes, _) = super::preview::count(&counted, &stop, |bytes, _| {
                    let _ = tell.unbounded_send((bytes, None));
                });
                let _ = tell.unbounded_send((bytes, Some(stop.load(Relaxed))));
            })
            .detach();
        cx.spawn(async move |view, cx| {
            while let Some((bytes, end)) = heard.next().await {
                let alive = view.update(cx, |view, cx| {
                    let Some(storage) = view.storage.as_mut().filter(|s| s.id == id) else {
                        return;
                    };
                    match end {
                        None => storage.counting = Some((dir.clone(), bytes)),
                        // Stopped before the end: counted again from its start.
                        Some(true) => {
                            storage.todo.insert(0, dir.clone());
                            (storage.stop, storage.counting) = (None, None);
                        }
                        Some(false) => {
                            storage.folders.push((dir.clone(), bytes));
                            storage.folders.sort_by(|a, b| b.1.cmp(&a.1));
                            (storage.stop, storage.counting) = (None, None);
                        }
                    }
                    if end.is_some() {
                        view.count_next(cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// How many rows the keys walk: disks, folders shown, the trash.
    fn storage_rows(&self) -> usize {
        let Some(s) = &self.storage else { return 0 };
        s.disks.as_ref().map_or(0, Vec::len) + s.folders.len().min(FOLDERS) + 1
    }

    /// The keys on the page; true when one was used.
    pub(super) fn storage_key(
        &mut self,
        key: &str,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let last = self.storage_rows().saturating_sub(1);
        let Some(at) = self.storage.as_ref().map(|s| s.cursor) else { return false };
        let to = match key {
            "escape" | "backspace" => {
                self.close_storage(window, cx);
                return true;
            }
            "left" | "up" if alt => {
                self.close_storage(window, cx);
                return true;
            }
            "enter" | "right" => {
                self.storage_open_row(at, window, cx);
                return true;
            }
            "down" => (at + 1).min(last),
            "up" => at.saturating_sub(1),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        if let Some(storage) = self.storage.as_mut() {
            storage.cursor = to;
        }
        true
    }

    /// Goes where a row leads: a disk, a folder, the trash.
    fn storage_open_row(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.storage else { return };
        let disks = s.disks.clone().unwrap_or_default();
        let to = match at.checked_sub(disks.len()) {
            None => Some(disks[at].path.clone()),
            Some(at) => s.folders.iter().take(FOLDERS).nth(at).map(|(path, _)| path.clone()),
        };
        self.storage = None;
        match to {
            Some(path) => self.go(path, None, window, cx),
            None => self.show_trash(window, cx),
        }
    }

    /// The page itself, in the pane.
    pub(super) fn storage_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = &self.storage else { return div().into_any_element() };
        let bar_w = if self.room.views { 140.0 } else { 56.0 };
        let cursor = s.cursor;
        let meter = |part: f32, words: String| {
            let fill = if part > 0.9 { ui::Fill::Alarm } else { ui::Fill::Accent };
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(3.0))
                .w(px(bar_w))
                .child(ui::Progress::bar(part).fill(fill))
                .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(words))
                .into_any_element()
        };
        let mut page = div().flex().flex_col().gap(sp(S5)).p(sp(S2)).pb(sp(S5));

        // The disks.
        let mut at = 0;
        let card = match &s.disks {
            None => ui::List::new([quiet_line("Reading the disks…")]),
            Some(disks) if disks.is_empty() => ui::List::new([quiet_line("No disk could be read")]),
            Some(disks) => ui::List::new(disks.iter().map(|disk| {
                let part = used(disk.total, disk.free);
                let tile = ui::IconTile::new(g::DRIVE, color(theme::SLATE)).into_any_element();
                let line = format!(
                    "{} of {} used · {} free",
                    size_text(disk.total.saturating_sub(disk.free)),
                    size_text(disk.total),
                    size_text(disk.free)
                );
                let end = meter(part, percent(part));
                let click = open_row(at, cx);
                at += 1;
                row(at - 1, cursor, tile, disk.name.clone(), line, end, click)
            })),
        };
        page = page.child(ui::Section::new("Disks").child(card));

        // Home's folders, largest first, the one being counted below them.
        let counting = s.counting.as_ref().map_or(0, |c| c.1);
        let largest = s.folders.first().map_or(0, |f| f.1).max(counting);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (path, bytes) in s.folders.iter().take(FOLDERS) {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let art = folder_art(32.0, folder_colour(&name)).into_any_element();
            let part = if largest > 0 { *bytes as f32 / largest as f32 } else { 0.0 };
            let bar =
                div().w(px(bar_w)).flex_none().child(ui::Progress::bar(part).fill(ui::Fill::Ink));
            let click = open_row(at, cx);
            rows.push(row(at, cursor, art, name, size_text(*bytes), bar.into_any_element(), click));
            at += 1;
        }
        let left = s.todo.len();
        match &s.counting {
            Some((path, bytes)) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let more = match left {
                    0 => String::new(),
                    n => format!(", {n} more to go"),
                };
                let words = format!("Counting {name}: {} so far{more}", size_text(*bytes));
                let words = div().flex_1().min_w_0().truncate().child(words);
                rows.push(
                    quiet_line("")
                        .flex()
                        .items_center()
                        .gap(sp(S3))
                        .child(ui::Progress::ring(None))
                        .child(words)
                        .into_any_element(),
                );
            }
            None if left > 0 => {
                rows.push(quiet_line(format!("{left} folders to count")).into_any_element())
            }
            None if rows.is_empty() && s.disks.is_some() => rows
                .push(quiet_line("Nothing in your home folder takes room yet").into_any_element()),
            None => {}
        }
        if !rows.is_empty() {
            page = page.child(ui::Section::new("In your home").child(ui::List::new(rows)));
        }

        // The trash, with the way to empty it.
        let trash = s.trash;
        let line = match trash {
            None => "Counting…".to_string(),
            Some(0) => "Empty".into(),
            Some(bytes) => format!("{} to get back or let go", size_text(bytes)),
        };
        let button = ui::Button::danger("storage-empty-trash", "Empty trash")
            .disabled(trash.is_none_or(|bytes| bytes == 0))
            .on_click(cx.listener(|view, _, _, cx| {
                cx.stop_propagation();
                view.empty_trash(cx)
            }));
        let tile = ui::IconTile::new(g::TRASH, color(theme::SLATE)).into_any_element();
        let click = open_row(at, cx);
        let trash_row =
            row(at, cursor, tile, "Trash".into(), line, button.into_any_element(), click);
        page = page.child(ui::Section::new("Trash").child(ui::List::new([trash_row])));

        div()
            .id("storage")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .font_weight(FontWeight::NORMAL)
            .child(page)
            .into_any_element()
    }
}

/// Home's folders shown: the largest.
const FOLDERS: usize = 12;

/// A quiet line in a list: what is under way, or why it is empty.
fn quiet_line(words: impl Into<SharedString>) -> gpui::Div {
    div().px(sp(S3)).py(sp(S3)).text_size(tx(LABEL)).text_color(quiet()).child(words.into())
}

fn open_row(
    at: usize,
    cx: &mut Context<FilesView>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |view, _: &gpui::ClickEvent, window, cx| view.storage_open_row(at, window, cx))
}

/// A row of the page: a picture, a name with a line under it, and what it
/// measures at the end; it leads where it names.
fn row(
    at: usize,
    cursor: usize,
    picture: AnyElement,
    name: String,
    line: String,
    end: AnyElement,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().truncate().text_color(ink()).child(name.clone()))
        .child(div().truncate().text_size(tx(CAPTION)).text_color(quiet()).child(line));
    let face = div()
        .flex()
        .items_center()
        .gap(sp(S3))
        .h(px(ui::PICK_ROW))
        .px(sp(S3))
        .child(picture)
        .child(words)
        .child(end);
    ui::Pressable::flush(("storage-row", at), SharedString::from(name))
        .corner(ui::Corner::Row)
        .focused(at == cursor)
        .on_click(click)
        .child(face)
        .into_any_element()
}

/// "42%".
fn percent(part: f32) -> String {
    format!("{:.0}%", part * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn folders_are_counted_only_while_the_page_is_seen() {
        assert!(wanted(true, true, 3));
        assert!(!wanted(false, true, 3), "left: the count stops");
        assert!(!wanted(true, false, 3), "unseen (covered, locked, another workspace)");
        assert!(!wanted(true, true, 0), "nothing left to count");
    }

    #[test]
    fn disks_are_each_listed_once_and_measured() {
        let home = scratch("storage");
        std::fs::create_dir_all(home.join(".cache")).unwrap();
        std::fs::create_dir_all(home.join("Music")).unwrap();
        std::fs::write(home.join("a file"), "x").unwrap();
        // Home, and a "drive" that is the same filesystem: listed once.
        let list = disks(&home, vec![("Stick".into(), home.clone())]);
        assert!(!list.is_empty() && list.len() <= 2, "{list:?}");
        assert!(list.iter().all(|d| d.free <= d.total));
        assert!(!list.iter().any(|d| d.name == "Stick"), "the same disk again is left out");
        assert!(disks(&home, vec![("Gone".into(), "/no/such/place".into())]).len() <= 2);
        // Hidden folders count; files and links do not.
        std::os::unix::fs::symlink(home.join("Music"), home.join("link")).unwrap();
        let names: Vec<_> =
            home_folders(&home).iter().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, [".cache", "Music"]);
        assert_eq!(used(100, 25), 0.75);
        assert_eq!(used(0, 0), 0.0);
        assert_eq!(percent(0.416), "42%");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
