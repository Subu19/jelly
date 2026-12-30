//! The engine against real files, each test in a fresh folder of its own under
//! the temporary folder. The trash, the disks and free space come from a
//! [`World`] pointing inside that folder: `disk/` plays another disk, the
//! rest is home. Nothing here touches a real trash, home or mount.

use std::{
    ffi::OsString,
    fs,
    os::unix::{
        ffi::OsStringExt,
        fs::{MetadataExt, PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use super::{trash::TrashItem, *};

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir();
        let root = base.join(format!("jelly-fileops-{}-{n}-{name}", std::process::id()));
        assert!(root.starts_with(&base) && root != base);
        assert!(fs::symlink_metadata(&root).is_err(), "a fresh folder");
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("disk")).unwrap();
        Sandbox { root }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = self.at(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn world(&self) -> World {
        let disk = self.at("disk");
        let (same, top) = (disk.clone(), disk.clone());
        World {
            home_trash: self.at("home/.local/share/Trash"),
            // SAFETY: getuid cannot fail.
            uid: unsafe { libc::getuid() },
            gio_trash: false,
            same_fs: Arc::new(move |a, b| a.starts_with(&same) == b.starts_with(&same)),
            top_dir: Arc::new(move |path| path.starts_with(&top).then(|| top.clone())),
            tops: Arc::new(move || vec![disk.clone()]),
            free_space: Arc::new(|_| Some(u64::MAX)),
        }
    }

    fn engine(&self) -> Engine {
        Engine::new(self.world())
    }

    /// The names in a folder, sorted, as lossy text.
    fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.at(rel))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Read-only folders made by a test must not stop the cleanup.
        fn open_up(path: &Path) {
            if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
                for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                    open_up(&entry.path());
                }
            }
        }
        open_up(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait(engine: &Engine, id: JobId) -> JobInfo {
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        let info = engine.job(id).unwrap();
        if info.finished() {
            return info;
        }
        assert!(Instant::now() < until, "the job never ended: {info:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn wait_for(engine: &Engine, id: JobId, what: impl Fn(&JobInfo) -> bool) -> JobInfo {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let info = engine.job(id).unwrap();
        if what(&info) {
            return info;
        }
        assert!(!info.finished(), "it ended first: {info:?}");
        assert!(Instant::now() < until, "never: {info:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn clash(engine: &Engine, id: JobId) -> Clash {
    match wait_for(engine, id, |info| matches!(info.state, State::Asking(_))).state {
        State::Asking(clash) => clash,
        _ => unreachable!(),
    }
}

/// Answers whatever the job asks now.
fn reply(engine: &Engine, id: JobId, answer: Answer) {
    engine.answer(id, &clash(engine, id).target, answer);
}

fn answer(choice: Choice, all: bool) -> Answer {
    Answer { choice, all }
}

fn no_parts(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".part"), "a half copy was left: {name}");
        if entry.file_type().unwrap().is_dir() {
            no_parts(&entry.path());
        }
    }
}

fn odd_name() -> OsString {
    OsString::from_vec(b"not utf8 \xff\xfe name".to_vec())
}

#[test]
fn a_copied_tree_keeps_links_modes_times_and_odd_names() {
    let sandbox = Sandbox::new("tree");
    let file = sandbox.write("home/src/tree/a.txt", b"hello");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
    symlink("../../outside", sandbox.at("home/src/tree/link")).unwrap();
    let odd = sandbox.at("home/src/tree").join(odd_name());
    fs::write(&odd, b"odd").unwrap();
    fs::create_dir(sandbox.at("home/src/tree/empty")).unwrap();
    sandbox.write("home/src/tree/locked/inside", b"x");
    let locked = sandbox.at("home/src/tree/locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    fs::create_dir(sandbox.at("home/dst")).unwrap();
    let engine = sandbox.engine();
    let id = engine.start(Task::Copy {
        sources: vec![sandbox.at("home/src/tree")],
        into: sandbox.at("home/dst"),
    });
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done);
    assert_eq!(info.failures, []);
    let copy = sandbox.at("home/dst/tree");
    assert_eq!(fs::read(copy.join("a.txt")).unwrap(), b"hello");
    let meta = fs::metadata(copy.join("a.txt")).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o640);
    assert_eq!(meta.modified().unwrap(), old);
    assert_eq!(fs::read_link(copy.join("link")).unwrap(), PathBuf::from("../../outside"));
    assert_eq!(fs::read(copy.join(odd_name())).unwrap(), b"odd");
    assert!(copy.join("empty").is_dir());
    assert_eq!(fs::read(copy.join("locked/inside")).unwrap(), b"x");
    let mode = fs::metadata(copy.join("locked")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o555);
    no_parts(&sandbox.at("home/dst"));
    assert!(info.counted);
    assert_eq!((info.done_items, info.done_bytes), (info.total_items, info.total_bytes));
    // Three folders and an empty one, three files and a link.
    assert_eq!((info.total_items, info.total_bytes), (7, 9));
    assert_eq!(fs::read(&file).unwrap(), b"hello", "the source is as it was");
}

