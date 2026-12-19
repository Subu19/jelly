//! Everything around the folder: the sidebar, the toolbar with its path
//! and search, the tabs, the status bar and the menus.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, ClickEvent, Context, Div, ExternalPaths, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Stateful, Window, anchored,
    deferred, div, img, prelude::*, px,
};

use super::{
    Band, Dragged, Field, FilesView, Menu, MenuOn, Overlay, PREVIEW, PinDrag, SIDEBAR, View, Which,
    icons::glyph as g,
    model::{Kind, Line, Sort, Source, band_hits, free_name, quote, segments, size_text},
};
use crate::fileops::{State, Task};
use crate::theme::{
    BODY, CAPTION, CARD_RADIUS, ICON, ICON_SMALL, LABEL, PANE_RADIUS, ROW_RADIUS, S1, S2, S3, S4,
    WINDOW_INSET, alarm, chosen, disabled, faint, icon, ink, lit, nested, pressed, quiet, rule,
    smoke, well,
};

/// What a menu item does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open,
    OpenWith,
    OpenApp(usize),
    Look,
    NewTab(PathBuf),
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    CopyPath,
    Terminal,
    Props,
    Pin(PathBuf),
    Unpin(PathBuf),
    NewFolder,
    NewFile,
    Sort(Sort),
    SortMenu,
    Reverse,
    Hidden,
    View(View),
    Compress,
    Extract,
    Back,
    Undo,
    Redo,
    Restore,
    Forget,
    EmptyTrash,
    OpenTrash,
    /// A file chooser's filter, by its place.
    Filter(usize),
    /// An option of a file chooser's question: the question's place, its.
    Choose(usize, usize),
}

pub struct Item {
    pub words: SharedString,
    pub keys: &'static str,
    pub act: Act,
    pub on: bool,
}

fn item(words: impl Into<SharedString>, keys: &'static str, act: Act) -> Item {
    Item { words: words.into(), keys, act, on: true }
}

/// A round flat button in the shell's way.
pub fn button(id: impl Into<gpui::ElementId>, glyph: &'static [u8], on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .when(on, |b| b.bg(lit()))
        .hover(|b| b.bg(lit()))
        .active(|b| b.bg(pressed()))
        .child(icon(glyph, ICON, if on { ink() } else { quiet() }))
}

/// A typed line with its caret.
pub fn line_view(line: &Line, accent: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(SharedString::from(line.before().to_string()))
        .child(div().w(px(1.5)).h(px(16.0)).flex_none().bg(accent))
        .child(SharedString::from(line.after().to_string()))
}

