//! Where each film was left, so it opens there again: a small JSON list in
//! Jelly's state folder (`reel.json`), newest first, written when a film is
//! paused, left or closed, never on a timer.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use super::engine::resume_at;

/// How many films it remembers; the oldest go first.
const KEPT: usize = 200;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Left {
    /// Each film and the second it was left at, the newest first.
    films: Vec<(PathBuf, f64)>,
}

impl Left {
    fn file() -> Option<PathBuf> {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
        Some(state.or_else(home)?.join("jelly/reel.json"))
    }

    /// The list as it was saved; none (or unreadable) is an empty one.
    pub fn load() -> Left {
        let read = Left::file().and_then(|file| std::fs::read(file).ok());
        let films: Vec<(PathBuf, f64)> =
            read.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Left { films }
    }

    /// Writes it whole, then puts it in place. Waits on the disk: off the
    /// UI thread.
    pub fn save(&self) {
        let Some(file) = Left::file() else { return };
        let Ok(bytes) = serde_json::to_vec(&self.films) else { return };
        let new = file.with_extension("json.new");
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&new, bytes))
            .and_then(|()| std::fs::rename(&new, &file));
        if let Err(error) = written {
            log::warn!("reel: cannot remember where films were left: {error}");
        }
    }

    /// Where `film` opens again, if anywhere but its start.
    pub fn at(&self, film: &Path) -> Option<Duration> {
        let (_, secs) = self.films.iter().find(|(path, _)| path == film)?;
        Duration::try_from_secs_f64(*secs).ok()
    }

    /// Notes that `film` was left at `at` of `total`: remembered when it is
    /// far enough from both ends, else forgotten. Says whether that changed
    /// anything, so it is saved only then.
    pub fn note(&mut self, film: &Path, at: Duration, total: Option<Duration>) -> bool {
        let before = self.clone();
        self.films.retain(|(path, _)| path != film);
        if let Some(at) = resume_at(at, total) {
            self.films.insert(0, (film.to_path_buf(), at.as_secs_f64().floor()));
            self.films.truncate(KEPT);
        }
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_is_remembered_only_away_from_its_ends() {
        let (s, film) = (Duration::from_secs, Path::new("/f/sea.mkv"));
        let mut left = Left::default();
        assert!(left.note(film, s(600), Some(s(3600))));
        assert_eq!(left.at(film), Some(s(600)));
        assert!(!left.note(film, s(600), Some(s(3600))), "nothing new: no write");
        assert!(left.note(film, s(3590), Some(s(3600))), "watched to the end: forgotten");
        assert_eq!(left.at(film), None);
        assert!(!left.note(film, s(10), Some(s(3600))), "near the start: nothing to forget");
    }

    #[test]
    fn the_newest_come_first_and_the_list_has_a_cap() {
        let s = Duration::from_secs;
        let mut left = Left::default();
        for n in 0..KEPT + 5 {
            left.note(Path::new(&format!("/f/{n}.mkv")), s(100), None);
        }
        assert_eq!(left.films.len(), KEPT);
        assert_eq!(left.films[0].0, Path::new(&format!("/f/{}.mkv", KEPT + 4)));
        assert_eq!(left.at(Path::new("/f/0.mkv")), None, "the oldest went");
    }
}
