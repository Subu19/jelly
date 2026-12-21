//! Files as a file chooser: an app's Open or Save dialog (asked over the
//! portal, see `crate::chooser`) and Settings' wallpaper are this same
//! window, with the app's filters and a bar below to answer with. What it
//! decides is here as plain functions; the window only shows it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use futures::channel::oneshot;
use gpui::{AnyElement, Context, Hsla, SharedString, Window, div, prelude::*, px};

use super::{
    Field, FilesView, MenuOn, Overlay, Which,
    chrome::{Act, Item},
    model::{Line, Mode},
};
use crate::theme::{LABEL, S2, S3, quiet, sp, tx};

/// Its own app id, so the compositor floats it at its size.
pub const APP_ID: &str = "jelly-files-picker";
pub const SIZE: (f32, f32) = (960.0, 600.0);

/// What an app lets choose by: a name, and globs or MIME types.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub name: String,
    pub globs: Vec<String>,
    pub mimes: Vec<String>,
}

impl Filter {
    pub fn globs(name: &str, globs: &[&str]) -> Filter {
        let globs = globs.iter().map(|g| g.to_string()).collect();
        Filter { name: name.into(), globs, mimes: Vec::new() }
    }

    /// Lets no file through: choosing a folder.
    pub fn folders() -> Filter {
        Filter { name: "Folders".into(), ..Filter::default() }
    }

    /// Whether a file of this name shows. Globs are matched without
    /// regard to case: apps write `*.png` and mean `sea.PNG` too.
    pub fn lets(&self, name: &str) -> bool {
        let name = name.rsplit('/').next().unwrap_or(name);
        let low: Vec<char> = name.to_lowercase().chars().collect();
        let by_glob = |g: &String| glob(&g.to_lowercase().chars().collect::<Vec<_>>(), &low);
        // shortcut: a MIME type is known by the name's ending only, so a
        // file without one (`README`) never fits `text/plain`.
        let mime = super::icons::mime(name, false);
        self.globs.iter().any(by_glob) || self.mimes.iter().any(|m| mime_lets(m, mime))
    }
}

/// `*`, `?` and `[a-z]` (`[!a]` for all but), as shells match.
fn glob(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|at| glob(rest, &name[at..])),
        Some(('?', rest)) => !name.is_empty() && glob(rest, &name[1..]),
        Some(('[', rest)) if rest.contains(&']') => {
            let end = rest.iter().position(|&c| c == ']').unwrap_or_default();
            let Some((&c, after)) = name.split_first() else { return false };
            in_class(&rest[..end], c) && glob(&rest[end + 1..], after)
        }
        Some((p, rest)) => name.first() == Some(p) && glob(rest, &name[1..]),
    }
}

fn in_class(class: &[char], c: char) -> bool {
    let (not, class) = match class.split_first() {
        Some(('!' | '^', rest)) => (true, rest),
        _ => (false, class),
    };
    let mut at = 0;
    let mut found = false;
    while at < class.len() {
        if at + 2 < class.len() && class[at + 1] == '-' {
            found |= (class[at]..=class[at + 2]).contains(&c);
            at += 3;
        } else {
            found |= class[at] == c;
            at += 1;
        }
    }
    found != not
}

fn mime_lets(wanted: &str, mime: &str) -> bool {
    match wanted {
        "*/*" | "application/octet-stream" => true,
        _ if mime.is_empty() => false,
        _ => {
            wanted == mime
                || wanted
                    .strip_suffix("/*")
                    .is_some_and(|kind| mime.split('/').next() == Some(kind))
        }
    }
}

/// An app's extra question, like "Encoding": its options, or none for a
/// tick box (`"true"` or `"false"`), and what is chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub chosen: String,
}

impl Choice {
    pub fn ticked(&self) -> bool {
        self.chosen == "true"
    }
}

/// What is asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// Who asks, as the portal names it, to remember where it was last.
    pub app: String,
    pub title: String,
    /// The app's word for the button, else ours.
    pub accept: Option<String>,
    pub filters: Vec<Filter>,
    /// Which filter is in use.
    pub filter: usize,
    pub multiple: bool,
    /// Choosing folders, not files.
    pub folders: bool,
    /// Saving one file: the name to start with.
    pub save: Option<String>,
    /// Saving several: their names, into the folder chosen.
    pub files: Vec<PathBuf>,
    pub choices: Vec<Choice>,
    /// Where to start.
    pub folder: Option<PathBuf>,
}

