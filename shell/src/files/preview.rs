//! Looking at a file without opening it: the preview pane beside the
//! folder, Quick Look over it on Space, and Properties. What they read
//! comes off the UI thread.

use std::{
    cell::Cell,
    io::Read,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::SystemTime,
};

use alhazen_core::demux::{self, Codec, StreamKind};
use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
    relative, uniform_list,
};

use super::{
    FilesView, Many, MenuOn, Overlay, Peek, Slot,
    icons::{glyph as g, mime},
    model::{self, Entry, Kind, count_text, date_text, size_text},
    rename::{self, How},
};
use crate::fileops::{Choice, Clash, Failure};
use crate::theme::{
    self, BODY, CAPTION, CARD_RADIUS, HERO, LABEL, NAME_RADIUS, PANEL_RADIUS, S1, S2, S3, S4,
    alarm, ink, nested, quiet, sp, tx, well,
};
use crate::ui;

/// Text files are read this far for a preview.
const PEEK: usize = 64 * 1024;
/// The things of a folder its preview shows.
const PEEKED: usize = 12;

/// A monospace family that is installed, for code: GPUI knows none by the
/// name "monospace". Looked for once.
fn mono(cx: &gpui::App) -> Option<SharedString> {
    static MONO: std::sync::OnceLock<Option<SharedString>> = std::sync::OnceLock::new();
    MONO.get_or_init(|| {
        let installed = cx.text_system().all_font_names();
        [
            "JetBrains Mono",
            "JetBrainsMono Nerd Font",
            "Fira Code",
            "Source Code Pro",
            "Adwaita Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ]
        .into_iter()
        .find(|name| installed.iter().any(|font| font == name))
        .map(SharedString::from)
    })
    .clone()
}

/// A film's length.
fn length_text(length: std::time::Duration) -> String {
    let secs = length.as_secs();
    match secs / 3600 {
        0 => format!("{}:{:02}", secs / 60, secs % 60),
        hours => format!("{hours}:{:02}:{:02}", secs / 60 % 60, secs % 60),
    }
}

fn codec_text(codec: &Codec) -> String {
    match codec {
        Codec::H264 => "H.264".into(),
        Codec::Hevc => "HEVC".into(),
        Codec::Av1 => "AV1".into(),
        Codec::Vp8 => "VP8".into(),
        Codec::Vp9 => "VP9".into(),
        Codec::ProRes => "ProRes".into(),
        Codec::Aac => "AAC".into(),
        Codec::Mp3 => "MP3".into(),
        Codec::Flac => "FLAC".into(),
        Codec::Pcm(_) => "PCM".into(),
        Codec::Other(name) => name.clone(),
        other => format!("{other:?}"),
    }
}

/// What a picture's, film's or song's header says, without decoding it.
fn facts(path: &Path, kind: Kind) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    // A named pipe would hold the thread until written to.
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return facts;
    }
    if kind == Kind::Image {
        if let Ok((w, h)) = image::image_dimensions(path) {
            facts.push(("Dimensions", format!("{w} × {h}")));
        }
        return facts;
    }
    let file = alhazen_core::Source::File(path.to_path_buf());
    let streams = (|| {
        let mut src = file.open().ok()?;
        let format = demux::probe(src.as_mut()).ok()??;
        let registry = crate::fileops::thumbs::registry();
        Some(registry.open_demuxer(&file, format, src, None).ok()?.streams().to_vec())
    })()
    .unwrap_or_default();
    let want = if kind == Kind::Video { StreamKind::Video } else { StreamKind::Audio };
    let Some(stream) = streams.iter().find(|s| s.kind == want) else { return facts };
    if let Some(length) = stream.duration.filter(|d| !d.is_zero()) {
        facts.push(("Length", length_text(length)));
    }
    if stream.width > 0 && stream.height > 0 {
        facts.push(("Dimensions", format!("{} × {}", stream.width, stream.height)));
    }
    facts.push(("Codec", codec_text(&stream.codec)));
    facts
}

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

