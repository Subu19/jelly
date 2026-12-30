//! Renaming many at once: what each name becomes, and which of them may not
//! be. Pure rules; `fileops` does the renaming.

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
};

use crate::fileops::ending_at;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum How {
    #[default]
    Replace,
    Add,
    Number,
}

/// What was asked.
#[derive(Clone, Debug, Default)]
pub struct Rule {
    pub how: How,
    pub find: String,
    pub with: String,
    pub add: String,
    /// The added text goes before the name, not after it.
    pub before: bool,
    pub name: String,
    /// The first number, as typed: "001" makes them all three wide.
    pub start: String,
    /// Replace and Add leave the ending alone unless this.
    pub endings: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Empty,
    Slash,
    Clash,
}

impl Problem {
    pub fn words(self) -> &'static str {
        match self {
            Problem::Empty => "no name",
            Problem::Slash => "no “/” in names",
            Problem::Clash => "taken",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub from: PathBuf,
    pub new: OsString,
    pub problem: Option<Problem>,
}

impl Row {
    pub fn old(&self) -> &OsStr {
        self.from.file_name().unwrap_or_default()
    }

    pub fn to(&self) -> PathBuf {
        self.from.with_file_name(&self.new)
    }

    pub fn changes(&self) -> bool {
        self.old() != self.new
    }
}

/// `bytes` with every `find` made `with`.
fn replaced(bytes: &[u8], find: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if !find.is_empty() && bytes[at..].starts_with(find) {
            out.extend_from_slice(with);
            at += find.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// The new name of the `at`th of `count` things, and why it may not be, but
/// for clashing.
fn renamed(
    rule: &Rule,
    old: &OsStr,
    dir: bool,
    at: usize,
    count: usize,
) -> (OsString, Option<Problem>) {
    let bytes = old.as_bytes();
    let keep = rule.how == How::Number || !rule.endings;
    let (stem, ending) = bytes.split_at(if keep { ending_at(bytes, dir) } else { bytes.len() });
    let new = match rule.how {
        How::Replace => replaced(stem, rule.find.as_bytes(), rule.with.as_bytes()),
        How::Add if rule.before => [rule.add.as_bytes(), stem].concat(),
        How::Add => [stem, rule.add.as_bytes()].concat(),
        How::Number => {
            let start: u64 = rule.start.parse().unwrap_or(1);
            // Wide enough for the last, so they sort in their order.
            let last = start.saturating_add(count.saturating_sub(1) as u64);
            let width = rule.start.len().max(last.to_string().len()).min(12);
            let number = format!("{:0width$}", start.saturating_add(at as u64));
            let space = if rule.name.is_empty() { "" } else { " " };
            format!("{}{space}{number}", rule.name).into_bytes()
        }
    };
    let gone = new.is_empty() && !stem.is_empty();
    let name = [new.as_slice(), ending].concat();
    let problem = if name.contains(&b'/') || name.contains(&0) {
        Some(Problem::Slash)
    } else if gone || matches!(name.as_slice(), b"" | b"." | b"..") {
        Some(Problem::Empty)
    } else {
        None
    };
    (OsString::from_vec(name), problem)
}

/// What `rule` makes of `items` (each a path, and whether it is a folder),
/// in their order. `taken` is everything in the folders they are in: a new
/// name may be one of theirs only when its owner moves away from it.
pub fn plan(rule: &Rule, items: &[(PathBuf, bool)], taken: &HashSet<PathBuf>) -> Vec<Row> {
    let mut rows: Vec<Row> = items
        .iter()
        .enumerate()
        .map(|(at, (from, dir))| {
            let old = from.file_name().unwrap_or_default();
            let (new, problem) = renamed(rule, old, *dir, at, items.len());
            Row { from: from.clone(), new, problem }
        })
        .collect();
    let mut wanted: HashMap<PathBuf, usize> = HashMap::new();
    for row in &rows {
        *wanted.entry(row.to()).or_default() += 1;
    }
    let chosen: HashSet<&PathBuf> = items.iter().map(|(from, _)| from).collect();
    for row in &mut rows {
        let to = row.to();
        let held = !chosen.contains(&to) && taken.contains(&to);
        if row.problem.is_none() && (wanted[&to] > 1 || (row.changes() && held)) {
            row.problem = Some(Problem::Clash);
        }
    }
    rows
}

/// The pairs to rename, or `None` while something is wrong or nothing
/// changes. Deepest first, so a folder is renamed after what is in it.
pub fn pairs(rows: &[Row]) -> Option<Vec<(PathBuf, PathBuf)>> {
    if rows.iter().any(|row| row.problem.is_some()) {
        return None;
    }
    let mut pairs: Vec<_> =
        rows.iter().filter(|r| r.changes()).map(|r| (r.from.clone(), r.to())).collect();
    pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.components().count()));
    (!pairs.is_empty()).then_some(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&str]) -> Vec<(PathBuf, bool)> {
        names.iter().map(|n| (PathBuf::from("/d").join(n), false)).collect()
    }