impl Ask {
    /// Settings' wallpaper: one picture or video Jelly can show.
    pub fn picture(folder: Option<PathBuf>) -> Ask {
        // As `walls::is_picture` and `jelly_core::config::is_video` take them.
        let kinds =
            ["*.jpg", "*.jpeg", "*.png", "*.webp", "*.mp4", "*.webm", "*.mkv", "*.mov", "*.m4v"];
        Ask {
            app: "jelly-wallpaper".into(),
            title: "Choose a wallpaper".into(),
            accept: Some("Use".into()),
            filters: vec![Filter::globs("Pictures and videos", &kinds)],
            folder,
            ..Ask::default()
        }
    }

    /// Reel: one video to play.
    pub fn video() -> Ask {
        let kinds = ["*.mp4", "*.m4v", "*.mkv", "*.webm", "*.mov", "*.avi", "*.ts", "*.ogv"];
        Ask {
            app: "jelly-reel".into(),
            title: "Open a video".into(),
            accept: Some("Play".into()),
            filters: vec![Filter::globs("Videos", &kinds)],
            ..Ask::default()
        }
    }

    pub fn saving(&self) -> bool {
        self.save.is_some() || !self.files.is_empty()
    }

    pub fn accept_word(&self) -> String {
        let ours = match () {
            _ if self.saving() => "Save",
            _ if self.folders => "Choose",
            _ => "Open",
        };
        // GTK apps send mnemonics: `_Open`.
        let theirs = self.accept.as_deref().map(|a| a.replace('_', ""));
        theirs.filter(|a| !a.trim().is_empty()).unwrap_or_else(|| ours.into())
    }

    /// What files show: in a folder chooser none, else the filter's.
    pub fn only(&self) -> Option<Arc<Filter>> {
        match self.folders || !self.files.is_empty() {
            true => Some(Arc::new(Filter::folders())),
            false => self.filters.get(self.filter).cloned().map(Arc::new),
        }
    }
}

/// The answer: what was chosen, with the filter and choices in use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked {
    pub paths: Vec<PathBuf>,
    pub filter: Option<usize>,
    pub choices: Vec<(String, String)>,
}

/// Where the answer goes; dropped unanswered, it is a cancel.
pub type Answer = oneshot::Sender<Option<Picked>>;

/// What accepting does.
#[derive(Clone, Debug, PartialEq)]
pub enum Accept {
    Done(Vec<PathBuf>),
    /// A folder was opened, not chosen: go into it.
    Into(PathBuf),
    /// Saving over what is there: asked first.
    Replace(Vec<PathBuf>),
    Nothing,
}

/// What accepting does, from the folder shown, what is chosen in it (with
/// whether each is a folder), the name typed when saving, and whether it
/// was the button (else Enter or a double click on an item). `stat` says
/// whether a path is a folder, or `None` when nothing is there.
pub fn accept(
    ask: &Ask,
    here: &Path,
    chosen: &[(PathBuf, bool)],
    name: &str,
    button: bool,
    stat: impl Fn(&Path) -> Option<bool>,
) -> Accept {
    let dirs: Vec<PathBuf> = chosen.iter().filter(|(_, d)| *d).map(|(p, _)| p.clone()).collect();
    let files: Vec<PathBuf> = chosen.iter().filter(|(_, d)| !*d).map(|(p, _)| p.clone()).collect();
    // A folder double clicked, or Enter on it, is opened, in every kind.
    if let ([(dir, true)], false) = (chosen, button) {
        return Accept::Into(dir.clone());
    }
    let replace_or_done = |paths: Vec<PathBuf>| match paths.iter().any(|p| stat(p).is_some()) {
        true => Accept::Replace(paths),
        false => Accept::Done(paths),
    };
    if !ask.files.is_empty() {
        return replace_or_done(ask.files.iter().map(|name| here.join(name)).collect());
    }
    if ask.save.is_some() {
        if let ([file], false) = (files.as_slice(), button) {
            return Accept::Replace(vec![file.clone()]);
        }
        let name = name.trim();
        if name.is_empty() {
            return Accept::Nothing;
        }
        // A path typed goes where it says.
        let path = here.join(name);
        return match stat(&path) {
            Some(true) => Accept::Into(path),
            Some(false) => Accept::Replace(vec![path]),
            None => Accept::Done(vec![path]),
        };
    }
    if ask.folders {
        let mut dirs = if dirs.is_empty() { vec![here.to_path_buf()] } else { dirs };
        dirs.truncate(if ask.multiple { usize::MAX } else { 1 });
        return Accept::Done(dirs);
    }
    match (files.is_empty(), dirs.first()) {
        (false, _) => {
            let mut files = files;
            files.truncate(if ask.multiple { usize::MAX } else { 1 });
            Accept::Done(files)
        }
        (true, Some(dir)) => Accept::Into(dir.clone()),
        (true, None) => Accept::Nothing,
    }
}

