//! The island's shelf: files held on to until the computer restarts, so they
//! can be taken to another workspace or monitor. It knows only where they
//! are: nothing here moves, copies or deletes a file.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use gpui::{App, Context, Global, WeakEntity};

use crate::{
    Model,
    fileops::{clip, thumbs},
};

/// How many things it holds; one more pushes out the oldest.
pub const MOST: usize = 20;
const FILE: &str = "shelf";
const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "avif"];

/// What a look at a held file said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub folder: bool,
    /// Moved or deleted meanwhile.
    pub gone: bool,
    /// Its own small picture.
    pub thumb: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub path: PathBuf,
    pub look: Look,
}

/// The newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held(pub Vec<Thing>);

impl Held {
    fn add(&mut self, paths: &[PathBuf]) {
        self.0.retain(|thing| !paths.contains(&thing.path));
        let new = paths.iter().map(|path| Thing { path: path.clone(), look: Look::default() });
        self.0.splice(0..0, new);
        self.0.truncate(MOST);
    }

    /// The boot it is good for, then the files, as a URI list writes them.
    fn written(&self, boot: &str) -> String {
        let paths: Vec<PathBuf> = self.0.iter().map(|thing| thing.path.clone()).collect();
        format!("# {boot}\r\n{}", clip::uri_list(&paths))
    }

    /// Empty after the computer restarted.
    fn read(text: &str, boot: &str) -> Held {
        let mut held = Held::default();
        let same = text.lines().next().and_then(|line| line.strip_prefix("# ")) == Some(boot);
        if same && let Some(paths) = clip::parse_uri_list(text) {
            held.add(&paths);
        }
        held
    }

    /// The files that are there, for a drag of all.
    pub fn there(&self) -> impl Iterator<Item = &Thing> {
        self.0.iter().filter(|thing| !thing.look.gone)
    }
}

fn boot() -> String {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    id.trim().to_string()
}

/// As it was before the shell or the session restarted.
pub fn load() -> Held {
    let text = crate::state_path(FILE).and_then(|path| std::fs::read_to_string(path).ok());
    let held = text.map(|text| Held::read(&text, &boot())).unwrap_or_default();
    let mut kept: Vec<PathBuf> = held.0.iter().map(|thing| thing.path.clone()).collect();
    std::thread::spawn(move || {
        let state = crate::state_path(FILE)?.parent()?.parent()?.to_path_buf();
        // One of them may be on the desktop. Not known: all stay.
        let config = crate::settings::config_path();
        kept.extend(
            crate::controls::read(config.as_deref()).ok()?.wallpaper().map(Path::to_path_buf),
        );
        sweep(&state.join(jelly_core::ipc::SHELF), &kept);
        Some(())
    });
    held
}