    fn news(rows: &[Row]) -> Vec<(String, Option<Problem>)> {
        rows.iter().map(|r| (r.new.to_string_lossy().into_owned(), r.problem)).collect()
    }

    fn ok(name: &str) -> (String, Option<Problem>) {
        (name.into(), None)
    }

    fn rule(how: How) -> Rule {
        Rule { how, ..Rule::default() }
    }

    #[test]
    fn endings_stay_unless_asked() {
        let files = items(&["a.txt", "b.tar.gz", ".bashrc"]);
        let mut add = Rule { add: "-x".into(), ..rule(How::Add) };
        let none = HashSet::new();
        assert_eq!(
            news(&plan(&add, &files, &none)),
            [ok("a-x.txt"), ok("b-x.tar.gz"), ok(".bashrc-x")]
        );
        add.endings = true;
        assert_eq!(news(&plan(&add, &files, &none))[0], ok("a.txt-x"));
        add = Rule { before: true, add: "x-".into(), ..rule(How::Add) };
        assert_eq!(news(&plan(&add, &files, &none))[0], ok("x-a.txt"));
        // A folder has no ending.
        let folder = [(PathBuf::from("/d/v1.2"), true)];
        let add = Rule { add: "-x".into(), ..rule(How::Add) };
        assert_eq!(news(&plan(&add, &folder, &none)), [ok("v1.2-x")]);
    }

    #[test]
    fn numbers_count_on_from_the_start_and_sort_in_order() {
        let files = items(&["x.jpg", "y.jpg", "z.png"]);
        let mut n = Rule { name: "Trip".into(), start: "9".into(), ..rule(How::Number) };
        assert_eq!(
            news(&plan(&n, &files, &HashSet::new())),
            [ok("Trip 09.jpg"), ok("Trip 10.jpg"), ok("Trip 11.png")]
        );
        (n.name, n.start) = (String::new(), "001".into());
        assert_eq!(news(&plan(&n, &files, &HashSet::new()))[0], ok("001.jpg"));
        n.start = String::new();
        assert_eq!(news(&plan(&n, &files, &HashSet::new()))[2], ok("3.png"));
    }

    #[test]
    fn clashes_empty_names_and_slashes_are_marked_and_stop_the_button() {
        let files = items(&["a1.txt", "a2.txt"]);
        let taken: HashSet<PathBuf> =
            ["/d/a1.txt", "/d/a2.txt", "/d/b1.txt"].map(PathBuf::from).into();
        // Two made the same.
        let same = Rule { find: "1".into(), with: "2".into(), ..rule(How::Replace) };
        let rows = plan(&same, &files, &taken);
        assert_eq!(rows.iter().filter(|r| r.problem == Some(Problem::Clash)).count(), 2);
        assert_eq!(pairs(&rows), None);
        // One onto a file that stays.
        let onto = Rule { find: "a1".into(), with: "b1".into(), ..rule(How::Replace) };
        assert_eq!(plan(&onto, &files, &taken)[0].problem, Some(Problem::Clash));
        let empty = Rule { find: "a1".into(), ..rule(How::Replace) };
        assert_eq!(plan(&empty, &files, &taken)[0].problem, Some(Problem::Empty));
        let slash = Rule { add: "/".into(), ..rule(How::Add) };
        assert_eq!(plan(&slash, &files, &taken)[0].problem, Some(Problem::Slash));
        // Nothing changed: nothing to do.
        assert_eq!(pairs(&plan(&rule(How::Replace), &files, &taken)), None);
    }

    #[test]
    fn a_name_another_leaves_is_free_so_swaps_and_chains_are_fine() {
        let files = items(&["1.txt", "2.txt"]);
        let taken: HashSet<PathBuf> = ["/d/1.txt", "/d/2.txt"].map(PathBuf::from).into();
        let up = Rule { start: "2".into(), ..rule(How::Number) };
        let rows = plan(&up, &files, &taken);
        assert_eq!(news(&rows), [ok("2.txt"), ok("3.txt")]);
        assert_eq!(pairs(&rows).unwrap().len(), 2);
    }

    #[test]
    fn what_is_inside_a_folder_is_renamed_before_it() {
        let items = [(PathBuf::from("/d/a"), true), (PathBuf::from("/d/a/x"), false)];
        let add = Rule { add: "2".into(), ..rule(How::Add) };
        let pairs = pairs(&plan(&add, &items, &HashSet::new())).unwrap();
        assert_eq!(pairs[0].0, PathBuf::from("/d/a/x"));
    }
}