#[test]
fn clashes_ask_and_each_answer_does_what_it_says() {
    let sandbox = Sandbox::new("clash");
    for name in ["a.txt", "b.txt", "c.txt"] {
        sandbox.write(&format!("home/src/{name}"), b"new");
    }
    sandbox.write("home/dst/a.txt", b"old a");
    sandbox.write("home/dst/b.txt", b"old b");
    let engine = sandbox.engine();
    let sources: Vec<PathBuf> =
        ["a.txt", "b.txt", "c.txt"].iter().map(|n| sandbox.at(&format!("home/src/{n}"))).collect();
    let into = sandbox.at("home/dst");
    let id = engine.start(Task::Copy { sources: sources.clone(), into: into.clone() });
    let asked = clash(&engine, id);
    assert_eq!(asked.target, into.join("a.txt"));
    assert_eq!((asked.source_size, asked.target_size), (3, 5));
    reply(&engine, id, answer(Choice::Skip, false));
    let asked = wait_for(&engine, id, |info| match &info.state {
        State::Asking(clash) => clash.target == into.join("b.txt"),
        _ => false,
    });
    assert!(matches!(asked.state, State::Asking(_)), "asked again: not for all");
    reply(&engine, id, answer(Choice::KeepBoth, false));
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done);
    assert_eq!(sandbox.names("home/dst"), ["a.txt", "b (2).txt", "b.txt", "c.txt"]);
    assert_eq!(fs::read(into.join("a.txt")).unwrap(), b"old a", "skipped");
    assert_eq!(fs::read(into.join("b.txt")).unwrap(), b"old b", "kept");
    // Replace, for all.
    let id = engine.start(Task::Copy { sources, into: into.clone() });
    clash(&engine, id);
    reply(&engine, id, answer(Choice::Replace, true));
    assert_eq!(wait(&engine, id).state, State::Done);
    for name in ["a.txt", "b.txt", "c.txt"] {
        assert_eq!(fs::read(into.join(name)).unwrap(), b"new", "{name}");
    }
    no_parts(&into);
}

#[test]
fn replacing_a_folder_merges_and_asks_inside() {
    let sandbox = Sandbox::new("merge");
    sandbox.write("home/src/f/same", b"new");
    sandbox.write("home/src/f/only new", b"n");
    sandbox.write("home/dst/f/same", b"old");
    sandbox.write("home/dst/f/only old", b"o");
    let engine = sandbox.engine();
    let task = Task::Move { sources: vec![sandbox.at("home/src/f")], into: sandbox.at("home/dst") };
    let id = engine.start(task);
    assert!(clash(&engine, id).target_dir);
    reply(&engine, id, answer(Choice::Replace, false));
    let same = sandbox.at("home/dst/f/same");
    wait_for(&engine, id, |info| matches!(&info.state, State::Asking(c) if c.target == same));
    reply(&engine, id, answer(Choice::Skip, false));
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done);
    assert_eq!(sandbox.names("home/dst/f"), ["only new", "only old", "same"]);
    assert_eq!(fs::read(&same).unwrap(), b"old");
    // The skipped file keeps its folder in place.
    assert_eq!(sandbox.names("home/src/f"), ["same"]);
}

#[test]
fn a_stale_answer_is_dropped() {
    let sandbox = Sandbox::new("stale");
    for name in ["a.txt", "b.txt"] {
        sandbox.write(&format!("home/src/{name}"), b"new");
        sandbox.write(&format!("home/dst/{name}"), b"old");
    }
    let engine = sandbox.engine();
    let sources = vec![sandbox.at("home/src/a.txt"), sandbox.at("home/src/b.txt")];
    let into = sandbox.at("home/dst");
    let id = engine.start(Task::Copy { sources, into: into.clone() });
    let first = clash(&engine, id).target;
    engine.answer(id, &first, answer(Choice::Skip, false));
    wait_for(&engine, id, |info| matches!(&info.state, State::Asking(c) if c.target != first));
    // The other window still shows a.txt: its Replace must not land on b.txt.
    engine.answer(id, &first, answer(Choice::Replace, false));
    std::thread::sleep(Duration::from_millis(50));
    assert!(matches!(engine.job(id).unwrap().state, State::Asking(_)), "still asking");
    reply(&engine, id, answer(Choice::Skip, false));
    assert_eq!(wait(&engine, id).state, State::Done);
    assert_eq!(fs::read(into.join("b.txt")).unwrap(), b"old");
}

#[test]
fn the_same_folder_duplicates_and_the_same_file_twice_is_copied_once() {
    let sandbox = Sandbox::new("twice");
    let a = sandbox.write("home/a.tar.gz", b"a");
    let engine = sandbox.engine();
    let task = Task::Copy { sources: vec![a.clone(), a.clone()], into: sandbox.at("home") };
    let info = wait(&engine, engine.start(task));
    assert_eq!(info.failures, []);
    assert_eq!(sandbox.names("home"), ["a (2).tar.gz", "a.tar.gz"]);
    // Moving it where it already is does nothing.
    let id = engine.start(Task::Move { sources: vec![a.clone()], into: sandbox.at("home") });
    assert_eq!(wait(&engine, id).state, State::Done);
    assert_eq!(fs::read(&a).unwrap(), b"a");
}

#[test]
fn numbered_names() {
    let n = |name: &str, dir: bool| {
        work::numbered(name.as_ref(), dir, 2).to_string_lossy().into_owned()
    };
    assert_eq!(n("a.txt", false), "a (2).txt");
    assert_eq!(n("a (7).txt", false), "a (2).txt");
    assert_eq!(n(".bashrc", false), ".bashrc (2)");
    assert_eq!(n("x.tar.gz", false), "x (2).tar.gz");
    assert_eq!(n("v1.0", true), "v1.0 (2)");
    assert_eq!(n("(3)", false), "(3) (2)");
    let sandbox = Sandbox::new("numbers");
    sandbox.write("home/a (2).txt", b"");
    sandbox.write("home/a (3).txt", b"");
    let next = work::free_name(&sandbox.at("home/a (2).txt"), false);
    assert_eq!(next, sandbox.at("home/a (4).txt"));
}

#[test]
fn a_folder_cannot_go_inside_itself() {
    let sandbox = Sandbox::new("itself");
    sandbox.write("home/f/sub/x", b"x");
    let engine = sandbox.engine();
    let f = sandbox.at("home/f");
    for task in [
        Task::Copy { sources: vec![f.clone()], into: sandbox.at("home/f/sub") },
        Task::Move { sources: vec![f.clone()], into: sandbox.at("home/f/sub") },
        Task::Move { sources: vec![f.clone()], into: f.clone() },
    ] {
        let info = wait(&engine, engine.start(task));
        assert_eq!(info.failures.len(), 1, "{info:?}");
        assert!(info.failures[0].reason.contains("inside itself"));
    }
    assert_eq!(sandbox.names("home/f/sub"), ["x"]);
    assert_eq!(sandbox.names("home/f"), ["sub"]);
}

