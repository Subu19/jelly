//! The folder itself: as an icon grid, a details list or columns. Each is
//! a `uniform_list`, so only the rows on screen are ever built.

use std::path::PathBuf;

use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, ExternalDragPayload, ExternalPaths,
    FileDragPaths, MouseButton, MouseDownEvent, ScrollDelta, ScrollEvent, SharedString, Stateful,
    UniformListScrollHandle, div, prelude::*, px, uniform_list,
};

use super::{
    DragView, Dragged, Field, FilesView, MenuOn, ROW, Resize, View,
    chrome::{line_view, picture},
    icons::fallback,
    model::{Entry, Folder, Kind},
};
use crate::theme::{
    CAPTION, LABEL, PANE_RADIUS, ROW_RADIUS, S1, S2, chosen, focus_ring, ink, lit, nested, quiet,
};

/// Which of a pane's lists a row is drawn for.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Main,
    Above,
    Inside,
}

impl FilesView {
    pub(super) fn pane_view(&mut self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.tabs[self.tab];
        let (split, active) = (tab.panes.len() == 2, tab.active == at);
        let pane = &tab.panes[at];
        let (id, folder) = (pane.id, &pane.folder);
        let into = folder.dir.clone();
        let fixed = folder.search.is_none() && !folder.listed();
        let accent = self.accent;
        let dev = pane.dev;
        let note = self.empty_note(folder);
        let body: AnyElement = match note {
            Some(note) => note,
            None => match self.prefs.view {
                View::Grid => self.grid_view(at, cx),
                View::List => self.list_view(at, cx),
                View::Columns => self.columns_view(at, cx),
            },
        };
        let band = active.then(|| self.band_view()).flatten();
        let ext = into.clone();
        div()
            .id(("pane", id as usize))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(PANE_RADIUS))
            .when(split && active, |b| b.border_1().border_color(accent.opacity(0.45)))
            .when(split && !active, |b| b.border_1().border_color(gpui::transparent_black()))
            .child(body)
            .children(band)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.band_from(at, event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    if std::mem::take(&mut view.pressed_item) {
                        return;
                    }
                    view.focus_pane(at);
                    view.pane_mut().sel.clear();
                    view.open_menu(MenuOn::Empty, Some(event.position), cx);
                }),
            )
            .on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| {
                if event.modifiers.control && view.prefs.view == View::Grid {
                    let up = match event.delta {
                        ScrollDelta::Pixels(d) => f32::from(d.y) > 0.0,
                        ScrollDelta::Lines(d) => d.y > 0.0,
                    };
                    view.zoom(up, cx);
                    cx.stop_propagation();
                }
            }))
            .when(fixed, |b| {
                b.on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                    let paths = view.drag_paths(dragged);
                    view.drop_paths(paths, Some(dragged.dev), into.clone(), Some(dev), window, cx);
                }))
                .on_drop(cx.listener(
                    move |view, paths: &ExternalPaths, window, cx| {
                        view.drop_paths(
                            paths.paths().to_vec(),
                            None,
                            ext.clone(),
                            Some(dev),
                            window,
                            cx,
                        );
                    },
                ))
            })
            .into_any_element()
    }

    /// Never a blank pane: reading, a problem, empty, or nothing found.
    fn empty_note(&self, folder: &Folder) -> Option<AnyElement> {
        if !folder.order.is_empty() {
            return None;
        }
        let (title, words) = if let Some(trouble) = &folder.trouble {
            ("Can't open this folder", trouble.clone())
        } else if folder.reading {
            ("", String::new())
        } else if folder.searching {
            ("Searching…", "Results show as they are found.".into())
        } else if let Some(query) = &folder.search {
            ("Nothing found", format!("No name below here holds “{query}”."))
        } else if !folder.filter.is_empty() {
            ("Nothing matches", format!("No name here holds “{}”. Esc shows all.", folder.filter))
        } else if folder.trash() {
            ("The trash is empty", "What you delete waits here until it is emptied.".into())
        } else if folder.listed() {
            ("Nothing recent", "Files you open show up here.".into())
        } else {
            ("Empty folder", "Drop files here, or make a new folder with Ctrl+Shift+N.".into())
        };
        Some(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .child(div().text_size(px(16.0)).text_color(ink()).child(title))
                .child(div().text_size(px(13.0)).text_color(quiet()).child(words))
                .into_any_element(),
        )
    }

    /// The picture for an entry at a size, asking for a thumbnail when it
    /// is a picture.
    fn entry_picture(
        &mut self,
        dir: &std::path::Path,
        entry: &Entry,
        size: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = dir.join(&entry.name);
        let source = match entry.kind {
            Kind::Image if entry.name.to_lowercase().ends_with(".svg") && size >= 32.0 => {
                Some(path)
            }
            Kind::Image if size >= 32.0 => {
                self.want_thumb(path, cx).or_else(|| self.theme_icon(dir, entry, size))
            }
            _ => self.theme_icon(dir, entry, size),
        };
        picture(source, fallback(entry.kind), size)
    }

    fn theme_icon(&self, dir: &std::path::Path, entry: &Entry, size: f32) -> Option<PathBuf> {
        let special = entry.dir.then(|| self.special(&dir.join(&entry.name))).flatten();
        self.theme.find(&entry.name, entry.dir, entry.kind, special, size > 24.0)
    }

    /// The theme's own folder pictures for the person's folders.
    fn special(&self, path: &std::path::Path) -> Option<&'static str> {
        if path == self.dirs.home {
            return Some("user-home");
        }
        let place = self.places.iter().find(|p| p.path == path)?;
        Some(place.theme)
    }

    /// What every item answers: press to select, double click to open,
    /// right click for its menu, drag to move or copy, drop onto a folder.
    fn item_events(
        &self,
        el: Stateful<Div>,
        pane: usize,
        row: usize,
        entry: &Entry,
        dir: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.accent;
        // Cut and not pasted yet: faded, as everywhere.
        let el = el.when(self.cut.contains(&dir.join(&entry.name)), |b| b.opacity(0.5));
        let pane_id = self.tabs[self.tab].panes[pane].id;
        let dragged = Dragged {
            pane: pane_id,
            name: entry.name.clone(),
            dev: self.tabs[self.tab].panes[pane].dev,
            from: dir.to_path_buf(),
        };
        let weak = cx.entity().downgrade();
        let weak2 = weak.clone();
        let into = dir.join(&entry.name);
        let (ext, folder_dev) = (into.clone(), entry.dev);
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                let held = event.modifiers;
                view.press_item(pane, row, held.control, held.shift, cx);
            }),
        )
        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
            let held = event.modifiers();
            if event.click_count() >= 2 {
                view.open(window, cx);
            } else if !held.control && !held.shift && view.pane().sel.len() > 1 {
                view.choose(row, false, false, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                view.pressed_item = true;
                view.focus_pane(pane);
                let name = view.pane().folder.at(row).name.clone();
                if !view.pane().sel.has(&name) {
                    view.choose(row, false, false, cx);
                }
                view.pane_mut().folder.chosen = row;
                view.open_menu(MenuOn::Files, Some(event.position), cx);
            }),
        )
        .on_drag(dragged, move |dragged, _, _, cx| {
            let paths = weak.upgrade().map(|v| v.read(cx).drag_paths(dragged)).unwrap_or_default();
            cx.new(|_| DragView::files(&paths))
        })
        .external_drag_payload::<Dragged>(move |dragged, _, cx| {
            let view = weak2.upgrade()?;
            let view = view.read(cx);
            let paths = view.drag_paths(dragged);
            let dirs: Vec<(PathBuf, bool)> = paths
                .into_iter()
                .map(|p| {
                    let dir = view.is_dir_shown(&p);
                    (p, dir)
                })
                .collect();
            Some(ExternalDragPayload::Files(FileDragPaths::new(dirs)))
        })
        .when(entry.dir, |el| {
            el.drag_over::<Dragged>(move |s, _, _, _| s.bg(accent.opacity(0.4)))
                .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(accent.opacity(0.4)))
                .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                    cx.stop_propagation();
                    let paths = view.drag_paths(dragged);
                    view.drop_paths(
                        paths,
                        Some(dragged.dev),
                        into.clone(),
                        Some(folder_dev),
                        window,
                        cx,
                    );
                }))
                .on_drop(cx.listener(move |view, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    view.drop_paths(
                        paths.paths().to_vec(),
                        None,
                        ext.clone(),
                        Some(folder_dev),
                        window,
                        cx,
                    );
                }))
        })
    }

    /// The name, or the field renaming it.
    fn name_view(&self, entry: &Entry, center: bool) -> AnyElement {
        if let Some(Field::Rename(name, line)) = &self.field
            && *name == entry.name
        {
            return line_view(line, self.accent)
                .px(px(S1))
                .rounded(px(nested(ROW_RADIUS, 2.0)))
                .bg(gpui::black().opacity(0.5))
                .border_1()
                .border_color(self.accent)
                .into_any_element();
        }
        let name = SharedString::from(entry.shown().to_string());
        if center {
            div().w_full().text_center().line_clamp(2).child(name).into_any_element()
        } else {
            div().flex_1().min_w_0().truncate().child(name).into_any_element()
        }
    }

    // The grid.

    fn grid_view(&mut self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let width = self.last_width;
        let grid = self.grid(width);
        let (id, count, scroll) = {
            let p = &self.tabs[self.tab].panes[pane];
            (p.id, p.folder.order.len(), p.scroll.clone())
        };
        let tab = self.tab;
        uniform_list(
            ("grid", id as usize),
            grid.rows(count),
            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                range.map(|row| view.grid_row(tab, pane, row, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&scroll)
        .flex_1()
        .into_any_element()
    }

    fn grid_row(
        &mut self,
        tab: usize,
        pane: usize,
        row: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grid = self.grid(self.last_width);
        let icon = self.prefs.icon;
        let mut line = div().flex().h(px(grid.cell_h));
        let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else {
            return line.into_any_element();
        };
        let folder_dir = p.folder.dir.clone();
        let count = p.folder.order.len();
        for item in row * grid.cols..((row + 1) * grid.cols).min(count) {
            let p = &self.tabs[tab].panes[pane];
            let entry = p.folder.at(item).clone();
            let selected = p.sel.has(&entry.name);
            let cursor = item == p.folder.chosen && self.tabs[tab].active == pane;
            let accent = self.accent;
            let picture = self.entry_picture(&folder_dir, &entry, icon, cx);
            // The keys' ring is always there, clear when not, so nothing
            // inside moves when it comes.
            let tile = focus_ring(div(), cursor && !selected, accent)
                .id(("item", item))
                .w(px(grid.cell_w - 8.0))
                .h(px(grid.cell_h - 6.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(S1))
                .pt(px(6.0))
                .px(px(2.0))
                .rounded(px(ROW_RADIUS))
                .text_size(px(CAPTION))
                .text_color(ink())
                .when(selected, |b| b.bg(chosen(accent)))
                .when(!selected, |b| b.hover(|b| b.bg(lit())))
                .child(picture)
                .child(self.name_view(&entry, true));
            let tile = self.item_events(tile, pane, item, &entry, &folder_dir, cx);
            line = line.child(
                div()
                    .w(px(grid.cell_w))
                    .h(px(grid.cell_h))
                    .flex()
                    .justify_center()
                    .pt(px(3.0))
                    .child(tile),
            );
        }
        line.into_any_element()
    }

    // The details list.

    fn list_view(&mut self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let (id, count, scroll, searching) = {
            let p = &self.tabs[self.tab].panes[pane];
            let many = p.folder.search.is_some() || p.folder.listed();
            (p.id, p.folder.order.len(), p.scroll.clone(), many)
        };
        let tab = self.tab;
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.list_head(searching, cx))
            .child(
                uniform_list(
                    ("list", id as usize),
                    count,
                    cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                        range.map(|row| view.list_row(tab, pane, row, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&scroll)
                .flex_1(),
            )
            .into_any_element()
    }

    /// Name, size, modified and kind: click one to sort by it, again to
    /// turn the order round; drag a column's left edge to size it.
    fn list_head(&mut self, within: bool, cx: &mut Context<Self>) -> AnyElement {
        use super::model::Sort;
        let (sort, rev, widths) = (self.prefs.sort, self.prefs.rev, self.prefs.widths);
        let mut head = div()
            .id("list-head")
            // A press here sorts or sizes; it never starts a rubber band.
            .on_mouse_down(MouseButton::Left, cx.listener(|view, _, _, _| view.pressed_item = true))
            .h(px(28.0))
            .flex_none()
            .flex()
            .items_center()
            .px(px(12.0))
            .text_size(px(CAPTION))
            .text_color(quiet());
        let names = [
            (Sort::Name, if within { "Name · where" } else { "Name" }),
            (Sort::Size, "Size"),
            (Sort::Date, "Modified"),
            (Sort::Kind, "Kind"),
        ];
        for (col, (by, words)) in names.into_iter().enumerate() {
            let arrow = match (sort == by, rev) {
                (false, _) => "",
                (true, false) => " ↓",
                (true, true) => " ↑",
            };
            let cell = div()
                .id(("head", col))
                .h_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|b| b.text_color(ink()))
                .when(sort == by, |b| b.text_color(ink()))
                .when(col == 0, |b| b.flex_1().min_w_0().pl(px(26.0)))
                .when(col > 0, |b| b.w(px(widths[col])).flex_none().pl(px(10.0)))
                .when(col == 1, |b| b.justify_end().pr(px(10.0)))
                .relative()
                .child(format!("{words}{arrow}"))
                .on_click(cx.listener(move |view, _, _, cx| view.set_sort(by, cx)));
            let cell = if col > 0 {
                cell.child(
                    div()
                        .id(("edge", col))
                        .absolute()
                        .left(px(-3.0))
                        .top_0()
                        .h_full()
                        .w(px(6.0))
                        .cursor_col_resize()
                        .on_drag(Resize(col), |_, _, _, cx| cx.new(|_| DragView::none()))
                        .on_click(|_, _, cx| cx.stop_propagation()),
                )
                .on_drag_move(cx.listener(
                    move |view, event: &DragMoveEvent<Resize>, _, cx| {
                        if event.drag(cx).0 == col {
                            let width = f32::from(event.bounds.right() - event.event.position.x);
                            view.prefs.widths[col] = width.clamp(60.0, 400.0);
                            view.resized = true;
                            cx.notify();
                        }
                    },
                ))
            } else {
                cell
            };
            head = head.child(cell);
        }
        head.into_any_element()
    }

    fn list_row(
        &mut self,
        tab: usize,
        pane: usize,
        row: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else {
            return div().into_any_element();
        };
        let dir = p.folder.dir.clone();
        let entry = p.folder.at(row).clone();
        let selected = p.sel.has(&entry.name);
        let cursor = row == p.folder.chosen && self.tabs[tab].active == pane;
        let widths = self.prefs.widths;
        let accent = self.accent;
        let many = p.folder.search.is_some() || p.folder.listed();
        let picture = self.entry_picture(&dir, &entry, 18.0, cx);
        let small = |w: f32| {
            div()
                .w(px(w))
                .flex_none()
                .pl(px(10.0))
                .truncate()
                .text_size(px(CAPTION))
                .text_color(quiet())
        };
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(picture)
            .child(self.name_view(&entry, false))
            .children(entry.within().filter(|_| many).map(|w| {
                div()
                    .flex_none()
                    .max_w(px(220.0))
                    .truncate()
                    .text_size(px(CAPTION))
                    .text_color(quiet())
                    .child(SharedString::from(w.to_string()))
            }));
        // Under the head's words: 12 px, of which the ring takes 2.
        let el = focus_ring(div(), cursor && !selected, accent)
            .id(("row", row))
            .h(px(ROW))
            .flex()
            .items_center()
            .px(px(10.0))
            .rounded(px(ROW_RADIUS))
            .text_color(ink())
            .when(selected, |b| b.bg(chosen(accent)))
            .when(!selected && row % 2 == 1, |b| b.bg(gpui::white().opacity(0.02)))
            .when(!selected, |b| b.hover(|b| b.bg(lit())))
            .child(name)
            .child(
                small(widths[1]).flex().justify_end().pr(px(10.0)).child(entry.size_text.clone()),
            )
            .child(small(widths[2]).child(entry.date_text.clone()))
            .child(small(widths[3]).child(entry.kind_text.clone()));
        self.item_events(el, pane, row, &entry, &dir, cx).into_any_element()
    }

    // Columns: the folder above, this one, and what is chosen in it, like
    // yazi or Finder's columns.

    fn columns_view(&mut self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.tabs[self.tab].panes[pane];
        let (id, scroll, above_scroll) = (p.id, p.scroll.clone(), p.above_scroll.clone());
        let chosen_dir = p.folder.entry().is_some_and(|e| e.dir);
        let above = !p.above.dir.as_os_str().is_empty() && p.folder.dir.parent().is_some();
        let column = |el: AnyElement| {
            div().flex_1().min_w_0().h_full().flex().flex_col().rounded(px(PANE_RADIUS)).child(el)
        };
        let mut row = div().flex_1().min_h_0().flex().gap(px(S1));
        if above {
            row = row.child(
                column(self.column(pane, Part::Above, id, above_scroll, cx))
                    .bg(gpui::black().opacity(0.12)),
            );
        }
        row = row.child(column(self.column(pane, Part::Main, id, scroll, cx)));
        let last = if chosen_dir {
            let handle = UniformListScrollHandle::new();
            self.column(pane, Part::Inside, id, handle, cx)
        } else {
            self.preview_pane(0.0, cx)
        };
        row.child(column(last).bg(gpui::black().opacity(0.12))).into_any_element()
    }

    fn column(
        &mut self,
        pane: usize,
        part: Part,
        id: u64,
        scroll: UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.tabs[self.tab].panes[pane];
        let folder = match part {
            Part::Main => &p.folder,
            Part::Above => &p.above,
            Part::Inside => &p.inside,
        };
        if folder.order.is_empty() {
            let words = if folder.reading {
                ""
            } else if folder.trouble.is_some() {
                "Can't open"
            } else {
                "Empty"
            };
            return div()
                .p(px(14.0))
                .text_color(quiet())
                .text_size(px(LABEL))
                .child(words)
                .into_any_element();
        }
        let tab = self.tab;
        let name = match part {
            Part::Main => "col-main",
            Part::Above => "col-above",
            Part::Inside => "col-inside",
        };
        uniform_list(
            (name, id as usize),
            folder.order.len(),
            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                range.map(|row| view.column_row(tab, pane, part, row, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&scroll)
        .flex_1()
        .p(px(4.0))
        .into_any_element()
    }

    fn column_row(
        &mut self,
        tab: usize,
        pane: usize,
        part: Part,
        row: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if part == Part::Main {
            return self.list_row_compact(tab, pane, row, cx);
        }
        let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else {
            return div().into_any_element();
        };
        let folder = if part == Part::Above { &p.above } else { &p.inside };
        let (dir, entry) = (folder.dir.clone(), folder.at(row).clone());
        let here = part == Part::Above && row == folder.chosen;
        let accent = self.accent;
        let picture = self.entry_picture(&dir, &entry, 16.0, cx);
        let path = dir.join(&entry.name);
        let (is_dir, parent) = (entry.dir, dir.clone());
        let name = entry.name.clone();
        div()
            .id((if part == Part::Above { "above" } else { "inside" }, row))
            .h(px(ROW - 2.0))
            .flex()
            .items_center()
            .gap(px(S2))
            .px(px(10.0))
            .rounded(px(ROW_RADIUS))
            .text_size(px(LABEL))
            .text_color(if here { ink() } else { quiet() })
            .when(here, |b| b.bg(chosen(accent)))
            .hover(|b| b.bg(lit()))
            .cursor_pointer()
            .child(picture)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(entry.shown().to_string())),
            )
            .when(is_dir, |b| {
                b.child(crate::theme::icon(super::icons::glyph::FORWARD, 12.0, quiet()))
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|view, _, _, _| view.pressed_item = true))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.focus_pane(pane);
                match (part, is_dir) {
                    (Part::Above, true) => view.go(path.clone(), None, window, cx),
                    (Part::Above, false) => view.go(parent.clone(), Some(name.clone()), window, cx),
                    (_, true) => view.go(path.clone(), None, window, cx),
                    (_, false) => {
                        let parent = parent.clone();
                        view.go(parent, Some(name.clone()), window, cx);
                    }
                }
            }))
            .into_any_element()
    }

    /// The middle column: the same rows as the list, without the details.
    fn list_row_compact(
        &mut self,
        tab: usize,
        pane: usize,
        row: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else {
            return div().into_any_element();
        };
        let dir = p.folder.dir.clone();
        let entry = p.folder.at(row).clone();
        let selected = p.sel.has(&entry.name);
        let cursor = row == p.folder.chosen && self.tabs[tab].active == pane;
        let accent = self.accent;
        let picture = self.entry_picture(&dir, &entry, 16.0, cx);
        let el = focus_ring(div(), cursor && !selected, accent)
            .id(("row", row))
            .h(px(ROW - 2.0))
            .flex()
            .items_center()
            .gap(px(S2))
            .px(px(S2))
            .rounded(px(ROW_RADIUS))
            .text_size(px(LABEL))
            .when(selected, |b| b.bg(chosen(accent)))
            .when(!selected, |b| b.hover(|b| b.bg(lit())))
            .child(picture)
            .child(self.name_view(&entry, false))
            .when(entry.dir, |b| {
                b.child(crate::theme::icon(super::icons::glyph::FORWARD, 12.0, quiet()))
            });
        self.item_events(el, pane, row, &entry, &dir, cx).into_any_element()
    }

    /// What a drag carries: the selection, if the dragged item is in it,
    /// else that item alone.
    pub(super) fn drag_paths(&self, dragged: &Dragged) -> Vec<PathBuf> {
        let pane = self.tabs.iter().flat_map(|t| t.panes.iter()).find(|p| p.id == dragged.pane);
        match pane {
            Some(p) if p.folder.dir == dragged.from && p.sel.has(&dragged.name) => p.chosen_paths(),
            _ => vec![dragged.from.join(&dragged.name)],
        }
    }
}
