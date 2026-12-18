//! Which apps open a kind of file, and which one opens it by default: the
//! answer `xdg-mime query default` gives, read from the `mimeapps.list` files
//! directly, as the MIME Applications Associations specification orders them.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use crate::apps::AppEntry;

/// One `mimeapps.list`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MimeApps {
    pub defaults: HashMap<String, Vec<String>>,
    pub added: HashMap<String, Vec<String>>,
    pub removed: HashMap<String, Vec<String>>,
}

pub fn parse(text: &str) -> MimeApps {
    let mut apps = MimeApps::default();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((mime, ids)) = line.split_once('=') else { continue };
        let map = match section {
            "[Default Applications]" => &mut apps.defaults,
            "[Added Associations]" => &mut apps.added,
            "[Removed Associations]" => &mut apps.removed,
            _ => continue,
        };
        let ids = ids.split(';').map(str::trim).filter(|id| !id.is_empty()).map(String::from);
        map.entry(mime.trim().to_string()).or_default().extend(ids);
    }
    apps
}

/// The `mimeapps.list` files, most important first.
pub fn paths() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = env("HOME").map(PathBuf::from).unwrap_or_default();
    let config = env("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let data = env("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
    let config_dirs = env("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".into());
    let data_dirs = env("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let desktops: Vec<String> =
        desktops.split(':').filter(|d| !d.is_empty()).map(str::to_lowercase).collect();
    let mut paths = Vec::new();
    let mut add = |dir: &Path| {
        for desktop in &desktops {
            paths.push(dir.join(format!("{desktop}-mimeapps.list")));
        }
        paths.push(dir.join("mimeapps.list"));
    };
    add(&config);
    std::env::split_paths(&config_dirs).for_each(|dir| add(&dir));
    add(&data.join("applications"));
    std::env::split_paths(&data_dirs).for_each(|dir| add(&dir.join("applications")));
    paths
}

/// Every list that exists, in order. Reads files: not for the UI thread.
pub fn load() -> Vec<MimeApps> {
    paths()
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .map(|t| parse(&t))
        .collect()
}

/// The default app id for a type: the first installed one any list names.
pub fn default_app(
    lists: &[MimeApps],
    mime: &str,
    installed: impl Fn(&str) -> bool,
) -> Option<String> {
    lists
        .iter()
        .filter_map(|list| list.defaults.get(mime))
        .flatten()
        .find(|id| installed(id))
        .cloned()
}

/// Whether an app says it opens this type; every text is plain text too.
fn opens(app: &AppEntry, mime: &str) -> bool {
    app.mimes
        .iter()
        .any(|known| known == mime || (mime.starts_with("text/") && known == "text/plain"))
}

/// Apps for "Open With": the default first, then those the lists add, then
/// those that say they open it; never those the lists remove.
pub fn open_with<'a>(apps: &'a [AppEntry], lists: &[MimeApps], mime: &str) -> Vec<&'a AppEntry> {
    let find = |id: &str| apps.iter().find(|app| app.id == id);
    let removed: Vec<&String> =
        lists.iter().filter_map(|l| l.removed.get(mime)).flatten().collect();
    let mut found: Vec<&AppEntry> = Vec::new();
    let mut add = |app: &'a AppEntry| {
        if !removed.contains(&&app.id) && !found.iter().any(|known| known.id == app.id) {
            found.push(app);
        }
    };
    if let Some(app) = default_app(lists, mime, |id| find(id).is_some()).and_then(|id| find(&id)) {
        add(app);
    }
    lists
        .iter()
        .filter_map(|l| l.added.get(mime))
        .flatten()
        .filter_map(|id| find(id))
        .for_each(&mut add);
    apps.iter().filter(|app| opens(app, mime)).for_each(&mut add);
    found
}

/// The command that opens these files with this app.
// shortcut: appends the paths instead of filling %f/%U from Exec; upgrade if an
// app needs its files in the middle of its command line.
pub fn command(app: &AppEntry, files: &[PathBuf]) -> String {
    let quote = |path: &PathBuf| format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"));
    let files: Vec<String> = files.iter().map(quote).collect();
    format!("{} {}", app.command, files.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "[Default Applications]\nimage/png=missing.desktop;viewer.desktop;\n\
        \n[Added Associations]\nimage/png=editor.desktop;\n\
        [Removed Associations]\nimage/png=paint.desktop\n";
    const SYSTEM: &str =
        "[Default Applications]\nimage/png=paint.desktop\ntext/plain=edit.desktop\n";

    fn app(id: &str, mimes: &[&str]) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: id.into(),
            about: String::new(),
            keywords: String::new(),
            command: format!("run-{id}"),
            class: String::new(),
            terminal: false,
            icon: None,
            mimes: mimes.iter().map(|m| m.to_string()).collect(),
        }
    }

    #[test]
    fn mimeapps_files_are_read_in_order() {
        let lists = [parse(USER), parse(SYSTEM)];
        assert_eq!(lists[0].defaults["image/png"], ["missing.desktop", "viewer.desktop"]);
        assert_eq!(lists[0].removed["image/png"], ["paint.desktop"]);
        let installed = |id: &str| id != "missing.desktop";
        assert_eq!(default_app(&lists, "image/png", installed).as_deref(), Some("viewer.desktop"));
        assert_eq!(default_app(&lists, "text/plain", installed).as_deref(), Some("edit.desktop"));
        assert_eq!(default_app(&lists, "video/mp4", installed), None);
        assert_eq!(parse("[Other]\nimage/png=x.desktop\n"), MimeApps::default());
    }

    #[test]
    fn open_with_lists_the_default_first_and_never_the_removed() {
        let apps = [
            app("paint.desktop", &["image/png"]),
            app("viewer.desktop", &["image/png", "image/jpeg"]),
            app("editor.desktop", &[]),
            app("gimp.desktop", &["image/png"]),
            app("edit.desktop", &["text/plain"]),
        ];
        let lists = [parse(USER), parse(SYSTEM)];
        let ids = |mime| -> Vec<String> {
            open_with(&apps, &lists, mime).iter().map(|a| a.id.clone()).collect()
        };
        assert_eq!(ids("image/png"), ["viewer.desktop", "editor.desktop", "gimp.desktop"]);
        assert_eq!(ids("text/rust"), ["edit.desktop"], "text opens as plain text");
        let files = [PathBuf::from("/a/it's.png")];
        assert_eq!(command(&apps[1], &files), r"run-viewer.desktop '/a/it'\''s.png'");
    }
}
