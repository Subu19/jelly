//! The sidebar's places and what the window remembers between openings:
//! the person's own folders, the ones they pinned, the view they like. All
//! of it is read and written off the UI thread, and every function takes
//! its folders as arguments, so tests never touch a real home.

use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, value};

use super::model::Sort;

/// The folders a session keeps things in.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
}

impl Dirs {
    pub fn from_env() -> Dirs {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        let xdg = |name: &str, or: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(or))
        };
        Dirs {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            cache: xdg("XDG_CACHE_HOME", ".cache"),
            home,
        }
    }

    pub fn prefs(&self) -> PathBuf {
        self.config.join("jelly/files.toml")
    }

    pub fn recent(&self) -> PathBuf {
        self.data.join("recently-used.xbel")
    }
}

/// A place in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub icon: &'static [u8],
}

/// Home and the person's own folders, as `user-dirs.dirs` names them, in
/// the order Finder shows them. A folder that does not exist is left out.
pub fn favourites(config: &Path, home: &Path) -> Vec<Place> {
    use super::icons::glyph as g;
    let text = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let named = |key: &str, or: &str| {
        let line =
            text.lines().find_map(|line| line.trim().strip_prefix(&format!("XDG_{key}_DIR=")));
        let value =
            line.map(|v| v.trim().trim_matches('"').replace("$HOME", &home.to_string_lossy()));
        value.map_or_else(|| home.join(or), PathBuf::from)
    };
    let mut places = vec![Place { name: "Home".into(), path: home.into(), icon: g::HOME }];
    for (key, or, icon) in [
        ("DESKTOP", "Desktop", g::DESKTOP),
        ("DOCUMENTS", "Documents", g::DOCUMENTS),
        ("DOWNLOAD", "Downloads", g::DOWNLOADS),
        ("PICTURES", "Pictures", g::PICTURES),
        ("MUSIC", "Music", g::MUSIC),
        ("VIDEOS", "Videos", g::VIDEOS),
    ] {
        let path = named(key, or);
        // `XDG_DESKTOP_DIR="$HOME/"` means there is none.
        if path != home && path.is_dir() {
            let name = path.file_name().map_or(or.into(), |n| n.to_string_lossy().into_owned());
            places.push(Place { name, path, icon });
        }
    }
    places
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Grid,
    List,
    Columns,
}

impl View {
    pub fn word(self) -> &'static str {
        match self {
            View::Grid => "grid",
            View::List => "list",
            View::Columns => "columns",
        }
    }
}

/// What the window remembers. One view for every folder: the same keys
/// always show the same thing, and Ctrl+1/2/3 change it everywhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub view: View,
    /// The grid's picture size.
    pub icon: f32,
    pub hidden: bool,
    pub preview: bool,
    pub sort: Sort,
    pub rev: bool,
    pub pins: Vec<PathBuf>,
    /// The details list's columns: name, size, modified, kind.
    pub widths: [f32; 4],
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            view: View::Grid,
            icon: 96.0,
            hidden: false,
            preview: false,
            sort: Sort::Name,
            rev: false,
            pins: Vec::new(),
            widths: [320.0, 90.0, 150.0, 130.0],
        }
    }
}

pub const ICON_SIZES: [f32; 5] = [40.0, 64.0, 96.0, 128.0, 192.0];

impl Prefs {
    /// Anything missing or odd keeps its default.
    pub fn load(file: &Path) -> Prefs {
        let mut prefs = Prefs::default();
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let Ok(doc) = text.parse::<DocumentMut>() else { return prefs };
        let word = |key| doc.get(key).and_then(|v| v.as_str());
        let flag = |key, or| doc.get(key).and_then(|v| v.as_bool()).unwrap_or(or);
        prefs.view = match word("view") {
            Some("list") => View::List,
            Some("columns") => View::Columns,
            _ => View::Grid,
        };
        if let Some(icon) = doc.get("icon").and_then(|v| v.as_integer()) {
            prefs.icon = (icon as f32).clamp(ICON_SIZES[0], ICON_SIZES[4]);
        }
        prefs.hidden = flag("hidden", false);
        prefs.preview = flag("preview", false);
        prefs.rev = flag("reverse", false);
        prefs.sort = word("sort").and_then(Sort::from_word).unwrap_or(Sort::Name);
        if let Some(pins) = doc.get("pins").and_then(|v| v.as_array()) {
            prefs.pins = pins.iter().filter_map(|p| p.as_str()).map(PathBuf::from).collect();
        }
        if let Some(widths) = doc.get("columns").and_then(|v| v.as_array()) {
            for (at, width) in widths.iter().filter_map(|w| w.as_integer()).take(4).enumerate() {
                prefs.widths[at] = (width as f32).clamp(60.0, 900.0);
            }
        }
        prefs
    }

    /// Written whole, through a file beside it, so a crash never leaves
    /// half of one.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let mut doc = DocumentMut::new();
        doc["view"] = value(self.view.word());
        doc["icon"] = value(self.icon as i64);
        doc["hidden"] = value(self.hidden);
        doc["preview"] = value(self.preview);
        doc["sort"] = value(self.sort.word());
        doc["reverse"] = value(self.rev);
        let pins: Array = self.pins.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        doc["pins"] = value(pins);
        let widths: Array = self.widths.iter().map(|w| *w as i64).collect();
        doc["columns"] = value(widths);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = file.with_extension("toml.new");
        std::fs::write(&new, format!("# Jelly's Files window remembers these.\n{doc}"))?;
        std::fs::rename(new, file)
    }
}

/// Free bytes on the filesystem holding `dir`, for the status bar.
pub fn free_space(dir: &Path) -> Option<u64> {
    usage(dir).map(|(_, free)| free)
}

/// How large the filesystem holding `dir` is and how much of it is free to
/// use, in bytes.
pub fn usage(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a struct of the right type to fill.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block = stat.f_frsize as u64;
    Some((stat.f_blocks as u64 * block, stat.f_bavail as u64 * block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn prefs_come_back_as_they_were_saved() {
        let dir = scratch("prefs");
        let file = dir.join("jelly/files.toml");
        assert_eq!(Prefs::load(&file), Prefs::default(), "none yet is the default");
        let prefs = Prefs {
            view: View::Columns,
            icon: 128.0,
            hidden: true,
            preview: true,
            sort: Sort::Date,
            rev: true,
            pins: vec![dir.join("Projects"), PathBuf::from("/srv/it's")],
            widths: [400.0, 80.0, 160.0, 120.0],
        };
        prefs.save(&file).unwrap();
        assert_eq!(Prefs::load(&file), prefs);
        std::fs::write(&file, "view = 3\nicon = 99999\npins = 'x'\n").unwrap();
        let odd = Prefs::load(&file);
        assert_eq!((odd.view, odd.icon, odd.pins.len()), (View::Grid, 192.0, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn favourites_follow_user_dirs_and_skip_missing_ones() {
        let home = scratch("favourites");
        let config = home.join(".config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(home.join("Bilder")).unwrap();
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        let text = "XDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_DESKTOP_DIR=\"$HOME/\"\n";
        std::fs::write(config.join("user-dirs.dirs"), text).unwrap();
        let names: Vec<_> = favourites(&config, &home).into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Home", "Downloads", "Bilder"]);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn free_space_is_known_for_a_real_folder() {
        assert!(free_space(&std::env::temp_dir()).is_some());
        assert!(free_space(Path::new("/no/such/place")).is_none());
        let (total, free) = usage(&std::env::temp_dir()).unwrap();
        assert!(total > 0 && free <= total);
    }
}