/// Pictures and texts have files of the shelf's own: those no longer on it
/// go. Not a new one: the compositor may be about to tell of it.
fn sweep(own: &Path, kept: &[PathBuf]) {
    const NEW: std::time::Duration = std::time::Duration::from_secs(60);
    for file in std::fs::read_dir(own).into_iter().flatten().flatten() {
        let made = file.metadata().and_then(|about| about.modified()).ok();
        let old = made.and_then(|made| made.elapsed().ok()).is_some_and(|age| age > NEW);
        if old && !kept.contains(&file.path()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

pub fn picture(path: &Path) -> bool {
    let end = path.extension().map(|end| end.to_string_lossy().to_lowercase());
    end.is_some_and(|end| PICTURES.contains(&end.as_str()))
}

/// Blocks, so not for the main thread.
fn look(path: &Path) -> Look {
    let Ok(about) = std::fs::metadata(path) else { return Look { gone: true, ..Look::default() } };
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache"));
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(home);
    let thumb = cache.filter(|_| about.is_file() && picture(path));
    let thumb = thumb.and_then(|cache| thumbs::get(&cache, path, false));
    Look { folder: about.is_dir(), gone: false, thumb }
}

/// Puts this picture on the desktop.
pub fn wallpaper(path: PathBuf) {
    std::thread::spawn(move || {
        if let Err(error) = set_wallpaper(&path) {
            log::warn!("the wallpaper stays: {error}");
        }
    });
}

/// Writes it in the config. Reads and writes the disk: off the UI thread.
pub fn set_wallpaper(path: &std::path::Path) -> Result<(), String> {
    let config = crate::settings::config_path();
    let mut doc = crate::controls::read(config.as_deref()).map_err(|e| e.to_string())?;
    doc.set_wallpaper(Some(path)).map_err(|e| e.to_string())?;
    config.map_or(Ok(()), |config| doc.save(&config).map_err(|e| e.to_string()))
}

/// The way to the shelf for windows that do not know the model.
struct Way(WeakEntity<Model>);
impl Global for Way {}

pub fn open_way(model: WeakEntity<Model>, cx: &mut App) {
    cx.set_global(Way(model));
}

/// The shell's model, for what a window of its own asks of it.
pub fn model(cx: &App) -> Option<gpui::Entity<Model>> {
    cx.try_global::<Way>().and_then(|way| way.0.upgrade())
}

/// Holds these files in the island.
pub fn hold(paths: Vec<PathBuf>, cx: &mut App) {
    let model = cx.try_global::<Way>().map(|way| way.0.clone());
    // Not from inside a window's own drawing or the model's own change.
    cx.defer(move |cx| {
        if let Some(model) = model {
            let _ = model.update(cx, |model, cx| model.hold(&paths, cx));
        }
    });
}

/// Puts these files on the clipboard.
pub fn copy(paths: Vec<PathBuf>, cx: &mut App) {
    let model = cx.try_global::<Way>().map(|way| way.0.clone());
    cx.defer(move |cx| {
        if let Some(model) = model {
            let files = clip::FileCopy { paths, cut: false };
            let _ = model.update(cx, |model, _| model.copy(crate::copies::Copy::Files(files)));
        }
    });
}

/// The places in the island a drag can be let go on, by the names of their
/// parts.
pub const HOLD: &str = "drop.hold";
pub const WALL: &str = "drop.wall";
pub const COPY: &str = "drop.copy";

/// A held text or picture as itself, for the clipboard. Blocks.
fn copied(path: &Path) -> Option<crate::copies::Copy> {
    let kind = match path.extension()?.to_str()? {
        "txt" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => return None,
    };
    crate::copies::from_bytes(kind, std::fs::read(path).ok()?)
}

impl Model {
    /// A picture or text of an app was let go over the island, on the place
    /// called `on`. It is held whatever else is done with it: the file is
    /// the shelf's own.
    pub fn caught(&mut self, path: PathBuf, on: Option<&str>, cx: &mut Context<Self>) {
        self.hold(std::slice::from_ref(&path), cx);
        match on {
            Some(WALL) => wallpaper(path),
            Some(COPY) => {
                let tell = self.tell.clone();
                std::thread::spawn(move || {
                    let copy = copied(&path).unwrap_or_else(|| {
                        crate::copies::Copy::Files(clip::FileCopy { paths: vec![path], cut: false })
                    });
                    tell.unbounded_send(crate::link::News::Copy(copy))
                });
            }
            _ => {}
        }
    }

    pub fn hold(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        // A question of Drop's let go where it came from.
        if crate::nearby::marked(paths).is_some() {
            return;
        }
        self.held.add(paths);
        self.nudge();
        self.held_changed(cx);
    }

    /// Takes one thing off the shelf, or all of them. The files stay.
    pub fn let_go(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        self.held.0.retain(|thing| path.is_some_and(|path| thing.path != path));
        self.held_changed(cx);
    }

    pub(crate) fn held_changed(&mut self, cx: &mut Context<Self>) {
        static WRITTEN: Mutex<u64> = Mutex::new(0);
        self.held_turn += 1;
        let (turn, held) = (self.held_turn, self.held.clone());
        std::thread::spawn(move || {
            let mut last = WRITTEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // A newer list may have been first.
            let Some(path) = crate::state_path(FILE).filter(|_| *last < turn) else { return };
            *last = turn;
            if let Err(error) = crate::write_whole(&path, held.written(&boot()).as_bytes()) {
                log::warn!("the shelf is not kept: {error}");
            }
        });
        self.look_at_held(cx);
        cx.notify();
    }

    /// Looks again at what is held: whether it is there, and its picture.
    pub fn look_at_held(&self, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = self.held.0.iter().map(|thing| thing.path.clone()).collect();
        if paths.is_empty() {
            return;
        }
        let looks = cx.background_executor().spawn(async move {
            paths.into_iter().map(|path| (look(&path), path)).collect::<Vec<_>>()
        });
        cx.spawn(async move |model, cx| {
            let looks = looks.await;
            let _ = model.update(cx, |model, cx| {
                let before = model.held.clone();
                for (look, path) in looks {
                    if let Some(thing) = model.held.0.iter_mut().find(|t| t.path == path) {
                        thing.look = look;
                    }
                }
                if model.held != before {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_its_own_go_once_they_are_off_the_shelf() {
        let own = std::env::temp_dir().join(format!("jelly-held-{}", std::process::id()));
        std::fs::create_dir_all(&own).unwrap();
        let hour = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let [on, off, new] = ["on", "off", "new"].map(|name| own.join(name));
        for path in [&on, &off, &new] {
            let file = std::fs::File::create(path).unwrap();
            if *path != new {
                file.set_modified(hour).unwrap();
            }
        }
        sweep(&own, std::slice::from_ref(&on));
        assert_eq!([on.exists(), off.exists(), new.exists()], [true, false, true]);
        std::fs::remove_dir_all(&own).unwrap();
    }

    #[test]
    fn a_held_text_is_copied_as_a_text() {
        let path = std::env::temp_dir().join(format!("jelly-held-{}.txt", std::process::id()));
        std::fs::write(&path, "Dear Ana").unwrap();
        assert_eq!(copied(&path), Some(crate::copies::Copy::Text("Dear Ana".into())));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(copied(&path), None, "gone");
        assert_eq!(copied(Path::new("/a/b.pdf")), None, "a file stays a file");
    }

    #[test]
    fn it_holds_twenty_newest_first_each_once() {
        let path = |n: usize| PathBuf::from(format!("/a/{n}"));
        let mut held = Held::default();
        (0..25).for_each(|n| held.add(&[path(n)]));
        assert_eq!((held.0.len(), &held.0[0].path, &held.0[19].path), (20, &path(24), &path(5)));
        held.add(&[path(7), path(30)]);
        assert_eq!((held.0.len(), &held.0[0].path, &held.0[1].path), (20, &path(7), &path(30)));
        assert_eq!(held.0.iter().filter(|thing| thing.path == path(7)).count(), 1);
    }

    #[test]
    fn it_lasts_until_the_computer_restarts() {
        let mut held = Held::default();
        held.add(&["/home/a/My Files/100% #1.txt".into(), "/tmp/ü".into()]);
        let text = held.written("boot-1");
        assert_eq!(Held::read(&text, "boot-1"), held);
        assert_eq!(Held::read(&text, "boot-2"), Held::default());
        assert_eq!(Held::read("", "boot-1"), Held::default());
        assert_eq!(Held::read(&Held::default().written("b"), "b"), Held::default());
    }
}
