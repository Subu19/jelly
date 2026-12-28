//! What was played, newest first, and where each film was left, so it opens
//! there again and the empty window can offer it: a small JSON list in
//! Jelly's state folder (`reel.json`), written when a film is paused, left
//! or closed, never on a timer. Beside it, in the cache, the picture each
//! was left on.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use super::engine::resume_at;

/// How many films it remembers; the oldest go first.
const KEPT: usize = 200;

/// One film played: the second it opens at again (0: its start) and its
/// length, once known.
type Film = (PathBuf, f64, Option<f64>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Left {
    films: Vec<Film>,
}

/// A film the empty window offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    pub path: PathBuf,
    /// Where it opens again, if anywhere but its start.
    pub at: Option<Duration>,
    pub total: Option<Duration>,
}

fn secs(secs: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(secs).ok().filter(|at| !at.is_zero())
}

impl Left {
    fn file() -> Option<PathBuf> {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
        Some(state.or_else(home)?.join("jelly/reel.json"))
    }

    /// The list as it was saved; none (or unreadable) is an empty one.
    pub fn load() -> Left {
        let read = Left::file().and_then(|file| std::fs::read(file).ok()).unwrap_or_default();
        Left::read(&read)
    }

    /// The list from its JSON, also as Reel wrote it before lengths were
    /// kept (`[path, at]`).
    fn read(bytes: &[u8]) -> Left {
        let films = serde_json::from_slice::<Vec<Film>>(bytes).ok().or_else(|| {
            let old: Vec<(PathBuf, f64)> = serde_json::from_slice(bytes).ok()?;
            Some(old.into_iter().map(|(path, at)| (path, at, None)).collect())
        });
        Left { films: films.unwrap_or_default() }
    }

    /// Writes it whole, then puts it in place, and lets go of the pictures
    /// of films it no longer holds. Waits on the disk: off the UI thread.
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
        let Some(dir) = pictures() else { return };
        let kept: Vec<PathBuf> =
            self.films.iter().filter_map(|(path, ..)| picture_file(path)).collect();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if !kept.contains(&entry.path()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Where `film` opens again, if anywhere but its start.
    pub fn at(&self, film: &Path) -> Option<Duration> {
        let (_, at, _) = self.films.iter().find(|(path, ..)| path == film)?;
        secs(*at)
    }

    /// The films played, newest first, `most` of them.
    pub fn recent(&self, most: usize) -> Vec<Played> {
        let played = |(path, at, total): &Film| Played {
            path: path.clone(),
            at: secs(*at),
            total: total.and_then(secs),
        };
        self.films.iter().take(most).map(played).collect()
    }

    /// Notes that `film` was left at `at` of `total`: first among those
    /// played, to open there again when that is far enough from both ends,
    /// else at its start. Says whether that changed anything, so it is
    /// saved only then.
    pub fn note(&mut self, film: &Path, at: Duration, total: Option<Duration>) -> bool {
        let before = self.clone();
        self.films.retain(|(path, ..)| path != film);
        let at = resume_at(at, total).map_or(0.0, |at| at.as_secs_f64().floor());
        let total = total.map(|total| total.as_secs_f64().round());
        self.films.insert(0, (film.to_path_buf(), at, total));
        self.films.truncate(KEPT);
        *self != before
    }

    /// Takes `film` off the list. Says whether it was on it.
    pub fn forget(&mut self, film: &Path) -> bool {
        let before = self.films.len();
        self.films.retain(|(path, ..)| path != film);
        self.films.len() != before
    }
}

/// Where the picture `film` was left on is kept: in Jelly's cache, by a
/// hash of its path that stays the same from build to build.
pub fn picture_file(film: &Path) -> Option<PathBuf> {
    // FNV-1a: std's hasher may change between Rust releases.
    let hash =
        film.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    Some(pictures()?.join(format!("{hash:016x}.jpg")))
}

/// The folder of those pictures: Reel's alone.
fn pictures() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache"));
    Some(cache.or_else(home)?.join("jelly/reel"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_opens_where_it_was_left_only_away_from_its_ends() {
        let (s, film) = (Duration::from_secs, Path::new("/f/sea.mkv"));
        let mut left = Left::default();
        assert!(left.note(film, s(600), Some(s(3600))));
        assert_eq!(left.at(film), Some(s(600)));
        assert!(!left.note(film, s(600), Some(s(3600))), "nothing new: no write");
        assert!(left.note(film, s(3590), Some(s(3600))), "watched to the end: from its start");
        assert_eq!(left.at(film), None);
        assert!(!left.note(film, s(10), Some(s(3600))), "near the start: the same");
        let played = left.recent(10);
        assert_eq!(played, [Played { path: film.into(), at: None, total: Some(s(3600)) }]);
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
        let recent = left.recent(3);
        assert_eq!(recent.len(), 3);
        assert_eq!(recent[0].at, Some(s(100)));
        assert!(left.forget(Path::new("/f/204.mkv")));
        assert!(!left.forget(Path::new("/f/204.mkv")));
    }

    #[test]
    fn a_list_saved_before_lengths_were_kept_still_reads() {
        let left = Left::read(br#"[["/f/sea.mkv", 600.0]]"#);
        assert_eq!(left.at(Path::new("/f/sea.mkv")), Some(Duration::from_secs(600)));
        assert_eq!(Left::read(b"not json"), Left::default());
        let new = Left::read(br#"[["/f/sea.mkv", 0.0, 3600.0]]"#);
        assert_eq!(new.recent(1)[0].total, Some(Duration::from_secs(3600)));
    }

    #[test]
    fn each_film_has_a_picture_file_of_its_own() {
        let (a, b) = (picture_file(Path::new("/f/a.mkv")), picture_file(Path::new("/f/b.mkv")));
        assert!(a.is_some() && a != b);
        assert_eq!(a, picture_file(Path::new("/f/a.mkv")));
    }
}