impl FilesView {
    pub(super) fn root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panes = self.tabs[self.tab].panes.len();
        let mut content = div().flex_1().min_h_0().flex().gap(px(WINDOW_INSET));
        for at in 0..panes {
            content = content.child(self.pane_view(at, cx));
        }
        if self.prefs.preview && self.prefs.view != View::Columns {
            content = content.child(
                div()
                    .w(px(PREVIEW))
                    .flex_none()
                    .h_full()
                    .rounded(px(PANE_RADIUS))
                    .bg(gpui::black().opacity(0.18))
                    .child(self.preview_pane(PREVIEW, cx)),
            );
        }
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(WINDOW_INSET))
            .child(self.toolbar(cx))
            .children((self.tabs.len() > 1).then(|| self.tab_strip(cx)))
            .child(content)
            .child(self.status(cx))
            .children(self.pick_bar(cx));
        let menu = self.menu.as_ref().map(|menu| menu.at).map(|at| self.menu_view(at, cx));
        let overlay = self.overlay_view(window, cx);
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                view.pointer = event.position;
                if view.band.is_some() {
                    view.band_to(event.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, cx| {
                    view.pressed_item = false;
                    if view.band.take().is_some() {
                        cx.notify();
                    }
                    if std::mem::take(&mut view.resized) {
                        view.save_prefs(cx);
                    }
                }),
            )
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
            // 4 px from the window's edge, so the panes' corners follow its own.
            .p(px(WINDOW_INSET))
            .gap(px(S2))
            .text_size(px(BODY))
            .text_color(ink())
            // Smoke over the glass, so names read on any wallpaper, and
            // without glass (the plain look) on any window behind.
            .bg(smoke())
            .child(self.sidebar(cx))
            .child(main)
            .children(overlay)
            .children(menu)
    }

    // The sidebar.

    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let here = self.pane().folder.dir.clone();
        // In a list, no folder in the sidebar is where one is.
        let listed = self.pane().folder.listed();
        let recent = matches!(self.pane().folder.source, Source::Recent(_));
        let in_trash = self.pane().folder.trash();
        let head = |words: &'static str| {
            div()
                .px(px(S3))
                .pt(px(S3))
                .pb(px(S1))
                .text_size(px(CAPTION))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(quiet())
                .child(words)
        };
        let mut bar = div()
            .id("sidebar")
            .w(px(SIDEBAR))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(head("Favourites"));
        for (at, place) in self.places.clone().into_iter().enumerate() {
            let on = place.path == here && !listed;
            let name = place.name.into();
            bar = bar.child(self.place(("fav", at), place.icon, name, place.path, on, false, cx));
        }
        let pins_head = head("Pinned")
            .id("pins-head")
            .drag_over::<Dragged>(|s, _, _, _| s.text_color(ink()))
            .on_drop(cx.listener(|view, dragged: &Dragged, _, cx| {
                for path in view.drag_paths(dragged) {
                    view.pin(path, cx);
                }
            }));
        bar = bar.child(pins_head);
        if self.prefs.pins.is_empty() {
            bar = bar.child(
                div()
                    .px(px(S3))
                    .py(px(S1))
                    .text_size(px(CAPTION))
                    .text_color(quiet())
                    .child("Drop folders here"),
            );
        }
        for (at, path) in self.prefs.pins.clone().into_iter().enumerate() {
            let name = path.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
            let on = path == here && !listed;
            bar = bar.child(self.place(("pin", at), g::PIN, name.into(), path, on, true, cx));
        }
        bar = bar.child(head("Places"));
        bar = bar.child(
            self.place_row("recent", g::RECENT, "Recent".into(), recent)
                .on_click(cx.listener(|view, _, window, cx| view.recent(window, cx))),
        );
        let accent = self.accent;
        bar = bar.child(
            self.place_row("trash", g::TRASH, "Trash".into(), in_trash)
                .on_click(cx.listener(|view, _, window, cx| view.show_trash(window, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|view, event: &MouseDownEvent, _, cx| {
                        view.open_menu(MenuOn::Trash, Some(event.position), cx);
                    }),
                )
                .drag_over::<Dragged>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
                .on_drop(cx.listener(|view, dragged: &Dragged, _, cx| {
                    let paths = view.drag_paths(dragged);
                    view.start(Task::Trash(paths), None, cx);
                }))
                .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                    view.start(Task::Trash(paths.paths().to_vec()), None, cx);
                })),
        );
        bar = bar.child(head("Devices"));
        let on = here == Path::new("/") && !listed;
        bar = bar.child(self.place(
            "root",
            g::DRIVE,
            "File system".into(),
            "/".into(),
            on,
            false,
            cx,
        ));
        let drives = self.drives.iter().filter(|d| !d.system).cloned().enumerate();
        for (at, drive) in drives.collect::<Vec<_>>() {
            let name: SharedString = match (drive.label.is_empty(), drive.size) {
                (false, _) => drive.label.clone().into(),
                (true, 0) => drive.device.display().to_string().into(),
                (true, size) => format!("{} drive", size_text(size)).into(),
            };
            let id = drive.id.clone();
            match drive.mount.clone() {
                Some(mount) => {
                    let on = here == mount && !listed;
                    let row = self.place(("drive", at), g::DRIVE, name, mount, on, false, cx);
                    let task = match drive.ejectable {
                        true => Task::Eject(id),
                        false => Task::Unmount(id),
                    };
                    let away = drive.removable || drive.ejectable;
                    bar = bar.child(row.when(away, |row| {
                        row.child(button(("eject", at), g::EJECT, false).size(px(22.0)).on_click(
                            cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.start(task.clone(), None, cx)
                            }),
                        ))
                    }));
                }
                // Opened on a click, and gone to once it is.
                None => {
                    bar = bar.child(
                        self.place_row(("drive", at), g::DRIVE, name, false).opacity(0.7).on_click(
                            cx.listener(move |view, _, _, cx| {
                                view.start(Task::Mount(id.clone()), Some(super::Then::Go), cx)
                            }),
                        ),
                    );
                }
            }
        }
        bar
    }

    fn place_row(
        &self,
        id: impl Into<gpui::ElementId>,
        glyph: &'static [u8],
        name: SharedString,
        on: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(30.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(S2))
            .px(px(S3))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .text_size(px(LABEL))
            .text_color(if on { ink() } else { quiet() })
            .when(on, |b| b.bg(chosen(self.accent)))
            .hover(|b| b.bg(lit()))
            .active(|b| b.bg(pressed()))
            .child(icon(glyph, ICON_SMALL, if on { self.accent } else { quiet() }))
            .child(div().flex_1().min_w_0().truncate().child(name))
    }

    /// A place to go to, drop onto and right-click; a pin can be dragged
    /// onto another to reorder.
    #[allow(clippy::too_many_arguments)]
    fn place(
        &self,
        id: impl Into<gpui::ElementId>,
        glyph: &'static [u8],
        name: SharedString,
        path: PathBuf,
        on: bool,
        pinned: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.accent;
        let (go, menu, drop, ext) = (path.clone(), path.clone(), path.clone(), path.clone());
        let mut row = self
            .place_row(id, glyph, name, on)
            .on_click(cx.listener(move |view, _, window, cx| view.go(go.clone(), None, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.open_menu(MenuOn::Place(menu.clone(), pinned), Some(event.position), cx);
                }),
            )
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
            .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                let paths = view.drag_paths(dragged);
                view.drop_paths(paths, Some(dragged.dev), drop.clone(), None, window, cx);
            }))
            .on_drop(cx.listener(move |view, paths: &ExternalPaths, window, cx| {
                view.drop_paths(paths.paths().to_vec(), None, ext.clone(), None, window, cx);
            }));
        if pinned {
            let to = path.clone();
            row = row
                .on_drag(PinDrag(path), |pin, _, _, cx| cx.new(|_| super::DragView::pin(&pin.0)))
                .drag_over::<PinDrag>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
                .on_drop(cx.listener(move |view, pin: &PinDrag, _, cx| {
                    view.move_pin(&pin.0.clone(), &to, cx);
                }));
        }
        row
    }

    // The toolbar.

    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane();
        let (back, forward) = (pane.history.can_back(), pane.history.can_forward());
        let view = self.prefs.view;
        let split = self.tabs[self.tab].panes.len() == 2;
        let switch = |id: &'static str, glyph, this: View| {
            button(id, glyph, view == this)
                .on_click(cx.listener(move |v, _, _, cx| v.set_view(this, cx)))
        };
        let switches = div()
            .flex()
            .flex_none()
            .p(px(2.0))
            .rounded_full()
            .bg(well())
            .child(switch("grid", g::GRID, View::Grid))
            .child(switch("list", g::LIST, View::List))
            .child(switch("columns", g::COLUMNS, View::Columns));
        div()
            .h(px(40.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(S1))
            .child(
                button("back", g::BACK, false)
                    .when(!back, |b| b.opacity(0.35))
                    .on_click(cx.listener(|v, _, window, cx| v.back(window, cx))),
            )
            .child(
                button("forward", g::FORWARD, false)
                    .when(!forward, |b| b.opacity(0.35))
                    .on_click(cx.listener(|v, _, window, cx| v.forward(window, cx))),
            )
            .child(
                button("up", g::UP, false)
                    .on_click(cx.listener(|v, _, window, cx| v.up(window, cx))),
            )
            .child(self.path_bar(cx))
            .child(self.search_box(cx))
            .child(switches)
            .child(button("sort", g::SORT, false).on_click(cx.listener(
                |v, e: &ClickEvent, _, cx| {
                    let at = e.position();
                    v.open_menu(MenuOn::Sort, Some(at), cx);
                },
            )))
            .child(
                button("new-folder", g::NEW_FOLDER, false)
                    .on_click(cx.listener(|v, _, _, cx| v.new_folder(false, cx))),
            )
            .child(
                button("split", g::SPLIT, split)
                    .on_click(cx.listener(|v, _, window, cx| v.toggle_split(window, cx))),
            )
            .child(
                button("preview", g::INFO, self.prefs.preview)
                    .on_click(cx.listener(|v, _, _, cx| v.toggle_preview(cx))),
            )
    }

    /// The way here as crumbs to click or drop onto; a click beside them,
    /// or Ctrl+L, turns it into a field to type a path into, with Tab
    /// filling in folder names.
    fn path_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let accent = self.accent;
        let bar = div()
            .id("path")
            .flex_1()
            .min_w_0()
            .h(px(32.0))
            .flex()
            .items_center()
            .px(px(6.0))
            .rounded_full()
            .bg(well())
            .overflow_hidden();
        if let Some(Field::Path(line)) = &self.field {
            return bar
                .border_1()
                .border_color(accent.opacity(0.7))
                .px(px(14.0))
                .child(line_view(line, accent))
                .into_any_element();
        }
        let folder = &self.pane().folder;
        if let Some(label) = folder.label() {
            return bar.px(px(14.0)).child(label).into_any_element();
        }
        let way = segments(&folder.dir, &self.dirs.home);
        let last = way.len() - 1;
        let mut crumbs = div().flex().items_center().min_w_0().overflow_hidden();
        // A long way keeps its end in sight: the first crumbs give way.
        let skip = way.len().saturating_sub(6);
        if skip > 0 {
            crumbs = crumbs.child(div().px(px(6.0)).text_color(quiet()).child("…"));
        }
        for (at, (name, path)) in way.into_iter().enumerate().skip(skip) {
            if at > skip || skip > 0 {
                crumbs = crumbs.child(div().text_color(quiet().opacity(0.6)).child("›"));
            }
            let (go, drop) = (path.clone(), path);
            crumbs = crumbs.child(
                div()
                    .id(("way", at))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded_full()
                    .cursor_pointer()
                    .flex_none()
                    .text_size(px(13.5))
                    .text_color(if at == last { ink() } else { quiet() })
                    .hover(|b| b.bg(lit()))
                    .active(|b| b.bg(pressed()))
                    .child(name)
                    .drag_over::<Dragged>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
                    .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                        let paths = view.drag_paths(dragged);
                        view.drop_paths(paths, Some(dragged.dev), drop.clone(), None, window, cx);
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.go(go.clone(), None, window, cx)
                    })),
            );
        }
        if let Some(query) = &folder.search {
            crumbs =
                crumbs.child(div().px(px(8.0)).text_color(quiet()).child(format!("› “{query}”")));
        }
        bar.cursor_text()
            .child(crumbs)
            .child(div().flex_1().h_full())
            .on_click(cx.listener(|view, _, _, cx| view.start_path(cx)))
            .into_any_element()
    }

    fn search_box(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent;
        let folder = &self.pane().folder;
        let typing = matches!(self.field, Some(Field::Search(_)));
        let shown: AnyElement = match &self.field {
            Some(Field::Search(line)) => line_view(line, accent).flex_1().into_any_element(),
            _ => {
                let now = folder.search.clone().unwrap_or_else(|| folder.filter.clone());
                let empty = now.is_empty();
                let words = if empty { "Search".to_string() } else { now };
                div()
                    .flex_1()
                    .truncate()
                    .text_color(if empty { quiet() } else { ink() })
                    .child(words)
                    .into_any_element()
            }
        };
        let hint = if folder.searching {
            Some("searching…")
        } else if typing && folder.search.is_none() {
            Some("⏎ in subfolders")
        } else {
            None
        };
        div()
            .id("search")
            .w(px(230.0))
            .flex_none()
            .h(px(32.0))
            .flex()
            .items_center()
            .gap(px(S2))
            .px(px(S3))
            .rounded_full()
            .cursor_text()
            .bg(well())
            .when(typing, |b| b.border_1().border_color(accent.opacity(0.7)))
            .child(icon(g::FIND, ICON_SMALL, quiet()))
            .child(shown)
            .children(
                hint.map(|h| div().flex_none().text_size(px(CAPTION)).text_color(quiet()).child(h)),
            )
            .on_click(cx.listener(|view, _, _, cx| view.start_search(cx)))
    }

    fn tab_strip(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent;
        let mut strip = div().flex().flex_none().gap(px(S1)).h(px(30.0));
        for at in 0..self.tabs.len() {
            let tab = &self.tabs[at];
            let folder = &tab.panes[tab.active].folder;
            let name = if let Some(label) = folder.label() {
                label.to_string()
            } else {
                folder.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned())
            };
            let into = folder.dir.clone();
            let on = at == self.tab;
            let bg = if on { well() } else { gpui::white().opacity(0.03) };
            strip = strip.child(
                div()
                    .id(("tab", at))
                    .flex_1()
                    .min_w_0()
                    .max_w(px(220.0))
                    .flex()
                    .items_center()
                    .gap(px(S2))
                    .pl(px(S3))
                    .pr(px(S1))
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(LABEL))
                    .text_color(if on { ink() } else { quiet() })
                    .bg(bg)
                    .hover(|b| b.bg(lit()))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .id(("close-tab", at))
                            .size(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|b| b.bg(lit()))
                            .child(icon(g::CLOSE, 12.0, quiet()))
                            .on_click(cx.listener(move |v, _, window, cx| {
                                cx.stop_propagation();
                                v.close_tab(at, window, cx)
                            })),
                    )
                    .drag_over::<Dragged>(move |s, _, _, _| s.bg(accent.opacity(0.35)))
                    .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                        let paths = view.drag_paths(dragged);
                        view.drop_paths(paths, Some(dragged.dev), into.clone(), None, window, cx);
                    }))
                    .on_click(cx.listener(move |v, _, window, cx| {
                        v.tab = at;
                        v.went(window, cx);
                    })),
            );
        }
        strip.child(button("new-tab", g::PLUS, false).on_click(
            cx.listener(|v, _, window, cx| v.new_tab(v.pane().folder.dir.clone(), window, cx)),
        ))
    }

    // The status bar.

    fn status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane();
        let folder = &pane.folder;
        let mut left = super::model::count_text(folder.order.len());
        if !pane.sel.is_empty() {
            let size: u64 = folder
                .order
                .iter()
                .map(|&i| &folder.entries[i])
                .filter(|e| pane.sel.has(&e.name))
                .map(|e| e.size)
                .sum();
            left += &format!(" · {} selected", pane.sel.len());
            if size > 0 {
                left += &format!(", {}", size_text(size));
            }
        }
        if let Some(free) = pane.free {
            left += &format!(" · {} free", size_text(free));
        }
        if folder.hidden {
            left += " · hidden shown";
        }
        if !self.ahead.0.is_empty() && self.ahead.1.elapsed() < super::model::AHEAD {
            left += &format!(" · “{}”", self.ahead.0);
        }
        let mut right = div().flex_1().flex().justify_end().items_center().gap(px(S2)).min_w_0();
        if let Some(job) = self.jobs.first() {
            let (done, total) = match job.total_bytes {
                0 => (job.done_items, job.total_items),
                bytes => (job.done_bytes, bytes),
            };
            let part = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let mut words = job.task.title();
            if job.speed > 0 {
                words += &format!(" · {}/s", size_text(job.speed));
            }
            if let Some(eta) = job.eta.filter(|eta| eta.as_secs() >= 5) {
                words += &format!(" · {} left", eta_text(eta.as_secs()));
            }
            if self.jobs.len() > 1 {
                words += &format!(" (+{})", self.jobs.len() - 1);
            }
            let fill = div().h_full().w(gpui::relative(part.max(0.04))).rounded_full();
            let (id, paused) = (job.id, job.state == State::Paused);
            right = right.child(div().truncate().child(words)).child(
                div()
                    .w(px(120.0))
                    .h(px(4.0))
                    .flex_none()
                    .rounded_full()
                    .bg(faint())
                    .child(fill.bg(if paused { quiet() } else { self.accent })),
            );
            let glyph = if paused { g::PLAY } else { g::PAUSE };
            right = right.child(
                button("pause-job", glyph, false)
                    .size(px(20.0))
                    .on_click(cx.listener(move |view, _, _, _| view.engine.pause(id, !paused))),
            );
            right = right.child(
                button("cancel-job", g::CLOSE, false)
                    .size(px(20.0))
                    .on_click(cx.listener(move |view, _, _, _| view.engine.cancel(id))),
            );
        } else if let Some(trouble) = &folder.trouble {
            right = right.child(div().truncate().text_color(alarm()).child(trouble.clone()));
        } else if let Some((words, warn, at)) = &self.note
            && at.elapsed().as_secs() < 8
        {
            let note = div().truncate().when(*warn, |b| b.text_color(alarm()));
            right = right.child(note.child(words.clone()));
        } else if folder.reading {
            right = right.child("reading…");
        } else if let Some(entry) = folder.entry() {
            let words = match entry.dir {
                true => entry.shown().to_string(),
                false => format!("{}  {}", entry.shown(), entry.size_text),
            };
            right = right.child(div().truncate().child(words));
        }
        div()
            .h(px(22.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(S4))
            .px(px(S3))
            .text_size(px(CAPTION))
            .text_color(quiet())
            .child(div().flex_none().child(left))
            .child(right)
    }

    // Menus.

    pub(super) fn open_menu(
        &mut self,
        on: MenuOn,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let at = at.or(self.menu.as_ref().map(|m| m.at)).unwrap_or(self.pointer);
        self.menu = Some(Menu { at, on, hover: 0 });
        cx.notify();
    }

    fn menu_items(&self, on: &MenuOn) -> Vec<Item> {
        let pane = self.pane();
        let folder = &pane.folder;
        let fixed = folder.search.is_none() && !folder.listed();
        let path = folder.path();
        let hidden = if self.prefs.hidden { "Hide hidden files" } else { "Show hidden files" };
        let paste = Item { on: self.can_paste() && fixed, ..item("Paste", "Ctrl+V", Act::Paste) };
        let trash = folder.trash();
        let undo = |label: Option<String>, words: &str, keys, act| match label {
            Some(label) => item(format!("{words} {label}"), keys, act),
            None => Item { on: false, ..item(words.to_string(), keys, act) },
        };
        match on {
            MenuOn::Filters | MenuOn::Choice(_) => self.pick_menu_items(on),
            MenuOn::Files if trash => vec![
                item("Put back", "", Act::Restore),
                item("Delete for good", "Del", Act::Forget),
                item("Copy", "Ctrl+C", Act::Copy),
                item("Properties", "Alt+Enter", Act::Props),
            ],
            MenuOn::Empty if trash => vec![
                Item { on: !folder.entries.is_empty(), ..item("Empty trash", "", Act::EmptyTrash) },
                item("Sort by…", "", Act::SortMenu),
            ],
            MenuOn::Trash => {
                vec![item("Open", "", Act::OpenTrash), item("Empty trash", "", Act::EmptyTrash)]
            }
            MenuOn::Files => {
                let Some(entry) = folder.entry() else { return Vec::new() };
                let path = path.unwrap_or_default();
                let mut items = vec![item("Open", "Enter", Act::Open)];
                if entry.dir {
                    items.push(item("Open in new tab", "", Act::NewTab(path.clone())));
                    items.push(item("Pin to sidebar", "", Act::Pin(path)));
                } else {
                    items.push(item("Open with…", "", Act::OpenWith));
                    items.push(item("Quick Look", "Space", Act::Look));
                }
                items.push(item("Cut", "Ctrl+X", Act::Cut));
                items.push(item("Copy", "Ctrl+C", Act::Copy));
                if entry.dir {
                    items.push(paste);
                }
                items.push(Item { on: !folder.listed(), ..item("Rename", "F2", Act::Rename) });
                items.push(Item {
                    on: !folder.listed(),
                    ..item("Move to trash", "Del", Act::Trash)
                });
                items.push(item("Copy path", "Ctrl+Shift+C", Act::CopyPath));
                items.push(item("Open terminal here", "F4", Act::Terminal));
                if self.archiver {
                    if entry.kind == Kind::Archive {
                        items.push(Item { on: fixed, ..item("Extract here", "", Act::Extract) });
                    }
                    items.push(Item { on: fixed, ..item("Compress to zip", "", Act::Compress) });
                }
                items.push(item("Properties", "Alt+Enter", Act::Props));
                items
            }
            MenuOn::Empty => vec![
                Item { on: fixed, ..item("New folder", "Ctrl+Shift+N", Act::NewFolder) },
                Item { on: fixed, ..item("New file", "", Act::NewFile) },
                paste,
                undo(self.engine.undo_label(), "Undo", "Ctrl+Z", Act::Undo),
                undo(self.engine.redo_label(), "Redo", "Ctrl+Shift+Z", Act::Redo),
                item("Sort by…", "", Act::SortMenu),
                item("Grid", "Ctrl+1", Act::View(View::Grid)),
                item("List", "Ctrl+2", Act::View(View::List)),
                item("Columns", "Ctrl+3", Act::View(View::Columns)),
                item(hidden, "Ctrl+H", Act::Hidden),
                item("Open terminal here", "F4", Act::Terminal),
            ],
            MenuOn::Sort => {
                let mark = |sort: Sort, words: &str| {
                    let on = self.prefs.sort == sort;
                    let arrow = match (on, self.prefs.rev) {
                        (false, _) => "",
                        (true, false) => "  ↓",
                        (true, true) => "  ↑",
                    };
                    item(format!("{words}{arrow}"), "", Act::Sort(sort))
                };
                vec![
                    mark(Sort::Name, "Name"),
                    mark(Sort::Size, "Size"),
                    mark(Sort::Date, "Modified"),
                    mark(Sort::Kind, "Kind"),
                    item("Reverse", "", Act::Reverse),
                    item(hidden, "Ctrl+H", Act::Hidden),
                ]
            }
            MenuOn::Place(path, pinned) => vec![
                item("Open", "", Act::Open),
                item("Open in new tab", "", Act::NewTab(path.clone())),
                if *pinned {
                    item("Remove from sidebar", "", Act::Unpin(path.clone()))
                } else {
                    item("Pin to sidebar", "", Act::Pin(path.clone()))
                },
            ],
            MenuOn::OpenWith => {
                let apps = path.map(|p| self.apps_for(&p)).unwrap_or_default();
                let mut items = vec![item("‹ Back", "", Act::Back)];
                if apps.is_empty() {
                    items.push(Item {
                        on: false,
                        ..item("No app says it opens this", "", Act::Back)
                    });
                }
                for (at, app) in apps.into_iter().enumerate() {
                    items.push(item(app.name, "", Act::OpenApp(at)));
                }
                items
            }
        }
    }

    fn menu_view(&self, at: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = &self.menu else { return div().into_any_element() };
        let items = self.menu_items(&menu.on);
        let hover = menu.hover;
        let accent = self.accent;
        let mut list = div()
            .id("menu")
            .w(px(250.0))
            .p(px(S1))
            .flex()
            .flex_col()
            .rounded(px(CARD_RADIUS))
            .bg(crate::theme::card_fill())
            .border_1()
            .border_color(rule())
            .shadow_lg()
            .occlude()
            .text_size(px(LABEL))
            // Or the window's own press closes the menu before an item hears it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        for (row, it) in items.into_iter().enumerate() {
            let act = it.act.clone();
            list =
                list.child(
                    div()
                        .id(("menu-item", row))
                        .flex()
                        .items_center()
                        .px(px(S2))
                        .py(px(6.0))
                        // Its border and padding in from the menu's corners.
                        .rounded(px(nested(CARD_RADIUS, S1 + 1.0)))
                        .text_color(if it.on { ink() } else { disabled() })
                        .when(row == hover && it.on, |b| b.bg(chosen(accent)))
                        .when(it.on, |b| b.cursor_pointer().hover(|b| b.bg(lit())))
                        .child(div().flex_1().truncate().child(it.words))
                        .child(div().text_size(px(CAPTION)).text_color(quiet()).child(it.keys))
                        .when(it.on, |b| {
                            b.on_click(cx.listener(move |view, _, window, cx| {
                                view.run(act.clone(), window, cx)
                            }))
                        }),
                );
        }
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(list))
            .with_priority(1)
            .into_any_element()
    }

    pub(super) fn menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(on) = self.menu.as_ref().map(|m| m.on.clone()) else { return };
        let items = self.menu_items(&on);
        let Some(menu) = &mut self.menu else { return };
        let count = items.len().max(1);
        match key {
            "escape" => self.menu = None,
            "down" | "j" | "tab" => menu.hover = (menu.hover + 1) % count,
            "up" | "k" => menu.hover = (menu.hover + count - 1) % count,
            "enter" | "space" => {
                let hover = menu.hover;
                if let Some(it) = items.into_iter().nth(hover).filter(|it| it.on) {
                    self.run(it.act, window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.menu.as_ref().map(|m| m.on.clone());
        // Drilling into a menu keeps it where it is; everything else closes it.
        if !matches!(act, Act::OpenWith | Act::Back | Act::SortMenu) {
            self.menu = None;
        }
        match act {
            Act::Open => match on {
                Some(MenuOn::Place(path, _)) => self.go(path, None, window, cx),
                _ => self.open(window, cx),
            },
            Act::OpenWith => self.open_menu(MenuOn::OpenWith, None, cx),
            Act::Back => self.open_menu(MenuOn::Files, None, cx),
            Act::SortMenu => self.open_menu(MenuOn::Sort, None, cx),
            Act::OpenApp(at) => {
                let paths = self.pane().chosen_paths();
                let app = paths.first().and_then(|p| self.apps_for(p).into_iter().nth(at));
                if let Some(app) = app {
                    self.open_with(&app, &paths);
                }
            }
            Act::Look => self.toggle_look(cx),
            Act::NewTab(path) => self.new_tab(path, window, cx),
            Act::Cut => self.clip(true, cx),
            Act::Copy => self.clip(false, cx),
            Act::Paste => self.paste(cx),
            Act::Rename => self.start_rename(cx),
            Act::Trash => self.trash(false, cx),
            Act::Undo => self.undo(false, cx),
            Act::Redo => self.undo(true, cx),
            Act::Restore => self.restore(cx),
            Act::Forget => self.trash(true, cx),
            Act::EmptyTrash => self.empty_trash(cx),
            Act::OpenTrash => self.show_trash(window, cx),
            Act::CopyPath => self.copy_path(),
            Act::Terminal => self.terminal_here(),
            Act::Props => self.open_props(cx),
            Act::Pin(path) => self.pin(path, cx),
            Act::Unpin(path) => self.unpin(&path, cx),
            Act::NewFolder => self.new_folder(false, cx),
            Act::NewFile => self.new_folder(true, cx),
            Act::Sort(sort) => self.set_sort(sort, cx),
            Act::Reverse => self.set_sort(self.prefs.sort, cx),
            Act::Hidden => self.toggle_hidden(cx),
            Act::View(view) => self.set_view(view, cx),
            Act::Compress => self.compress(),
            Act::Extract => self.extract(),
            Act::Filter(at) => self.set_pick_filter(at, cx),
            Act::Choose(at, option) => self.set_choice(at, Some(option), cx),
        }
        cx.notify();
    }

    /// The selection into one zip beside it, by `bsdtar`, which the
    /// launcher runs; the new file shows up through the folder's watch.
    fn compress(&mut self) {
        let pane = self.pane();
        let paths = pane.chosen_paths();
        let Some(first) = paths.first() else { return };
        let stem = match paths.len() {
            1 => first.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            _ => "Archive".into(),
        };
        let names: std::collections::HashSet<&str> =
            pane.folder.entries.iter().map(|e| e.name.as_str()).collect();
        let zip = free_name(&format!("{stem}.zip"), |n| names.contains(n));
        let parts: Vec<String> =
            paths.iter().filter_map(|p| p.file_name()).map(|n| quote(Path::new(n))).collect();
        let command = format!(
            "cd {} && bsdtar -a -cf {} -- {}",
            quote(&pane.folder.dir),
            quote(Path::new(&zip)),
            parts.join(" ")
        );
        self.requests.act(jelly_core::desktop::Action::Spawn(command));
        self.say(format!("Compressing into {zip}"), false);
    }

    /// An archive into a folder of its name beside it.
    fn extract(&mut self) {
        let pane = self.pane();
        let (Some(path), Some(entry)) = (pane.folder.path(), pane.folder.entry()) else { return };
        let name = entry.shown().to_string();
        let stem = name.split('.').next().filter(|s| !s.is_empty()).unwrap_or("Extracted");
        let names: std::collections::HashSet<&str> =
            pane.folder.entries.iter().map(|e| e.name.as_str()).collect();
        let into = pane.folder.dir.join(free_name(stem, |n| names.contains(n)));
        let command =
            format!("mkdir -p {} && bsdtar -xf {} -C {}", quote(&into), quote(&path), quote(&into));
        self.requests.act(jelly_core::desktop::Action::Spawn(command));
        self.say(format!("Extracting {name}"), false);
    }

    // The rubber band.

    /// A press on the empty part of a pane: the band starts here, unless
    /// the press was on an item.
    pub(super) fn band_from(
        &mut self,
        pane: usize,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.pressed_item) || self.prefs.view == View::Columns {
            return;
        }
        self.focus_pane(pane);
        if let Some(Field::Rename(..)) = &self.field {
            self.commit_rename(cx);
        }
        self.menu = None;
        let at = self.content_point(event.position);
        let p = self.pane_mut();
        let before = if event.modifiers.control { p.sel.set() } else { Default::default() };
        if !event.modifiers.control {
            p.sel.clear();
        }
        self.band = Some(Band { from: at, to: at, before });
        cx.notify();
    }

    /// A point in the window as a point in the active pane's content.
    fn content_point(&self, at: Point<Pixels>) -> (f32, f32) {
        let state = self.pane().scroll.0.borrow();
        let handle = &state.base_handle;
        let (bounds, offset) = (handle.bounds(), handle.offset());
        (f32::from(at.x - bounds.left()), f32::from(at.y - bounds.top() - offset.y))
    }

    fn band_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let to = self.content_point(at);
        let (cols, cell) = match self.prefs.view {
            View::Grid => {
                let grid = self.grid(self.last_width);
                (grid.cols, (grid.cell_w, grid.cell_h))
            }
            _ => (1, (self.last_width.max(1.0), super::ROW)),
        };
        let count = self.count();
        let Some(band) = &mut self.band else { return };
        band.to = to;
        let hits = band_hits(band.from, band.to, cols, cell, count);
        let before = band.before.clone();
        let pane = self.pane_mut();
        let folder = &pane.folder;
        pane.sel.band(&before, &hits, |r| folder.at(r).name.as_str());
        if let Some(&last) = hits.last() {
            pane.folder.chosen = last;
        }
        cx.notify();
    }

    /// The band as drawn over the content.
    pub(super) fn band_view(&self) -> Option<AnyElement> {
        let band = self.band.as_ref()?;
        let offset = f32::from(self.pane().scroll.0.borrow().base_handle.offset().y);
        let (x0, x1) = (band.from.0.min(band.to.0), band.from.0.max(band.to.0));
        let (y0, y1) = (band.from.1.min(band.to.1) + offset, band.from.1.max(band.to.1) + offset);
        Some(
            div()
                .absolute()
                .left(px(x0))
                .top(px(y0))
                .w(px(x1 - x0))
                .h(px(y1 - y0))
                .rounded(px(4.0))
                .bg(self.accent.opacity(0.14))
                .border_1()
                .border_color(self.accent.opacity(0.6))
                .into_any_element(),
        )
    }

    /// Keeps what depends on the cursor in step: the columns beside it and
    /// the preview's text. Cheap when nothing changed.
    pub(super) fn sync(&mut self, cx: &mut Context<Self>) {
        self.sync_cut();
        let columns = self.prefs.view == View::Columns;
        let mut jobs = Vec::new();
        for pane in self.tabs[self.tab].panes.iter_mut() {
            if !columns || pane.folder.search.is_some() || pane.folder.listed() {
                continue;
            }
            let (sort, rev, hidden) = (pane.folder.sort, pane.folder.rev, pane.folder.hidden);
            if let Some(parent) = pane.folder.dir.parent()
                && pane.above.dir != parent
            {
                (pane.above.sort, pane.above.rev, pane.above.hidden) = (sort, rev, hidden);
                let keep = pane.folder.dir.file_name().map(|n| n.to_string_lossy().into_owned());
                jobs.push((pane.id, Which::Above, pane.above.go(parent.to_path_buf(), keep)));
            }
            let inside =
                pane.folder.entry().filter(|e| e.dir).map(|e| pane.folder.dir.join(&e.name));
            if let Some(inside) = inside
                && pane.inside.dir != inside
            {
                (pane.inside.sort, pane.inside.rev, pane.inside.hidden) = (sort, rev, hidden);
                jobs.push((pane.id, Which::Inside, pane.inside.go(inside, None)));
            }
        }
        for (pane, which, job) in jobs {
            self.ask(pane, which, job, cx);
        }
        if self.prefs.preview || columns || matches!(self.overlay, Some(Overlay::Look)) {
            self.peek_chosen(cx);
        }
    }
}

/// The picture of a file at a size: its thumbnail or the theme's icon if
/// there is one, else our own glyph.
pub fn picture(source: Option<PathBuf>, glyph: (&'static [u8], Hsla), size: f32) -> AnyElement {
    match source {
        Some(path) => img(path)
            .size(px(size))
            .flex_none()
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element(),
        None => div()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(icon(glyph.0, size * 0.8, glyph.1))
            .into_any_element(),
    }
}

/// A time left, roughly: "40 s", "3 min", "2 h 5 min".
fn eta_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs.div_ceil(60)),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}