/// A folder of many files, so copying it is not over before a pause lands.
fn big_folder(sandbox: &Sandbox, rel: &str) -> Vec<u8> {
    let big: Vec<u8> = (0..256u32 << 10).map(|n| (n / 7) as u8).collect();
    for n in 0..FILES {
        sandbox.write(&format!("{rel}/{n}.bin"), &big);
    }
    big
}

const FILES: u64 = 200;

// GIO tells progress once a file on local copies, so a pause lands between
// files there, never in the middle of one: these copy many files.
#[test]
fn cancelling_a_paused_move_leaves_nothing_and_the_source_as_it_was() {
    let sandbox = Sandbox::new("cancel");
    let big = big_folder(&sandbox, "home/f");
    fs::create_dir(sandbox.at("disk/dst")).unwrap();
    let engine = sandbox.engine();
    // Across disks, so it is a copy and the original is deleted after.
    let task = Task::Move { sources: vec![sandbox.at("home/f")], into: sandbox.at("disk/dst") };
    let id = engine.start(task);
    wait_for(&engine, id, |info| info.done_bytes > 0);
    engine.pause(id, true);
    let paused = wait_for(&engine, id, |info| info.state == State::Paused);
    assert!(paused.done_bytes < FILES * big.len() as u64, "paused in the middle");
    engine.cancel(id);
    assert_eq!(wait(&engine, id).state, State::Cancelled);
    assert!(sandbox.names("disk/dst").is_empty(), "{:?}", sandbox.names("disk/dst"));
    assert_eq!(sandbox.names("home/f").len(), FILES as usize);
    assert_eq!(fs::read(sandbox.at("home/f/7.bin")).unwrap(), big);
}

#[test]
fn cancelling_while_asking_or_queued_stops_cleanly() {
    let sandbox = Sandbox::new("cancel-ask");
    let a = sandbox.write("home/src/a", b"new");
    sandbox.write("home/dst/a", b"old");
    let engine = sandbox.engine();
    let id = engine.start(Task::Copy { sources: vec![a.clone()], into: sandbox.at("home/dst") });
    clash(&engine, id);
    // A second job to the same disk waits behind the first.
    let b = sandbox.write("home/src/b", b"b");
    let queued = engine.start(Task::Copy { sources: vec![b], into: sandbox.at("home/dst") });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(engine.job(queued).unwrap().state, State::Queued);
    engine.cancel(queued);
    engine.cancel(id);
    assert_eq!(wait(&engine, id).state, State::Cancelled);
    assert_eq!(wait(&engine, queued).state, State::Cancelled);
    assert_eq!(sandbox.names("home/dst"), ["a"]);
    assert_eq!(fs::read(sandbox.at("home/dst/a")).unwrap(), b"old");
}

#[test]
fn a_move_across_disks_deletes_the_original_only_when_all_was_copied() {
    let sandbox = Sandbox::new("move");
    sandbox.write("home/whole/a", b"a");
    sandbox.write("home/whole/sub/b", b"b");
    sandbox.write("home/partly/ok", b"ok");
    let unreadable = sandbox.write("home/partly/secret", b"s");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    fs::create_dir(sandbox.at("disk/dst")).unwrap();
    let engine = sandbox.engine();
    let id = engine.start(Task::Move {
        sources: vec![sandbox.at("home/whole"), sandbox.at("home/partly")],
        into: sandbox.at("disk/dst"),
    });
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done);
    assert!(!sandbox.at("home/whole").exists(), "moved");
    assert_eq!(fs::read(sandbox.at("disk/dst/whole/sub/b")).unwrap(), b"b");
    // One file could not be read: that folder stays where it was, whole.
    assert_eq!(sandbox.names("home/partly"), ["ok", "secret"]);
    let reasons: Vec<&str> = info.failures.iter().map(|f| f.reason.as_str()).collect();
    assert!(reasons.iter().any(|r| r.contains("Permission denied")), "{reasons:?}");
    assert!(reasons.iter().any(|r| r.contains("Kept")), "{reasons:?}");
    no_parts(&sandbox.at("disk/dst"));
}

#[test]
fn a_move_on_one_disk_is_a_rename() {
    let sandbox = Sandbox::new("rename-move");
    let a = sandbox.write("home/a", b"a");
    let inode = fs::metadata(&a).unwrap().ino();
    fs::create_dir(sandbox.at("home/dst")).unwrap();
    let engine = sandbox.engine();
    let task = Task::Move { sources: vec![a], into: sandbox.at("home/dst") };
    let info = wait(&engine, engine.start(task));
    assert_eq!(info.failures, []);
    assert_eq!(fs::metadata(sandbox.at("home/dst/a")).unwrap().ino(), inode);
    assert_eq!((info.done_items, info.total_items), (1, 1));
}

#[test]
fn a_read_only_place_fails_each_file_and_leaves_nothing() {
    let sandbox = Sandbox::new("read-only");
    let a = sandbox.write("home/a", b"a");
    let b = sandbox.write("home/b", b"b");
    let dst = sandbox.at("home/dst");
    fs::create_dir(&dst).unwrap();
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o555)).unwrap();
    let engine = sandbox.engine();
    let info = wait(&engine, engine.start(Task::Copy { sources: vec![a, b], into: dst.clone() }));
    assert_eq!(info.state, State::Done);
    assert_eq!(info.failures.len(), 2, "{:?}", info.failures);
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(sandbox.names("home/dst").is_empty());
}

