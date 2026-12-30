//! AppImages installed like apps: the file moved into `~/Applications`, with a
//! desktop entry and an icon the launcher reads. All of it blocks: not for the
//! UI thread.

use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

/// What starts the id of an entry made here.
const PREFIX: &str = "jelly-appimage-";
/// The entry's line naming the file it is for.
const MARK: &str = "X-Jelly-AppImage=";
/// Kept from the app's own entry; the rest is ours or not wanted.
const KEPT: [&str; 7] =
    ["Name", "GenericName", "Comment", "Categories", "Keywords", "MimeType", "StartupWMClass"];

/// What Files is to ask about an AppImage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offer {
    Install,
    Uninstall,
}

pub struct Dirs {
    /// Where the AppImages live.
    pub apps: PathBuf,
    /// `$XDG_DATA_HOME`.
    pub data: PathBuf,
}

impl Dirs {
    pub fn user() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let data = std::env::var_os("XDG_DATA_HOME").filter(|dir| !dir.is_empty());
        Dirs {
            apps: home.join("Applications"),
            data: data.map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")),
        }
    }

    fn entry(&self, file: &Path) -> PathBuf {
        self.data.join("applications").join(format!("{PREFIX}{}.desktop", slug(file)))
    }

    fn icon(&self, file: &Path, kind: &str) -> PathBuf {
        self.data.join("jelly/appimages").join(format!("{}.{kind}", slug(file)))
    }

    /// Whether this file is one installed here.
    pub fn installed(&self, file: &Path) -> bool {
        file.parent() == Some(&self.apps) && self.entry(file).exists()
    }

    /// Whether installing this file takes the place of another.
    pub fn replaces(&self, file: &Path) -> bool {
        file.file_name().is_some_and(|name| {
            let to = self.apps.join(name);
            to != file && to.exists()
        })
    }

    /// The file a launcher entry of this id was made for.
    pub fn file_of(&self, id: &str) -> Option<PathBuf> {
        if !id.starts_with(PREFIX) {
            return None;
        }
        let text = fs::read_to_string(self.data.join("applications").join(id)).ok()?;
        text.lines().find_map(|line| line.strip_prefix(MARK)).map(PathBuf::from)
    }

    /// Moves the file into `apps` and writes its entry. Where it is now.
    /// `at` hears how far it is, of 100.
    pub fn install(&self, file: &Path, at: &dyn Fn(u8)) -> Result<PathBuf, String> {
        let kind = kind(file).ok_or("This is not an AppImage.")?;
        let name = file.file_name().ok_or("This is not a file.")?;
        let to = self.apps.join(name);
        if to.to_str().is_none_or(|path| path.contains(['\n', '\r'])) {
            return Err("Rename the file first: its name cannot go in the launcher.".into());
        }
        let say = |error: std::io::Error| format!("Could not install it: {error}");
        fs::create_dir_all(&self.apps).map_err(say)?;
        if file != to {
            // A rename does not cross disks. Copied beside its place first: an
            // app installed there stays whole until the new one is.
            if fs::rename(file, &to).is_err() {
                let mut half = std::ffi::OsString::from(".");
                half.push(name);
                half.push(".part");
                let half = self.apps.join(half);
                let copied =
                    copy(file, &half, &|done| at(done / 2)).and_then(|()| fs::rename(&half, &to));
                if let Err(error) = copied {
                    let _ = fs::remove_file(&half);
                    return Err(say(error));
                }
                fs::remove_file(file).map_err(say)?;
            }
        }
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).map_err(say)?;

        at(50);
        // Only type 2 is sure to unpack rather than start when asked to.
        let (own, icon) = match kind {
            2 => self.unpack(&to),
            _ => Default::default(),
        };
        at(90);
        let icon = icon.and_then(|bytes| {
            let path = self.icon(&to, if bytes.starts_with(b"\x89PNG") { "png" } else { "svg" });
            fs::create_dir_all(path.parent()?).ok()?;
            fs::write(&path, bytes).ok()?;
            Some(path)
        });
        let entry = self.entry(&to);
        fs::create_dir_all(entry.parent().ok_or("No data folder.")?).map_err(say)?;
        let text = desktop(&own, &to, icon.as_deref());
        fs::write(&entry, &text).map_err(say)?;
        at(100);
        Ok(to)
    }

    /// The app's own desktop entry and icon, as far as it has them. This runs
    /// the AppImage's runtime.
    fn unpack(&self, file: &Path) -> (String, Option<Vec<u8>>) {
        let work = self.data.join(format!("jelly/appimages/.unpack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        if fs::create_dir_all(&work).is_err() {
            return Default::default();
        }
        let extract = |pattern: &str| {
            let done = Command::new(file)
                .arg("--appimage-extract")
                .arg(pattern)
                .current_dir(&work)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if let Err(error) = done {
                log::warn!("could not unpack {}: {error}", file.display());
            }
        };
        let root = work.join("squashfs-root");
        // What a name in there holds. Often a link into `usr/share`, which
        // is unpacked in turn.
        let read = |mut name: PathBuf| {
            for _ in 0..4 {
                extract(&name.to_string_lossy());
                match fs::read_link(root.join(&name)) {
                    Ok(to) if inside(&to) => name = name.parent().unwrap_or(Path::new("")).join(to),
                    Ok(_) => return None,
                    Err(_) => break,
                }
            }
            // A folder on the way may be a link too: stay inside.
            let found = root.join(&name).canonicalize().ok()?;
            found.starts_with(root.canonicalize().ok()?).then(|| fs::read(found).ok()).flatten()
        };
        extract("*.desktop");
        let own = fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|found| PathBuf::from(found.file_name()))
            .find(|name| name.extension().is_some_and(|kind| kind == "desktop"))
            .and_then(&read)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let named = value(&own, "Icon").filter(|name| !name.contains(['/', '*']));
        let names = named.map(|name| [format!("{name}.svg"), format!("{name}.png")]);
        let mut names = names.into_iter().flatten().chain([".DirIcon".into()]);
        let icon = names.find_map(|name| read(name.into()));
        let _ = fs::remove_dir_all(&work);
        (own, icon)
    }

    /// The AppImage to the trash; its entry and icon gone.
    pub fn uninstall(&self, file: &Path) -> Result<(), String> {
        if file.exists() {
            gio::prelude::FileExt::trash(&gio::File::for_path(file), gio::Cancellable::NONE)
                .map_err(|error| format!("Could not remove it: {}", error.message()))?;
        }
        self.forget(file)
    }

    fn forget(&self, file: &Path) -> Result<(), String> {
        for kind in ["png", "svg"] {
            let _ = fs::remove_file(self.icon(file, kind));
        }
        fs::remove_file(self.entry(file)).map_err(|error| format!("Could not remove it: {error}"))
    }
}