/// Who can do what with it, from its mode, in words: a line for its owner,
/// its group and everyone else, those two as one where they may do the same.
pub fn who_can(mode: u32, dir: bool, owner: &str) -> String {
    let can = |shift: u32| {
        let bits = (mode >> shift) & 7;
        // Running is a program's; a folder's bit goes with opening it.
        let able: Vec<&str> = [(4, "open"), (2, "change"), (1, "run")]
            .into_iter()
            .filter(|(bit, word)| bits & bit != 0 && !(dir && *word == "run"))
            .map(|(_, word)| word)
            .collect();
        match able[..] {
            [] => "cannot open it".to_string(),
            [one] => format!("can only {one} it"),
            [one, two] => format!("can {one} and {two} it"),
            _ => "can open, change and run it".to_string(),
        }
    };
    let (own, group, rest) = (can(6), can(3), can(0));
    match group == rest {
        true => format!("{owner} {own}\nEveryone else {rest}"),
        false => format!("{owner} {own}\nIts group {group}\nEveryone else {rest}"),
    }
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

    /// Reads what the preview shows of the chosen file, once per file and
    /// again once it changes.
    pub(super) fn peek_chosen(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane();
        let Some(entry) = pane.folder.entry() else { return };
        let path = entry.path_in(&pane.folder.dir);
        let same = self.peek.as_ref().is_some_and(|(p, _)| *p == path);
        if same && !self.peek_stale {
            return;
        }
        let (dir, kind, size) = (entry.dir, entry.kind, entry.size);
        let (sort, rev, hidden) = (pane.folder.sort, pane.folder.rev, pane.folder.hidden);
        // Read again, it keeps showing what it showed.
        if !same {
            self.peek = Some((path.clone(), Peek::Coming));
        }
        self.peek_stale = false;
        let wanted = path.clone();
        let work = cx.background_executor().spawn(async move {
            if dir {
                let all = model::read(&path).unwrap_or_default();
                let mut order = model::arrange(&all, sort, rev, hidden, "");
                // Pictures and films first: they say what is in there.
                order.sort_by_key(|&i| !matches!(all[i].kind, Kind::Image | Kind::Video));
                let first = order.iter().take(PEEKED).map(|&i| all[i].clone()).collect();
                return Peek::Folder(first, order.len());
            }
            if matches!(kind, Kind::Image | Kind::Video | Kind::Audio) {
                return Peek::Facts(facts(&path, kind));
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

    /// The first things of a folder as small pictures, `size` wide, each over
    /// its name, and how many more there are.
    fn folder_grid(
        &mut self,
        dir: &Path,
        items: &[Entry],
        total: usize,
        size: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut grid = div().w_full().flex().flex_wrap().justify_center().gap(sp(S2));
        for entry in items {
            let pictured = matches!(entry.kind, Kind::Image | Kind::Video) && !entry.dir;
            let thumb = pictured.then(|| self.want_thumb(entry.path_in(dir), cx)).flatten();
            let art = match thumb {
                // Filling their squares, so the grid reads as one.
                Some(thumb) => ui::picture(thumb)
                    .size(px(size))
                    .object_fit(gpui::ObjectFit::Cover)
                    .rounded(px(NAME_RADIUS))
                    .into_any_element(),
                None => self.entry_art(dir, entry, size, cx),
            };
            let name = SharedString::from(entry.shown().to_string());
            let name = div().w_full().truncate().text_center().text_size(tx(CAPTION)).child(name);
            // Room past the picture for the name, and none between two names
            // but the gap.
            let cell = div().flex_none().w(px(size + 2.0 * S2)).flex().flex_col().items_center();
            grid = grid.child(cell.gap(sp(S1)).child(div().size(px(size)).child(art)).child(name));
        }
        let more = total.saturating_sub(items.len());
        let more = (more > 0).then(|| {
            div()
                .w_full()
                .text_center()
                .text_size(tx(CAPTION))
                .text_color(quiet())
                .child(format!("and {more} more"))
        });
        grid.children(more)
    }

    /// Beside the folder: the chosen file large, what it is, what can be
    /// done with it and its first lines; or what the selection adds up to.
    pub(super) fn preview_pane(&mut self, _width: f32, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.pane();
        let col = div()
            .id("preview")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .gap(sp(S3))
            .p(sp(S4));
        if pane.sel.len() > 1 {
            return self.many_view(col, cx);
        }
        let Some(entry) = pane.folder.entry().cloned() else {
            return col
                .justify_center()
                .child(div().text_color(quiet()).child("Nothing chosen"))
                .into_any_element();
        };
        let dir = pane.folder.dir.clone();
        let path = entry.path_in(&dir);
        let peek = self.peek_for(&path).cloned();
        // A thumbnail, not the picture: arrowing through photos never
        // keeps a dozen full-size ones in memory.
        let thumb = (matches!(entry.kind, Kind::Image | Kind::Video) && !entry.dir)
            .then(|| self.want_thumb(path.clone(), cx))
            .flatten();
        let mut kind = entry.kind_text.to_string();
        let big: AnyElement = match (&peek, thumb) {
            (Some(Peek::Folder(items, total)), _) => {
                kind += &format!(" · {}", count_text(*total));
                match items.is_empty() {
                    true => self.entry_art(&dir, &entry, 128.0, cx),
                    false => self.folder_grid(&path, items, *total, 56.0, cx).into_any_element(),
                }
            }
            (_, Some(thumb)) => ui::picture(thumb)
                .w_full()
                // one-off: a picture's frame, not a control.
                .h(px(180.0))
                .object_fit(gpui::ObjectFit::Contain)
                .rounded(px(nested(CARD_RADIUS, S2)))
                .into_any_element(),
            _ => self.entry_art(&dir, &entry, 128.0, cx),
        };
        if !entry.dir {
            kind += &format!(" · {}", entry.size_text);
        }
        let mut facts = vec![("Modified", entry.date_text.to_string())];
        if let Some(within) = entry.within() {
            facts.push(("Where", within.to_string()));
        }
        if let Some(Peek::Facts(more)) = &peek {
            facts.extend(more.iter().cloned());
        }
        let col = col
            .child(big)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(sp(S1))
                    .text_center()
                    .child(
                        div()
                            .text_size(tx(BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(entry.shown().to_string())),
                    )
                    .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(kind)),
            )
            .child(details(facts))
            .child(self.preview_actions(cx));
        match peek {
            Some(Peek::Text(text)) => col.child(
                excerpt(&text, (entry.kind == Kind::Code).then(|| mono(cx)).flatten(), 40)
                    .flex_none()
                    .w_full()
                    .p(sp(S3))
                    .rounded(px(nested(CARD_RADIUS, S2)))
                    .bg(well())
                    .text_size(tx(CAPTION)),
            ),
            _ => col,
        }
        .into_any_element()
    }

    /// Several chosen: their pictures in a stack, and what they add up to.
    fn many_view(&mut self, col: gpui::Stateful<Div>, cx: &mut Context<Self>) -> AnyElement {
        const ART: f32 = 96.0;
        const ASIDE: f32 = 22.0;
        let pane = self.pane();
        let f = &pane.folder;
        let chosen = f.order.iter().map(|&i| &f.entries[i]).filter(|e| pane.sel.has(&e.name));
        let size: u64 = chosen.clone().map(|e| e.size).sum();
        let first: Vec<Entry> = chosen.take(3).cloned().collect();
        let (dir, many) = (f.dir.clone(), pane.sel.len());
        let under = first.len().saturating_sub(1) as f32;
        let mut stack =
            div().relative().flex_none().w(px(ART + ASIDE * 2.0 * under)).h(px(ART + S3 * under));
        // The furthest first: each further back is higher and to a side.
        for (at, entry) in first.iter().enumerate().rev() {
            let art = self.entry_art(&dir, entry, ART, cx);
            let x = match at {
                0 => ASIDE * under,
                1 => 0.0,
                _ => ASIDE * 2.0 * under,
            };
            let y = S3 * (under - at.min(1) as f32);
            stack = stack.child(div().absolute().left(px(x)).top(px(y)).child(art));
        }
        col.justify_center()
            .child(stack)
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} selected", count_text(many))),
            )
            .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(size_text(size)))
            .into_any_element()
    }

    /// Open, Send and the rest of the file's menu.
    fn preview_actions(&mut self, cx: &mut Context<Self>) -> Div {
        let place = self.preview_place.clone();
        let more = place.clone();
        div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(sp(S2))
            .child(
                ui::Button::new("preview-open", "Open")
                    .on_click(cx.listener(|view, _, window, cx| view.open(window, cx))),
            )
            .child(ui::Button::new("preview-send", "Send").on_click(
                cx.listener(|view, _, _, cx| {
                    crate::nearby::send_to(view.pane().chosen_paths(), cx)
                }),
            ))
            .child(ui::Button::icon("preview-more", g::DOTS, "More").place(&place).on_click(
                cx.listener(move |view, _, window, cx| {
                    view.open_menu(MenuOn::Files, Some(more.over(g::DOTS)), window, cx)
                }),
            ))
    }

    pub(super) fn overlay_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.overlay.as_ref()?;
        // The card is on a surface of its own: here only what closes it on a
        // click. Quick Look without popup glass has none, and is drawn here.
        let here = matches!(self.overlay, Some(Overlay::Look)) && !ui::popover_glass();
        let card = here.then(|| self.dialog_view(window, cx)).flatten();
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
            Overlay::Keys => {
                keys_view(self.fitted(720.0), f32::from(self.window_size.height) * 0.8)
            }
            Overlay::Clash(_, clash, all) => self.clash_view(clash.clone(), *all, cx),
            Overlay::Failures(title, failures) => self.failures_view(title, failures, cx),
            Overlay::Confirm(words, _) => self.confirm_view(words, "Delete", cx),
            Overlay::Replace(words, _) => self.confirm_view(words, "Replace", cx),
            Overlay::Rename(many) => self.rename_view(many, cx),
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
            Overlay::Confirm(..) | Overlay::Replace(..) => fitted(420.0),
            Overlay::Rename(_) => fitted(520.0),
        })
    }

    /// A dialog's width, narrower in a narrow window.
    fn fitted(&self, want: f32) -> f32 {
        want.min(f32::from(self.window_size.width) - 2.0 * S4)
    }

    /// Opens, keeps or closes what the dialog is on: under the island like
    /// every dialog, but Quick Look, which pours out of the window's title.
    pub(super) fn pour_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        (self.window_size, self.handle) = (size, Some(window.window_handle()));
        let look = matches!(self.overlay, Some(Overlay::Look));
        let width = self.dialog_width(size);
        let peek = width.filter(|_| look && ui::popover_glass());
        let ask = width.filter(|_| !look);
        if self.under.as_ref().map(|u| u.width) != ask {
            if let Some(old) = self.under.take() {
                old.close(cx);
            }
            self.under =
                ask.map(|width| crate::under::island(cx.entity(), width, Self::dialog_view, cx));
        }
        if self.poured.as_ref().map(|p| p.width) == peek {
            return;
        }
        // Quick Look follows the window's width: the same popup, wider.
        if let (Some(poured), Some(width)) = (&mut self.poured, peek) {
            return poured.resize(width, cx);
        }
        if let Some(old) = self.poured.take() {
            old.close(cx);
        }
        self.poured = peek.map(|width| {
            let to = gpui::point((size.width - px(width)) / 2.0, size.height * 0.08);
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

    /// Quick Look: the file large, over the folder, on a card so its words
    /// read over anything. Pictures at full size with zoom (+ and -), text
    /// in a view of its own, a folder's things as small pictures, the rest
    /// as a big picture with what is known of it. Arrows go to the next.
    fn look_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.pane();
        let entry = pane.folder.entry()?.clone();
        let path = entry.path_in(&pane.folder.dir);
        let pane_dir = pane.folder.dir.clone();
        let size = self.window_size;
        let (w, h) = (f32::from(size.width) * 0.82, f32::from(size.height) * 0.84);
        let zoom = self.look_zoom;
        let peek = self.peek_for(&path).cloned();
        let centred = || {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(sp(S3))
                .p(sp(S4))
        };
        let body: AnyElement = match (entry.kind, &peek) {
            (Kind::Image, _) if !entry.dir => div()
                .id("look-scroll")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .child(
                    ui::picture(path.clone())
                        .w(relative(zoom))
                        .h(relative(zoom))
                        .object_fit(gpui::ObjectFit::Contain),
                )
                .into_any_element(),
            (kind, Some(Peek::Text(text))) => {
                excerpt(text, (kind == Kind::Code).then(|| mono(cx)).flatten(), 2000)
                    .id("look-text")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(sp(S4))
                    .text_size(tx(LABEL))
                    .into_any_element()
            }
            (_, Some(Peek::Folder(items, total))) if !items.is_empty() => {
                let grid = self.folder_grid(&path, items, *total, 96.0, cx);
                centred().child(grid.max_w(px(760.0))).into_any_element()
            }
            _ => {
                let mut facts = Vec::new();
                if let Some(Peek::Folder(_, total)) = &peek {
                    facts.push(("Holds", count_text(*total)));
                }
                if let Some(Peek::Facts(more)) = &peek {
                    facts.extend(more.iter().cloned());
                }
                facts.push(("Modified", entry.date_text.to_string()));
                let art = self.entry_art(&pane_dir, &entry, 192.0, cx);
                centred().child(art).child(details(facts).max_w(px(320.0))).into_any_element()
            }
        };
        let open = ui::Button::new("look-open", "Open").on_click(cx.listener(|view, _, _, cx| {
            view.overlay = None;
            view.in_window(cx, |view, window, cx| view.open(window, cx));
            cx.notify();
        }));
        let close = ui::Button::icon("look-close", g::CLOSE, "Close").on_click(cx.listener(
            |view, _, _, cx| {
                view.overlay = None;
                cx.notify();
            },
        ));
        let mut about = entry.kind_text.to_string();
        if !entry.dir {
            about += &format!(" · {}", entry.size_text);
        } else if let Some(Peek::Folder(_, total)) = &peek {
            about += &format!(" · {}", count_text(*total));
        }
        if zoom > 1.0 {
            about += &format!(" · {:.0}%", zoom * 100.0);
        }
        // What needs no more room gets no more: a picture and a page do.
        let roomy =
            !entry.dir && (entry.kind == Kind::Image || matches!(peek, Some(Peek::Text(_))));
        // one-off: two rows of a folder's things with their names.
        let h = if roomy { h } else { h.min(440.0) };
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(S3))
            .px(sp(S2))
            .pb(sp(S1))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(sp(S2))
                    .child(
                        div()
                            .truncate()
                            .text_size(tx(HERO))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(entry.shown().to_string())),
                    )
                    .child(div().text_size(tx(CAPTION)).text_color(quiet()).child(about)),
            )
            .child(open)
            .child(close);
        Some(
            self.card()
                .w(px(w))
                .h(px(h))
                .p(sp(S2))
                .gap(sp(S2))
                .text_color(ink())
                .rounded(px(PANEL_RADIUS))
                // Its name and buttons on the glass, the file on a card.
                .child(head)
                .child(ui::Card::new().fill().child(body))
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
                    .child(row("Permissions", who_can(meta.mode, meta.dir, &meta.owner)));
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

    /// Renaming many: how, what is typed, and each old name beside its new
    /// one, the ones that may not be marked.
    fn rename_view(&self, many: &Many, cx: &mut Context<Self>) -> AnyElement {
        let at = many.at;
        let field = |cx: &mut Context<Self>, slot: Slot, ask: &'static str| {
            let line = &many.lines[slot.line().unwrap_or(0)];
            let here = at == slot;
            ui::Field::text(ask, ask)
                .value(line.text.clone())
                .selected(here.then(|| line.selected()).flatten())
                .caret(here.then_some(line.cursor))
                .focused(here)
                .on_click(rename_click(slot, cx))
        };
        let how = match many.rule.how {
            How::Replace => 0,
            How::Add => 1,
            How::Number => 2,
        };
        let how = ui::choice("rename-how", ["Replace text", "Add text", "Number"], how)
            .focused(at == Slot::How)
            .on_change(rename_change(cx, |many, to| {
                many.at = Slot::How;
                many.how([How::Replace, How::Add, How::Number][to.min(2)]);
            }));
        let typed = match many.rule.how {
            How::Replace => div()
                .flex()
                .flex_col()
                .gap(sp(S2))
                .child(field(cx, Slot::Find, "Find"))
                .child(field(cx, Slot::With, "Replace with")),
            How::Add => div()
                .flex()
                .items_center()
                .gap(sp(S2))
                .child(div().flex_1().min_w_0().child(field(cx, Slot::Add, "Text to add")))
                .child(
                    ui::choice("rename-side", ["Before", "After"], !many.rule.before as usize)
                        .focused(at == Slot::Side)
                        .on_change(rename_change(cx, |many, to| {
                            (many.at, many.rule.before) = (Slot::Side, to == 0);
                            many.plan();
                        })),
                ),
            How::Number => div()
                .flex()
                .items_center()
                .gap(sp(S2))
                .child(div().flex_1().min_w_0().child(field(cx, Slot::Name, "Name")))
                .child(div().text_size(tx(LABEL)).text_color(quiet()).child("Start at"))
                .child(div().w(px(96.0)).flex_none().child(field(cx, Slot::Start, "1"))),
        };
        // A number keeps each ending: there is nothing to ask.
        let endings = (many.rule.how != How::Number).then(|| {
            let toggle = cx.listener(|view: &mut Self, on: &bool, _, cx| {
                if let Some(Overlay::Rename(many)) = &mut view.overlay {
                    (many.at, many.rule.endings) = (Slot::Endings, *on);
                    many.plan();
                    cx.notify();
                }
            });
            div()
                .flex()
                .items_center()
                .text_size(tx(LABEL))
                .child(div().flex_1().child("Change endings too"))
                .child(
                    ui::switch("rename-endings", many.rule.endings)
                        .name("Change endings too")
                        .focused(at == Slot::Endings)
                        .on_toggle(toggle),
                )
        });
        let rows = many.rows.clone();
        let height = rows.len().min(RENAME_ROWS) as f32 * RENAME_ROW;
        let list = uniform_list("rename-rows", rows.len(), move |range, _, _| {
            range.map(|n| renamed_row(&rows[n])).collect::<Vec<_>>()
        })
        .h(px(height));
        let wrong = many.rows.iter().filter(|row| row.problem.is_some()).count();
        let changing = many.rows.iter().filter(|row| row.changes()).count();
        let (says, warn) = match (wrong, changing) {
            (0, 0) => ("Nothing changes yet".to_string(), false),
            (0, n) => (format!("{n} of {} change", many.rows.len()), false),
            (1, _) => ("1 name can't be used".to_string(), true),
            (n, _) => (format!("{n} names can't be used"), true),
        };
        let no = ui::Button::new("rename-no", "Cancel").focused(at == Slot::Cancel).on_click(
            cx.listener(|view, _, _, cx| {
                view.overlay = None;
                cx.notify();
            }),
        );
        let yes = ui::Button::primary("rename-yes", "Rename")
            .focused(at == Slot::Go)
            .disabled(many.ready().is_none())
            .on_click(cx.listener(|view, _, _, cx| view.apply_rename(cx)));
        self.card()
            .w(px(self.fitted(520.0)))
            .p(px(20.0))
            .gap(sp(S3))
            .child(
                div()
                    .text_size(tx(HERO))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Rename {}", count_text(many.items.len()))),
            )
            .child(div().flex().child(how))
            .child(typed)
            .children(endings)
            .child(ui::Card::new().child(div().p(sp(S2)).child(list)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(S2))
                    .child(
                        div()
                            .flex_1()
                            .text_size(tx(CAPTION))
                            .text_color(if warn { alarm() } else { quiet() })
                            .child(says),
                    )
                    .child(no)
                    .child(yes),
            )
            .into_any_element()
    }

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

