//! The files sheet: folders as cascading glass columns, as in the
//! prototype. The keys move through them, the mouse clicks through them.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    AnyElement, Bounds, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, SharedString, Window, canvas, div, prelude::*, px,
};
use jelly_core::{
    desktop::Action,
    ipc::{Panel, Request},
};

use crate::{
    Model,
    link::Requests,
    theme::{icon, icons, ink, quiet},
};

pub const SIZE: (f32, f32) = (900.0, 540.0);
const COLUMN: f32 = 260.0;
const ROW: f32 = 30.0;
/// Columns on screen at once; the older ones slide away to the left.
const SHOWN: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

/// What a folder holds: folders first, then by name, hidden ones only if
/// asked for.
pub fn read(dir: &Path, hidden: bool) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut entries: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let dir = e.path().is_dir();
            (hidden || !name.starts_with('.')).then_some(Entry { name, dir })
        })
        .collect();
    entries.sort_by_key(|e| (!e.dir, e.name.to_lowercase()));
    entries
}

/// Those whose names hold what was typed, in any case.
pub fn filtered<'a>(entries: &'a [Entry], typed: &str) -> Vec<&'a Entry> {
    let typed = typed.to_lowercase();
    entries.iter().filter(|e| e.name.to_lowercase().contains(&typed)).collect()
}

/// A path as one word for the shell.
pub fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

/// Reads again the folder that held what is gone, and closes what was
/// opened beside it.
fn gone(columns: &mut Vec<Column>, path: &Path, hidden: bool) {
    let Some(at) = columns.iter().position(|c| Some(c.dir.as_path()) == path.parent()) else {
        return;
    };
    let chosen = columns[at].chosen;
    columns[at] = Column::new(columns[at].dir.clone(), hidden);
    let last = columns[at].entries.len().saturating_sub(1);
    columns[at].chosen = chosen.min(last);
    columns.truncate(at + 1);
}

struct Column {
    dir: PathBuf,
    entries: Vec<Entry>,
    chosen: usize,
}

impl Column {
    fn new(dir: PathBuf, hidden: bool) -> Column {
        Column { entries: read(&dir, hidden), dir, chosen: 0 }
    }
}

/// A right click: what can be done with a file, and where it was asked.
struct Menu {
    path: PathBuf,
    at: Point<Pixels>,
}

pub struct FilesView {
    requests: Requests,
    keeper: crate::copies::Keeper,
    columns: Vec<Column>,
    /// The column the keys are in; the one after it shows what is chosen.
    cur: usize,
    typed: String,
    hidden: bool,
    menu: Option<Menu>,
    knobs: Rc<RefCell<Vec<[f32; 5]>>>,
    sent: Rc<RefCell<Vec<[f32; 5]>>>,
    focus: FocusHandle,
}

impl FilesView {
    pub fn new(model: Entity<Model>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        let mut view = FilesView {
            requests: model.read(cx).requests.clone(),
            keeper: model.read(cx).keeper.clone(),
            columns: vec![Column::new(home, false)],
            cur: 0,
            typed: String::new(),
            hidden: false,
            menu: None,
            knobs: Rc::default(),
            sent: Rc::default(),
            focus,
        };
        view.preview();
        view
    }