/// Copies, saying how far it is, of 100.
fn copy(from: &Path, to: &Path, at: &dyn Fn(u8)) -> std::io::Result<()> {
    let mut from = fs::File::open(from)?;
    let all = from.metadata()?.len().max(1);
    let mut to = fs::File::create(to)?;
    let mut piece = vec![0; 1 << 20];
    let (mut done, mut said) = (0, 0);
    loop {
        let read = from.read(&mut piece)?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&piece[..read])?;
        done += read as u64;
        let now = (done * 100 / all).min(100) as u8;
        if now != said {
            said = now;
            at(now);
        }
    }
}

/// Whether the name says AppImage.
pub fn named(file: &Path) -> bool {
    file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("appimage"))
}

/// The AppImage type from the file's first bytes: an ELF with `AI` in it.
fn kind(file: &Path) -> Option<u8> {
    let mut head = [0; 11];
    fs::File::open(file).ok()?.read_exact(&mut head).ok()?;
    match head {
        [0x7f, b'E', b'L', b'F', _, _, _, _, b'A', b'I', kind] => Some(kind),
        // Old ones carry no mark; the name has to do.
        [0x7f, b'E', b'L', b'F', ..] if named(file) => Some(1),
        _ => None,
    }
}

fn inside(path: &Path) -> bool {
    path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

fn slug(file: &Path) -> String {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    stem.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect()
}

/// A key of the `[Desktop Entry]` group.
fn value<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    let group = entry.lines().skip_while(|line| line.trim() != "[Desktop Entry]").skip(1);
    group
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix(key)?.trim_start().strip_prefix('='))
        .map(str::trim)
}