#[test]
fn not_enough_space_fails_before_writing() {
    let sandbox = Sandbox::new("space");
    let a = sandbox.write("home/a", &[1; 1000]);
    fs::create_dir(sandbox.at("disk/dst")).unwrap();
    let mut world = sandbox.world();
    world.free_space = Arc::new(|_| Some(10));
    let engine = Engine::new(world);
    let task = Task::Copy { sources: vec![a], into: sandbox.at("disk/dst") };
    let info = wait(&engine, engine.start(task));
    match &info.state {
        State::Failed(why) => assert!(why.contains("Not enough space"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(sandbox.names("disk/dst").is_empty());
}

#[test]
fn deleting_never_follows_a_link() {
    let sandbox = Sandbox::new("delete");
    let outside = sandbox.write("home/outside/keep", b"keep");
    sandbox.write("home/doomed/file", b"x");
    symlink(sandbox.at("home/outside"), sandbox.at("home/doomed/link")).unwrap();
    let engine = sandbox.engine();
    let info = wait(&engine, engine.start(Task::Delete(vec![sandbox.at("home/doomed")])));
    assert_eq!(info.failures, []);
    assert!(!sandbox.at("home/doomed").exists());
    assert_eq!(fs::read(outside).unwrap(), b"keep");
    assert_eq!((info.done_items, info.total_items), (3, 3));
}

#[test]
fn sizes_are_counted() {
    let sandbox = Sandbox::new("size");
    sandbox.write("home/f/a", &[0; 100]);
    sandbox.write("home/f/b/c", &[0; 50]);
    let engine = sandbox.engine();
    let info = wait(&engine, engine.start(Task::Size(vec![sandbox.at("home/f")])));
    assert_eq!((info.total_items, info.total_bytes, info.counted), (4, 150, true));
}

fn info_of(found: &TrashItem) -> String {
    fs::read_to_string(&found.info).unwrap()
}

#[test]
fn the_home_trash_follows_the_specification() {
    let sandbox = Sandbox::new("trash-home");
    let world = sandbox.world();
    let a = sandbox.write("home/my docs/a.txt", b"first");
    let first = trash::trash(&world, &a).unwrap().unwrap();
    let trash = sandbox.at("home/.local/share/Trash");
    assert_eq!(first.file, trash.join("files/a.txt"));
    assert_eq!(first.info, trash.join("info/a.txt.trashinfo"));
    let text = info_of(&first);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "[Trash Info]");
    assert_eq!(lines[1], format!("Path={}", clip::escape(&a)));
    assert!(lines[1].contains("my%20docs"), "{}", lines[1]);
    let date = lines[2].strip_prefix("DeletionDate=").unwrap();
    assert_eq!((date.len(), &date[4..5], &date[10..11]), (19, "-", "T"), "{date}");
    // The same name again gets a name of its own.
    let again = sandbox.write("home/my docs/a.txt", b"second");
    let second = trash::trash(&world, &again).unwrap().unwrap();
    assert_eq!(second.file, trash.join("files/a.txt.2"));
    let odd = sandbox.at("home").join(odd_name());
    fs::write(&odd, b"odd").unwrap();
    let third = trash::trash(&world, &odd).unwrap().unwrap();
    let listed = trash::list(&world);
    assert_eq!(listed.len(), 3);
    assert!(listed.iter().any(|found| found.original == odd && found.size == 3));
    assert_eq!(trash::parse_info(&info_of(&third)).unwrap().0, odd);
    assert!(!a.exists());
}

#[test]
fn other_disks_use_their_own_trash_and_none_means_the_file_stays() {
    let sandbox = Sandbox::new("trash-disk");
    let world = sandbox.world();
    let uid = world.uid;
    let a = sandbox.write("disk/folder/a", b"a");
    let found = trash::trash(&world, &a).unwrap().unwrap();
    let own = sandbox.at(&format!("disk/.Trash-{uid}"));
    assert_eq!(found.file, own.join("files/a"));
    assert!(info_of(&found).contains("\nPath=folder/a\n"), "relative to the disk");
    assert_eq!(trash::list(&world)[0].original, a);
    // An administrator's sticky .Trash is used first.
    let shared = sandbox.at("disk/.Trash");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
    let b = sandbox.write("disk/b", b"b");
    let found = trash::trash(&world, &b).unwrap().unwrap();
    assert_eq!(found.file, shared.join(format!("{uid}/files/b")));
    // Not sticky: not safe, so not used.
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let c = sandbox.write("disk/c", b"c");
    assert_eq!(trash::trash(&world, &c).unwrap().unwrap().file, own.join("files/c"));
    // A disk without any trash: the file stays.
    let mut world = sandbox.world();
    world.same_fs = Arc::new(|_, _| false);
    world.top_dir = Arc::new(|_| None);
    let d = sandbox.write("home/d", b"d");
    assert!(trash::trash(&world, &d).is_err());
    assert_eq!(fs::read(&d).unwrap(), b"d");
}

#[test]
fn restoring_puts_back_and_asks_on_a_clash_and_emptying_empties() {
    let sandbox = Sandbox::new("restore");
    let engine = sandbox.engine();
    let a = sandbox.write("home/f/a.txt", b"a");
    let b = sandbox.write("disk/b", b"b");
    let info = wait(&engine, engine.start(Task::Trash(vec![a.clone(), b.clone()])));
    assert_eq!(info.failures, []);
    assert!(!a.exists() && !b.exists());
    let listed = trash::list(engine.world());
    let of = |path: &Path| listed.iter().find(|f| f.original == path).unwrap().clone();
    // Its folder went too: it is made again.
    fs::remove_dir(sandbox.at("home/f")).unwrap();
    wait(&engine, engine.start(Task::Restore(vec![of(&a)])));
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert!(!of(&a).info.exists());
    sandbox.write("disk/b", b"new b");
    let id = engine.start(Task::Restore(vec![of(&b)]));
    assert_eq!(clash(&engine, id).target, b);
    reply(&engine, id, answer(Choice::KeepBoth, false));
    wait(&engine, id);
    assert_eq!(fs::read(sandbox.at("disk/b (2)")).unwrap(), b"b");
    assert_eq!(fs::read(&b).unwrap(), b"new b");
    // Emptying.
    wait(&engine, engine.start(Task::Trash(vec![a.clone(), b.clone()])));
    assert_eq!(trash::list(engine.world()).len(), 2);
    let info = wait(&engine, engine.start(Task::EmptyTrash));
    assert_eq!(info.failures, []);
    assert!(trash::list(engine.world()).is_empty());
    let uid = engine.world().uid;
    for dir in ["home/.local/share/Trash".to_string(), format!("disk/.Trash-{uid}")] {
        assert!(sandbox.names(&format!("{dir}/files")).is_empty());
        assert!(sandbox.names(&format!("{dir}/info")).is_empty());
    }
}

#[test]
fn undo_and_redo_go_back_and_forth() {
    let sandbox = Sandbox::new("undo");
    let engine = sandbox.engine();
    let finish = |id: Result<JobId, String>| wait(&engine, id.unwrap());
    let a = sandbox.write("home/a", b"a");
    let dst = sandbox.at("disk/dst");
    fs::create_dir(&dst).unwrap();
    // A move across disks.
    wait(&engine, engine.start(Task::Move { sources: vec![a.clone()], into: dst.clone() }));
    assert_eq!(engine.undo_label().as_deref(), Some("Move of 1 item"));
    assert_eq!(finish(engine.undo()).failures, []);
    assert_eq!((a.exists(), dst.join("a").exists()), (true, false));
    finish(engine.redo());
    assert_eq!((a.exists(), dst.join("a").exists()), (false, true));
    finish(engine.undo());
    // A copy: undo takes the copy to the trash.
    wait(&engine, engine.start(Task::Copy { sources: vec![a.clone()], into: dst.clone() }));
    finish(engine.undo());
    assert!(!dst.join("a").exists() && a.exists());
    assert_eq!(trash::list(engine.world()).len(), 1);
    finish(engine.redo());
    assert!(dst.join("a").exists());
    // A rename.
    wait(&engine, engine.start(Task::Rename { path: a.clone(), name: "b".into() }));
    finish(engine.undo());
    assert!(a.exists());
    finish(engine.redo());
    let b = sandbox.at("home/b");
    assert!(b.exists() && !a.exists());
    // To the trash and back.
    wait(&engine, engine.start(Task::Trash(vec![b.clone()])));
    assert!(!b.exists());
    finish(engine.undo());
    assert_eq!(fs::read(&b).unwrap(), b"a");
    // A new folder goes only while it is empty.
    let new = Task::NewFolder { inside: sandbox.at("home"), name: "New".into() };
    let folder = wait(&engine, engine.start(new)).made[0].clone();
    finish(engine.undo());
    assert!(!folder.exists());
    finish(engine.redo());
    assert!(folder.is_dir());
    fs::write(folder.join("x"), b"x").unwrap();
    let refused = finish(engine.undo());
    assert!(refused.failures[0].reason.contains("put in it"), "{refused:?}");
    assert!(folder.join("x").exists());
    // A move whose file has gone since cannot be undone, and says so.
    let c = sandbox.write("home/c", b"c");
    wait(&engine, engine.start(Task::Move { sources: vec![c], into: dst.clone() }));
    fs::remove_file(dst.join("c")).unwrap();
    let gone = finish(engine.undo());
    assert!(gone.failures[0].reason.contains("not there"), "{gone:?}");
    assert!(engine.redo().is_err(), "a failed undo cannot be redone");
}

#[test]
fn twenty_thousand_files_copy_with_steady_progress() {
    let sandbox = Sandbox::new("many");
    for folder in 0..100 {
        for file in 0..200 {
            sandbox.write(&format!("home/src/many/{folder}/{file}.txt"), b"some small file\n");
        }
    }
    let engine = sandbox.engine();
    let mut updates = engine.subscribe();
    fs::create_dir(sandbox.at("disk/dst")).unwrap();
    let task =
        Task::Copy { sources: vec![sandbox.at("home/src/many")], into: sandbox.at("disk/dst") };
    let id = engine.start(task);
    let info = wait(&engine, id);
    assert_eq!(info.failures, []);
    assert_eq!((info.done_items, info.total_items), (20_101, 20_101));
    assert_eq!(info.done_bytes, 20_000 * 16);
    let mut seen = Vec::new();
    while let Ok(update) = updates.try_recv() {
        if update.id == id && update.state == State::Running {
            seen.push(update.done_items);
        }
    }
    assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]), "progress never goes back");
    assert!(seen.len() >= 3, "{} updates", seen.len());
    assert_eq!(fs::read_dir(sandbox.at("disk/dst/many")).unwrap().count(), 100);
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let peak = status.lines().find(|l| l.starts_with("VmHWM")).unwrap_or_default().to_string();
    eprintln!("peak memory of the test process: {peak}");
}

