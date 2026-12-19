//! Installed apps, from their desktop files.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub struct AppEntry {
    /// Name of its file, to count how often it is used.
    pub id: String,
    pub name: String,
    pub about: String,
    pub keywords: String,
    pub command: String,
    /// StartupWMClass, which names its windows when the file id does not.
    pub class: String,
    pub terminal: bool,
    pub icon: Option<PathBuf>,
    /// The kinds of file it opens, from `MimeType`.
    pub mimes: Vec<String>,
}

/// How well `app_id` of a window names this app: lower is better, `None` is not at all.
pub fn owns(app: &AppEntry, app_id: &str) -> Option<u8> {
    let window = app_id.to_lowercase();
    if window.is_empty() {
        return None;
    }
    let id = app.id.to_lowercase();
    let id = id.strip_suffix(".desktop").unwrap_or(&id);
    let last = |name: &str| name.rsplit('.').next().unwrap_or_default().to_string();
    let exec = app.command.split_whitespace().next().unwrap_or_default();
    let exec = exec.rsplit('/').next().unwrap_or_default().to_lowercase();
    if window == id {
        Some(0)
    } else if last(&window) == last(id) {
        Some(1)
    } else if !app.class.is_empty() && app.class.to_lowercase() == window {
        Some(2)
    } else if !exec.is_empty() && exec == window {
        Some(3)
    } else if id.len() >= 3 && window.starts_with(&format!("{id}-")) {
        // `zen-browser` for zen, `code-url-handler` for code.
        Some(4)
    } else {
        None
    }
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|dirs| !dirs.is_empty());
    let shared = shared.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let flatpak =
        [home.join(".local/share/flatpak/exports/share"), "/var/lib/flatpak/exports/share".into()];
    let own = own.unwrap_or_else(|| home.join(".local/share"));
    let mut dirs = vec![own];
    dirs.extend(std::env::split_paths(&shared));
    dirs.extend(flatpak);
    let mut seen = Vec::new();
    dirs.retain(|dir| {
        !seen.contains(dir) && {
            seen.push(dir.clone());
            true
        }
    });
    dirs
}

/// The command without the places for files, which nobody gives us.
fn command(exec: &str) -> String {
    let mut out = String::new();
    let mut letters = exec.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '%' => {
                if letters.next() == Some('%') {
                    out.push('%');
                }
            }
            letter => out.push(letter),
        }
    }
    out.trim().to_string()
}

fn parse(id: &str, text: &str, find_icon: impl Fn(&str) -> Option<PathBuf>) -> Option<AppEntry> {
    let mut values: HashMap<&str, &str> = HashMap::new();
    let section = text.lines().skip_while(|line| line.trim() != "[Desktop Entry]").skip(1);
    for line in section.take_while(|line| !line.starts_with('[')) {
        if let Some((key, value)) = line.split_once('=') {
            values.entry(key.trim()).or_insert(value.trim());
        }
    }
    let get = |key: &str| values.get(key).copied().unwrap_or_default();
    let off = |key| get(key) == "true";
    let desktops = |key| get(key).split(';').any(|name| name.eq_ignore_ascii_case("jelly"));
    let elsewhere = !get("OnlyShowIn").is_empty() && !desktops("OnlyShowIn");
    if get("Type") != "Application"
        || off("NoDisplay")
        || off("Hidden")
        || elsewhere
        || desktops("NotShowIn")
        || get("Exec").is_empty()
        || get("Name").is_empty()
    {
        return None;
    }
    let about = if get("GenericName").is_empty() { get("Comment") } else { get("GenericName") };
    Some(AppEntry {
        id: id.into(),
        name: get("Name").into(),
        about: about.into(),
        keywords: format!(
            "{} {} {}",
            get("Keywords").replace(';', " "),
            get("GenericName"),
            get("Categories").replace(';', " ")
        ),
        command: command(get("Exec")),
        class: get("StartupWMClass").into(),
        terminal: off("Terminal"),
        icon: find_icon(get("Icon")),
        mimes: get("MimeType").split(';').filter(|m| !m.is_empty()).map(String::from).collect(),
    })
}