/// Our entry for `file`, with what the app's own entry says of itself.
fn desktop(own: &str, file: &Path, icon: Option<&Path>) -> String {
    let path = file.to_string_lossy();
    let mut quoted = String::new();
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => quoted.extend(['\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    // The app's arguments stay (`--no-sandbox %U`); the program is the file.
    let arguments = value(own, "Exec").and_then(|exec| exec.split_once(' ')).map_or("%U", |e| e.1);
    let mut out = String::from("[Desktop Entry]\nType=Application\n");
    for key in KEPT {
        if let Some(said) = value(own, key) {
            out += &format!("{key}={said}\n");
        }
    }
    if value(own, "Name").is_none() {
        out += &format!("Name={}\n", file.file_stem().unwrap_or_default().to_string_lossy());
    }
    if value(own, "Terminal") == Some("true") {
        out += "Terminal=true\n";
    }
    if let Some(icon) = icon {
        out += &format!("Icon={}\n", icon.display());
    }
    // TryExec: a file deleted by hand takes its launcher entry with it.
    out + &format!("Exec=\"{quoted}\" {arguments}\nTryExec={path}\n{MARK}{path}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_keeps_what_the_app_says_and_points_at_the_file() {
        let own = "[Desktop Entry]\nName=Obs\nExec=AppRun --no-sandbox %U\nIcon=obs\n\
            TryExec=obs\n[Desktop Action x]\nComment=Not this\n";
        let text = desktop(own, Path::new("/h/Applications/My $App.AppImage"), None);
        assert_eq!(value(&text, "Name"), Some("Obs"));
        assert_eq!(
            value(&text, "Exec"),
            Some("\"/h/Applications/My \\$App.AppImage\" --no-sandbox %U")
        );
        assert_eq!(value(&text, "TryExec"), Some("/h/Applications/My $App.AppImage"));
        assert_eq!(value(&text, "Comment"), None);
        assert_eq!(value(&desktop("", Path::new("/a/Bare.AppImage"), None), "Name"), Some("Bare"));
    }

    #[test]
    fn installed_then_forgotten() {
        let root = std::env::temp_dir().join(format!("jelly-appimage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dirs = Dirs { apps: root.join("Applications"), data: root.join("data") };
        fs::create_dir_all(&root).unwrap();
        let text = root.join("Not.AppImage");
        fs::write(&text, "just words in a file").unwrap();
        assert!(dirs.install(&text, &|_| {}).is_err());
        // Type 1: never run.
        let file = root.join("My App.AppImage");
        fs::write(&file, b"\x7fELF\x02\x01\x01\0AI\x01rest").unwrap();
        let to = dirs.apps.join("My App.AppImage");
        assert_eq!(dirs.install(&file, &|_| {}).unwrap(), to);
        assert!(!file.exists() && dirs.installed(&to));
        assert_eq!(fs::metadata(&to).unwrap().permissions().mode() & 0o111, 0o111);
        assert_eq!(dirs.file_of("jelly-appimage-My-App.desktop"), Some(to.clone()));
        assert_eq!(dirs.file_of("other.desktop"), None);
        // Another of its name takes its place, and says so first.
        assert!(!dirs.replaces(&to));
        fs::write(&file, b"\x7fELF\x02\x01\x01\0AI\x01newer").unwrap();
        assert!(dirs.replaces(&file));
        dirs.install(&file, &|_| {}).unwrap();
        assert!(fs::read(&to).unwrap().ends_with(b"newer"));
        dirs.forget(&to).unwrap();
        assert!(!dirs.installed(&to));
        let _ = fs::remove_dir_all(&root);
    }

    /// From another disk it is copied. Skipped where there is only one.
    #[test]
    fn a_copy_that_fails_leaves_the_installed_app_whole() {
        use std::os::unix::fs::MetadataExt;
        let id = std::process::id();
        let root = std::env::current_dir().unwrap().join(format!("target/appimage-{id}"));
        let other = Path::new("/dev/shm").join(format!("jelly-appimage-{id}"));
        let dirs = Dirs { apps: root.join("Applications"), data: root.join("data") };
        fs::create_dir_all(&dirs.apps).unwrap();
        let disk = |path: &Path| fs::metadata(path).map(|about| about.dev()).ok();
        if fs::create_dir_all(&other).is_ok() && disk(&other) != disk(&root) {
            let (file, to) = (other.join("App.AppImage"), dirs.apps.join("App.AppImage"));
            fs::write(&to, "the old one").unwrap();
            fs::write(&file, b"\x7fELF\x02\x01\x01\0AI\x01newer").unwrap();
            // Something in the way of the copy.
            let half = dirs.apps.join(".App.AppImage.part");
            fs::create_dir(&half).unwrap();
            assert!(dirs.install(&file, &|_| {}).is_err());
            assert_eq!(fs::read(&to).unwrap(), b"the old one");
            assert!(file.exists());
            fs::remove_dir(&half).unwrap();
            dirs.install(&file, &|_| {}).unwrap();
            assert!(fs::read(&to).unwrap().ends_with(b"newer"));
            assert!(!half.exists() && !file.exists());
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn links_out_of_the_unpacked_folder_are_not_followed() {
        assert!(inside(Path::new("usr/share/icons/a.png")));
        assert!(!inside(Path::new("/etc/passwd")));
        assert!(!inside(Path::new("../../secret")));
    }
}
