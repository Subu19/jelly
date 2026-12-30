//! The folder itself: as an icon grid (in date groups when sorted by
//! date), a details list or columns. Each builds only the lines on screen:
//! the grid is a `list` of rows and headings, the others `uniform_list`s.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, ExternalDragPayload, ExternalPaths,
    FileDragPaths, FontWeight, MouseButton, MouseDownEvent, ScrollDelta, ScrollEvent, SharedString,
    Stateful, UniformListScrollHandle, Window, div, list, prelude::*, px, uniform_list,
};

use super::{
    DragView, Dragged, Field, FilesView, HEAD, MenuOn, ROW, Resize, View,
    chrome::line_view,
    icons::{file_art, glyph as g},
    model::{
        Entry, Folder, Kind, Narrow, Shelf, Shelves, columns_fit, columns_shown, count_text,
        day_word,
    },
    preview::DragCard,
};
use crate::{
    theme::{
        self, BODY, CAPTION, CARD_RADIUS, HERO, LABEL, ROW_HIGHLIGHT_RADIUS, S1, S2, S3, chosen,
        ink, quiet, sp, tx,
    },
    ui,
};

/// Which of a pane's lists a row is drawn for.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Main,
    Above,
    Inside,
}

/// How long a drag rests on a folder before it opens.
const SPRING: Duration = Duration::from_millis(700);

/// A drag resting on a folder, and the one-shot that will open it. Dropped,
/// and its timer with it, when the drag leaves or drops.
pub(super) struct Hover {
    into: PathBuf,
    /// The pane it opens in.
    pane: usize,
    _open: gpui::Task<()>,
}

/// Whether the keys' ring is on an item: the keys have moved the place
/// since the last click, the item is where it is, and its tint does not
/// already say so.
fn ringed(keyed: bool, cursor: bool, selected: bool, many: bool) -> bool {
    keyed && cursor && (!selected || many)
}