/// The height of a line of the rename list, and how many show at once.
const RENAME_ROW: f32 = 26.0;
const RENAME_ROWS: usize = 7;

fn renamed_row(row: &rename::Row) -> Div {
    let words = |name: &std::ffi::OsStr| SharedString::from(name.to_string_lossy().into_owned());
    let half = || div().flex_1().min_w_0().truncate();
    let new = match row.changes() {
        true => ink(),
        false => quiet(),
    };
    div()
        .w_full()
        .h(px(RENAME_ROW))
        .flex()
        .items_center()
        .gap(sp(S2))
        .px(sp(S1))
        .text_size(tx(LABEL))
        .child(half().text_color(quiet()).child(words(row.old())))
        .child(div().flex_none().text_color(quiet()).child("→"))
        .child(
            half()
                .text_color(if row.problem.is_some() { alarm() } else { new })
                .child(words(&row.new)),
        )
        .children(row.problem.map(|problem| {
            div().flex_none().text_size(tx(CAPTION)).text_color(alarm()).child(problem.words())
        }))
}

/// A click that puts the keys on a part of the rename dialog.
fn rename_click(
    slot: Slot,
    cx: &mut Context<FilesView>,
) -> Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)> {
    Box::new(cx.listener(move |view, _, _, cx| {
        if let Some(Overlay::Rename(many)) = &mut view.overlay {
            many.at = slot;
            cx.notify();
        }
    }))
}

