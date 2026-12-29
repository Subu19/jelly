//! Everything around the folder: the sidebar, the toolbar with its path
//! and search, the tabs, the status bar and the menus.

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, ExternalPaths, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, NavigationDirection, Pixels, Point, SharedString, Window, div, prelude::*, px,
};

use super::{
    Band, Dragged, Field, FilesView, HEAD, INSET, Menu, MenuOn, Overlay, PREVIEW, PinDrag, View,
    Which,
    icons::{folder_colour, glyph as g},
    model::{Kind, Line, Sort, Source, free_name, quote, segments, size_text},
};
use crate::{
    appimage::{self, Offer},
    fileops::{State, Task},
    nearby,
    theme::{
        self, BODY, CAPTION, HONEY, LABEL, MINT, S1, S2, S3, S4, SKY, SLATE, alarm, color, ink,
        quiet, smoke, sp, tx,
    },
    ui,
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
    /// Onto the island's shelf.
    Hold,
    /// To a phone or a computer near.
    Send,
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
    /// A copy beside it, numbered.
    Duplicate,
    /// The picture or film on the desktop.
    Wallpaper,
    /// Ask to install the chosen AppImage, or to take it out.
    AppImage(Offer),
    /// From a list (recent, found) to the folder it is in.
    ShowInFolder,
    Storage,
    Back,
    Undo,
    Redo,
    Restore,
    Forget,
    EmptyTrash,
    OpenTrash,
    /// Somewhere on the way here.
    Go(PathBuf),
    TypePath,
    Split,
    Preview,
    Zoom(bool),
    Keys,
}

pub struct Item {
    pub words: SharedString,
    pub keys: &'static str,
    pub act: Act,
    pub on: bool,
    pub ticked: bool,
}

fn item(words: impl Into<SharedString>, keys: &'static str, act: Act) -> Item {
    Item { words: words.into(), keys, act, on: true, ticked: false }
}

/// A typed line with its caret.
pub fn line_view(line: &Line) -> Div {
    ui::field_words(&line.text, "", Some(line.cursor), 16.0)
}

