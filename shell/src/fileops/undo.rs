//! What was done, so it can be undone and done again. Undo never deletes for
//! good: copies it takes back go to the trash.

use std::{collections::HashMap, path::PathBuf};

use super::{job::Task, trash::TrashItem};

/// How many steps back undo reaches.
pub const STEPS: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    /// Each original and its copy.
    Copied(Vec<(PathBuf, PathBuf)>),
    /// Each from and to.
    Moved(Vec<(PathBuf, PathBuf)>),
    Trashed(Vec<TrashItem>),
    Renamed(PathBuf, PathBuf),
    /// Each from and to, in the order they were done.
    RenamedMany(Vec<(PathBuf, PathBuf)>),
    /// A new folder (`true`) or file.
    Made(PathBuf, bool),
    /// What a compressing or extracting made, and the job that did it.
    Packed(Box<Task>, PathBuf),
}

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

impl Done {
    pub fn is_empty(&self) -> bool {
        match self {
            Done::Copied(pairs) | Done::Moved(pairs) => pairs.is_empty(),
            Done::Trashed(found) => found.is_empty(),
            Done::RenamedMany(pairs) => pairs.is_empty(),
            Done::Renamed(..) | Done::Made(..) | Done::Packed(..) => false,
        }
    }

    /// "Copy of 3 items", for an Undo menu entry.
    pub fn title(&self) -> String {
        match self {
            Done::Copied(pairs) => format!("Copy of {}", count(pairs.len())),
            Done::Moved(pairs) => format!("Move of {}", count(pairs.len())),
            Done::Trashed(found) => format!("Trash of {}", count(found.len())),
            Done::Renamed(..) => "Rename".into(),
            Done::RenamedMany(pairs) => format!("Rename of {}", count(pairs.len())),
            Done::Made(_, true) => "New folder".into(),
            Done::Made(_, false) => "New file".into(),
            Done::Packed(task, _) if matches!(**task, Task::Extract(_)) => "Extract".into(),
            Done::Packed(..) => "Compress".into(),
        }
    }

    pub fn undo(&self) -> Task {
        match self {
            Done::Copied(pairs) => {
                Task::Trash(pairs.iter().map(|(_, copy)| copy.clone()).collect())
            }
            Done::Moved(pairs) => {
                Task::Relocate(pairs.iter().map(|(from, to)| (to.clone(), from.clone())).collect())
            }
            Done::Trashed(found) => Task::Restore(found.clone()),
            // Backwards, so a folder has its old name before what is in it.
            Done::RenamedMany(pairs) => Task::RenameMany(
                pairs.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect(),
            ),
            Done::Renamed(from, to) => Task::Rename {
                path: to.clone(),
                name: from.file_name().unwrap_or_default().to_os_string(),
            },
            Done::Made(path, _) => Task::RemoveEmpty(path.clone()),
            Done::Packed(_, made) => Task::Trash(vec![made.clone()]),
        }
    }

    /// Undone only in part, each of `went` having gone back: what can be done
    /// again, and what can still be undone. Only of what moves things.
    pub fn parted(&self, went: &[(PathBuf, PathBuf)]) -> (Option<Done>, Option<Done>) {
        let (pairs, kind): (_, fn(_) -> Done) = match self {
            Done::Moved(pairs) => (pairs, Done::Moved),
            Done::RenamedMany(pairs) => (pairs, Done::RenamedMany),
            _ => return (None, None),
        };
        let back: HashMap<_, _> = went.iter().map(|(from, to)| (from, to)).collect();
        let (mut gone, mut left) = (Vec::new(), Vec::new());
        for (from, to) in pairs {
            match back.get(to) {
                Some(now) => gone.push(((*now).clone(), to.clone())),
                None => left.push((from.clone(), to.clone())),
            }
        }
        // None went: trying again would only fail again, before every older
        // step.
        if gone.is_empty() {
            return (None, None);
        }
        (Some(kind(gone)), (!left.is_empty()).then(|| kind(left)))
    }