/// Asked before saving over: the one name, or how many.
pub fn replace_words(paths: &[PathBuf], there: usize) -> String {
    match (paths, there) {
        ([one], _) => {
            let name = one.file_name().unwrap_or_default().to_string_lossy();
            format!("“{name}” is already there. Replace it?")
        }
        (_, 1) => "One of these files is already there. Replace it?".into(),
        _ => format!("{there} of these files are already there. Replace them?"),
    }
}

/// The name being saved under. Fresh, the part before the ending is as if
/// selected: the first letter typed replaces it, keeping `.txt`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Name {
    pub line: Line,
    pub fresh: bool,
}

impl Name {
    pub fn new(text: &str) -> Name {
        let mut line = Line::new(text);
        line.cursor = stem_end(text);
        Name { line, fresh: true }
    }

    /// Chars before the ending; a dotfile is all name.
    pub fn stem(&self) -> usize {
        stem_end(&self.line.text)
    }

    pub fn insert(&mut self, typed: &str) {
        if std::mem::take(&mut self.fresh) {
            self.drop_stem();
        }
        self.line.insert(typed);
    }

    /// An editing key; says whether it was one.
    pub fn key(&mut self, key: &str, control: bool) -> bool {
        if self.fresh && matches!(key, "backspace" | "delete") {
            self.fresh = false;
            self.drop_stem();
            return true;
        }
        let done = self.line.key(key, control);
        self.fresh &= !done;
        done
    }

    fn drop_stem(&mut self) {
        let stem = self.stem();
        let rest: String = self.line.text.chars().skip(stem).collect();
        self.line = Line { text: rest, cursor: 0 };
    }
}

fn stem_end(text: &str) -> usize {
    let dot = text.rfind('.').filter(|&at| at > 0);
    dot.map_or(text.chars().count(), |at| text[..at].chars().count())
}

/// The folder an app was in last, from the list kept of them.
pub fn remembered(text: &str, app: &str) -> Option<PathBuf> {
    let list: serde_json::Value = serde_json::from_str(text).ok()?;
    list.get(app)?.as_str().map(PathBuf::from).filter(|p| p.is_absolute())
}

/// The list with this app's folder in it.
pub fn remember(text: &str, app: &str, folder: &Path) -> String {
    let mut list: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(text).unwrap_or_default();
    list.insert(app.into(), folder.to_string_lossy().into_owned().into());
    serde_json::to_string_pretty(&list).unwrap_or_default()
}

pub fn last_folders() -> Option<PathBuf> {
    crate::state_path("picked.json")
}

impl FilesView {
    /// Turns a window just made into a chooser for `ask`.
    pub fn start_pick(
        &mut self,
        ask: Ask,
        answer: Answer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = ask.folder.clone().unwrap_or_else(|| self.dirs.home.clone());
        let name = ask.save.clone();
        let only = ask.only();
        (self.mode, self.answer) = (Mode::Pick(Box::new(ask)), Some(answer));
        self.pane_mut().folder.only = only;
        self.go(start, None, window, cx);
        if let Some(name) = name {
            (self.name, self.field) = (Name::new(&name), Some(Field::Name));
        }
    }

    pub(super) fn asked(&self) -> Option<&Ask> {
        match &self.mode {
            Mode::Pick(ask) => Some(ask),
            Mode::Browse => None,
        }
    }

    fn asked_mut(&mut self) -> Option<&mut Ask> {
        match &mut self.mode {
            Mode::Pick(ask) => Some(ask),
            Mode::Browse => None,
        }
    }

