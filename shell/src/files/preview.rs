//! Looking at a file without opening it: the preview pane beside the
//! folder, Quick Look over it on Space, and Properties. What they read
//! comes off the UI thread.

use crate::appimage::Offer;
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::SystemTime,
};

use gpui::{
    AnyElement, Context, MouseButton, SharedString, Window, div, img, prelude::*, px, relative,
};

use super::{
    FilesView, Overlay, Peek,
    icons::{glyph as g, mime},
    model::{Kind, count_text, date_text, size_text},
};
use crate::fileops::{Choice, Clash, Failure};
use crate::theme::{
    self, BODY, CAPTION, CARD_RADIUS, HERO, LABEL, PANEL_RADIUS, S2, S3, S4, icon, ink, nested,
    quiet, sp, tx, well,
};
use crate::ui;

/// Text files are read this far for a preview.
const PEEK: usize = 64 * 1024;

/// The first part of a file as text, if it is text: binary has a NUL in
/// its first bytes.
pub fn peek_text(path: &Path) -> Option<String> {
    // A named pipe or a device would hold the thread until written to.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(PEEK);
    file.by_ref().take(PEEK as u64).read_to_end(&mut bytes).ok()?;
    if bytes.iter().take(4096).any(|&b| b == 0) {
        return None;
    }
    // A cut in the middle of a letter is dropped, not shown as a box.
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let good = error.utf8_error().valid_up_to();
            if good + 4 < error.as_bytes().len() {
                return None;
            }
            String::from_utf8_lossy(&error.as_bytes()[..good]).into_owned()
        }
    };
    Some(text.replace('\t', "    "))
}

/// Properties of one file or folder.
pub struct Props {
    pub path: PathBuf,
    pub stop: Arc<AtomicBool>,
    pub meta: Option<Result<Meta, String>>,
    /// Bytes and files counted so far, and whether the count is done.
    pub size: (u64, u64, bool),
    pub default_app: Option<String>,
}

/// Closed, replaced, or its window gone: the count stops.
impl Drop for Props {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[derive(Clone, Debug)]
pub struct Meta {
    pub dir: bool,
    pub link: Option<PathBuf>,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: u32,
    pub owner: String,
}

/// `rwxr-x---` from a mode.
pub fn mode_text(mode: u32) -> String {
    let mut out = String::new();
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 7;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        out.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    out
}

/// Bytes and files below a folder, counted as they come; stops when told.
pub fn count(dir: &Path, stop: &AtomicBool, mut tell: impl FnMut(u64, u64)) -> (u64, u64) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut todo = vec![dir.to_path_buf()];
    // Like `du -x`: a share or a disk mounted inside is not this folder's room.
    let dev = std::fs::metadata(dir).map(|m| m.dev()).ok();
    while let Some(dir) = todo.pop() {
        if stop.load(Relaxed) {
            break;
        }
        for item in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_dir() {
                if Some(meta.dev()) == dev {
                    todo.push(item.path());
                }
            } else {
                (bytes, files) = (bytes + meta.len(), files + 1);
                if files % 2000 == 0 {
                    tell(bytes, files);
                }
            }
        }
    }
    (bytes, files)
}

fn owner(uid: u32) -> String {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd
        .lines()
        .find_map(|line| {
            let mut parts = line.split(':');
            let name = parts.next()?;
            (parts.nth(1)? == uid.to_string()).then(|| name.to_string())
        })
        .unwrap_or_else(|| uid.to_string())
}

impl Props {
    pub fn start(path: PathBuf, cx: &mut Context<FilesView>) -> Props {
        let stop = Arc::new(AtomicBool::new(false));
        let (for_meta, for_count, stop_count) = (path.clone(), path.clone(), stop.clone());
        let work = cx.background_executor().spawn(async move {
            let link = std::fs::read_link(&for_meta).ok();
            let meta = std::fs::metadata(&for_meta).map_err(|e| super::model::trouble(&e))?;
            let name = for_meta.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let kind = mime(&name, meta.is_dir());
            let default = std::process::Command::new("xdg-mime")
                .args(["query", "default", kind])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|id| !id.is_empty() && !kind.is_empty());
            Ok::<_, String>((
                Meta {
                    dir: meta.is_dir(),
                    link,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                    accessed: meta.accessed().ok(),
                    created: meta.created().ok(),
                    mode: meta.permissions().mode(),
                    owner: owner(meta.uid()),
                },
                default,
            ))
        });
        let same = path.clone();
        cx.spawn(async move |view, cx| {
            let done = work.await;
            let _ = view.update(cx, |view, cx| {
                let apps = view.apps.clone();
                let Some(Overlay::Props(props)) = &mut view.overlay else { return };
                if props.path != same {
                    return;
                }
                let dir = done.as_ref().is_ok_and(|(m, _)| m.dir);
                match done {
                    Ok((meta, default)) => {
                        if !meta.dir {
                            props.size = (meta.size, 1, true);
                        }
                        props.default_app = default.map(|id| {
                            apps.iter().find(|a| a.id == id).map_or(id, |a| a.name.clone())
                        });
                        props.meta = Some(Ok(meta));
                    }
                    Err(why) => props.meta = Some(Err(why)),
                }
                if dir {
                    view.count_props(for_count.clone(), stop_count.clone(), cx);
                }
                cx.notify();
            });
        })
        .detach();
        Props { path, stop, meta: None, size: (0, 0, false), default_app: None }
    }
}