    /// Where each thing it moved or renamed was, and is.
    pub fn moved(&self) -> Vec<(PathBuf, PathBuf)> {
        match self {
            Done::Moved(pairs) | Done::RenamedMany(pairs) => pairs.clone(),
            Done::Renamed(from, to) => vec![(from.clone(), to.clone())],
            _ => Vec::new(),
        }
    }

    pub fn redo(&self) -> Task {
        match self {
            Done::Packed(task, _) => (**task).clone(),
            Done::Copied(pairs) => Task::CopyTo(pairs.clone()),
            Done::Moved(pairs) => Task::Relocate(pairs.clone()),
            Done::Trashed(found) => Task::Trash(found.iter().map(|f| f.original.clone()).collect()),
            Done::RenamedMany(pairs) => Task::RenameMany(pairs.clone()),
            Done::Renamed(from, to) => Task::Rename {
                path: from.clone(),
                name: to.file_name().unwrap_or_default().to_os_string(),
            },
            Done::Made(path, dir) => {
                let inside = path.parent().unwrap_or(path).to_path_buf();
                let name = path.file_name().unwrap_or_default().to_os_string();
                if *dir { Task::NewFolder { inside, name } } else { Task::NewFile { inside, name } }
            }
        }
    }
}

/// The last things done, and the last undone.
#[derive(Default)]
pub struct History {
    undo: Vec<Done>,
    redo: Vec<Done>,
}

impl History {
    /// Something new was done: what was undone can no longer be redone.
    pub fn push(&mut self, done: Done) {
        self.redo.clear();
        self.redone(done);
    }

    /// Done again by redo; the rest of redo stays.
    pub fn redone(&mut self, done: Done) {
        self.undo.push(done);
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }

    /// Undone, so it can be redone.
    pub fn undone(&mut self, done: Done) {
        self.redo.push(done);
    }

    pub fn take_undo(&mut self) -> Option<Done> {
        self.undo.pop()
    }

    pub fn take_redo(&mut self) -> Option<Done> {
        self.redo.pop()
    }

    pub fn next_undo(&self) -> Option<&Done> {
        self.undo.last()
    }

    pub fn next_redo(&self) -> Option<&Done> {
        self.redo.last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_bounded_and_something_new_ends_redo() {
        let made = |n: usize| Done::Made(PathBuf::from(format!("/t/{n}")), true);
        let mut history = History::default();
        for n in 0..STEPS + 10 {
            history.push(made(n));
        }
        assert_eq!(history.undo.len(), STEPS);
        assert_eq!(history.undo[0], made(10), "the oldest went");
        let last = history.take_undo().unwrap();
        history.undone(last.clone());
        assert_eq!(history.next_redo(), Some(&last));
        history.push(made(99));
        assert_eq!(history.next_redo(), None);
    }

    #[test]
    fn each_kind_undoes_the_right_way() {
        let pair = (PathBuf::from("/a/x"), PathBuf::from("/b/x (2)"));
        assert_eq!(Done::Copied(vec![pair.clone()]).undo(), Task::Trash(vec!["/b/x (2)".into()]));
        assert_eq!(
            Done::Moved(vec![pair.clone()]).undo(),
            Task::Relocate(vec![(pair.1.clone(), pair.0.clone())])
        );
        let renamed = Done::Renamed("/a/old".into(), "/a/new".into());
        assert_eq!(renamed.undo(), Task::Rename { path: "/a/new".into(), name: "old".into() });
        assert_eq!(renamed.redo(), Task::Rename { path: "/a/old".into(), name: "new".into() });
        assert_eq!(
            Done::Made("/a/New folder".into(), true).redo(),
            Task::NewFolder { inside: "/a".into(), name: "New folder".into() }
        );
        let packed = Done::Packed(Box::new(Task::Extract("/a/x.zip".into())), "/a/x".into());
        assert_eq!(packed.undo(), Task::Trash(vec!["/a/x".into()]), "never the archive");
        assert_eq!(packed.redo(), Task::Extract("/a/x.zip".into()));
    }
}