/// Icons by name for the tray: apps' own, and the status icons tray apps use.
pub fn tray_icons() -> HashMap<String, PathBuf> {
    icons(&data_dirs(), &["apps", "status"])
}

/// Every icon of these kinds by name. Larger ones win, drawings win over all.
fn icons(dirs: &[PathBuf], kinds: &[&str]) -> HashMap<String, PathBuf> {
    let mut found: HashMap<String, (u32, PathBuf)> = HashMap::new();
    let mut add = |folder: &Path, worth: u32| {
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            let known = path.extension().is_some_and(|kind| kind == "svg" || kind == "png");
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else { continue };
            if known && found.get(name).is_none_or(|(best, _)| *best < worth) {
                found.insert(name.into(), (worth, path.clone()));
            }
        }
    };
    for dir in dirs {
        add(&dir.join("pixmaps"), 1);
        for (theme, plus) in [("hicolor", 10), ("breeze", 0), ("Adwaita", 0)] {
            for kind in kinds {
                // Tray icons are often only small.
                for size in [16, 22, 24, 32, 48, 64, 96, 128, 256] {
                    let folder = dir.join(format!("icons/{theme}/{size}x{size}/{kind}"));
                    // Huge pictures only cost time to shrink.
                    let worth = if size == 256 { 40 } else { size };
                    add(&folder, worth + plus);
                    add(&dir.join(format!("icons/{theme}/{kind}/{size}")), worth + plus);
                }
                add(&dir.join(format!("icons/{theme}/scalable/{kind}")), 1000 + plus);
            }
        }
    }
    found.into_iter().map(|(name, (_, path))| (name, path)).collect()
}

/// Desktop files below `folder`; a file in a subfolder gets the folder's name in its id
/// (`kde/app.desktop` is `kde-app.desktop`), as the spec says.
fn files(folder: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, name) = (file.path(), file.file_name().to_string_lossy().into_owned());
        if path.is_dir() {
            files(&path, &format!("{prefix}{name}-"), out);
        } else if name.ends_with(".desktop") {
            out.push((format!("{prefix}{name}"), path));
        }
    }
}

/// Whether `TryExec` names something that can run.
fn installed(program: &str) -> bool {
    let path = Path::new(program);
    if path.is_absolute() {
        return path.exists();
    }
    let paths = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&paths).any(|dir| dir.join(program).exists())
}