#[test]
fn a_file_never_replaces_a_folder_even_after_replace_for_all() {
    let sandbox = Sandbox::new("kinds");
    let y = sandbox.write("home/src/y", b"new y");
    let x = sandbox.write("home/src/x", b"file x");
    sandbox.write("home/dst/y", b"old y");
    sandbox.write("home/dst/x/keep", b"keep");
    let engine = sandbox.engine();
    let id = engine.start(Task::Copy { sources: vec![y, x], into: sandbox.at("home/dst") });
    clash(&engine, id);
    reply(&engine, id, answer(Choice::Replace, true));
    // The folder is still asked about, and Replace keeps both instead.
    let asked = wait_for(&engine, id, |info| match &info.state {
        State::Asking(clash) => clash.target_dir,
        _ => false,
    });
    assert!(matches!(asked.state, State::Asking(_)));
    reply(&engine, id, answer(Choice::Replace, false));
    assert_eq!(wait(&engine, id).state, State::Done);
    assert_eq!(fs::read(sandbox.at("home/dst/x/keep")).unwrap(), b"keep");
    assert_eq!(fs::read(sandbox.at("home/dst/x (2)")).unwrap(), b"file x");
    assert_eq!(fs::read(sandbox.at("home/dst/y")).unwrap(), b"new y");
}

