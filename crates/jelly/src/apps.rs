//! Gives Alacritty and yazi Jelly's colors, through files beside the config.

use std::path::{Path, PathBuf};

use jelly_core::theme;
use tracing::warn;

use crate::state::Jelly;

impl Jelly {
    /// Where Jelly keeps settings for other programs.
    fn apps_dir(&self) -> Option<PathBuf> {
        Some(self.options.config.as_ref()?.parent()?.to_path_buf())
    }

    /// Writes the app settings for the current accent, if they changed.
    /// On one worker thread, in order: files are not touched on the loop.
    pub fn theme_apps(&self) {
        type Job = (PathBuf, [u8; 3]);
        static WORKER: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<Job>>> =
            std::sync::OnceLock::new();
        let Some(dir) = self.apps_dir() else { return };
        let worker = WORKER.get_or_init(|| {
            let (give, take) = std::sync::mpsc::channel::<Job>();
            // Parked on the channel while the accent stays.
            std::thread::spawn(move || take.into_iter().for_each(|(dir, a)| write_themes(&dir, a)));
            std::sync::Mutex::new(give)
        });
        let worker = worker.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = worker.send((dir, self.config.accent));
    }

    /// Before the first app starts, which reads them.
    pub fn theme_apps_now(&self) {
        if let Some(dir) = self.apps_dir() {
            write_themes(&dir, self.config.accent);
        }
    }

    /// The terminal to start: the default Alacritty gets Jelly's colors.
    pub fn terminal(&self) -> String {
        let terminal = &self.config.terminal;
        match self.apps_dir() {
            Some(dir) if terminal == "alacritty" => {
                let file = dir.join("alacritty.toml");
                format!(
                    "alacritty --config-file '{}'",
                    file.display().to_string().replace('\'', "")
                )
            }
            _ => terminal.clone(),
        }
    }

    /// Where yazi finds Jelly's colors.
    pub fn yazi_dir(&self) -> Option<PathBuf> {
        Some(self.apps_dir()?.join("yazi"))
    }
}

fn write_themes(dir: &Path, accent: [u8; 3]) {
    let user = user_alacritty().filter(|path| path.exists());
    let user = user.as_deref().and_then(Path::to_str);
    write(&dir.join("alacritty.toml"), &theme::alacritty(accent, user));
    write(&dir.join("yazi/theme.toml"), &theme::yazi(accent));
}

fn user_alacritty() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"));
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or(home)?;
    Some(config.join("alacritty/alacritty.toml"))
}

fn write(path: &Path, text: &str) {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return;
    }
    let made = path.parent().map_or(Ok(()), std::fs::create_dir_all);
    if let Err(error) = made.and_then(|()| std::fs::write(path, text)) {
        warn!("could not write {}: {error}", path.display());
    }
}