/// Reads every desktop file in `dirs`' `applications` folders, earlier folders first.
fn scan(dirs: &[PathBuf], find_icon: impl Fn(&str) -> Option<PathBuf>) -> Vec<AppEntry> {
    let mut apps: HashMap<String, Option<AppEntry>> = HashMap::new();
    for dir in dirs {
        let mut found = Vec::new();
        files(&dir.join("applications"), "", &mut found);
        for (id, path) in found {
            // The first folder with an id wins, hidden or not.
            if !apps.contains_key(&id) {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let try_exec = text.lines().find_map(|line| line.strip_prefix("TryExec="));
                let gone = try_exec.is_some_and(|program| !installed(program.trim()));
                apps.insert(id.clone(), parse(&id, &text, &find_icon).filter(|_| !gone));
            }
        }
    }
    let mut apps: Vec<AppEntry> = apps.into_values().flatten().collect();
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

/// Reads them all. Takes a moment, so not for the main thread. Called again each time the
/// launcher opens, so an app installed meanwhile shows up.
pub fn load() -> Vec<AppEntry> {
    let dirs = data_dirs();
    let icons = icons(&dirs, &["apps"]);
    scan(&dirs, |name| {
        let path = Path::new(name);
        if path.is_absolute() { Some(path.into()) } else { icons.get(name).cloned() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n\
        Exec=files --new %U\nIcon=files\nTerminal=false\nMimeType=inode/directory;text/plain;\n\
        \n[Desktop Action x]\nName=Other\n";

    #[test]
    fn desktop_files_are_read() {
        let app = parse("files.desktop", FILE, |_| None).unwrap();
        assert_eq!((app.name.as_str(), app.command.as_str()), ("Files", "files --new"));
        assert_eq!(app.mimes, ["inode/directory", "text/plain"]);
        assert!(!app.terminal);
        for hidden in ["NoDisplay=true", "Hidden=true", "OnlyShowIn=KDE;", "NotShowIn=jelly;"] {
            let text = FILE.replace("Terminal=false", hidden);
            assert_eq!(parse("x", &text, |_| None), None, "{hidden}");
        }
        assert!(parse("x", "", |_| None).is_none());
    }

    fn entry(id: &str, command: &str, class: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: id.into(),
            about: String::new(),
            keywords: String::new(),
            command: command.into(),
            class: class.into(),
            terminal: false,
            icon: None,
            mimes: Vec::new(),
        }
    }

    #[test]
    fn windows_are_matched_to_their_app() {
        let zen = entry("zen.desktop", "zen-browser %u", "");
        let code = entry("code.desktop", "/usr/bin/code --unity-launch", "");
        let kitty = entry("Alacritty.desktop", "alacritty", "");
        let flat = entry("org.mozilla.firefox.desktop", "firefox", "");
        let odd = entry("viewer.desktop", "sh -c view", "Gwenview");
        for id in ["zen", "Zen", "zen-browser"] {
            assert!(owns(&zen, id).is_some(), "{id}");
        }
        for id in ["code", "Code", "code-url-handler"] {
            assert!(owns(&code, id).is_some(), "{id}");
        }
        assert_eq!(owns(&kitty, "alacritty"), Some(0));
        assert!(owns(&flat, "firefox").is_some(), "last part of a reverse-DNS id");
        assert_eq!(owns(&odd, "gwenview"), Some(2), "StartupWMClass");
        assert_eq!(owns(&code, "zen"), None);
        assert_eq!(owns(&code, ""), None);
        assert_eq!(owns(&zen, "z"), None);
    }

    #[test]
    fn scanning_finds_new_files_subfolders_and_obeys_overrides_and_hiding() {
        let root = std::env::temp_dir().join(format!("jelly-apps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (first, second) = (root.join("a"), root.join("b"));
        let write = |dir: &Path, name: &str, text: &str| {
            let path = dir.join("applications").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let app = |name: &str, extra: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n{extra}\n")
        };
        let names = |dirs: &[PathBuf]| -> Vec<String> {
            scan(dirs, |_| None).into_iter().map(|app| app.name).collect()
        };
        let dirs = [first.clone(), second.clone()];
        write(&second, "files.desktop", &app("Old Files", ""));
        assert_eq!(names(&dirs), ["Old Files"]);
        // Installed after the first scan.
        write(&first, "discord.desktop", &app("Discord", ""));
        write(&first, "files.desktop", &app("Files", ""));
        write(&first, "kde/tool.desktop", &app("Tool", ""));
        write(&first, "no.desktop", &app("No", "NoDisplay=true"));
        write(&first, "off.desktop", &app("Off", "Hidden=true"));
        write(&first, "kde.desktop", &app("Kde", "OnlyShowIn=KDE;"));
        write(&first, "gone.desktop", &app("Gone", "TryExec=/no/such/program"));
        write(&second, "no.desktop", &app("Shown Later", ""));
        assert_eq!(names(&dirs), ["Discord", "Files", "Tool"]);
        let all = scan(&dirs, |_| None);
        assert!(all.iter().any(|app| app.id == "kde-tool.desktop"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn percent_signs_survive() {
        assert_eq!(command("sh -c \"date +%%H\" %f"), "sh -c \"date +%H\"");
        assert_eq!(command("odd %"), "odd");
    }
}