#[test]
fn hard_links_are_two_files() {
    let sandbox = Sandbox::new("hard");
    let a = sandbox.write("home/a", b"same");
    let b = sandbox.at("home/b");
    fs::hard_link(&a, &b).unwrap();
    fs::create_dir(sandbox.at("home/dst")).unwrap();
    let engine = sandbox.engine();
    wait(&engine, engine.start(Task::Copy { sources: vec![a, b], into: sandbox.at("home/dst") }));
    assert_eq!(sandbox.names("home/dst"), ["a", "b"]);
}

#[test]
fn one_thing_can_be_deleted_from_the_trash() {
    let sandbox = Sandbox::new("forget");
    let engine = sandbox.engine();
    let a = sandbox.write("home/a", b"a");
    let b = sandbox.write("home/b", b"b");
    wait(&engine, engine.start(Task::Trash(vec![a.clone(), b])));
    let found = trash::list(engine.world()).into_iter().find(|f| f.original == a).unwrap();
    let info = wait(&engine, engine.start(Task::Forget(vec![found.clone()])));
    assert_eq!(info.failures, []);
    assert!(!found.file.exists() && !found.info.exists());
    let left = trash::list(engine.world());
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].original, sandbox.at("home/b"));
}

#[test]
fn a_paused_copy_resumes_to_the_end() {
    let sandbox = Sandbox::new("resume");
    let big = big_folder(&sandbox, "home/f");
    fs::create_dir(sandbox.at("disk/dst")).unwrap();
    let engine = sandbox.engine();
    let task = Task::Copy { sources: vec![sandbox.at("home/f")], into: sandbox.at("disk/dst") };
    let id = engine.start(task);
    let all = FILES * big.len() as u64;
    wait_for(&engine, id, |info| info.done_bytes > 0);
    engine.pause(id, true);
    let paused = wait_for(&engine, id, |info| info.state == State::Paused);
    assert!(paused.done_bytes < all, "paused in the middle");
    std::thread::sleep(Duration::from_millis(30));
    let held = engine.job(id).unwrap();
    assert_eq!((held.state, held.done_bytes), (State::Paused, paused.done_bytes), "stays paused");
    engine.pause(id, false);
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done);
    assert_eq!((info.done_bytes, info.total_bytes), (all, all));
    assert_eq!(fs::read(sandbox.at("disk/dst/f/3.bin")).unwrap(), big);
}

#[test]
fn new_files_are_empty_and_numbered_when_taken() {
    let sandbox = Sandbox::new("new-file");
    sandbox.write("home/notes.txt", b"mine");
    let engine = sandbox.engine();
    let task = Task::NewFile { inside: sandbox.at("home"), name: "notes.txt".into() };
    let made = wait(&engine, engine.start(task)).made;
    assert_eq!(made, [sandbox.at("home/notes (2).txt")]);
    assert_eq!(fs::read(&made[0]).unwrap(), b"");
    assert_eq!(fs::read(sandbox.at("home/notes.txt")).unwrap(), b"mine");
    let bad = Task::NewFile { inside: sandbox.at("home"), name: "a/b".into() };
    assert!(matches!(wait(&engine, engine.start(bad)).state, State::Failed(_)));
}

#[test]
fn deleting_a_big_tree_counts_it_all_first() {
    let sandbox = Sandbox::new("delete-big");
    for folder in 0..30 {
        for file in 0..100 {
            sandbox.write(&format!("home/big/{folder}/{file}"), b"x");
        }
    }
    let engine = sandbox.engine();
    let info = wait(&engine, engine.start(Task::Delete(vec![sandbox.at("home/big")])));
    assert_eq!(info.failures, []);
    assert!(info.counted);
    assert_eq!((info.done_items, info.total_items), (3031, 3031));
    assert!(!sandbox.at("home/big").exists());
}

/// The real machine, through GIO and the real trash: run it with
/// `cargo test fileops::tests::on_this_machine -- --ignored --nocapture`.
/// Works in a folder of its own under home, and puts back what it trashes.
#[test]
#[ignore]
fn on_this_machine() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let root = home.join(format!(".cache/jelly-fileops-check-{}", std::process::id()));
    let write = |rel: &str, bytes: &[u8]| {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    };
    write("src/tree/a", b"new a");
    write("src/tree/b", b"b");
    write("dst/tree/a", b"old a");
    let engine = Engine::new(World::real());
    let task = Task::Copy { sources: vec![root.join("src/tree")], into: root.join("dst") };
    let id = engine.start(task);
    assert!(clash(&engine, id).target_dir);
    reply(&engine, id, answer(Choice::Replace, false));
    let a = root.join("dst/tree/a");
    wait_for(&engine, id, |info| matches!(&info.state, State::Asking(c) if c.target == a));
    reply(&engine, id, answer(Choice::KeepBoth, false));
    let info = wait(&engine, id);
    assert_eq!((info.state, info.failures), (State::Done, vec![]));
    let mut names: Vec<_> = fs::read_dir(root.join("dst/tree")).unwrap().flatten().collect();
    names.sort_by_key(|entry| entry.file_name());
    let names: Vec<_> = names.iter().map(|entry| entry.file_name()).collect();
    assert_eq!(names, ["a", "a (2)", "b"]);
    assert_eq!(fs::read(root.join("dst/tree/a (2)")).unwrap(), b"new a");
    // To the real trash, and back.
    let b = root.join("dst/tree/b");
    let info = wait(&engine, engine.start(Task::Trash(vec![b.clone()])));
    assert_eq!(info.failures, []);
    assert!(!b.exists());
    let found = trash::list(engine.world()).into_iter().find(|item| item.original == b).unwrap();
    assert!(found.file.exists() && found.info.exists(), "{found:?}");
    assert_eq!(wait(&engine, engine.undo().unwrap()).failures, []);
    assert_eq!(fs::read(&b).unwrap(), b"b");
    assert!(!found.file.exists() && !found.info.exists(), "nothing left in the trash");
    let drives = drives::list();
    eprintln!("{} drives", drives.len());
    for drive in drives {
        eprintln!("drive: {drive:?}");
    }
    fs::remove_dir_all(&root).unwrap();
}

