//! Puts what arrives on the disk: beside its place as `.part` first, and in
//! its place only when it is whole. Never over something that is there.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use bytes::Bytes;
use sha2::{Digest, Sha256};
use tokio::{fs, io::AsyncWriteExt, sync::mpsc};
use tokio_util::sync::CancellationToken;

use crate::rules::numbered;

/// Nothing came for this long: the other side is gone.
pub const STALL: Duration = Duration::from_secs(60);
/// Always left free: a full disk breaks more than a transfer.
const SPARE: u64 = 200 << 20;
const TRIES: usize = 10_000;

/// A folder that is not there yet is made when it is needed: it has the room of
/// the nearest one above it.
pub fn has_room(folder: &Path, bytes: u64) -> bool {
    let fs = folder.ancestors().find_map(|at| rustix::fs::statvfs(at).ok());
    fs.is_some_and(|fs| fs.f_bavail.saturating_mul(fs.f_frsize) >= bytes.saturating_add(SPARE))
}

/// A folder that was not there before, so nothing in it can lead elsewhere.
pub async fn new_folder(inside: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 1..TRIES {
        let path = inside.join(numbered(name, n));
        match fs::create_dir(&path).await {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done.map(|()| path),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

async fn new_file(inside: &Path, name: &str, end: &str) -> io::Result<(fs::File, PathBuf)> {
    for n in 1..TRIES {
        let path = inside.join(numbered(name, n) + end);
        match fs::OpenOptions::new().write(true).create_new(true).open(&path).await {
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done.map(|file| (file, path)),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// One file as it was announced.
pub struct Expected {
    pub name: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// Writes one file into `folder` and says where it is. What is not whole is
/// taken away again.
pub async fn receive(
    folder: &Path,
    expected: &Expected,
    mut chunks: mpsc::Receiver<Bytes>,
    stop: &CancellationToken,
    mut wrote: impl FnMut(u64),
) -> Result<PathBuf, String> {
    let (mut file, part) =
        new_file(folder, &expected.name, ".part").await.map_err(|err| err.to_string())?;
    let written = write(&mut file, expected, &mut chunks, stop, &mut wrote).await;
    drop(file);
    let placed = match written {
        Ok(()) => place(folder, &expected.name, &part).await.map_err(|err| err.to_string()),
        Err(why) => Err(why),
    };
    if placed.is_err() {
        let _ = fs::remove_file(&part).await;
    }
    placed
}

async fn write(
    file: &mut fs::File,
    expected: &Expected,
    chunks: &mut mpsc::Receiver<Bytes>,
    stop: &CancellationToken,
    wrote: &mut impl FnMut(u64),
) -> Result<(), String> {
    let mut hash = expected.sha256.as_ref().map(|_| Sha256::new());
    let mut out = tokio::io::BufWriter::with_capacity(512 << 10, file);
    let mut size = 0u64;
    loop {
        // cost: a deadline, only while a file is arriving.
        let chunk = tokio::select! {
            _ = stop.cancelled() => return Err("Cancelled".into()),
            chunk = tokio::time::timeout(STALL, chunks.recv()) => chunk.map_err(|_| "It stopped coming")?,
        };
        let Some(chunk) = chunk else { break };
        size += chunk.len() as u64;
        if size > expected.size {
            return Err("More came than was announced".into());
        }
        if let Some(hash) = &mut hash {
            hash.update(&chunk);
        }
        out.write_all(&chunk).await.map_err(|err| err.to_string())?;
        wrote(chunk.len() as u64);
    }
    out.flush().await.map_err(|err| err.to_string())?;
    if size != expected.size {
        return Err("The connection broke".into());
    }
    if let (Some(hash), Some(want)) = (hash, &expected.sha256) {
        let got: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if !got.eq_ignore_ascii_case(want) {
            return Err("It arrived damaged".into());
        }
    }
    Ok(())
}

/// An empty file takes the name first, so nothing can come between looking
/// and renaming.
async fn place(folder: &Path, name: &str, part: &Path) -> io::Result<PathBuf> {
    let (_, path) = new_file(folder, name, "").await?;
    match fs::rename(part, &path).await {
        Ok(()) => Ok(path),
        Err(err) => {
            let _ = fs::remove_file(&path).await;
            Err(err)
        }
    }
}

/// Everything below what is to be sent, each with the name it is sent under.
/// Links are left out: they could lead anywhere, or round and round.
pub fn gather(paths: &[PathBuf]) -> io::Result<Vec<(PathBuf, String, u64)>> {
    fn walk(path: &Path, name: String, found: &mut Vec<(PathBuf, String, u64)>) -> io::Result<()> {
        let meta = std::fs::symlink_metadata(path)?;
        if meta.is_dir() {
            for entry in std::fs::read_dir(path)? {
                let entry = entry?;
                walk(
                    &entry.path(),
                    format!("{name}/{}", entry.file_name().to_string_lossy()),
                    found,
                )?;
            }
        } else if meta.is_file() {
            found.push((path.into(), name, meta.len()));
        }
        Ok(())
    }
    let mut found = Vec::new();
    for path in paths {
        // One named by the user is followed.
        let path = std::fs::canonicalize(path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        walk(&path, name, &mut found)?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn arrive(
        folder: &Path,
        size: u64,
        sha256: Option<&str>,
        sent: &[&str],
    ) -> Result<PathBuf, String> {
        let (tx, rx) = mpsc::channel(8);
        for chunk in sent {
            tx.send(Bytes::copy_from_slice(chunk.as_bytes())).await.unwrap();
        }
        drop(tx);
        let expected = Expected { name: "a.txt".into(), size, sha256: sha256.map(String::from) };
        receive(folder, &expected, rx, &CancellationToken::new(), |_| {}).await
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_whole_file_lands_and_nothing_is_written_over() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "mine").unwrap();
        // sha256 of "hello"
        let sum = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";
        let path = arrive(dir.path(), 5, Some(sum), &["he", "llo"]).await.unwrap();
        assert_eq!(path, dir.path().join("a (2).txt"));
        assert_eq!(std::fs::read(path).unwrap(), b"hello");
        assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), b"mine");
        assert_eq!(names(dir.path()), ["a (2).txt", "a.txt"]);
    }

    #[test]
    fn a_folder_still_to_be_made_has_the_room_of_the_one_above() {
        let dir = tempfile::tempdir().unwrap();
        let there = has_room(dir.path(), 0);
        assert_eq!(has_room(&dir.path().join("new/deeper"), 0), there);
        assert!(!has_room(&dir.path().join("new"), u64::MAX));
    }

    #[tokio::test]
    async fn what_is_not_whole_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(arrive(dir.path(), 5, None, &["hel"]).await.is_err());
        assert!(arrive(dir.path(), 5, None, &["hello", "!"]).await.is_err());
        assert!(arrive(dir.path(), 5, Some("00"), &["hello"]).await.is_err());
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn a_folder_is_sent_with_its_names_and_without_links() {
        let dir = tempfile::tempdir().unwrap();
        let trip = dir.path().join("trip");
        std::fs::create_dir_all(trip.join("day")).unwrap();
        std::fs::write(trip.join("day/a.jpg"), "abc").unwrap();
        std::os::unix::fs::symlink("/", trip.join("root")).unwrap();
        let found = gather(&[trip]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].1.as_str(), found[0].2), ("trip/day/a.jpg", 3));
    }
}
