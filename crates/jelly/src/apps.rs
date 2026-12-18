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
    pub fn theme_apps(&self) {
        let Some(dir) = self.apps_dir() else { return };
        let user = user_alacritty().filter(|path| path.exists());
        let user = user.as_deref().and_then(Path::to_str);
        let accent = self.config.accent;
        write(&dir.join("alacritty.toml"), &theme::alacritty(accent, user));
        write(&dir.join("yazi/theme.toml"), &theme::yazi(accent));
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