/// A choice made in it.
fn rename_change(
    cx: &mut Context<FilesView>,
    what: fn(&mut Many, usize),
) -> Box<dyn Fn(&usize, &mut Window, &mut gpui::App)> {
    Box::new(cx.listener(move |view, to: &usize, _, cx| {
        if let Some(Overlay::Rename(many)) = &mut view.overlay {
            what(many, *to);
            cx.notify();
        }
    }))
}

/// Facts, a line each: its name at one edge, what it is at the other.
fn details(facts: Vec<(&'static str, String)>) -> Div {
    let line = |(label, value): (&'static str, String)| {
        div()
            .flex()
            .gap(sp(S3))
            .child(div().flex_none().text_color(quiet()).child(label))
            .child(div().flex_1().min_w_0().text_right().child(value))
    };
    div()
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .gap(sp(S1))
        .text_size(tx(CAPTION))
        .children(facts.into_iter().map(line))
}

/// The first `most` lines of a text: code as written, in its `mono` family
/// and cut where it is too wide; words as words, wrapped.
fn excerpt(text: &str, mono: Option<SharedString>, most: usize) -> Div {
    let code = mono.is_some();
    let lines = text.lines().take(most).map(|line| {
        let words = SharedString::from(line.to_string());
        let line = div().flex_none().min_h(px(18.0)).line_height(px(18.0));
        match code {
            true => line.truncate().child(words),
            false => line.child(words),
        }
    });
    let view = div().flex().flex_col().overflow_hidden().text_color(ink()).children(lines);
    match mono {
        Some(family) => view.font_family(family),
        None => view,
    }
}

/// `?`: every key, by what it is for, so nothing needs the mouse. `most` is
/// how tall it gets before it scrolls.
fn keys_view(width: f32, most: f32) -> AnyElement {
    type Keys = &'static [(&'static str, &'static str)];
    const LEFT: &[(&str, Keys)] = &[
        (
            "Going places",
            &[
                ("Enter", "open"),
                ("Space", "Quick Look"),
                ("Backspace, Alt+↑", "up a folder"),
                ("Alt+← / Alt+→", "back / forward"),
                ("~", "home"),
                ("Ctrl+L", "type a path, Tab completes"),
                ("Ctrl+F, /", "search, Enter for subfolders"),
                ("Esc", "end the search, clear"),
            ],
        ),
        (
            "Choosing",
            &[
                ("Arrows, h j k l", "move, or type a name"),
                ("Shift + arrows", "select what is between"),
                ("Ctrl + arrows", "move without selecting"),
                ("Ctrl+Space", "add or take out one"),
                ("Ctrl+A", "select all"),
            ],
        ),
        (
            "Controls",
            &[
                ("Tab, Shift+Tab", "to the buttons and places"),
                ("F10", "the ⋯ menu"),
                ("Menu, Shift+F10", "the menu of what is chosen"),
            ],
        ),
    ];
    const RIGHT: &[(&str, Keys)] = &[
        (
            "Files",
            &[
                ("Ctrl+C / X / V", "copy / cut / paste"),
                ("Ctrl+D", "duplicate"),
                ("F2", "rename"),
                ("Delete", "to the trash"),
                ("Shift+Delete", "delete for good"),
                ("Ctrl+Z / Ctrl+Shift+Z", "undo / redo"),
                ("Ctrl+Shift+N", "new folder"),
                ("Ctrl+Shift+C", "copy the path"),
                ("Alt+Enter", "properties"),
                ("F4", "terminal here"),
                ("Drag + Ctrl / Shift", "copy / move"),
            ],
        ),
        (
            "The window",
            &[
                ("Ctrl+1 / 2 / 3", "icons / list / columns"),
                ("Ctrl + / Ctrl −", "bigger / smaller icons"),
                ("Ctrl+H / Ctrl+I", "hidden files / preview"),
                ("Ctrl+T / Ctrl+W", "new tab / close tab"),
                ("Ctrl+Tab", "next tab"),
                ("F3", "split in two, Tab to the other"),
                ("F5 / F6 in a split", "copy / move to the other"),
                ("Ctrl+R", "read again"),
            ],
        ),
    ];
    let column = |groups: &[(&'static str, Keys)]| {
        div().flex_1().min_w_0().flex().flex_col().gap(sp(S3)).children(groups.iter().map(
            |(name, keys)| {
                let title = div().text_size(tx(LABEL)).font_weight(gpui::FontWeight::SEMIBOLD);
                let title = title.text_color(ink()).child(*name);
                let lines = keys.iter().map(|(keys, what)| {
                    div()
                        .flex()
                        .gap(px(10.0))
                        .text_size(tx(LABEL))
                        .child(div().w(px(142.0)).flex_none().text_color(ink()).child(*keys))
                        .child(div().flex_1().min_w_0().text_color(quiet()).child(*what))
                });
                div().flex().flex_col().gap(px(4.0)).child(title).children(lines)
            },
        ))
    };
    let narrow = width < 600.0;
    let groups = div()
        .id("keys-list")
        .max_h(px(most))
        .overflow_y_scroll()
        .flex()
        .gap(sp(S4))
        .when(narrow, |b| b.flex_col())
        .child(column(LEFT))
        .child(column(RIGHT));
    ui::dialog_card()
        .id("keys")
        .w(px(width))
        .p(px(22.0))
        .gap(px(14.0))
        .child(div().text_size(tx(HERO)).font_weight(gpui::FontWeight::SEMIBOLD).child("Keys"))
        .child(groups)
        .into_any_element()
}

thread_local! {
    /// What letting go of a drag would do where it is now, told by what it
    /// is over as that is drawn, the innermost last.
    static OVER: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

pub(super) fn over(words: &'static str) {
    OVER.set(words);
}

impl super::Dragged {
    /// It is over the folder `into`, on the filesystem `dev` where that is
    /// known: whether it would be copied or moved there, or neither.
    pub(super) fn over(&self, into: &Path, dev: Option<u64>, window: &Window) {
        let held = window.modifiers();
        over(match dev {
            _ if into == self.from || into == self.path => "",
            Some(dev) if super::drop_copies(held.control, held.shift, Some(self.dev), dev) => {
                "Copy"
            }
            Some(_) => "Move",
            None if held.control => "Copy",
            None if held.shift => "Move",
            None => "",
        });
    }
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
    /// What letting go would do, as the last frame found.
    over: Rc<Cell<&'static str>>,
}

/// One card of the stack.
pub enum DragCard {
    Thumb(PathBuf),
    /// A folder's colour and the glyph on its front.
    Folder(jelly_ui::art::Rgb, Option<&'static [u8]>),
    File(String, Kind),
}

impl DragCard {
    /// A dragged path's card: its thumbnail when there is one made, else
    /// its kind's picture.
    pub fn of(
        path: &Path,
        dir: bool,
        thumb: Option<PathBuf>,
        (colour, glyph): (jelly_ui::art::Rgb, Option<&'static [u8]>),
    ) -> DragCard {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match (thumb, dir) {
            (Some(thumb), false) => DragCard::Thumb(thumb),
            (_, true) => DragCard::Folder(colour, glyph),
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
        let plain =
            |path: &Path| DragCard::of(path, false, None, (super::icons::folder_colour(""), None));
        DragView::stack(paths, plain, Default::default())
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
        DragView { words: words.into(), cards, count: paths.len(), held, over: Rc::default() }
    }

    pub fn pin(path: &Path) -> DragView {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        DragView { words: name.into(), count: 1, ..DragView::none() }
    }

    pub fn none() -> DragView {
        DragView {
            words: SharedString::default(),
            cards: Vec::new(),
            count: 0,
            held: Default::default(),
            over: Rc::default(),
        }
    }
}

impl gpui::Render for DragView {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // GPUI draws a drag in every window it draws meanwhile, the bar's
        // pills too: only the one the pointer is on shows it.
        if self.words.is_empty() || !window.is_window_hovered() {
            return div();
        }
        let how = self.over.get();
        // Drawn after all it could be over, which has told by then: one more
        // frame when that is something new.
        let shown = self.over.clone();
        let hear = gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let now = OVER.take();
                if shown.replace(now) != now {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
        );
        let label = div()
            .relative()
            .child(ui::over_lenses())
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
            .when(!how.is_empty(), |b| b.child(div().flex_none().text_color(quiet()).child(how)))
            .child(hear.absolute().size_0());
        if self.cards.is_empty() {
            return div().child(label);
        }
        // The stack: the top card lowest and leftmost, those under it
        // peeking out above and to the right.
        let under = self.cards.len() - 1;
        let side = DRAG_CARD + PEEK_OUT * under as f32;
        let mut stack = div().relative().flex_none().size(px(side)).child(ui::over_lenses());
        for (at, card) in self.cards.iter().enumerate().rev() {
            let art: AnyElement = match card {
                DragCard::Thumb(thumb) => ui::picture(thumb.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .into_any_element(),
                DragCard::Folder(colour, glyph) => {
                    ui::folder_art(44.0, *colour, Vec::new(), *glyph).into_any_element()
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
        let rose = (crate::theme::ROSE, None);
        let of = |path, dir, thumb| DragCard::of(p(path), dir, thumb, rose);
        assert!(matches!(of("/a/sea.jpg", false, thumb.clone()), DragCard::Thumb(_)));
        assert!(matches!(
            of("/a/Photos", true, thumb),
            DragCard::Folder(colour, None) if colour == rose.0
        ));
        assert!(matches!(of("/a/b.pdf", false, None), DragCard::File(_, Kind::Pdf)));
        let many = [PathBuf::from("/a/1"), PathBuf::from("/a/2"), "/a/3".into(), "/a/4".into()];
        let drag =
            DragView::stack(&many, |path| DragCard::of(path, true, None, rose), Default::default());
        assert_eq!((drag.cards.len(), drag.count, drag.words.as_ref()), (3, 4, "4 items"));
    }

    #[test]
    fn a_song_says_its_length_from_its_header() {
        // Two seconds of silence: 8 kHz, one channel, 16 bits.
        let data = 32_000u32;
        let mut wav = Vec::from(*b"RIFF");
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend([16, 0, 0, 0, 1, 0, 1, 0]);
        wav.extend(8_000u32.to_le_bytes());
        wav.extend(16_000u32.to_le_bytes());
        wav.extend([2, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend(data.to_le_bytes());
        wav.resize(wav.len() + data as usize, 0);
        let path = std::env::temp_dir().join(format!("jelly-facts-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let said = facts(&path, Kind::Audio);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(said.first(), Some(&("Length", "0:02".to_string())), "{said:?}");
    }

    #[test]
    fn a_length_reads_as_a_clock() {
        let s = std::time::Duration::from_secs;
        assert_eq!(length_text(s(65)), "1:05");
        assert_eq!(length_text(s(3 * 3600 + 7)), "3:00:07");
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
    fn permissions_are_words_and_folders_are_counted() {
        let words = who_can(0o754, false, "ann");
        let all = "ann can open, change and run it\nIts group can open and run it";
        assert_eq!(words, format!("{all}\nEveryone else can only open it"));
        let words = who_can(0o700, true, "ann");
        assert_eq!(words, "ann can open and change it\nEveryone else cannot open it");
        let dir = scratch("count");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/one"), "12345").unwrap();
        std::fs::write(dir.join("a/b/two"), "123").unwrap();
        assert_eq!(count(&dir, &AtomicBool::new(false), |_, _| {}), (8, 2));
        assert_eq!(count(&dir, &AtomicBool::new(true), |_, _| {}), (0, 0), "stopped at once");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