impl FilesView {
    fn count_props(&mut self, dir: PathBuf, stop: Arc<AtomicBool>, cx: &mut Context<Self>) {
        let (send, mut heard) = futures::channel::mpsc::unbounded();
        let same = dir.clone();
        cx.background_executor()
            .spawn(async move {
                let tell = send.clone();
                let (bytes, files) = count(&dir, &stop, |b, f| {
                    let _ = tell.unbounded_send((b, f, false));
                });
                let _ = send.unbounded_send((bytes, files, true));
            })
            .detach();
        cx.spawn(async move |view, cx| {
            use futures::StreamExt;
            while let Some(size) = heard.next().await {
                let alive = view.update(cx, |view, cx| {
                    if let Some(Overlay::Props(props)) = &mut view.overlay
                        && props.path == same
                    {
                        props.size = size;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads what the preview shows of the chosen file, once per file.
    pub(super) fn peek_chosen(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane();
        let Some(entry) = pane.folder.entry() else { return };
        let path = entry.path_in(&pane.folder.dir);
        if self.peek.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        let (dir, kind, size) = (entry.dir, entry.kind, entry.size);
        self.peek = Some((path.clone(), Peek::Coming));
        let wanted = path.clone();
        let work = cx.background_executor().spawn(async move {
            if dir {
                return Peek::Folder(std::fs::read_dir(&path).map_or(0, |list| list.count()));
            }
            let texty = matches!(kind, Kind::Text | Kind::Code | Kind::Other);
            match texty && size < 50_000_000 {
                true => peek_text(&path).map_or(Peek::Nothing, |t| Peek::Text(t.into())),
                false => Peek::Nothing,
            }
        });
        cx.spawn(async move |view, cx| {
            let peek = work.await;
            let _ = view.update(cx, |view, cx| {
                if view.peek.as_ref().is_some_and(|(p, _)| *p == wanted) {
                    view.peek = Some((wanted, peek));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn peek_for(&self, path: &Path) -> Option<&Peek> {
        self.peek.as_ref().filter(|(p, _)| p == path).map(|(_, peek)| peek)
    }

    /// Beside the folder: the chosen file large, what it is, and its first
    /// lines; or what the selection adds up to.
    pub(super) fn preview_pane(&mut self, _width: f32, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane();
        let mut col = div()
            .id("preview")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .p(px(14.0));
        if pane.sel.len() > 1 {
            let f = &pane.folder;
            let size: u64 =
                f.entries.iter().filter(|e| pane.sel.has(&e.name)).map(|e| e.size).sum();
            return col
                .justify_center()
                .child(
                    // one-off: the picture of many files at once, larger than any tile.
                    div()
                        .flex_none()
                        .size(px(56.0))
                        .rounded(px(17.0)) // one-off: see above.
                        .bg(theme::color(theme::SLATE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(g::FILE, 31.0, theme::pure_white())),
                )
                .child(
                    div()
                        .text_size(tx(HERO))
                        .child(format!("{} selected", count_text(pane.sel.len()))),
                )
                .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(size_text(size)))
                .into_any_element();
        }
        let Some(entry) = pane.folder.entry().cloned() else {
            return col.child(div().text_color(quiet()).child("Nothing chosen")).into_any_element();
        };
        let dir = pane.folder.dir.clone();
        let path = entry.path_in(&dir);
        // A thumbnail, not the picture: arrowing through photos never
        // keeps a dozen full-size ones in memory.
        let thumb =
            (entry.kind == Kind::Image).then(|| self.want_thumb(path.clone(), cx)).flatten();
        let big: AnyElement = match thumb {
            Some(thumb) => img(thumb)
                .w_full()
                .h(px(200.0))
                .object_fit(gpui::ObjectFit::Contain)
                .rounded(px(nested(CARD_RADIUS, 6.0)))
                .into_any_element(),
            None => self.entry_art(&dir, &entry, 120.0, cx),
        };
        col = col
            .child(big)
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(tx(BODY))
                    .line_clamp(3)
                    .child(SharedString::from(entry.shown().to_string())),
            )
            .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(entry.kind_text.clone()));
        let fact = |label: &'static str, value: SharedString| {
            div()
                .w_full()
                .flex()
                .text_size(tx(CAPTION))
                .child(div().w(px(80.0)).flex_none().text_color(quiet()).child(label))
                .child(div().flex_1().min_w_0().truncate().child(value))
        };
        if !entry.dir {
            col = col.child(fact("Size", entry.size_text.clone()));
        }
        col = col.child(fact("Modified", entry.date_text.clone()));
        if let Some(within) = entry.within() {
            col = col.child(fact("Where", within.to_string().into()));
        }
        match self.peek_for(&path) {
            Some(Peek::Folder(n)) => col = col.child(fact("Holds", count_text(*n).into())),
            Some(Peek::Text(text)) => {
                let lines: String = text.lines().take(60).collect::<Vec<_>>().join("\n");
                col = col.child(
                    div()
                        .w_full()
                        .mt(px(6.0))
                        .p(px(10.0))
                        .rounded(px(nested(CARD_RADIUS, 6.0)))
                        .bg(well())
                        .font_family("monospace")
                        .text_size(tx(CAPTION))
                        .text_color(ink())
                        .child(lines),
                );
            }
            _ => {}
        }
        col.into_any_element()
    }

    pub(super) fn overlay_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.overlay.as_ref()?;
        // Poured, the card is in a popup: here only what closes it on a click.
        let card = match ui::popover_glass() {
            true => None,
            false => self.dialog_view(window, cx),
        };
        Some(
            div()
                .id("overlay")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                // Dimmed behind the card either way, poured or drawn here.
                .bg(theme::scrim())
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, _, cx| {
                        cx.stop_propagation();
                        if !matches!(view.overlay, Some(Overlay::Clash(..))) {
                            view.close_overlay();
                            cx.notify();
                        }
                    }),
                )
                .children(card)
                .into_any_element(),
        )
    }

    /// The card of the dialog that is up.
    pub(super) fn dialog_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        Some(match self.overlay.as_ref()? {
            Overlay::Look => self.look_view(cx)?,
            Overlay::Props(_) => self.props_view(cx),
            Overlay::Keys => keys_view(self.fitted(720.0)),
            Overlay::Clash(_, clash, all) => self.clash_view(clash.clone(), *all, cx),
            Overlay::Failures(title, failures) => self.failures_view(title, failures, cx),
            Overlay::Confirm(words, _) => self.confirm_view(words, "Delete", cx),
            Overlay::Replace(words, _) => self.confirm_view(words, "Replace", cx),
            Overlay::AppImage(path, offer) => self.appimage_view(path, *offer, cx),
        })
    }

    /// How wide the card is, in a window `size` large.
    fn dialog_width(&self, size: gpui::Size<gpui::Pixels>) -> Option<f32> {
        let fitted = |want: f32| want.min(f32::from(size.width) - 2.0 * S4);
        Some(match self.overlay.as_ref()? {
            Overlay::Look => f32::from(size.width) * 0.82,
            Overlay::Props(_) => fitted(460.0),
            Overlay::Keys => fitted(720.0),
            Overlay::Clash(..) => fitted(480.0),
            Overlay::Failures(..) => fitted(520.0),
            Overlay::Confirm(..) | Overlay::Replace(..) | Overlay::AppImage(..) => fitted(420.0),
        })
    }

    /// A dialog's width, narrower in a narrow window.
    fn fitted(&self, want: f32) -> f32 {
        want.min(f32::from(self.window_size.width) - 2.0 * S4)
    }

    /// Opens, keeps or closes the popup the dialog pours into, out of the
    /// window's title.
    pub(super) fn pour_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        (self.window_size, self.handle) = (size, Some(window.window_handle()));
        let width = self.dialog_width(size).filter(|_| ui::popover_glass());
        if self.poured.as_ref().map(|p| p.width) == width {
            return;
        }
        // Quick Look follows the window's width: the same popup, wider.
        if let (Some(Overlay::Look), Some(poured), Some(width)) =
            (&self.overlay, &mut self.poured, width)
        {
            return poured.resize(width, cx);
        }
        if let Some(old) = self.poured.take() {
            old.close(cx);
        }
        self.poured = width.map(|width| {
            let top = match self.overlay {
                Some(Overlay::Look) => 0.08,
                _ => 0.16,
            };
            let to = gpui::point((size.width - px(width)) / 2.0, size.height * top);
            let from = self.title_place.bounds();
            ui::pour(cx.entity(), from, to, width, Self::dialog_view, window, cx)
        });
    }

    /// Runs `f` with the Files window: a poured dialog's clicks come from
    /// the popup's.
    fn in_window(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(window) = self.handle else { return };
        let view = cx.entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| view.update(cx, |v, cx| f(v, window, cx)));
        });
    }

    fn card(&self) -> gpui::Stateful<gpui::Div> {
        ui::dialog_card()
            .id("card")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    /// Quick Look: the file large, over the folder. Pictures at full size
    /// with zoom (+ and -), text in a monospace view, the rest as a big
    /// icon with what is known of it. Arrows go to the next file.
    fn look_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.pane();
        let entry = pane.folder.entry()?.clone();
        let path = entry.path_in(&pane.folder.dir);
        let pane_dir = pane.folder.dir.clone();
        let size = self.window_size;
        let (w, h) = (f32::from(size.width) * 0.82, f32::from(size.height) * 0.84);
        let zoom = self.look_zoom;
        let art = (entry.kind != Kind::Image).then(|| self.entry_art(&pane_dir, &entry, 160.0, cx));
        let body: AnyElement = match (entry.kind, self.peek_for(&path)) {
            (Kind::Image, _) => div()
                .id("look-scroll")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .child(
                    img(path.clone())
                        .w(relative(zoom))
                        .h(relative(zoom))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
            (_, Some(Peek::Text(text))) => {
                let text = text.clone();
                div()
                    .id("look-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.0))
                    .rounded(px(nested(PANEL_RADIUS, S3)))
                    .bg(well())
                    .font_family("monospace")
                    .text_size(tx(LABEL))
                    .children(
                        text.lines()
                            .take(2000)
                            .map(|l| div().min_h(px(17.0)).child(SharedString::from(l.to_string())))
                            .collect::<Vec<_>>(),
                    )
                    .into_any_element()
            }
            (_, peek) => {
                let mut col = div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .children(art)
                    .child(div().text_color(quiet()).child(entry.kind_text.clone()));
                if let Some(Peek::Folder(n)) = peek {
                    col = col.child(div().text_color(quiet()).child(count_text(*n)));
                }
                if !entry.dir {
                    col = col.child(div().text_color(quiet()).child(entry.size_text.clone()));
                }
                col.child(div().text_color(quiet()).child(entry.date_text.clone()))
                    .into_any_element()
            }
        };
        let open = ui::Button::icon("look-open", g::FORWARD, "Open").on_click(cx.listener(
            |view, _, _, cx| {
                view.overlay = None;
                view.in_window(cx, |view, window, cx| view.open(window, cx));
                cx.notify();
            },
        ));
        let close = ui::Button::icon("look-close", g::CLOSE, "Close").on_click(cx.listener(
            |view, _, _, cx| {
                view.overlay = None;
                cx.notify();
            },
        ));
        let zoomed = if zoom > 1.0 { format!("  ·  {:.0}%", zoom * 100.0) } else { String::new() };
        Some(
            self.card()
                .w(px(w))
                .h(px(h))
                .p(px(12.0))
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(tx(HERO))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(SharedString::from(entry.shown().to_string())),
                        )
                        .child(
                            div()
                                .text_size(tx(CAPTION))
                                .text_color(quiet())
                                .child(format!("{}  {}{zoomed}", entry.kind_text, entry.size_text)),
                        )
                        .child(open)
                        .child(close),
                )
                .child(body)
                .into_any_element(),
        )
    }

    fn props_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Overlay::Props(props)) = &self.overlay else { return div().into_any_element() };
        let name = props.path.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        let now = chrono::Local::now();
        let when = |t: Option<SystemTime>| {
            t.map_or_else(|| "—".to_string(), |t| super::model::date_text(t, now))
        };
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(12.0))
                .text_size(tx(LABEL))
                .child(div().w(px(110.0)).flex_none().text_color(quiet()).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let mut rows = div().flex().flex_col().gap(px(8.0));
        let where_ = props.path.parent().map_or(String::new(), |p| p.display().to_string());
        match &props.meta {
            None => rows = rows.child(div().text_color(quiet()).child("reading…")),
            Some(Err(why)) => rows = rows.child(div().child(why.clone())),
            Some(Ok(meta)) => {
                let kind = Kind::of(&name, meta.dir).text(&name);
                let (bytes, files, done) = props.size;
                let size = match (meta.dir, done) {
                    (false, _) => format!("{} ({bytes} bytes)", size_text(bytes)),
                    (true, true) => format!("{}, {}", size_text(bytes), count_text(files as usize)),
                    (true, false) => {
                        format!("{}, {} so far…", size_text(bytes), count_text(files as usize))
                    }
                };
                rows = rows
                    .child(row("Kind", kind))
                    .child(row("Size", size))
                    .child(row("Where", where_))
                    .children(meta.link.as_ref().map(|l| row("Points to", l.display().to_string())))
                    .child(row("Modified", when(meta.modified)))
                    .child(row("Opened", when(meta.accessed)))
                    .child(row("Created", when(meta.created)))
                    .child(row(
                        "Permissions",
                        format!("{}  ·  {}", mode_text(meta.mode), meta.owner),
                    ));
                if !meta.dir {
                    let app = props.default_app.clone().unwrap_or_else(|| "—".into());
                    rows = rows.child(row("Opens with", app));
                }
            }
        }
        let close = ui::Button::icon("props-close", g::CLOSE, "Close").on_click(cx.listener(
            |view, _, _, cx| {
                view.close_overlay();
                cx.notify();
            },
        ));
        self.card()
            .w(px(self.fitted(460.0)))
            .p(px(20.0))
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(tx(HERO))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(close),
            )
            .child(rows)
            .into_any_element()
    }

    /// A name taken where a file is going: both side by side, newer marked,
    /// and what to do, for this one or for every clash after it.
    fn clash_view(&mut self, clash: Clash, all: bool, cx: &mut Context<Self>) -> AnyElement {
        let name = clash.target.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let choice = |id: &'static str, words: &'static str, answer: Option<Choice>| {
            let button = match answer {
                Some(Choice::Replace) => ui::Button::primary(id, words),
                _ => ui::Button::new(id, words),
            };
            button.on_click(cx.listener(move |view, _, _, cx| view.answer(answer, cx)))
        };
        let now = chrono::Local::now();
        let newer = match (clash.source_modified, clash.target_modified) {
            (Some(s), Some(t)) if s != t => Some(s > t),
            _ => None,
        };
        let side = |words: &'static str, dir: bool, size: u64, when: Option<SystemTime>, new| {
            let size = if dir { "folder".to_string() } else { size_text(size) };
            let when = when.map_or(String::new(), |w| date_text(w, now));
            let mark = if new == Some(true) { " · newer" } else { "" };
            div()
                .flex()
                .gap(px(8.0))
                .child(div().w(px(64.0)).text_color(quiet()).child(words))
                .child(format!("{size} · {when}{mark}"))
        };
        self.card()
            .w(px(self.fitted(480.0)))
            .p(px(20.0))
            .gap(px(12.0))
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("“{name}” is already there")),
            )
            .child(
                div().text_size(tx(CAPTION)).text_color(quiet()).truncate().child(
                    clash.target.parent().map_or(String::new(), |p| p.display().to_string()),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .text_size(tx(LABEL))
                    .child(side(
                        "Coming",
                        clash.source_dir,
                        clash.source_size,
                        clash.source_modified,
                        newer,
                    ))
                    .child(side(
                        "There",
                        clash.target_dir,
                        clash.target_size,
                        clash.target_modified,
                        newer.map(|n| !n),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(tx(LABEL))
                    .child(div().flex_1().child("Do the same for every clash  (A)"))
                    .child(
                        ui::switch("clash-all", all).name("Do the same for every clash").on_toggle(
                            cx.listener(|view, on: &bool, _, cx| {
                                if let Some(Overlay::Clash(_, _, all)) = &mut view.overlay {
                                    *all = *on;
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(sp(S2))
                    .child(choice("clash-cancel", "Stop", None))
                    .child(choice("clash-skip", "Skip", Some(Choice::Skip)))
                    .child(choice("clash-both", "Keep both", Some(Choice::KeepBoth)))
                    .child(choice("clash-replace", "Replace", Some(Choice::Replace))),
            )
            .into_any_element()
    }

    /// What a job could not do, each with why.
    fn failures_view(
        &self,
        title: &str,
        failures: &[Failure],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut list = div()
            .id("failures")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .max_h(px(320.0))
            .overflow_y_scroll();
        for failure in failures.iter().take(200) {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(tx(LABEL))
                    .child(div().truncate().child(failure.path.display().to_string()))
                    .child(div().text_color(quiet()).child(failure.reason.clone())),
            );
        }
        self.card()
            .w(px(self.fitted(520.0)))
            .p(px(20.0))
            .gap(px(12.0))
            .child(
                div().text_size(tx(HERO)).font_weight(gpui::FontWeight::SEMIBOLD).child(format!(
                    "{}: {} not done",
                    title,
                    count_text(failures.len())
                )),
            )
            .child(list)
            .child(div().flex().justify_end().child(ui::Button::new("failures-ok", "OK").on_click(
                cx.listener(|view, _, _, cx| {
                    view.close_overlay();
                    cx.notify();
                }),
            )))
            .into_any_element()
    }

    fn appimage_view(&self, path: &Path, offer: Offer, cx: &mut Context<Self>) -> AnyElement {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let (words, more) = match offer {
            Offer::Install => (
                format!("Install {name}?"),
                "It moves to Applications and shows in the launcher. Installing or running it \
                 runs code from this file: only do so if you trust where it came from.",
            ),
            Offer::Uninstall => (
                format!("Uninstall {name}?"),
                "It goes to the trash and leaves the launcher. Its settings stay.",
            ),
        };
        let no =
            ui::Button::new("appimage-no", "Cancel").on_click(cx.listener(|view, _, _, cx| {
                view.overlay = None;
                cx.notify();
            }));
        let once = (offer == Offer::Install).then(|| {
            ui::Button::new("appimage-once", "Run once")
                .on_click(cx.listener(|view, _, _, cx| view.run_once(cx)))
        });
        let yes = match offer {
            Offer::Install => ui::Button::new("appimage-yes", "Install"),
            Offer::Uninstall => ui::Button::danger("appimage-yes", "Uninstall"),
        };
        let yes = yes.on_click(cx.listener(|view, _, _, cx| view.accept_offer(cx)));
        self.card()
            .w(px(self.fitted(420.0)))
            .p(px(20.0))
            .gap(px(16.0))
            .child(div().text_size(tx(HERO)).font_weight(gpui::FontWeight::SEMIBOLD).child(words))
            .child(div().text_color(quiet()).child(more))
            .child(div().flex().justify_end().gap(sp(S2)).child(no).children(once).child(yes))
            .into_any_element()
    }

    /// Asked before what cannot be undone.
    fn confirm_view(&self, words: &str, verb: &str, cx: &mut Context<Self>) -> AnyElement {
        let no = ui::Button::new("confirm-no", "Cancel").on_click(cx.listener(|view, _, _, cx| {
            view.overlay = None;
            cx.notify();
        }));
        // What cannot be undone says so in red words, never a red fill.
        let yes = ui::Button::danger("confirm-yes", verb.to_string()).on_click(cx.listener(
            |view, _, _, cx| {
                view.in_window(cx, |view, window, cx| view.confirmed(window, cx));
            },
        ));
        self.card()
            .w(px(self.fitted(420.0)))
            .p(px(20.0))
            .gap(px(16.0))
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(words.to_string()),
            )
            .child(div().flex().justify_end().gap(sp(S2)).child(no).child(yes))
            .into_any_element()
    }
}

/// `?`: every key, so nothing needs the mouse.
fn keys_view(width: f32) -> AnyElement {
    const KEYS: [(&str, &str); 35] = [
        ("Enter", "open"),
        ("Space", "Quick Look"),
        ("arrows, h j k l", "move (letters type ahead)"),
        ("Shift + arrows", "select a range"),
        ("Ctrl+A", "select all"),
        ("Backspace, Alt+↑", "up a folder"),
        ("Alt+← / Alt+→", "back / forward"),
        ("Ctrl+L", "type a path, Tab completes"),
        ("Ctrl+F, /", "search; Enter: subfolders"),
        ("Esc", "end the search, clear"),
        ("Ctrl+1 / 2 / 3", "grid / list / columns"),
        ("Ctrl + / Ctrl −", "bigger / smaller icons"),
        ("Ctrl+H", "hidden files"),
        ("Ctrl+I", "preview pane"),
        ("Alt+Enter", "properties"),
        ("F2", "rename"),
        ("Delete, Shift+Delete", "to the trash, delete for good"),
        ("Ctrl+C / X / V", "copy / cut / paste"),
        ("Ctrl+Shift+C", "copy path"),
        ("Ctrl+Z / Ctrl+Shift+Z", "undo / redo"),
        ("Ctrl+Shift+N", "new folder"),
        ("Ctrl+D", "duplicate"),
        ("Ctrl+T / Ctrl+W", "new tab / close tab"),
        ("Ctrl+Tab", "next tab"),
        ("F3", "split in two"),
        ("Tab", "the other pane"),
        ("F5 / F6 in a split", "copy / move to the other pane"),
        ("F5, Ctrl+R", "read again"),
        ("F4", "terminal here"),
        ("Menu, Shift+F10", "the menu"),
        ("Ctrl+N", "new window"),
        ("~", "home"),
        ("Drag + Ctrl", "copy"),
        ("Drag + Shift", "move"),
        ("?", "these keys"),
    ];
    let mut grid = div().flex().flex_wrap().gap_y(px(6.0));
    for (keys, what) in KEYS {
        grid = grid.child(
            div()
                .w(relative(if width < 600.0 { 1.0 } else { 0.5 }))
                .flex()
                .gap(px(10.0))
                .text_size(tx(LABEL))
                .child(div().w(px(150.0)).flex_none().text_color(ink()).child(keys))
                .child(div().flex_1().text_color(quiet()).child(what)),
        );
    }
    ui::dialog_card()
        .id("keys")
        .w(px(width))
        .p(px(22.0))
        .gap(px(14.0))
        .child(div().text_size(tx(HERO)).font_weight(gpui::FontWeight::SEMIBOLD).child("Keys"))
        .child(grid)
        .into_any_element()
}

/// What follows the pointer while dragging: the files as a stack of cards,
/// a picture's own thumbnail on top, how many there are, and their name;
/// all of it just past the pointer's tip, so what it is over stays seen.
pub struct DragView {
    words: SharedString,
    /// The first few, top first.
    cards: Vec<DragCard>,
    count: usize,
    /// Where the pointer took hold, from the corner of what was dragged.
    held: gpui::Point<gpui::Pixels>,
}

/// One card of the stack.
pub enum DragCard {
    Thumb(PathBuf),
    Folder(String),
    File(String, Kind),
}

impl DragCard {
    /// A dragged path's card: its thumbnail when there is one made, else
    /// its kind's picture.
    pub fn of(path: &Path, dir: bool, thumb: Option<PathBuf>) -> DragCard {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match (thumb, dir) {
            (Some(thumb), false) => DragCard::Thumb(thumb),
            (_, true) => DragCard::Folder(name),
            (None, false) => {
                let kind = Kind::of(&name, false);
                DragCard::File(name, kind)
            }
        }
    }
}

/// Cards drawn in a stack at most.
const STACK: usize = 3;
/// A card's side, and how far each card under it peeks out.
const DRAG_CARD: f32 = 64.0;
const PEEK_OUT: f32 = 6.0;

impl DragView {
    /// Files by name alone, each card its kind's picture.
    pub fn files(paths: &[PathBuf]) -> DragView {
        DragView::stack(paths, |path| DragCard::of(path, false, None), Default::default())
    }

    pub fn stack(
        paths: &[PathBuf],
        card: impl Fn(&Path) -> DragCard,
        held: gpui::Point<gpui::Pixels>,
    ) -> DragView {
        let words = match paths {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            _ => count_text(paths.len()),
        };
        let cards = paths.iter().take(STACK).map(|p| card(p)).collect();
        DragView { words: words.into(), cards, count: paths.len(), held }
    }

    pub fn pin(path: &Path) -> DragView {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        DragView { words: name.into(), cards: Vec::new(), count: 1, held: Default::default() }
    }

    pub fn none() -> DragView {
        DragView {
            words: SharedString::default(),
            cards: Vec::new(),
            count: 0,
            held: Default::default(),
        }
    }
}

impl gpui::Render for DragView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.words.is_empty() {
            return div();
        }
        let held = window.modifiers();
        let how = if held.control {
            "Copy"
        } else if held.shift {
            "Move"
        } else {
            ""
        };
        let label = div()
            .flex()
            .items_center()
            .gap(sp(S2))
            .max_w(px(220.0))
            .px(sp(S3))
            .py(px(5.0))
            .rounded_full()
            .bg(theme::card_fill())
            .shadow_lg()
            .text_size(tx(LABEL))
            .text_color(ink())
            .child(div().min_w_0().truncate().child(self.words.clone()))
            .when(!how.is_empty(), |b| b.child(div().flex_none().text_color(quiet()).child(how)));
        if self.cards.is_empty() {
            return div().child(label);
        }
        // The stack: the top card lowest and leftmost, those under it
        // peeking out above and to the right.
        let under = self.cards.len() - 1;
        let side = DRAG_CARD + PEEK_OUT * under as f32;
        let mut stack = div().relative().flex_none().size(px(side));
        for (at, card) in self.cards.iter().enumerate().rev() {
            let art: AnyElement = match card {
                DragCard::Thumb(thumb) => img(thumb.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element(),
                DragCard::Folder(name) => {
                    super::icons::folder_art(44.0, super::icons::folder_colour(name))
                        .into_any_element()
                }
                DragCard::File(name, kind) => {
                    super::icons::file_art(44.0, name, *kind).into_any_element()
                }
            };
            let thumb = matches!(card, DragCard::Thumb(_));
            stack = stack.child(
                div()
                    .absolute()
                    .left(px(PEEK_OUT * at as f32))
                    .top(px(PEEK_OUT * (under - at) as f32))
                    .size(px(DRAG_CARD))
                    .rounded(px(CARD_RADIUS))
                    .overflow_hidden()
                    .bg(theme::card_fill())
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .justify_center()
                    // Those under the top one are quieter.
                    .when(at > 0, |card| card.opacity(0.85))
                    .when(!thumb, |card| card.p(sp(S2)))
                    .child(art),
            );
        }
        if self.count > 1 {
            stack = stack.child(
                div()
                    .absolute()
                    .top(px(-PEEK_OUT))
                    .right(px(-PEEK_OUT))
                    .min_w(px(22.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(theme::accent())
                    .text_color(theme::on_accent())
                    .text_size(tx(CAPTION))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .flex()
                    .justify_center()
                    .child(self.count.to_string()),
            );
        }
        // Just past the tip of the pointer, wherever it took hold.
        div()
            .pl(self.held.x + px(14.0))
            .pt(self.held.y + px(16.0))
            .flex()
            .flex_col()
            .items_start()
            .gap(sp(S2))
            .child(stack)
            .child(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn a_dragged_file_shows_its_thumbnail_or_its_kind() {
        let p = Path::new;
        let thumb = Some(PathBuf::from("/cache/t.png"));
        assert!(matches!(DragCard::of(p("/a/sea.jpg"), false, thumb.clone()), DragCard::Thumb(_)));
        assert!(
            matches!(DragCard::of(p("/a/Photos"), true, thumb), DragCard::Folder(n) if n == "Photos")
        );
        assert!(matches!(DragCard::of(p("/a/b.pdf"), false, None), DragCard::File(_, Kind::Pdf)));
        let many = [PathBuf::from("/a/1"), PathBuf::from("/a/2"), "/a/3".into(), "/a/4".into()];
        let drag =
            DragView::stack(&many, |path| DragCard::of(path, true, None), Default::default());
        assert_eq!((drag.cards.len(), drag.count, drag.words.as_ref()), (3, 4, "4 items"));
    }

    #[test]
    fn text_is_peeked_and_binary_is_not() {
        let dir = scratch("peek");
        std::fs::write(dir.join("a.txt"), "hello\tthere\nwörld").unwrap();
        std::fs::write(dir.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        assert_eq!(peek_text(&dir.join("a.txt")).unwrap(), "hello    there\nwörld");
        assert!(peek_text(&dir.join("b.bin")).is_none());
        // Cut in the middle of a letter at the end: the half is dropped.
        let mut long = "x".repeat(PEEK - 1).into_bytes();
        long.extend("ö".as_bytes());
        std::fs::write(dir.join("c.txt"), &long).unwrap();
        assert_eq!(peek_text(&dir.join("c.txt")).unwrap().len(), PEEK - 1);
        // A named pipe nobody writes to is passed over, not waited on.
        let pipe =
            std::ffi::CString::new(dir.join("p").into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: a valid C string, alive for the call.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        assert!(peek_text(&dir.join("p")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn modes_read_like_ls_and_folders_are_counted() {
        assert_eq!(mode_text(0o754), "rwxr-xr--");
        let dir = scratch("count");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/one"), "12345").unwrap();
        std::fs::write(dir.join("a/b/two"), "123").unwrap();
        assert_eq!(count(&dir, &AtomicBool::new(false), |_, _| {}), (8, 2));
        assert_eq!(count(&dir, &AtomicBool::new(true), |_, _| {}), (0, 0), "stopped at once");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