/// Archives need bsdtar, which a build machine may be without.
fn no_bsdtar() -> bool {
    std::process::Command::new("bsdtar").arg("--version").output().is_err()
}

#[test]
fn an_archive_goes_there_and_back_and_can_be_undone() {
    if no_bsdtar() {
        return eprintln!("skipped: no bsdtar");
    }
    let sandbox = Sandbox::new("archives");
    sandbox.write("in/jelly-0.9/one.txt", b"one");
    sandbox.write("in/@odd: näme.txt", b"odd");
    let engine = sandbox.engine();
    // A folder keeps its whole name.
    let id = engine.start(Task::Compress(vec![sandbox.at("in/jelly-0.9")]));
    let info = wait(&engine, id);
    assert_eq!(info.state, State::Done, "{info:?}");
    assert_eq!(info.made, [sandbox.at("in/jelly-0.9.zip")]);
    assert_eq!(engine.undo_label().as_deref(), Some("Compress"));
    // One thing in it: just that, beside the one of its name.
    let id = engine.start(Task::Extract(sandbox.at("in/jelly-0.9.zip")));
    let info = wait(&engine, id);
    assert_eq!(info.made, [sandbox.at("in/jelly-0.9 (2)")], "{info:?}");
    assert_eq!(fs::read(sandbox.at("in/jelly-0.9 (2)/one.txt")).unwrap(), b"one");
    // Several things: a folder of the archive's name.
    let id = engine
        .start(Task::Compress(vec![sandbox.at("in/jelly-0.9"), sandbox.at("in/@odd: näme.txt")]));
    let info = wait(&engine, id);
    assert_eq!(info.made, [sandbox.at("in/Archive.zip")], "{info:?}");
    let id = engine.start(Task::Extract(sandbox.at("in/Archive.zip")));
    assert_eq!(wait(&engine, id).made, [sandbox.at("in/Archive")]);
    assert_eq!(sandbox.names("in/Archive"), ["@odd: näme.txt", "jelly-0.9"]);
    // Undone, only what it made goes to the trash; redone, it is back.
    let undone = engine.undo().unwrap();
    assert!(wait(&engine, undone).failures.is_empty());
    assert!(!sandbox.at("in/Archive").exists() && sandbox.at("in/Archive.zip").exists());
    let again = engine.redo().unwrap();
    assert_eq!(wait(&engine, again).made, [sandbox.at("in/Archive")]);
    no_parts(&sandbox.at("in"));
}

#[test]
fn a_broken_locked_or_stopped_archive_says_why_and_leaves_nothing() {
    if no_bsdtar() {
        return eprintln!("skipped: no bsdtar");
    }
    let sandbox = Sandbox::new("bad-archives");
    let engine = sandbox.engine();
    let failed = |path: PathBuf| match wait(&engine, engine.start(Task::Extract(path))).state {
        State::Failed(why) => why,
        state => panic!("{state:?}"),
    };
    let why = failed(sandbox.write("in/junk.zip", b"not an archive at all"));
    assert!(why.contains("Unrecognized archive format"), "{why}");
    let secret = sandbox.write("in/secret.txt", b"hush");
    let locked = std::process::Command::new("bsdtar")
        .args(["--format", "zip", "--options", "zip:encryption=traditional"])
        .args(["--passphrase", "x", "-cf"])
        .arg(sandbox.at("in/locked.zip"))
        .arg("-C")
        .arg(secret.parent().unwrap())
        .arg("secret.txt")
        .status();
    if locked.is_ok_and(|status| status.success()) {
        assert_eq!(failed(sandbox.at("in/locked.zip")), "It is locked with a password");
    }
    // Stopped while paused inside it: nothing half made stays.
    let mut noise = vec![0u8; 60 << 20];
    let mut x = 7u32;
    for byte in &mut noise {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        *byte = (x >> 24) as u8;
    }
    let big = sandbox.write("in/big.bin", &noise);
    let id = engine.start(Task::Compress(vec![big]));
    engine.pause(id, true);
    wait_for(&engine, id, |info| info.state == State::Paused);
    engine.cancel(id);
    assert_eq!(wait(&engine, id).state, State::Cancelled);
    assert_eq!(engine.undo_label(), None);
    let names = sandbox.names("in");
    assert!(!names.iter().any(|n| n.ends_with(".part") || n == "big.zip"), "{names:?}");
}

#[test]
fn many_renames_swap_and_one_undo_puts_them_all_back() {
    let sandbox = Sandbox::new("rename-many");
    sandbox.write("d/a", b"A");
    sandbox.write("d/b", b"B");
    sandbox.write("d/folder/c", b"C");
    let engine = sandbox.engine();
    let pair = |from: &str, to: &str| (sandbox.at(from), sandbox.at(to));
    // A swap, and a folder renamed after what is in it.
    let pairs = vec![pair("d/folder/c", "d/folder/e"), pair("d/a", "d/b"), pair("d/b", "d/a")];
    let pairs = [pairs, vec![pair("d/folder", "d/kept")]].concat();
    let info = wait(&engine, engine.start(Task::RenameMany(pairs)));
    assert_eq!(info.state, State::Done);
    assert_eq!(info.failures, []);
    assert_eq!(fs::read(sandbox.at("d/a")).unwrap(), b"B");
    assert_eq!(fs::read(sandbox.at("d/b")).unwrap(), b"A");
    assert_eq!(sandbox.names("d"), ["a", "b", "kept"]);
    assert_eq!(sandbox.names("d/kept"), ["e"]);
    assert_eq!(engine.undo_label().unwrap(), "Rename of 4 items");
    let info = wait(&engine, engine.undo().unwrap());
    assert_eq!(info.failures, []);
    assert_eq!(fs::read(sandbox.at("d/a")).unwrap(), b"A");
    assert_eq!(sandbox.names("d"), ["a", "b", "folder"]);
    assert_eq!(sandbox.names("d/folder"), ["c"]);
    assert_eq!(engine.undo_label(), None, "one step was the whole of it");
    let info = wait(&engine, engine.redo().unwrap());
    assert_eq!(info.failures, []);
    assert_eq!(fs::read(sandbox.at("d/a")).unwrap(), b"B");
}

