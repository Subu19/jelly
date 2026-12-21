//! Reel's playlist: the films opened together, in the order they came, and
//! which one plays. Pure, so every rule has a test.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// What happens at the end of a film.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    /// The next film, and after the last nothing.
    #[default]
    Off,
    /// The same film again.
    One,
    /// The next film, and after the last the first.
    All,
}

/// A film in the list. Its title and length are known once it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    pub title: Option<String>,
    pub length: Option<Duration>,
    /// Its header was read (or could not be): not read again.
    pub probed: bool,
}

impl Item {
    pub fn new(path: PathBuf) -> Item {
        Item { path, title: None, length: None, probed: false }
    }

    /// Its title, else its file's name.
    pub fn name(&self) -> String {
        match &self.title {
            Some(title) if !title.trim().is_empty() => title.clone(),
            _ => self.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }
}

#[derive(Default)]
pub struct Playlist {
    pub items: Vec<Item>,
    /// The one playing (or paused, ended or failed): `None` with none.
    pub at: Option<usize>,
}

impl Playlist {
    pub fn position(&self, path: &Path) -> Option<usize> {
        self.items.iter().position(|item| item.path == path)
    }

    /// Adds these at the end, in their order, leaving out any already
    /// listed. Says where the first of them is now, listed before or not.
    pub fn add(&mut self, paths: Vec<PathBuf>) -> Option<usize> {
        let first = paths.first().cloned();
        for path in paths {
            if self.position(&path).is_none() {
                self.items.push(Item::new(path));
            }
        }
        self.position(&first?)
    }

    /// What follows the one playing: at its end (`by_hand` false), or asked
    /// for with Next. Asked for, "one film" moves on as "the whole list" does.
    pub fn after(&self, repeat: Repeat, by_hand: bool) -> Option<usize> {
        let at = self.at?;
        let last = self.items.len().checked_sub(1)?;
        match (repeat, by_hand) {
            (Repeat::One, false) => Some(at),
            _ if at < last => Some(at + 1),
            (Repeat::Off, _) => None,
            _ => Some(0),
        }
    }

    /// What comes before the one playing, with Previous.
    pub fn before(&self, repeat: Repeat) -> Option<usize> {
        let at = self.at?;
        match at {
            0 if repeat == Repeat::Off || self.items.len() < 2 => None,
            0 => Some(self.items.len() - 1),
            _ => Some(at - 1),
        }
    }

    /// Takes one away. When it was the one playing, says which plays in its
    /// place: the one after it, else the one before; none when the list is
    /// empty. `Ok(None)`: the one playing stays.
    pub fn remove(&mut self, index: usize) -> Result<Option<usize>, ()> {
        if index >= self.items.len() {
            return Err(());
        }
        self.items.remove(index);
        match self.at {
            Some(at) if at == index => {
                let next = (!self.items.is_empty()).then(|| index.min(self.items.len() - 1));
                self.at = next;
                Ok(next)
            }
            Some(at) if at > index => {
                self.at = Some(at - 1);
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// Moves one to where another is; the one playing stays the one playing.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return;
        }
        let playing = self.at.map(|at| self.items[at].path.clone());
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.at = playing.and_then(|path| self.position(&path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str], at: Option<usize>) -> Playlist {
        let mut list = Playlist::default();
        list.add(names.iter().map(PathBuf::from).collect());
        list.at = at;
        list
    }

    fn names(list: &Playlist) -> Vec<String> {
        list.items.iter().map(|item| item.path.display().to_string()).collect()
    }

    #[test]
    fn films_keep_the_order_they_came_in_without_twins() {
        let mut list = list(&["/a", "/b"], Some(0));
        let first = list.add(vec!["/c".into(), "/a".into(), "/d".into()]);
        assert_eq!(names(&list), ["/a", "/b", "/c", "/d"]);
        assert_eq!(first, Some(2), "the first of those just added");
        assert_eq!(list.add(vec!["/b".into()]), Some(1), "one already listed is found");
        assert_eq!(list.add(vec![]), None);
    }

    #[test]
    fn next_and_previous_move_along_the_list() {
        let list = list(&["/a", "/b", "/c"], Some(1));
        assert_eq!(list.after(Repeat::Off, true), Some(2));
        assert_eq!(list.after(Repeat::Off, false), Some(2));
        assert_eq!(list.before(Repeat::Off), Some(0));
        assert_eq!(Playlist::default().after(Repeat::All, false), None, "an empty list");
    }

    #[test]
    fn the_end_of_the_list_follows_the_loop() {
        let list = list(&["/a", "/b", "/c"], Some(2));
        assert_eq!(list.after(Repeat::Off, false), None, "it stops after the last");
        assert_eq!(list.after(Repeat::Off, true), None);
        assert_eq!(list.after(Repeat::One, false), Some(2), "the same film again");
        assert_eq!(list.after(Repeat::One, true), Some(0), "Next still moves on");
        assert_eq!(list.after(Repeat::All, false), Some(0), "back to the first");
        let first = self::list(&["/a", "/b", "/c"], Some(0));
        assert_eq!(first.before(Repeat::Off), None);
        assert_eq!(first.before(Repeat::All), Some(2));
        let one = self::list(&["/a"], Some(0));
        assert_eq!(one.after(Repeat::All, false), Some(0), "one film, looped");
        assert_eq!(one.after(Repeat::Off, true), None);
        assert_eq!(one.before(Repeat::All), None);
    }

    #[test]
    fn removing_the_playing_film_plays_the_next_or_the_one_before() {
        let mut list = list(&["/a", "/b", "/c"], Some(1));
        assert_eq!(list.remove(1), Ok(Some(1)), "/c takes its place");
        assert_eq!(names(&list), ["/a", "/c"]);
        assert_eq!(list.remove(1), Ok(Some(0)), "the last: the one before");
        assert_eq!(list.remove(0), Ok(None));
        assert_eq!(list.at, None, "empty");
        assert_eq!(list.remove(0), Err(()));
    }

    #[test]
    fn removing_another_film_keeps_the_one_playing() {
        let mut list = list(&["/a", "/b", "/c"], Some(2));
        assert_eq!(list.remove(0), Ok(None));
        assert_eq!(list.at, Some(1));
        assert_eq!(list.items[1].path, Path::new("/c"));
        assert_eq!(list.remove(0), Ok(None));
        assert_eq!(list.at, Some(0));
    }

    #[test]
    fn reordering_keeps_the_one_playing() {
        let mut list = list(&["/a", "/b", "/c"], Some(0));
        list.reorder(0, 2);
        assert_eq!(names(&list), ["/b", "/c", "/a"]);
        assert_eq!(list.at, Some(2));
        list.reorder(2, 0);
        assert_eq!(names(&list), ["/a", "/b", "/c"]);
        list.reorder(5, 0);
        assert_eq!(names(&list), ["/a", "/b", "/c"], "out of range: nothing");
    }

    #[test]
    fn a_film_is_named_by_its_title_else_its_file() {
        let mut item = Item::new("/films/sea.mkv".into());
        assert_eq!(item.name(), "sea.mkv");
        item.title = Some("  ".into());
        assert_eq!(item.name(), "sea.mkv");
        item.title = Some("The Sea".into());
        assert_eq!(item.name(), "The Sea");
    }
}