    pub(super) fn set_pick_filter(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(ask) = self.asked_mut() else { return };
        ask.filter = at;
        let only = ask.only();
        let mut jobs = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|t| t.panes.iter_mut()) {
            pane.folder.only = only.clone();
            jobs.push((pane.id, pane.folder.rearrange()));
        }
        for (pane, job) in jobs {
            self.ask(pane, Which::Main, job, cx);
        }
    }

    pub(super) fn set_choice(&mut self, at: usize, option: Option<usize>, cx: &mut Context<Self>) {
        let Some(choice) = self.asked_mut().and_then(|ask| ask.choices.get_mut(at)) else { return };
        choice.chosen = match option {
            Some(option) => {
                choice.options.get(option).map_or(choice.chosen.clone(), |o| o.0.clone())
            }
            None => (!choice.ticked()).to_string(),
        };
        cx.notify();
    }

    /// The button, Enter or a double click.
    pub(super) fn pick_accept(
        &mut self,
        button: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ask) = self.asked() else { return };
        let pane = self.pane();
        if ask.saving() && pane.folder.listed() {
            self.say("Choose a folder to save in".into(), false);
            return cx.notify();
        }
        // The button takes what is selected; the cursor alone is only
        // where the keys are, and a folder chooser means the folder shown.
        let chosen = match button && pane.sel.is_empty() {
            true => Vec::new(),
            false => pane.chosen_entries(),
        };
        // A stat or two of what is chosen, off the UI thread: a folder on
        // the network can take its time.
        let (ask, here, name) = (ask.clone(), pane.folder.dir.clone(), self.name.line.text.clone());
        let decided = cx.background_executor().spawn(async move {
            let stat = |p: &Path| std::fs::metadata(p).ok().map(|m| m.is_dir());
            let decided = accept(&ask, &here, &chosen, &name, button, stat);
            let there = match &decided {
                Accept::Replace(paths) => paths.iter().filter(|p| stat(p).is_some()).count(),
                _ => 0,
            };
            (decided, there)
        });
        cx.spawn_in(window, async move |view, cx| {
            let (decided, there) = decided.await;
            let _ = view.update_in(cx, |view, window, cx| match decided {
                Accept::Into(dir) => view.go(dir, None, window, cx),
                Accept::Done(paths) => view.finish(paths, window, cx),
                Accept::Replace(paths) => {
                    view.close_overlay();
                    view.overlay = Some(Overlay::Replace(replace_words(&paths, there), paths));
                    cx.notify();
                }
                Accept::Nothing => {}
            });
        })
        .detach();
    }

    /// Answers the app, remembers the folder for its next time, and goes.
    pub(super) fn finish(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ask) = self.asked() else { return };
        let picked = Picked {
            paths,
            filter: (!ask.filters.is_empty()).then_some(ask.filter),
            choices: ask.choices.iter().map(|c| (c.id.clone(), c.chosen.clone())).collect(),
        };
        let (app, folder) = (ask.app.clone(), self.pane().folder.dir.clone());
        if !self.pane().folder.listed() {
            cx.background_executor()
                .spawn(async move {
                    let Some(file) = last_folders() else { return };
                    let text = std::fs::read_to_string(&file).unwrap_or_default();
                    let _ = file.parent().map(std::fs::create_dir_all);
                    if let Err(error) = std::fs::write(&file, remember(&text, &app, &folder)) {
                        log::warn!("could not remember the folder chosen in: {error}");
                    }
                })
                .detach();
        }
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(Some(picked));
        }
        window.remove_window();
    }

    pub(super) fn pick_cancel(&mut self, window: &mut Window) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(None);
        }
        window.remove_window();
    }

    /// Saving, a file clicked: its name is the one to save under.
    pub(super) fn pick_pressed(&mut self) {
        let saving = self.asked().is_some_and(|ask| ask.save.is_some());
        let file = self.pane().folder.entry().filter(|e| !e.dir).map(|e| e.shown().to_string());
        if let (true, Some(file)) = (saving, file) {
            self.name = Name::new(&file);
        }
    }

    /// Keys while the name is typed.
    pub(super) fn name_key(
        &mut self,
        key: &str,
        ctrl: bool,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.name.key(key, ctrl) {
        } else if let Some(typed) = typed.filter(|_| !matches!(key, "enter" | "escape" | "tab")) {
            self.name.insert(typed);
        } else {
            match key {
                "enter" => return self.pick_accept(true, window, cx),
                "escape" => return self.pick_cancel(window),
                // Down or Tab: to the folder, the name kept.
                "tab" | "down" => self.field = None,
                "l" if ctrl => self.start_path(cx),
                _ => return,
            }
        }
        cx.notify();
    }

    pub(super) fn pick_menu_items(&self, on: &MenuOn) -> Vec<Item> {
        let Some(ask) = self.asked() else { return Vec::new() };
        let item = |words: String, act| Item { words: words.into(), keys: "", act, on: true };
        let mark = |on: bool, words: &str| format!("{}{words}", if on { "✓  " } else { "     " });
        match on {
            MenuOn::Filters => ask
                .filters
                .iter()
                .enumerate()
                .map(|(at, f)| item(mark(at == ask.filter, &f.name), Act::Filter(at)))
                .collect(),
            MenuOn::Choice(at) => {
                let Some(choice) = ask.choices.get(*at) else { return Vec::new() };
                let options = choice.options.iter().enumerate();
                let act = |option| Act::Choose(*at, option);
                options
                    .map(|(o, (id, label))| item(mark(*id == choice.chosen, label), act(o)))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Below the folder: the name to save under, the filter, the app's
    /// questions, and Cancel beside the app's button.
    pub(super) fn pick_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.asked()?;
        let accent = self.accent;
        // A choice that opens a menu: a glass capsule, as `ui::button` is.
        let pill = |id: SharedString| {
            let pill = div().id(id).relative().h(px(crate::theme::CONTROL)).flex().items_center();
            let pill = pill.flex_none().gap(sp(S2)).px(px(16.0)).cursor_pointer();
            crate::ui::jelly(pill.text_size(tx(LABEL)), crate::ui::Look::Capsule, None)
        };
        let mut bar = div().h(px(52.0)).flex_none().flex().items_center().gap(sp(S2)).pb(sp(S2));
        if ask.save.is_some() {
            let typing = matches!(self.field, Some(Field::Name));
            bar =
                bar.child(div().flex_none().text_size(tx(LABEL)).text_color(quiet()).child("Name"));
            bar = bar.child(
                div()
                    .id("pick-name")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(380.0))
                    .h(px(crate::theme::FIELD_HEIGHT))
                    .flex()
                    .items_center()
                    .px(px(S3 + 2.0))
                    .rounded_full()
                    .cursor_text()
                    .bg(crate::theme::field_fill())
                    .child(name_view(&self.name, typing, accent))
                    .when(typing, |b| b.child(crate::ui::ring(18.0)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.field = Some(Field::Name);
                        cx.notify();
                    })),
            );
        } else {
            let words = match (ask.files.len(), self.pane().sel.len()) {
                (0, 0 | 1) => String::new(),
                (0, n) => format!("{n} chosen"),
                (1, _) => "Saves 1 file in this folder".into(),
                (n, _) => format!("Saves {n} files in this folder"),
            };
            bar = bar.child(div().flex_1().min_w_0().truncate().text_color(quiet()).child(words));
        }
        if ask.save.is_some() {
            bar = bar.child(div().flex_1());
        }
        if let Some(filter) = ask.filters.get(ask.filter).filter(|_| ask.filters.len() > 1) {
            let words = format!("{}  ▾", filter.name);
            let place = crate::ui::Place::default();
            bar = bar.child(
                pill("pick-filter".into())
                    .max_w(px(220.0))
                    .child(div().truncate().child(words))
                    .child(place.keep())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_menu(MenuOn::Filters, Some(place.under()), window, cx)
                    })),
            );
        }
        for (at, choice) in ask.choices.iter().enumerate() {
            let id: SharedString = format!("pick-choice-{at}").into();
            let el = if choice.options.is_empty() {
                let tick = if choice.ticked() { "☑" } else { "☐" };
                pill(id)
                    .child(format!("{tick}  {}", choice.label))
                    .on_click(cx.listener(move |view, _, _, cx| view.set_choice(at, None, cx)))
            } else {
                let now = choice.options.iter().find(|o| o.0 == choice.chosen).map_or("", |o| &o.1);
                let place = crate::ui::Place::default();
                pill(id)
                    .child(div().text_color(quiet()).child(choice.label.clone()))
                    .child(format!("{now}  ▾"))
                    .child(place.keep())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_menu(MenuOn::Choice(at), Some(place.under()), window, cx)
                    }))
            };
            bar = bar.child(el);
        }
        bar = bar.child(
            crate::ui::button("pick-cancel", "Cancel")
                .on_click(cx.listener(|view, _, window, _| view.pick_cancel(window))),
        );
        bar = bar.child(
            crate::ui::primary_button("pick-accept", ask.accept_word())
                .on_click(cx.listener(|view, _, window, cx| view.pick_accept(true, window, cx))),
        );
        Some(bar.into_any_element())
    }
}