impl FilesView {
    pub(super) fn root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = self.room;
        let mut content = div().flex_1().min_h_0().flex().gap(sp(S3));
        for at in self.panes_shown(fit) {
            content = content.child(self.pane_view(at, cx));
        }
        if self.preview_shown(fit) && !self.storage_shown() {
            let preview = ui::Card::new().fill().child(self.preview_pane(PREVIEW, cx));
            content = content
                .child(div().w(px(PREVIEW)).flex_none().h_full().flex().flex_col().child(preview));
        }
        // A lens lies over all the window draws: flat while a dialog or the
        // preview is over them.
        ui::cover(window, self.overlay.is_some() && !ui::popover_glass());
        self.pour_dialog(window, cx);
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(sp(S3))
            .px(px(super::gutter(window)))
            .pt(sp(S3))
            .child(self.toolbar(cx))
            .children((self.tabs.len() > 1).then(|| self.tab_strip(window, cx)))
            .child(content)
            .child(self.status(window, cx))
            .children(self.pick_bar(cx));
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
            .on_mouse_down(MouseButton::Left, |event, window, cx| {
                ui::dismiss_popovers(event.position, window, cx)
            })
            // The mouse's side buttons go back and forward.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|view, _, window, cx| view.back(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|view, _, window, cx| view.forward(window, cx)),
            )
            .relative()
            .size_full()
            .flex()
            // The sidebar inset from the window's edge, its corners nested in the window's.
            .p(px(INSET))
            .text_size(tx(BODY))
            .text_color(ink())
            // Frost over the glass, so names read on any wallpaper, and
            // without glass (the plain look) on any window behind.
            .bg(smoke())
            .child(self.sidebar(window, cx))
            .child(main)
            .children(overlay)
            .child(self.lenses())
    }

    /// Where its controls that are real glass go.
    fn lenses(&self) -> impl IntoElement + use<> {
        let requests = self.requests.clone();
        ui::lenses(move |lenses| requests.send(ui::lens_request(super::APP_ID, &lenses)))
    }

    // The sidebar.

    fn sidebar(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let here = self.pane().folder.dir.clone();
        // In a list, no folder in the sidebar is where one is.
        let listed = self.pane().folder.listed() || self.storage_shown();
        let away = self.storage_shown();
        let recent = matches!(self.pane().folder.source, Source::Recent(_)) && !away;
        let in_trash = self.pane().folder.trash() && !away;
        // Dropping folders on Favourites pins them there.
        let pin = cx.listener(|view, dragged: &Dragged, _, cx| {
            for path in view.drag_paths(dragged) {
                view.pin(path, cx);
            }
        });
        let mut bar = ui::Sidebar::new("places").drop_heading("Favourites", pin);
        for (at, place) in self.places.clone().into_iter().enumerate() {
            let on = place.path == here && !listed;
            let name = place.name.into();
            bar = bar.item(self.place(("fav", at), place.icon, name, place.path, on, false, cx));
        }
        for (at, path) in self.prefs.pins.clone().into_iter().enumerate() {
            let name = path.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
            let on = path == here && !listed;
            bar = bar.item(self.place(("pin", at), g::PIN, name.into(), path, on, true, cx));
        }
        bar = bar.heading("Places");
        bar = bar.item(
            ui::SidebarItem::new("recent", g::RECENT, color(HONEY), "Recent")
                .chosen(recent)
                .on_click(cx.listener(|view, _, window, cx| view.recent(window, cx))),
        );
        bar = bar.item(
            ui::SidebarItem::new("trash", g::TRASH, color(SLATE), "Trash")
                .chosen(in_trash)
                .on_click(cx.listener(|view, _, window, cx| view.show_trash(window, cx)))
                .on_right_click(cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    let at = Some(ui::Hang::At(event.position));
                    view.open_menu(MenuOn::Trash, at, window, cx);
                }))
                .on_drop(cx.listener(|view, dragged: &Dragged, _, cx| {
                    let paths = view.drag_paths(dragged);
                    view.start(Task::Trash(paths), None, cx);
                }))
                .on_drop(cx.listener(|view, paths: &ExternalPaths, _, cx| {
                    // Drop's question thrown away: no.
                    if let Some(id) = nearby::marked(paths.paths()) {
                        return nearby::decline(id, cx);
                    }
                    view.start(Task::Trash(paths.paths().to_vec()), None, cx);
                })),
        );
        // Devices take things as folders do; there is nothing to look through.
        let near = cx.try_global::<nearby::Known>().cloned().unwrap_or_default();
        if near.on && !near.devices.is_empty() && self.asked().is_none() {
            bar = bar.heading("Nearby");
            for (at, device) in near.devices.into_iter().enumerate() {
                let (to, too) = (device.fingerprint.clone(), device.fingerprint.clone());
                let glyph = device.glyph();
                let row = ui::SidebarItem::new(("near", at), glyph, color(SKY), device.name)
                    .on_click(|_, _, cx| nearby::open(cx))
                    .on_drop(cx.listener(move |view, dragged: &Dragged, _, cx| {
                        nearby::send(to.clone(), view.drag_paths(dragged), cx);
                    }))
                    .on_drop(move |paths: &ExternalPaths, _, cx| {
                        nearby::send(too.clone(), paths.paths().to_vec(), cx);
                    });
                bar = bar.item(row);
            }
        }
        bar = bar.heading("Devices");
        // How full home's disk is: a card at the foot, a plain item in a
        // rail. A click shows what fills it.
        let storage = self.storage_shown();
        if self.asked().is_none() {
            let open = cx.listener(|view: &mut Self, _: &gpui::ClickEvent, window, cx| {
                view.open_storage(window, cx)
            });
            match self.home_use.filter(|_| !ui::narrow(window)) {
                Some((total, free)) => {
                    let part = super::storage::used(total, free);
                    let fill = if part > 0.9 { ui::Fill::Alarm } else { ui::Fill::Accent };
                    let of = format!(
                        "{} of {} used",
                        crate::fileops::human_size(total.saturating_sub(free)),
                        crate::fileops::human_size(total)
                    );
                    let line = |words: String| {
                        div().text_size(tx(CAPTION)).text_color(quiet()).child(words)
                    };
                    bar = bar.foot(
                        ui::Pressable::flush("storage", "Storage")
                            .corner(ui::Corner::Card)
                            .chosen(storage)
                            .on_click(open)
                            .child(
                                ui::Card::new()
                                    .inset()
                                    .child(
                                        div()
                                            .flex()
                                            .justify_between()
                                            .child("Storage")
                                            .child(line(format!("{:.0}%", part * 100.0))),
                                    )
                                    .child(ui::Progress::bar(part).fill(fill))
                                    .child(line(of)),
                            ),
                    );
                }
                None => {
                    let item = ui::SidebarItem::new("storage", g::STORAGE, color(MINT), "Storage");
                    bar = bar.item(item.chosen(storage).on_click(open));
                }
            }
        }
        let on = here == Path::new("/") && !listed && !storage;
        bar =
            bar.item(self.place("root", g::DRIVE, "File system".into(), "/".into(), on, false, cx));
        let drives = self.drives.iter().filter(|d| !d.system).cloned().enumerate();
        for (at, drive) in drives.collect::<Vec<_>>() {
            let name: SharedString = super::storage::drive_name(&drive).into();
            let id = drive.id.clone();
            match drive.mount.clone() {
                Some(mount) => {
                    let on = here == mount && !listed;
                    let mut row = self.place(("drive", at), g::DRIVE, name, mount, on, false, cx);
                    let task = match drive.ejectable {
                        true => Task::Eject(id),
                        false => Task::Unmount(id),
                    };
                    let away = drive.removable || drive.ejectable;
                    if let Some(free) = drive.free.filter(|_| !away) {
                        let words = format!("{} free", size_text(free));
                        let free = div()
                            .flex_none()
                            .text_size(tx(CAPTION))
                            .text_color(quiet())
                            .child(words);
                        row = row.end(free);
                    }
                    if away {
                        let eject = ui::Button::icon(("eject", at), g::EJECT, "Eject")
                            .size(ui::Size::Small)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.start(task.clone(), None, cx)
                            }));
                        row = row.end(eject);
                    }
                    bar = bar.item(row);
                }
                // Opened on a click, and gone to once it is.
                None => {
                    bar = bar.item(
                        ui::SidebarItem::new(("drive", at), g::DRIVE, color(SLATE), name)
                            .faded(true)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.start(Task::Mount(id.clone()), Some(super::Then::Go), cx)
                            })),
                    );
                }
            }
        }
        bar
    }

    /// A place to go to, drop onto and right-click, in its folder's
    /// colour; a pin can be dragged onto another to reorder.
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
    ) -> ui::SidebarItem {
        let colour = match glyph == g::DRIVE {
            true => color(SLATE),
            false => folder_colour(&path.file_name().unwrap_or_default().to_string_lossy()),
        };
        let (go, menu, drop, ext) = (path.clone(), path.clone(), path.clone(), path.clone());
        let mut row = ui::SidebarItem::new(id, glyph, colour, name)
            .chosen(on)
            .on_click(cx.listener(move |view, _, window, cx| view.go(go.clone(), None, window, cx)))
            .on_right_click(cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                let (on, at) = (MenuOn::Place(menu.clone(), pinned), ui::Hang::At(event.position));
                view.open_menu(on, Some(at), window, cx);
            }))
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
                .on_drop(cx.listener(move |view, pin: &PinDrag, _, cx| {
                    view.move_pin(&pin.0.clone(), &to, cx);
                }));
        }
        row
    }

    // The toolbar: back and forward, where this is, the search, the view
    // and everything else under "…".

    fn toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = self.room;
        let storage = self.storage_shown();
        let pane = self.pane();
        let (back, forward) = (pane.history.can_back() || storage, pane.history.can_forward());
        let folder = &pane.folder;
        let finding = matches!(self.field, Some(Field::Search(_)))
            || folder.search.is_some()
            || !folder.filter.is_empty();
        let view = match self.prefs.view {
            View::Grid => 0,
            View::List => 1,
            View::Columns => 2,
        };
        let more = ui::Place::default();
        // Glass buttons, as the ⋯ beside them; one with nowhere to go fades.
        let step = |id: &'static str, glyph, on: bool, name: &'static str| {
            ui::Button::icon(id, glyph, name).floating().disabled(!on)
        };
        let history = div()
            .flex()
            .flex_none()
            .gap(sp(S1))
            .child(
                step("back", g::BACK, back, "Back")
                    .on_click(cx.listener(|v, _, window, cx| v.back(window, cx))),
            )
            .child(
                step("forward", g::FORWARD, forward, "Forward")
                    .on_click(cx.listener(|v, _, window, cx| v.forward(window, cx))),
            );
        let mut bar = div()
            .h(px(theme::CONTROL_LARGE))
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(S3))
            .child(history);
        // Narrow, a search being typed or shown takes the title's place.
        if !fit.search && finding && !storage {
            bar = bar.child(div().flex_1().min_w_0().child(self.search_box(cx)));
        } else {
            bar = bar.child(self.title(cx));
            if !storage {
                bar = match fit.search {
                    true => bar.child(div().w(px(240.0)).flex_none().child(self.search_box(cx))),
                    false => bar.child(
                        ui::Button::icon("find", g::FIND, "Search")
                            .floating()
                            .key("Ctrl+F")
                            .on_click(cx.listener(|v, _, _, cx| v.start_search(cx))),
                    ),
                };
            }
        }
        if fit.views && !storage {
            bar = bar.child(
                ui::tabs(
                    "view",
                    [(g::GRID, "Icons"), (g::LIST, "List"), (g::COLUMNS, "Columns")],
                    view,
                )
                .on_change(cx.listener(|v, at: &usize, _, cx| {
                    let to = [View::Grid, View::List, View::Columns][*at];
                    v.set_view(to, cx)
                })),
            );
        }
        bar.child(ui::Button::icon("more", g::DOTS, "More").floating().place(&more).on_click({
            let more = more.clone();
            cx.listener(move |v, _, window, cx| {
                v.open_menu(MenuOn::More, Some(more.over(g::DOTS)), window, cx)
            })
        }))
    }

    /// Where this is, as the page's title; a click shows the way here to
    /// go up it, and Ctrl+L turns it into a field to type a path into,
    /// with Tab filling in folder names.
    fn title(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(Field::Path(line)) = &self.field {
            let field = ui::Field::text("path", "Path")
                .value(line.text.clone())
                .caret(Some(line.cursor))
                .focused(true);
            return div().flex_1().min_w_0().child(field).into_any_element();
        }
        let folder = &self.pane().folder;
        let storage = self.storage_shown();
        let name = match (folder.label(), &folder.search) {
            _ if storage => "Storage".to_string(),
            (_, Some(query)) => format!("“{query}”"),
            (Some(label), _) => label.to_string(),
            _ => folder.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned()),
        };
        let fixed = folder.label().is_none() && !storage;
        let folder_name = SharedString::from(name.clone());
        let words = div()
            .relative()
            .px(sp(S1))
            .child(self.title_place.keep())
            .child(ui::page_title(name).relative().min_w_0().truncate());
        // A click shows the way here: a drop of jelly, as a popover's button.
        let title = match fixed {
            true => {
                let place = ui::Place::default();
                let name = folder_name;
                ui::Pressable::bare("title", name)
                    .corner(ui::Corner::Row)
                    .on_click({
                        let place = place.clone();
                        cx.listener(move |view, _, window, cx| {
                            view.open_menu(MenuOn::Way, Some(place.under()), window, cx)
                        })
                    })
                    .child(words.child(place.keep()))
                    .into_any_element()
            }
            false => words.into_any_element(),
        };
        // Shrinks with the toolbar, so a long name is cut short.
        div().flex_1().min_w_0().flex().child(div().min_w_0().child(title)).into_any_element()
    }

    fn search_box(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = &self.pane().folder;
        let (at, now) = match &self.field {
            Some(Field::Search(line)) => (Some(line.cursor), line.text.clone()),
            _ => (None, folder.search.clone().unwrap_or_else(|| folder.filter.clone())),
        };
        let typing = at.is_some();
        let hint = if folder.searching {
            Some("searching…")
        } else if typing && folder.search.is_none() && !now.is_empty() {
            Some("⏎ in folders inside")
        } else {
            None
        };
        let field = ui::Field::search("search", "Search")
            .value(now)
            .caret(at)
            .focused(typing)
            .on_click(cx.listener(|view, _, _, cx| view.start_search(cx)));
        let field = match hint {
            Some(hint) => {
                field.end(div().flex_none().text_size(tx(CAPTION)).text_color(quiet()).child(hint))
            }
            None => field,
        };
        field
    }

    fn tab_strip(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = self.accent;
        let capsule = div().relative().flex_1().min_w_0().flex().gap(sp(S1)).p(px(2.0));
        let mut strip = ui::float(capsule, None, ui::Material::Control, window);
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
            // The chosen one rides its pill; the others are drops of jelly.
            let close = ui::Button::icon(("close-tab", at), g::CLOSE, "Close tab")
                .size(ui::Size::Small)
                .on_glass()
                .on_click(cx.listener(move |v, _, window, cx| {
                    cx.stop_propagation();
                    v.close_tab(at, window, cx)
                }));
            let face = div()
                .flex()
                .items_center()
                .gap(sp(S2))
                .min_h(px(theme::SMALL - 4.0))
                .pl(px(S3 + 2.0))
                .pr(sp(S1))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(close);
            let tab = div()
                .id(("tab", at))
                .flex_1()
                .min_w_0()
                .rounded_full()
                .cursor_pointer()
                .text_size(tx(LABEL))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if on { ink() } else { quiet() })
                .role(gpui::Role::Tab)
                .aria_selected(on)
                // one-off: a tab takes drops and holds its own close button.
                .child(ui::Pressable::bare(("tab-face", at), name).chosen(on).child(face))
                .drag_over::<Dragged>(move |s, _, _, _| s.bg(theme::drop_tint(accent)))
                .on_drop(cx.listener(move |view, dragged: &Dragged, window, cx| {
                    let paths = view.drag_paths(dragged);
                    view.drop_paths(paths, Some(dragged.dev), into.clone(), None, window, cx);
                }))
                .on_click(cx.listener(move |v, _, window, cx| {
                    v.tab = at;
                    v.went(window, cx);
                }));
            strip = strip.child(tab);
        }
        let new = ui::Button::icon("new-tab", g::PLUS, "New tab").size(ui::Size::Small).floating();
        div().flex().flex_none().items_center().gap(sp(S1)).h(px(34.0)).child(strip).child(
            new.on_click(
                cx.listener(|v, _, window, cx| v.new_tab(v.pane().folder.dir.clone(), window, cx)),
            ),
        )
    }

    // The status line: quiet words under the folder, and what is being
    // copied as a chip beside them.

    fn status(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            left += " · hidden files shown";
        }
        if !self.ahead.0.is_empty() && self.ahead.1.elapsed() < super::model::AHEAD {
            left += &format!(" · “{}”", self.ahead.0);
        }
        // The storage page says what it measures itself.
        if self.storage_shown() {
            left.clear();
        }
        let room = self.room.views;
        let mut right = div().flex_1().flex().justify_end().items_center().gap(sp(S2)).min_w_0();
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
            let (id, paused) = (job.id, job.state == State::Paused);
            let glyph = if paused { g::PLAY } else { g::PAUSE };
            let small = |id: &'static str, glyph, name: &'static str| {
                ui::Button::icon(id, glyph, name).size(ui::Size::Small).on_glass()
            };
            let name = if paused { "Go on" } else { "Pause" };
            let bar = ui::Progress::bar(part.max(0.04)).on_glass().fill(if paused {
                ui::Fill::Paused
            } else {
                ui::Fill::Accent
            });
            // one-off: a capsule of glass holding the running job.
            let capsule =
                div().relative().h(px(theme::INLINE)).flex().items_center().rounded_full();
            right =
                right.child(
                    ui::float(capsule, None, ui::Material::Control, window)
                        .gap(sp(S2))
                        .pl(sp(S3))
                        .pr(sp(S1))
                        .min_w_0()
                        .text_color(ink())
                        .child(div().min_w_0().truncate().child(words))
                        .child(div().w(px(if room { 110.0 } else { 48.0 })).flex_none().child(bar))
                        .child(small("pause-job", glyph, name).on_click(
                            cx.listener(move |view, _, _, _| view.engine.pause(id, !paused)),
                        ))
                        .child(
                            small("cancel-job", g::CLOSE, "Stop")
                                .on_click(cx.listener(move |view, _, _, _| view.engine.cancel(id))),
                        ),
                );
        } else if let Some(trouble) = &folder.trouble {
            right = right.child(div().truncate().text_color(alarm()).child(trouble.clone()));
        } else if let Some((words, warn, at)) = &self.note
            && at.elapsed().as_secs() < 8
        {
            let note = div().truncate().when(*warn, |b| b.text_color(alarm()));
            right = right.child(note.child(words.clone()));
        } else if folder.reading {
            right = right.child("Reading…");
        }
        div()
            .h(px(36.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(S4))
            .px(sp(S2))
            .pb(sp(S1))
            .text_size(tx(CAPTION))
            .text_color(quiet())
            .child(div().min_w_0().truncate().child(left))
            .child(right)
    }

    // Menus.

    /// A menu as a popover hanging from `hang`; from where the last one
    /// hung when None (a step into "Open with…"), else at the pointer.
    pub(super) fn open_menu(
        &mut self,
        on: MenuOn,
        hang: Option<ui::Hang>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The menu open now stays where it hangs; one gone hangs nowhere.
        let open = self.menu.as_ref().filter(|m| m.pop.is_open(cx)).map(|m| m.hang.clone());
        let hang = hang.or(open).unwrap_or(ui::Hang::At(self.pointer));
        let items = self.menu_items(&on);
        if items.is_empty() {
            return self.close_menu(cx);
        }
        let files = cx.entity().downgrade();
        let lines = items.into_iter().map(|it| {
            let (files, act) = (files.clone(), it.act);
            ui::MenuItem::new(it.words, move |window, cx| {
                let _ = files.update(cx, |view, cx| view.run(act.clone(), window, cx));
            })
            .key(it.keys)
            .ticked(it.ticked)
            .disabled(!it.on)
        });
        let pop = ui::Menu::new(lines).open(hang.clone(), window, cx);
        self.menu = Some(Menu { hang, on, pop });
        cx.notify();
    }

    fn menu_items(&self, on: &MenuOn) -> Vec<Item> {
        let pane = self.pane();
        let folder = &pane.folder;
        let fixed = folder.search.is_none() && !folder.listed() && !self.storage_shown();
        let path = folder.path();
        let hidden = if self.prefs.hidden { "Hide hidden files" } else { "Show hidden files" };
        let paste = Item { on: self.can_paste() && fixed, ..item("Paste", "Ctrl+V", Act::Paste) };
        let trash = folder.trash();
        let undo = |label: Option<String>, words: &str, keys, act| match label {
            Some(label) => item(format!("{words} {label}"), keys, act),
            None => Item { on: false, ..item(words.to_string(), keys, act) },
        };
        match on {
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
                let one = pane.sel.len() <= 1;
                let mut items = vec![item("Open", "Enter", Act::Open)];
                if entry.dir {
                    items.push(item("Open in new tab", "", Act::NewTab(path.clone())));
                    items.push(item("Pin to sidebar", "", Act::Pin(path.clone())));
                } else {
                    items.push(item("Open with…", "", Act::OpenWith));
                    items.push(item("Quick Look", "Space", Act::Look));
                }
                if !fixed {
                    items.push(item("Show in folder", "", Act::ShowInFolder));
                }
                let wall = crate::held::picture(&path) || jelly_core::config::is_video(&path);
                if !entry.dir && one && wall && self.mode == super::Mode::Browse {
                    items.push(item("Set as wallpaper", "", Act::Wallpaper));
                }
                if !entry.dir && one && appimage::named(&path) && self.mode == super::Mode::Browse {
                    items.push(match appimage::Dirs::user().installed(&path) {
                        true => item("Uninstall…", "", Act::AppImage(Offer::Uninstall)),
                        false => item("Install…", "", Act::AppImage(Offer::Install)),
                    });
                }
                items.push(item("Cut", "Ctrl+X", Act::Cut));
                items.push(item("Copy", "Ctrl+C", Act::Copy));
                items.push(Item { on: fixed, ..item("Duplicate", "Ctrl+D", Act::Duplicate) });
                items.push(item("Hold in the island", "", Act::Hold));
                items.push(item("Send to a device…", "", Act::Send));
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
            MenuOn::More => {
                let split = self.tabs[self.tab].panes.len() == 2;
                let preview = if self.prefs.preview { "Hide preview" } else { "Show preview" };
                let grid = self.prefs.view == View::Grid;
                let room = self.room;
                // Narrow, the views wait here instead of beside it.
                let mut items: Vec<Item> = match room.views {
                    true => Vec::new(),
                    false => [("Icons", "Ctrl+1", View::Grid), ("List", "Ctrl+2", View::List)]
                        .into_iter()
                        .chain([("Columns", "Ctrl+3", View::Columns)])
                        .map(|(words, keys, view)| Item {
                            ticked: self.prefs.view == view,
                            ..item(words, keys, Act::View(view))
                        })
                        .collect(),
                };
                items.extend([
                    Item { on: fixed, ..item("New folder", "Ctrl+Shift+N", Act::NewFolder) },
                    Item { on: fixed, ..item("New file", "", Act::NewFile) },
                    item("New tab", "Ctrl+T", Act::NewTab(folder.dir.clone())),
                    Item {
                        on: split || room.split,
                        ..item(
                            if split { "Close the split" } else { "Split in two" },
                            "F3",
                            Act::Split,
                        )
                    },
                    item("Sort by…", "", Act::SortMenu),
                    item(hidden, "Ctrl+H", Act::Hidden),
                    Item { on: room.preview, ..item(preview, "Ctrl+I", Act::Preview) },
                    Item { on: grid, ..item("Bigger icons", "Ctrl +", Act::Zoom(true)) },
                    Item { on: grid, ..item("Smaller icons", "Ctrl −", Act::Zoom(false)) },
                    undo(self.engine.undo_label(), "Undo", "Ctrl+Z", Act::Undo),
                    undo(self.engine.redo_label(), "Redo", "Ctrl+Shift+Z", Act::Redo),
                    item("Open terminal here", "F4", Act::Terminal),
                    Item { on: self.asked().is_none(), ..item("Storage", "", Act::Storage) },
                    item("Keys", "?", Act::Keys),
                ]);
                items
            }
            MenuOn::Way => {
                let mut way = segments(&folder.dir, &self.dirs.home);
                way.pop();
                let mut items: Vec<Item> = way
                    .into_iter()
                    .rev()
                    .map(|(name, path)| item(name, "", Act::Go(path)))
                    .collect();
                items.push(item("Type a path…", "Ctrl+L", Act::TypePath));
                items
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

    /// A key while a menu is open goes to its popover, when the popover
    /// did not take the keyboard itself. True while one is open.
    pub(super) fn menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.pop.key(key, cx))
    }

    pub(super) fn close_menu(&mut self, cx: &mut App) {
        if let Some(menu) = self.menu.take() {
            menu.pop.close(cx);
        }
    }

    fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        // The popover is gone by now; what it was for stays.
        let on = self.menu.as_ref().map(|m| m.on.clone());
        match act {
            Act::Open => match on {
                Some(MenuOn::Place(path, _)) => self.go(path, None, window, cx),
                _ => self.open(window, cx),
            },
            // A step into a menu opens the next where it hung.
            Act::OpenWith => self.open_menu(MenuOn::OpenWith, None, window, cx),
            Act::Back => self.open_menu(MenuOn::Files, None, window, cx),
            Act::SortMenu => self.open_menu(MenuOn::Sort, None, window, cx),
            Act::OpenApp(at) => {
                let paths = self.pane().chosen_paths();
                let app = paths.first().and_then(|p| self.apps_for(p).into_iter().nth(at));
                if let Some(app) = app {
                    self.open_with(&app, &paths);
                }
            }
            Act::Look => self.toggle_look(cx),
            Act::AppImage(offer) => {
                if let Some(path) = self.pane().folder.path() {
                    crate::install::offer(path, offer, cx);
                }
            }
            Act::NewTab(path) => self.new_tab(path, window, cx),
            Act::Cut => self.clip(true, cx),
            Act::Copy => self.clip(false, cx),
            Act::Hold => crate::held::hold(self.pane().chosen_paths(), cx),
            Act::Send => nearby::send_to(self.pane().chosen_paths(), cx),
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
            Act::Duplicate => self.duplicate(cx),
            Act::Wallpaper => {
                if let Some(path) = self.pane().chosen_paths().into_iter().next() {
                    let work = cx
                        .background_executor()
                        .spawn(async move { crate::held::set_wallpaper(&path) });
                    cx.spawn(async move |view, cx| {
                        let done = work.await;
                        let _ = view.update(cx, |view, cx| {
                            match done {
                                Ok(()) => view.say("Set as the wallpaper".into(), false),
                                Err(why) => view.say(format!("The wallpaper stays: {why}"), true),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            Act::ShowInFolder => self.show_in_folder(window, cx),
            Act::Storage => self.open_storage(window, cx),
            Act::Go(path) => self.go(path, None, window, cx),
            Act::TypePath => self.start_path(cx),
            Act::Split => self.toggle_split(window, cx),
            Act::Preview => self.toggle_preview(cx),
            Act::Zoom(bigger) => self.zoom(bigger, cx),
            Act::Keys => self.overlay = Some(Overlay::Keys),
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
        self.close_menu(cx);
        let at = self.content_point(event.position);
        let p = self.pane_mut();
        let before = if event.modifiers.control { p.sel.set() } else { Default::default() };
        if !event.modifiers.control {
            p.sel.clear();
        }
        self.band = Some(Band { from: at, to: at, before });
        cx.notify();
    }

    /// A point in the window as a point in the active pane's content:
    /// where the grid's or the list's lines start, scrolling included.
    fn content_point(&self, at: Point<Pixels>) -> (f32, f32) {
        let p = self.pane();
        let (bounds, scrolled) = match self.prefs.view {
            View::Grid => (p.shelf.viewport_bounds(), self.shelf_scrolled(p, &self.shelves(p))),
            _ => {
                let state = p.scroll.0.borrow();
                let handle = &state.base_handle;
                (handle.bounds(), -f32::from(handle.offset().y))
            }
        };
        (f32::from(at.x - bounds.left()), f32::from(at.y - bounds.top()) + scrolled)
    }

    fn band_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let to = self.content_point(at);
        let shelves = self.shelves(self.pane());
        let cell = match self.prefs.view {
            View::Grid => {
                let grid = self.grid(self.last_width);
                (grid.cell_w, grid.cell_h)
            }
            _ => (self.last_width.max(1.0), super::ROW),
        };
        let Some(band) = &mut self.band else { return };
        band.to = to;
        let hits = shelves.hits(band.from, band.to, cell, HEAD);
        let before = band.before.clone();
        let pane = self.pane_mut();
        let folder = &pane.folder;
        pane.sel.band(&before, &hits, |r| folder.at(r).name.as_str());
        if let Some(&last) = hits.last() {
            pane.folder.chosen = last;
        }
        cx.notify();
    }

    /// The band as drawn over the lines, `scrolled` down.
    pub(super) fn band_view(&self, scrolled: f32) -> Option<AnyElement> {
        let band = self.band.as_ref()?;
        let (x0, x1) = (band.from.0.min(band.to.0), band.from.0.max(band.to.0));
        let (y0, y1) =
            (band.from.1.min(band.to.1) - scrolled, band.from.1.max(band.to.1) - scrolled);
        Some(
            div()
                .absolute()
                .left(px(x0))
                .top(px(y0))
                .w(px(x1 - x0))
                .h(px(y1 - y0))
                .rounded(px(theme::NAME_RADIUS))
                .bg(theme::band_fill(self.accent))
                .border_1()
                .border_color(theme::band_edge(self.accent))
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
            let inside = pane.folder.entry().filter(|e| e.dir).map(|e| e.path_in(&pane.folder.dir));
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

/// A time left, roughly: "40 s", "3 min", "2 h 5 min".
pub fn eta_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs.div_ceil(60)),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}