/// How a file's row is pressed: a flush jelly over its tint, ringed
/// where the keys are, unless it is the one thing selected, which its tint
/// tells already.
fn lit_face(
    id: impl Into<gpui::ElementId>,
    entry: &Entry,
    corner: ui::Corner,
    selected: bool,
    ring: bool,
    face: Div,
) -> AnyElement {
    ui::Pressable::flush(id, SharedString::from(entry.shown().to_string()))
        .option()
        .corner(corner)
        .chosen(selected)
        .unraised()
        .focused(ring)
        .child(face)
        .into_any_element()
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
        let note = self.empty_note(folder, cx);
        let storage = self.storage.as_ref().is_some_and(|s| s.pane == id);
        let body: AnyElement = match note {
            _ if storage => self.storage_view(cx),
            Some(note) => note,
            None => match self.prefs.view {
                View::Grid => self.grid_view(at, active, cx),
                View::List => self.list_view(at, active, cx),
                View::Columns => self.columns_view(at, cx),
            },
        };
        let ext = into.clone();
        let pane = div()
            .id(("pane", id as usize))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(CARD_RADIUS))
            .when(split && active, |b| b.border_1().border_color(theme::split_edge(accent)))
            .when(split && !active, |b| b.border_1().border_color(gpui::transparent_black()))
            .child(body);
        // The storage page is not the folder under it: nothing lands there.
        if storage {
            // A click focuses its half first, so a row opens in it.
            return pane
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, _| view.focus_pane(at)),
                )
                .into_any_element();
        }
        pane.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                view.band_from(at, event, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                if std::mem::take(&mut view.pressed_item) {
                    return;
                }
                view.focus_pane(at);
                view.pane_mut().sel.clear();
                view.open_menu(MenuOn::Empty, Some(ui::Hang::At(event.position)), window, cx);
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
            let hint = into.clone();
            b.drag_over::<Dragged>(move |s, dragged, window, _| {
                dragged.over(&hint, Some(dev), window);
                s
            })
            .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                let paths = view.drag_paths(dragged);
                view.drop_paths(paths, Some(dragged.dev), into.clone(), Some(dev), window, cx);
            }))
            .on_drop(cx.listener(move |view, paths: &ExternalPaths, window, cx| {
                view.drop_paths(paths.paths().to_vec(), None, ext.clone(), Some(dev), window, cx);
            }))
        })
        .into_any_element()
    }

    /// A drag of files is over the folder `into`: after a moment it opens
    /// in `pane`, so the drag can go on inside.
    pub(super) fn hold_over(
        &mut self,
        into: &Path,
        pane: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.files_drag {
            return;
        }
        self.hovered = true;
        if self.hover.as_ref().is_some_and(|h| h.into == into) {
            return;
        }
        let Some(shown) = self.tabs[self.tab].panes.get(pane).map(|p| &p.folder) else { return };
        // Not where the drag already is, nor into what it carries.
        let there = !shown.listed() && shown.search.is_none() && shown.dir == into;
        if there || self.carried.iter().any(|held| into.starts_with(held)) {
            if self.hover.take().is_some() {
                cx.notify();
            }
            return;
        }
        let into = into.to_path_buf();
        let open = cx.spawn_in(window, async move |view, cx| {
            // cost: a one-shot deadline, only while a drag rests on a folder;
            // dropped as it leaves or drops.
            cx.background_executor().timer(SPRING).await;
            let _ = view.update_in(cx, |view, window, cx| view.spring_open(window, cx));
        });
        self.hover = Some(Hover { into, pane, _open: open });
        cx.notify();
    }

    fn spring_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hover) = self.hover.take() else { return };
        // Gone from the window, the drag is no longer ours.
        if cx.has_active_drag() {
            self.focus_pane(hover.pane);
            self.go(hover.into, None, window, cx);
        }
        cx.notify();
    }

    /// Whether this folder is about to open under a drag.
    pub(super) fn springing(&self, into: &Path) -> bool {
        self.hover.as_ref().is_some_and(|h| h.into == into)
    }

    /// Never a blank pane: reading, a problem, empty, or nothing found,
    /// each saying what to do.
    fn empty_note(&self, folder: &Folder, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !folder.order.is_empty() {
            return None;
        }
        use theme::{HONEY, SKY, SLATE};
        // The folder that is empty, or one saying what is not there.
        let own = || self.wears(&folder.dir);
        let (art, title, words) = if let Some(trouble) = &folder.trouble {
            ((SLATE, None), "Can't open this folder".to_string(), trouble.clone())
        } else if folder.reading {
            return Some(div().flex_1().into_any_element());
        } else if folder.narrowed > 0 {
            let hidden = match folder.narrowed {
                1 => "1 item is".to_string(),
                n => format!("{n} items are"),
            };
            (
                (SKY, Some(g::FIND)),
                format!("Hidden by {}", folder.narrow.words()),
                format!("{hidden} left out. Show any kind and any time to see everything."),
            )
        } else if folder.searching {
            (
                (SKY, Some(g::FIND)),
                "Searching…".into(),
                "What is found shows here as it is found.".into(),
            )
        } else if let Some(query) = &folder.search {
            (
                (SKY, Some(g::FIND)),
                format!("No results for “{query}”"),
                "Check the spelling, or search from a folder further up.".into(),
            )
        } else if !folder.filter.is_empty() {
            (
                (SKY, Some(g::FIND)),
                format!("Nothing here is called “{}”", folder.filter),
                "Press Enter to look in the folders inside too, or Esc to see everything.".into(),
            )
        } else if folder.trash() {
            (
                (SLATE, Some(g::TRASH)),
                "The trash is empty".into(),
                "What you delete waits here until you empty it.".into(),
            )
        } else if folder.listed() {
            (
                (HONEY, Some(g::RECENT)),
                "Nothing recent yet".into(),
                "Files you open show up here.".into(),
            )
        } else {
            (
                own(),
                "This folder is empty".into(),
                "Drop files here, or make a new folder with Ctrl+Shift+N.".into(),
            )
        };
        let widen =
            (folder.narrowed > 0 && !folder.reading && folder.trouble.is_none()).then(|| {
                let all = ui::Button::new("show-everything", "Show everything");
                div().mt(sp(S2)).child(
                    all.on_click(cx.listener(|view, _, _, cx| view.narrow(Narrow::default(), cx))),
                )
            });
        Some(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(sp(S2))
                .pb(px(40.0))
                .child(ui::folder_art(112.0, art.0, Vec::new(), art.1))
                .child(
                    div()
                        .text_size(tx(HERO))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink())
                        .child(title),
                )
                .child(
                    div()
                        .max_w(px(440.0))
                        .text_center()
                        .text_size(tx(LABEL))
                        .text_color(quiet())
                        .child(words),
                )
                .children(widen)
                .into_any_element(),
        )
    }

    /// The picture for an entry at a size: Jelly's folder in its colour,
    /// the picture itself for a picture, else a sheet in its kind's colour.
    pub(super) fn entry_art(
        &mut self,
        dir: &Path,
        entry: &Entry,
        size: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = entry.path_in(&dir);
        if entry.dir {
            let (colour, glyph) = self.wears(&path);
            // Small, one glyph says it: nothing is read for what is not seen.
            let inside = match size >= jelly_ui::art::SMALL {
                true => self.inside(&path, cx),
                false => Vec::new(),
            };
            return ui::folder_art(size, colour, inside, glyph).into_any_element();
        }
        let media = crate::fileops::thumbs::media(&entry.name);
        let source = match entry.kind {
            _ if size < 32.0 => None,
            Kind::Image if entry.name.to_lowercase().ends_with(".svg") => Some(path),
            Kind::Image => self.want_thumb(path, cx),
            _ if media.is_some() => self.want_thumb(path, cx),
            _ => None,
        };
        match source {
            Some(source) => div()
                .flex_none()
                .size(px(size))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    ui::picture(source)
                        .w(px(size))
                        .h(px(size * 0.82))
                        .object_fit(gpui::ObjectFit::Contain)
                        .rounded(px((size * 0.07).max(3.0))),
                )
                .into_any_element(),
            None => file_art(size, entry.shown(), entry.kind).into_any_element(),
        }
    }

    /// What every item answers: press to select, double click to open,
    /// right click for its menu, drag to move or copy, drop onto a folder.
    fn item_events(
        &self,
        el: Stateful<Div>,
        pane: usize,
        row: usize,
        entry: &Entry,
        dir: &Path,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.accent;
        // Cut and not pasted yet: faded, as everywhere.
        let el = el.when(self.cut.contains(&entry.path_in(&dir)), |b| b.opacity(0.5));
        let pane_id = self.tabs[self.tab].panes[pane].id;
        let dragged = Dragged {
            pane: pane_id,
            name: entry.name.clone(),
            path: entry.path_in(dir),
            dev: self.tabs[self.tab].panes[pane].dev,
            from: dir.to_path_buf(),
        };
        let weak = cx.entity().downgrade();
        let (weak2, weak3) = (weak.clone(), weak.clone());
        let into = entry.path_in(&dir);
        let (ext, folder_dev, over) = (into.clone(), entry.dev, into.clone());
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
            cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                view.pressed_item = true;
                view.focus_pane(pane);
                let name = view.pane().folder.at(row).name.clone();
                if !view.pane().sel.has(&name) {
                    view.choose(row, false, false, cx);
                }
                view.pane_mut().folder.chosen = row;
                view.open_menu(MenuOn::Files, Some(ui::Hang::At(event.position)), window, cx);
            }),
        )
        .on_drag(dragged, move |dragged, held, _, cx| {
            // What it carries is settled now, before any folder springs open.
            let _ = weak3.update(cx, |view, _| {
                view.carried.clear();
                view.carried = view.drag_paths(dragged);
            });
            let view = weak.upgrade();
            let view = view.as_ref().map(|v| v.read(cx));
            let paths = view.map(|v| v.drag_paths(dragged)).unwrap_or_default();
            let drag = DragView::stack(
                &paths,
                |path| {
                    let dir = view.is_some_and(|v| v.is_dir_shown(path));
                    let thumb = view.and_then(|v| match v.thumbs.get(path) {
                        Some(super::Thumb::Ready(thumb)) => Some(thumb.clone()),
                        _ => None,
                    });
                    let wears = view.map_or((theme::SKY, None), |v| v.wears(path));
                    DragCard::of(path, dir, thumb, wears)
                },
                held,
            );
            cx.new(|_| drag)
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
            let hint = into.clone();
            el.on_mouse_move(
                cx.listener(move |view, _, window, cx| view.hold_over(&over, pane, window, cx)),
            )
            .drag_over::<Dragged>(move |s, dragged, window, _| {
                dragged.over(&hint, Some(folder_dev), window);
                s.bg(theme::drop_tint_item(accent))
            })
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(theme::drop_tint_item(accent)))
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

    /// The name, or the field renaming it. Under an icon it takes two
    /// lines and then gives way at the end, never in the middle.
    fn name_view(&self, entry: &Entry, center: bool) -> AnyElement {
        if let Some(Field::Rename(real, line)) = &self.field
            && *real == entry.real
        {
            return line_view(line)
                .px(sp(S1))
                .rounded(px(theme::NAME_RADIUS))
                .bg(theme::card_fill())
                .border_1()
                .border_color(self.accent)
                .into_any_element();
        }
        let name = SharedString::from(entry.shown().to_string());
        if center {
            // As wide as its words, so the pill behind it hugs them.
            div()
                .max_w_full()
                .text_center()
                .line_height(px(17.0))
                .line_clamp(2)
                .text_ellipsis()
                .child(name)
                .into_any_element()
        } else {
            div().flex_1().min_w_0().truncate().child(name).into_any_element()
        }
    }

    // The grid.

    fn grid_view(&mut self, pane: usize, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.tabs[self.tab].panes[pane];
        let shelves = self.shelves(p);
        self.sync_shelf(p, &shelves);
        let state = p.shelf.clone();
        let band = active.then(|| self.band_view(self.shelf_scrolled(p, &shelves))).flatten();
        let tab = self.tab;
        let lines = cx.processor(move |view, line: usize, _, cx| {
            view.grid_line(tab, pane, &shelves, line, cx)
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list(state, lines).size_full())
            .children(band)
            .into_any_element()
    }

    fn grid_line(
        &mut self,
        tab: usize,
        pane: usize,
        shelves: &Shelves,
        line: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grid = self.grid(self.last_width);
        let (start, end) = match shelves.lines.get(line) {
            Some(&Shelf::Row { start, end }) => (start, end),
            Some(&Shelf::Head { first, count }) => return self.heading(tab, pane, first, count),
            None => return div().into_any_element(),
        };
        let icon = self.prefs.icon;
        let mut row = div().flex().h(px(grid.cell_h));
        for item in start..end {
            let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else { break };
            let dir = p.folder.dir.clone();
            let entry = p.folder.at(item).clone();
            let selected = p.sel.has(&entry.name);
            let cursor = item == p.folder.chosen && self.tabs[tab].active == pane;
            let ring = ringed(self.keyed, cursor, selected, p.sel.len() > 1)
                || self.springing(&entry.path_in(&dir));
            let renaming =
                matches!(&self.field, Some(Field::Rename(real, _)) if *real == entry.real);
            let picture = self.entry_art(&dir, &entry, icon, cx);
            let caption = self.caption(&dir, &entry, cx);
            // Selected: a quiet plate behind the picture and the accent
            // behind the name alone. Hovered: the plate, fainter.
            let plate = div()
                .flex_none()
                .size(px(icon + 12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(CARD_RADIUS))
                .map(|b| match selected {
                    true => b.bg(theme::lit()),
                    false => b.group_hover("tile", |s| s.bg(theme::lit().opacity(0.5))),
                })
                .child(picture);
            let pill = selected && !renaming;
            let name = div()
                .max_w_full()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(theme::NAME_RADIUS))
                .when(pill, |b| b.bg(self.accent).text_color(theme::on_accent()))
                .when(renaming, |b| b.w_full())
                .child(self.name_view(&entry, true));
            let shown = SharedString::from(entry.shown().to_string());
            let tile = div()
                .id(("item", item))
                .group("tile")
                .role(gpui::Role::ListBoxOption)
                .aria_label(shown)
                .aria_selected(selected)
                .w(px(grid.cell_w - 12.0))
                .h(px(grid.cell_h - 6.0))
                .flex()
                .flex_col()
                .items_center()
                .pt(sp(S1))
                .rounded(px(CARD_RADIUS))
                .text_size(tx(LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink())
                .child(ui::Group::new(ui::Corner::Card).focused(ring).child(plate))
                .child(div().mt(px(3.0)).w_full().flex().justify_center().child(name))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .truncate()
                        .text_size(tx(CAPTION))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(quiet())
                        .child(caption),
                );
            let tile = self.item_events(tile, pane, item, &entry, &dir, cx);
            row = row.child(
                div()
                    .w(px(grid.cell_w))
                    .h(px(grid.cell_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(tile),
            );
        }
        row.into_any_element()
    }

    /// A date group's heading: its name large, how many it holds beside it.
    fn heading(&self, tab: usize, pane: usize, first: usize, count: usize) -> AnyElement {
        let Some(p) = self.tabs.get(tab).and_then(|t| t.panes.get(pane)) else {
            return div().into_any_element();
        };
        let year = chrono::Datelike::year(&chrono::Local::now());
        let words = day_word(p.folder.at(first).day, year);
        div()
            .h(px(HEAD))
            .flex()
            .items_end()
            .gap(px(10.0))
            .px(sp(S2))
            .pb(sp(S3))
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink())
                    .child(words),
            )
            .child(
                div()
                    .pb(px(1.0))
                    .text_size(tx(CAPTION))
                    .text_color(quiet())
                    .child(count_text(count)),
            )
            .into_any_element()
    }

    /// The quiet line under an item: what a folder holds, a file's size.
    fn caption(&mut self, dir: &Path, entry: &Entry, cx: &mut Context<Self>) -> SharedString {
        if !entry.dir {
            return entry.size_text.clone();
        }
        let count = self.want_holds(&entry.path_in(&dir), false, cx).count;
        count.map(count_text).unwrap_or_default().into()
    }

    // The details list.

    fn list_view(&mut self, pane: usize, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let (id, count, scroll, searching) = {
            let p = &self.tabs[self.tab].panes[pane];
            let many = p.folder.search.is_some() || p.folder.listed();
            (p.id, p.folder.order.len(), p.scroll.clone(), many)
        };
        let scrolled = -f32::from(scroll.0.borrow().base_handle.offset().y);
        let band = active.then(|| self.band_view(scrolled)).flatten();
        let tab = self.tab;
        let list = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(sp(S1))
            .child(self.list_head(searching, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        uniform_list(
                            ("list", id as usize),
                            count,
                            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|row| view.list_row(tab, pane, row, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&scroll)
                        .flex_1()
                        // Room for the keys' ring round a row.
                        .px(px(3.0))
                        .pt(px(3.0)),
                    )
                    .children(band),
            );
        ui::Card::new().fill().child(list).into_any_element()
    }

    /// Name, kind, size and modified: click one to sort by it, again to
    /// turn the order round; drag a column's left edge to size it.
    fn list_head(&mut self, within: bool, cx: &mut Context<Self>) -> AnyElement {
        use super::model::Sort;
        let (sort, rev, widths) = (self.prefs.sort, self.prefs.rev, self.prefs.widths);
        let mut head = div()
            .id("list-head")
            // A press here sorts or sizes; it never starts a rubber band.
            .on_mouse_down(MouseButton::Left, cx.listener(|view, _, _, _| view.pressed_item = true))
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .px(sp(S3))
            .mb(px(2.0))
            .border_b_1()
            .border_color(theme::rule())
            .text_size(tx(CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(quiet());
        // Each column with the width it keeps in the settings.
        let names = [
            (0, Sort::Name, if within { "Name · where" } else { "Name" }),
            (3, Sort::Kind, "Kind"),
            (1, Sort::Size, "Size"),
            (2, Sort::Date, "Modified"),
        ];
        let shown = self.columns_shown();
        for (col, by, words) in names.into_iter().filter(|(col, ..)| shown[*col]) {
            let arrow = match (sort == by, rev) {
                (false, _) => "",
                (true, false) => " ↓",
                (true, true) => " ↑",
            };
            let face = div()
                .h(px(theme::SMALL))
                .flex()
                .items_center()
                .when(col == 0, |b| b.pl(px(30.0)))
                .when(col > 0, |b| b.pl(px(10.0)))
                .when(col == 1, |b| b.justify_end().pr(px(10.0)))
                .child(format!("{words}{arrow}"));
            // one-off: a column's heading, as wide as its column.
            let press = ui::Pressable::flush(("head", col), words)
                .on_click(cx.listener(move |view, _, _, cx| view.set_sort(by, cx)))
                .child(face);
            let cell = div()
                .relative()
                .h_full()
                .flex()
                .flex_col()
                .justify_center()
                .when(sort == by, |b| b.text_color(ink()))
                .when(col == 0, |b| b.flex_1().min_w_0())
                .when(col > 0, |b| b.w(px(widths[col])).flex_none())
                .child(press);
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
        let ring = ringed(self.keyed, cursor, selected, p.sel.len() > 1)
            || self.springing(&entry.path_in(&dir));
        let widths = self.prefs.widths;
        let shown = self.columns_shown();
        let accent = self.accent;
        let many = p.folder.search.is_some() || p.folder.listed();
        let picture = self.entry_art(&dir, &entry, 22.0, cx);
        let size = self.caption(&dir, &entry, cx);
        let small = |w: f32| {
            div()
                .w(px(w))
                .flex_none()
                .pl(px(10.0))
                .truncate()
                .text_size(tx(CAPTION))
                .text_color(quiet())
        };
        let name = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(sp(S2))
            .child(picture)
            .child(self.name_view(&entry, false))
            .children(entry.within().filter(|_| many).map(|w| {
                div()
                    .flex_none()
                    .max_w(px(220.0))
                    .truncate()
                    .text_size(tx(CAPTION))
                    .text_color(quiet())
                    .child(SharedString::from(w.to_string()))
            }));
        let face = div()
            .relative()
            .w_full()
            .h(px(ROW))
            .flex()
            .items_center()
            .px(sp(S2))
            .text_size(tx(BODY))
            .text_color(ink())
            .child(name)
            .when(shown[3], |b| b.child(small(widths[3]).child(entry.kind_text.clone())))
            .when(shown[1], |b| {
                b.child(small(widths[1]).flex().justify_end().pr(px(10.0)).child(size))
            })
            .when(shown[2], |b| b.child(small(widths[2]).child(entry.date_text.clone())));
        let el = div()
            .id(("row", row))
            .w_full()
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .when(selected, |b| b.bg(chosen(accent)))
            // one-off: a file's row, which drags and takes drops.
            .child(lit_face(("row", row), &entry, ui::Corner::Row, selected, ring, face));
        self.item_events(el, pane, row, &entry, &dir, cx).into_any_element()
    }

    // Columns: the folder above, this one, and what is chosen in it, like
    // yazi or Finder's columns.

    fn columns_view(&mut self, pane: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.tabs[self.tab].panes[pane];
        let (id, scroll, above_scroll) = (p.id, p.scroll.clone(), p.above_scroll.clone());
        let chosen_dir = p.folder.entry().is_some_and(|e| e.dir);
        let (room_above, room_beside) = columns_fit(self.last_width);
        let above =
            room_above && !p.above.dir.as_os_str().is_empty() && p.folder.dir.parent().is_some();
        let column = |el: AnyElement| {
            let card = ui::Card::new().fill().child(el);
            div().flex_1().min_w_0().h_full().flex().flex_col().child(card)
        };
        let mut row = div().flex_1().min_h_0().flex().gap(sp(S2));
        if above {
            row = row.child(column(self.column(pane, Part::Above, id, above_scroll, cx)));
        }
        row = row.child(column(self.column(pane, Part::Main, id, scroll, cx)));
        if !room_beside {
            return row.into_any_element();
        }
        let last = if chosen_dir {
            let handle = UniformListScrollHandle::new();
            self.column(pane, Part::Inside, id, handle, cx)
        } else {
            self.preview_pane(0.0, cx)
        };
        row.child(column(last)).into_any_element()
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
                "Can't open this folder"
            } else {
                "Nothing in here"
            };
            return div()
                .p(px(14.0))
                .text_color(quiet())
                .text_size(tx(LABEL))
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
        .p(sp(S1))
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
        let picture = self.entry_art(&dir, &entry, 18.0, cx);
        let path = entry.path_in(&dir);
        let (is_dir, parent) = (entry.dir, dir.clone());
        let name = entry.name.clone();
        let id = (if part == Part::Above { "above" } else { "inside" }, row);
        let face = div()
            .relative()
            .w_full()
            .h(px(ROW - 4.0))
            .flex()
            .items_center()
            .gap(sp(S2))
            .px(sp(S2))
            .text_size(tx(LABEL))
            .text_color(if here { ink() } else { quiet() })
            .child(picture)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(entry.shown().to_string())),
            )
            .when(is_dir, |b| b.child(theme::icon(g::FORWARD, 12.0, quiet())));
        let (over, springing) = (path.clone(), self.springing(&path));
        // one-off: a folder or file in a column beside the one in use.
        let press = ui::Pressable::flush(id, SharedString::from(entry.shown().to_string()))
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
            .focused(springing)
            .child(face);
        div()
            .w_full()
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .when(here, |b| b.bg(chosen(accent)))
            .when(is_dir, |b| {
                b.on_mouse_move(
                    cx.listener(move |view, _, window, cx| view.hold_over(&over, pane, window, cx)),
                )
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|view, _, _, _| view.pressed_item = true))
            .child(press)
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
        let ring = ringed(self.keyed, cursor, selected, p.sel.len() > 1)
            || self.springing(&entry.path_in(&dir));
        let accent = self.accent;
        let picture = self.entry_art(&dir, &entry, 18.0, cx);
        let face = div()
            .relative()
            .w_full()
            .h(px(ROW - 4.0))
            .flex()
            .items_center()
            .gap(sp(S2))
            .px(sp(S2))
            .text_size(tx(LABEL))
            .child(picture)
            .child(self.name_view(&entry, false))
            .when(entry.dir, |b| b.child(theme::icon(g::FORWARD, 12.0, quiet())));
        let el = div()
            .id(("row", row))
            .w_full()
            .rounded(px(ROW_HIGHLIGHT_RADIUS))
            .when(selected, |b| b.bg(chosen(accent)))
            // one-off: a file's row, which drags and takes drops.
            .child(lit_face(("row", row), &entry, ui::Corner::Row, selected, ring, face));
        self.item_events(el, pane, row, &entry, &dir, cx).into_any_element()
    }

    /// The list's columns that fit its width now.
    fn columns_shown(&self) -> [bool; 4] {
        // The list's own room inside its card, round its rows.
        columns_shown(self.last_width - 2.0 * (S1 + S2) - 6.0, self.prefs.widths)
    }

    /// What a drag carries: the selection, if the dragged item is in it,
    /// else that item alone.
    pub(super) fn drag_paths(&self, dragged: &Dragged) -> Vec<PathBuf> {
        if self.carried.contains(&dragged.path) {
            return self.carried.clone();
        }
        let pane = self.tabs.iter().flat_map(|t| t.panes.iter()).find(|p| p.id == dragged.pane);
        match pane {
            Some(p) if p.folder.dir == dragged.from && p.sel.has(&dragged.name) => p.chosen_paths(),
            _ => vec![dragged.path.clone()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_shows_only_once_the_keys_have_moved_the_place() {
        assert!(!ringed(false, true, false, false), "opened, or clicked");
        assert!(ringed(true, true, false, false), "moved past it");
        assert!(!ringed(true, false, false, false), "only where the keys are");
        assert!(!ringed(true, true, true, false), "its tint says it");
        assert!(ringed(true, true, true, true), "one of several");
    }
}