/// The name, its fresh part as if selected, the caret while typed.
fn name_view(name: &Name, typing: bool, accent: Hsla) -> AnyElement {
    let text = &name.line.text;
    let at = |chars: usize| text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at);
    let row = div().flex().items_center().min_w_0().overflow_hidden().whitespace_nowrap();
    if name.fresh {
        let stem = at(name.stem());
        return row
            .child(
                div()
                    .rounded(px(crate::theme::BAR_RADIUS))
                    .bg(crate::theme::selection(accent, typing))
                    .child(SharedString::from(text[..stem].to_string())),
            )
            .child(SharedString::from(text[stem..].to_string()))
            .into_any_element();
    }
    if !typing {
        return row.child(SharedString::from(text.clone())).into_any_element();
    }
    super::chrome::line_view(&name.line).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(multiple: bool) -> Ask {
        Ask { multiple, ..Ask::default() }
    }

    fn nothing_there(_: &Path) -> Option<bool> {
        None
    }

    #[test]
    fn globs_and_mime_types_let_their_files_through() {
        let pictures = Filter::globs("Pictures", &["*.png", "*.[jJ][pP]g"]);
        assert!(pictures.lets("sea.png") && pictures.lets("SEA.PNG"), "case is not minded");
        assert!(pictures.lets("cat.jpg") && pictures.lets("dir/cat.JPG"));
        assert!(!pictures.lets("notes.txt") && !pictures.lets("png"));
        let any = Filter::globs("All", &["*"]);
        assert!(any.lets("README") && any.lets(".hidden"));
        let one = Filter::globs("One", &["report-?.pdf", "[!a]*.md"]);
        assert!(one.lets("report-1.pdf") && !one.lets("report-12.pdf"));
        assert!(one.lets("b.md") && !one.lets("a.md"));
        let images =
            Filter { name: "Images".into(), mimes: vec!["image/*".into()], ..Filter::default() };
        assert!(images.lets("x.webp") && !images.lets("x.mp4") && !images.lets("README"));
        let pdf = Filter { mimes: vec!["application/pdf".into()], ..Filter::default() };
        assert!(pdf.lets("a.PDF") && !pdf.lets("a.zip"));
        assert!(!Filter::folders().lets("anything"));
    }

    #[test]
    fn opening_takes_files_and_goes_into_folders() {
        let here = Path::new("/home/u");
        let (a, b, d) = (here.join("a.txt"), here.join("b.txt"), here.join("Docs"));
        let both = [(a.clone(), false), (b.clone(), false)];
        assert_eq!(
            accept(&opening(false), here, &both, "", true, nothing_there),
            Accept::Done(vec![a.clone()])
        );
        assert_eq!(
            accept(&opening(true), here, &both, "", false, nothing_there),
            Accept::Done(vec![a.clone(), b.clone()])
        );
        let folder = [(d.clone(), true)];
        assert_eq!(
            accept(&opening(false), here, &folder, "", false, nothing_there),
            Accept::Into(d.clone())
        );
        assert_eq!(
            accept(&opening(false), here, &folder, "", true, nothing_there),
            Accept::Into(d.clone())
        );
        let mixed = [(d.clone(), true), (a.clone(), false)];
        assert_eq!(
            accept(&opening(true), here, &mixed, "", true, nothing_there),
            Accept::Done(vec![a])
        );
        assert_eq!(accept(&opening(false), here, &[], "", true, nothing_there), Accept::Nothing);
    }

    #[test]
    fn a_folder_chooser_takes_the_folder_shown_or_the_one_chosen() {
        let ask = Ask { folders: true, ..Ask::default() };
        let here = Path::new("/home/u");
        let d = here.join("Docs");
        assert_eq!(
            accept(&ask, here, &[], "", true, nothing_there),
            Accept::Done(vec![here.into()])
        );
        let chosen = [(d.clone(), true)];
        assert_eq!(
            accept(&ask, here, &chosen, "", true, nothing_there),
            Accept::Done(vec![d.clone()])
        );
        assert_eq!(
            accept(&ask, here, &chosen, "", false, nothing_there),
            Accept::Into(d),
            "Enter opens it"
        );
    }

    #[test]
    fn saving_asks_before_replacing_and_goes_into_a_folder_named() {
        let ask = Ask { save: Some("x.txt".into()), ..Ask::default() };
        let here = Path::new("/home/u");
        let there = |p: &Path| match p.file_name()?.to_str()? {
            "old.txt" => Some(false),
            "Docs" => Some(true),
            _ => None,
        };
        assert_eq!(
            accept(&ask, here, &[], "new.txt", true, there),
            Accept::Done(vec![here.join("new.txt")])
        );
        assert_eq!(
            accept(&ask, here, &[], " old.txt ", true, there),
            Accept::Replace(vec![here.join("old.txt")])
        );
        assert_eq!(accept(&ask, here, &[], "Docs", true, there), Accept::Into(here.join("Docs")));
        assert_eq!(accept(&ask, here, &[], "  ", true, there), Accept::Nothing);
        assert_eq!(
            accept(&ask, here, &[], "/tmp/abs.txt", true, there),
            Accept::Done(vec!["/tmp/abs.txt".into()]),
            "a path typed goes where it says"
        );
        // A file double clicked is saved over, once asked.
        let old = [(here.join("old.txt"), false)];
        assert_eq!(
            accept(&ask, here, &old, "new.txt", false, there),
            Accept::Replace(vec![here.join("old.txt")])
        );
        // Several files: into the folder shown.
        let many = Ask { files: vec!["a.txt".into(), "old.txt".into()], ..Ask::default() };
        let paths = vec![here.join("a.txt"), here.join("old.txt")];
        assert_eq!(accept(&many, here, &[], "", true, there), Accept::Replace(paths));
        assert_eq!(
            accept(&many, here, &[], "", true, nothing_there),
            Accept::Done(vec![here.join("a.txt"), here.join("old.txt")])
        );
        assert_eq!(
            replace_words(&[here.join("old.txt")], 1),
            "“old.txt” is already there. Replace it?"
        );
    }

    #[test]
    fn a_fresh_name_is_typed_over_but_keeps_its_ending() {
        let mut name = Name::new("report.final.pdf");
        assert_eq!((name.stem(), name.line.cursor), (12, 12));
        name.insert("x");
        assert_eq!(name.line.text, "x.pdf");
        name.insert("y");
        assert_eq!(name.line.text, "xy.pdf", "only the first letter replaces");
        let mut name = Name::new("notes.txt");
        assert!(name.key("backspace", false));
        assert_eq!((name.line.text.as_str(), name.fresh), (".txt", false));
        let mut name = Name::new("notes.txt");
        assert!(name.key("end", false));
        name.insert("s");
        assert_eq!(name.line.text, "notes.txts", "moved first: typed where the caret is");
        assert_eq!(Name::new(".bashrc").stem(), 7, "a dotfile is all name");
    }

    #[test]
    fn each_app_starts_where_it_was_last() {
        let text = remember("", "org.mozilla.firefox", Path::new("/home/u/Downloads"));
        let text = remember(&text, "", Path::new("/home/u/My Files"));
        assert_eq!(remembered(&text, "org.mozilla.firefox"), Some("/home/u/Downloads".into()));
        assert_eq!(remembered(&text, ""), Some("/home/u/My Files".into()));
        assert_eq!(remembered(&text, "discord"), None);
        assert_eq!(remembered("not json", "x"), None);
    }

    #[test]
    fn the_button_says_what_the_app_says_without_its_mnemonic() {
        assert_eq!(
            Ask { accept: Some("_Upload".into()), ..Ask::default() }.accept_word(),
            "Upload"
        );
        assert_eq!(Ask::default().accept_word(), "Open");
        assert_eq!(Ask { save: Some(String::new()), ..Ask::default() }.accept_word(), "Save");
        assert_eq!(Ask { folders: true, ..Ask::default() }.accept_word(), "Choose");
        let wallpaper = Ask::picture(None).only().unwrap();
        assert!(wallpaper.lets("sea.webp") && wallpaper.lets("waves.MP4"));
        assert!(!wallpaper.lets("notes.txt"));
        assert_eq!(
            Ask { folders: true, ..Ask::default() }.only().as_deref(),
            Some(&Filter::folders())
        );
    }
}