#[test]
fn many_renames_never_overwrite_and_undo_restores_what_did_move() {
    let sandbox = Sandbox::new("rename-part");
    sandbox.write("d/a", b"A");
    sandbox.write("d/b", b"B");
    sandbox.write("d/in-the-way", b"keep");
    let engine = sandbox.engine();
    let pair = |from: &str, to: &str| (sandbox.at(from), sandbox.at(to));
    let task = Task::RenameMany(vec![pair("d/a", "d/b"), pair("d/b", "d/in-the-way")]);
    let info = wait(&engine, engine.start(task));
    // b could not move, so a, which wanted its name, stays too.
    assert_eq!(info.failures.len(), 2, "{:?}", info.failures);
    assert_eq!(sandbox.names("d"), ["a", "b", "in-the-way"]);
    assert_eq!(fs::read(sandbox.at("d/in-the-way")).unwrap(), b"keep");
    assert_eq!(fs::read(sandbox.at("d/a")).unwrap(), b"A");
    let task = Task::RenameMany(vec![pair("d/a", "d/a2"), pair("d/b", "d/in-the-way")]);
    let info = wait(&engine, engine.start(task));
    assert_eq!(info.failures.len(), 1);
    assert_eq!(sandbox.names("d"), ["a2", "b", "in-the-way"]);
    wait(&engine, engine.undo().unwrap());
    assert_eq!(sandbox.names("d"), ["a", "b", "in-the-way"]);
}

#[test]
fn an_undo_done_in_part_can_be_gone_on_with() {
    let sandbox = Sandbox::new("undo-part");
    sandbox.write("d/a", b"A");
    sandbox.write("d/b", b"B");
    let engine = sandbox.engine();
    let pair = |from: &str, to: &str| (sandbox.at(from), sandbox.at(to));
    let pairs = vec![pair("d/a", "d/x"), pair("d/b", "d/y")];
    let info = wait(&engine, engine.start(Task::RenameMany(pairs.clone())));
    assert_eq!(info.moved, pairs);
    let way = sandbox.write("d/a", b"in the way");
    let info = wait(&engine, engine.undo().unwrap());
    assert_eq!(info.failures.len(), 1);
    assert_eq!(sandbox.names("d"), ["a", "b", "x"]);
    assert_eq!(engine.undo_label().unwrap(), "Rename of 1 item");
    fs::remove_file(way).unwrap();
    let info = wait(&engine, engine.undo().unwrap());
    assert_eq!(info.failures, []);
    assert_eq!(sandbox.names("d"), ["a", "b"]);
    assert_eq!(fs::read(sandbox.at("d/a")).unwrap(), b"A");
    // One that goes nowhere at all does not stand before the older steps.
    wait(&engine, engine.redo().unwrap());
    sandbox.write("d/a", b"in the way");
    wait(&engine, engine.undo().unwrap());
    assert_eq!(engine.undo_label(), None);
}

/// Run again as root of a user namespace of its own, where it may mount.
#[test]
fn deleting_a_folder_leaves_a_disk_mounted_in_it_alone() {
    const INSIDE: &str = "JELLY_TEST_MOUNTS";
    if std::env::var_os(INSIDE).is_none() {
        let unshare = || {
            let mut command = std::process::Command::new("unshare");
            command.arg("-rm");
            command
        };
        if !unshare().arg("true").status().is_ok_and(|status| status.success()) {
            return eprintln!("skipped: no user namespaces here");
        }
        let name = "fileops::tests::deleting_a_folder_leaves_a_disk_mounted_in_it_alone";
        let mut again = unshare();
        again.arg(std::env::current_exe().unwrap()).args(["--exact", name]).env(INSIDE, "1");
        let out = again.output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let sandbox = Sandbox::new("mounted");
    let precious = sandbox.write("elsewhere/precious", b"P");
    sandbox.write("d/plain/file", b"F");
    fs::create_dir_all(sandbox.at("d/disk")).unwrap();
    // The same disk, so a device number would not tell.
    let mount = |args: &[&std::ffi::OsStr], program: &str| {
        assert!(std::process::Command::new(program).args(args).status().unwrap().success());
    };
    let (from, at) = (sandbox.at("elsewhere"), sandbox.at("d/disk"));
    mount(&["--bind".as_ref(), from.as_ref(), at.as_ref()], "mount");
    symlink(sandbox.at("d"), sandbox.at("link")).unwrap();
    let engine = sandbox.engine();
    // By a link to the folder above it too.
    for path in ["link/disk", "d"] {
        let info = wait(&engine, engine.start(Task::Delete(vec![sandbox.at(path)])));
        assert_eq!(info.failures.len(), 1, "{:?}", info.failures);
        assert!(precious.exists(), "{path}");
    }
    assert_eq!(sandbox.names("d"), ["disk"], "the rest went");
    mount(&[at.as_ref()], "umount");
}

#[test]
fn how_far_a_job_is_is_never_a_guess() {
    let mut info = JobInfo {
        id: 1,
        task: Task::EmptyTrash,
        state: State::Running,
        total_items: 4,
        total_bytes: 0,
        counted: false,
        done_items: 1,
        done_bytes: 0,
        current: None,
        speed: 0,
        eta: None,
        failures: Vec::new(),
        made: Vec::new(),
        moved: Vec::new(),
    };
    assert_eq!(info.part(), None, "still counting");
    info.counted = true;
    assert_eq!(info.part(), Some(0.25));
    (info.total_bytes, info.done_bytes) = (10, 20);
    assert_eq!(info.part(), Some(1.0), "a file that grew");
}