    pub fn show(&mut self, _: Panel, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// What is chosen in a column; typing narrows only the current one.
    fn path_of(&self, at: usize) -> Option<PathBuf> {
        let column = self.columns.get(at)?;
        let typed = if at == self.cur { self.typed.as_str() } else { "" };
        filtered(&column.entries, typed).get(column.chosen).map(|e| column.dir.join(&e.name))
    }

    /// The folder chosen in the current column shows beside it.
    fn preview(&mut self) {
        self.columns.truncate(self.cur + 1);
        if let Some(path) = self.path_of(self.cur).filter(|p| p.is_dir()) {
            self.columns.push(Column::new(path, self.hidden));
        }
    }

    fn choose(&mut self, column: usize, row: usize, cx: &mut Context<Self>) {
        (self.cur, self.menu) = (column, None);
        self.typed.clear();
        self.columns[column].chosen = row;
        self.preview();
        cx.notify();
    }

    fn open(&mut self, path: &Path, window: &mut Window) {
        self.requests.act(Action::Spawn(format!("xdg-open {}", quote(path))));
        window.remove_window();
    }

    fn terminal_in(&mut self, path: &Path, window: &mut Window) {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        self.requests.act(Action::Spawn(format!("cd {} && $JELLY_TERMINAL", quote(dir))));
        window.remove_window();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let at = self.cur;
        let count = filtered(&self.columns[at].entries, &self.typed).len();
        self.menu = None;
        match key {
            "escape" if !self.typed.is_empty() => self.typed.clear(),
            "escape" => return window.remove_window(),
            "down" => self.columns[at].chosen = (self.columns[at].chosen + 1).min(count.max(1) - 1),
            "up" => self.columns[at].chosen = self.columns[at].chosen.saturating_sub(1),
            "right" | "enter" => match self.path_of(at) {
                Some(path) if path.is_dir() && self.columns.len() > at + 1 => {
                    self.typed.clear();
                    self.cur += 1;
                    self.columns[self.cur].chosen = 0;
                }
                Some(path) if key == "enter" && !path.is_dir() => return self.open(&path, window),
                _ => return,
            },
            "left" if self.typed.is_empty() && at > 0 => self.cur -= 1,
            "backspace" if self.typed.pop().is_none() && at > 0 => self.cur -= 1,
            "backspace" => {}
            "h" if event.keystroke.modifiers.control => {
                self.hidden = !self.hidden;
                for column in &mut self.columns {
                    column.entries = read(&column.dir, self.hidden);
                    column.chosen = 0;
                }
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or("");
                let plain = !event.keystroke.modifiers.control && !event.keystroke.modifiers.alt;
                if !plain || typed.is_empty() || typed.chars().any(char::is_control) {
                    return;
                }
                self.typed.push_str(typed);
                self.columns[at].chosen = 0;
            }
        }
        self.preview();
        cx.notify();
    }

    fn column(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let column = &self.columns[index];
        let keys = index == self.cur;
        let typed = if keys { self.typed.as_str() } else { "" };
        let mut list =
            div().id(("column", index)).flex().flex_col().gap(px(1.0)).overflow_y_scroll().flex_1();
        let shown = filtered(&column.entries, typed);
        if shown.is_empty() {
            let note = if typed.is_empty() { "empty" } else { "nothing matches" };
            list = list.child(div().p(px(10.0)).text_color(quiet()).child(note));
        }
        for (row, entry) in shown.into_iter().enumerate() {
            let here = row == column.chosen;
            let path = column.dir.join(&entry.name);
            let picture = if entry.dir { icons::FOLDER } else { icons::FILE };
            let knobs = self.knobs.clone();
            let mut line = div()
                .id(("entry", index * 100_000 + row))
                .relative()
                .flex_none()
                .h(px(ROW))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .rounded(px(10.0))
                .cursor_pointer()
                .text_color(if here { ink() } else { quiet() })
                .hover(|b| b.bg(gpui::white().opacity(0.07)))
                .active(|b| b.bg(gpui::white().opacity(0.16)))
                .child(icon(picture, 16.0, if here { ink() } else { quiet() }))
                .child(div().flex_1().truncate().child(SharedString::from(entry.name.clone())))
                .when(entry.dir, |b| b.child(div().text_color(quiet()).child("›")))
                .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                    view.choose(index, row, cx);
                    if event.click_count() >= 2 && !path.is_dir() {
                        view.open(&path, window);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener({
                        let path = column.dir.join(&entry.name);
                        move |view, event: &MouseDownEvent, _, cx| {
                            view.choose(index, row, cx);
                            view.menu = Some(Menu { path: path.clone(), at: event.position });
                            cx.notify();
                        }
                    }),
                );
            if here {
                // The chosen file sits under a drop of clear glass.
                line = line.bg(gpui::white().opacity(if keys { 0.08 } else { 0.04 })).child(
                    canvas(
                        move |b: Bounds<Pixels>, window: &mut Window, _| {
                            let (x, y) = (f32::from(b.left()), f32::from(b.top()));
                            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                            let seen = crate::controls::seen(window);
                            if let Some([x, y, w, h]) = crate::controls::clip([x, y, w, h], seen) {
                                knobs.borrow_mut().push([x, y, w, h, 2.0]);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                );
            }
            list = list.child(line);
        }
        let name = column.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        div()
            .w(px(COLUMN))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(8.0))
            .gap(px(6.0))
            .rounded(px(22.0))
            .bg(gpui::white().opacity(0.05))
            .border_1()
            .border_color(gpui::white().opacity(if keys { 0.14 } else { 0.06 }))
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(4.0))
                    .text_size(px(12.5))
                    .text_color(quiet())
                    .truncate()
                    .child(SharedString::from(name)),
            )
            .child(list)
            .into_any_element()
    }

    fn menu(&self, menu: &Menu, cx: &mut Context<Self>) -> AnyElement {
        let path = menu.path.clone();
        let item = |id: &'static str, words: &'static str| {
            div()
                .id(id)
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .cursor_pointer()
                .hover(|b| b.bg(gpui::white().opacity(0.12)))
                .active(|b| b.bg(gpui::white().opacity(0.22)))
                .child(words)
        };
        let (p1, p2, p3, p4) = (path.clone(), path.clone(), path.clone(), path);
        div()
            .absolute()
            .left(menu.at.x)
            .top(menu.at.y)
            .w(px(190.0))
            .p(px(5.0))
            .rounded(px(14.0))
            .bg(gpui::black().opacity(0.72))
            .border_1()
            .border_color(gpui::white().opacity(0.12))
            .child(
                item("open", "Open")
                    .on_click(cx.listener(move |view, _, window, _| view.open(&p1, window))),
            )
            .child(
                item("term", "Terminal here")
                    .on_click(cx.listener(move |view, _, window, _| view.terminal_in(&p2, window))),
            )
            .child(item("copy", "Copy path").on_click(cx.listener(move |view, _, _, cx| {
                view.keeper.keep(crate::copies::Copy::Text(p3.to_string_lossy().into()));
                view.menu = None;
                cx.notify();
            })))
            .child(item("trash", "Move to trash").on_click(cx.listener(move |view, _, _, cx| {
                // The trash keeps it: it can be put back. The list changes
                // only once it is really gone.
                let trashed = std::process::Command::new("gio").arg("trash").arg(&p4).status();
                if trashed.is_ok_and(|status| status.success()) {
                    gone(&mut view.columns, &p4, view.hidden);
                }
                view.menu = None;
                cx.notify();
            })))
            .into_any_element()
    }
}

impl Drop for FilesView {
    fn drop(&mut self) {
        self.requests.send(Request::Knobs(Vec::new()));
    }
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.knobs.borrow_mut().clear();
        let from = self.columns.len().saturating_sub(SHOWN);
        let columns: Vec<AnyElement> =
            (from..self.columns.len()).map(|i| self.column(i, cx)).collect();
        let path = self.columns[self.cur].dir.to_string_lossy().into_owned();
        let hint: SharedString = if self.typed.is_empty() {
            format!("{path}   ·   type to find   ← → folders   Enter opens   right click for more")
                .into()
        } else {
            format!("{path}   ·   finding “{}”", self.typed).into()
        };
        let (knobs, sent, requests) =
            (self.knobs.clone(), self.sent.clone(), self.requests.clone());
        let flush = canvas(
            move |_, _, _| {
                let now = knobs.borrow().clone();
                if *sent.borrow() != now {
                    requests.send(Request::Knobs(now.clone()));
                    *sent.borrow_mut() = now;
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        let menu = self.menu.as_ref().map(|menu| self.menu(menu, cx));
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
            .p(px(14.0))
            .gap(px(8.0))
            .text_size(px(14.0))
            .text_color(ink())
            .child(
                // Each column a little lower than the one before: a cascade.
                div().flex_1().min_h_0().flex().gap(px(10.0)).children(
                    columns.into_iter().enumerate().map(|(i, c)| {
                        div().flex().pt(px(i as f32 * 10.0)).child(c).into_any_element()
                    }),
                ),
            )
            .child(div().px(px(8.0)).text_size(px(12.0)).text_color(quiet()).truncate().child(hint))
            .children(menu)
            .child(flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_hidden_ones_only_if_asked() {
        let dir = std::env::temp_dir().join(format!("jelly-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("b-dir")).unwrap();
        std::fs::write(dir.join("a.txt"), "").unwrap();
        std::fs::write(dir.join(".secret"), "").unwrap();
        let names = |hidden| read(&dir, hidden).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(false), ["b-dir", "a.txt"]);
        assert_eq!(names(true), ["b-dir", ".secret", "a.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_went_to_the_trash_leaves_its_own_folder_only() {
        let dir = std::env::temp_dir().join(format!("jelly-trash-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/deeper")).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        std::fs::write(dir.join("a/notes.txt"), "").unwrap();
        let mut columns = vec![
            Column::new(dir.clone(), false),
            Column::new(dir.join("a"), false),
            Column::new(dir.join("a/deeper"), false),
        ];
        std::fs::remove_file(dir.join("a/notes.txt")).unwrap();
        gone(&mut columns, &dir.join("a/notes.txt"), false);
        let names = |c: &Column| c.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&columns[0]), ["a", "notes.txt"]);
        assert_eq!(names(&columns[1]), ["deeper"]);
        // What was opened beside it may have been what went.
        assert_eq!(columns.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn typing_finds_by_any_part_of_the_name() {
        let e = |name: &str| Entry { name: name.into(), dir: false };
        let all = [e("Notes.md"), e("photo.png"), e("NOTICE")];
        let found: Vec<_> = filtered(&all, "not").into_iter().map(|e| e.name.as_str()).collect();
        assert_eq!(found, ["Notes.md", "NOTICE"]);
    }

    #[test]
    fn odd_names_stay_one_word() {
        assert_eq!(quote(Path::new("/home/a/it's here")), r"'/home/a/it'\''s here'");
    }
}
