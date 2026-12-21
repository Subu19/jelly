//! Pictures and videos for the desktop: where they are found, and small
//! copies to choose from.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// The size of a small copy, twice the tile, so it is sharp when scaled.
const THUMB: (u32, u32) = (304, 172);

pub fn is_picture(path: &Path) -> bool {
    let kind = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    // What Jelly's wallpaper can read.
    kind.is_some_and(|kind| ["jpg", "jpeg", "png", "webp"].contains(&kind.as_str()))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where pictures are looked for, whether there or not.
pub fn folders() -> Vec<PathBuf> {
    let config = crate::settings::config_path().and_then(|p| Some(p.parent()?.join("wallpapers")));
    [home().map(|home| home.join("Pictures/Wallpapers")), config].into_iter().flatten().collect()
}

/// Every picture and video in these folders, by name.
pub fn list(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_picture(path) || jelly_core::config::is_video(path))
        .filter(|path| !path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// A small copy to choose by; a video's is of its first picture. Slow for
/// a big picture or any video: never on the UI thread.
pub fn thumb(path: &Path) -> Option<Arc<gpui::Image>> {
    let poster = jelly_core::config::is_video(path).then(|| poster(path)).flatten();
    let path = poster.as_deref().unwrap_or(path);
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Triangle);
    let mut png = std::io::Cursor::new(Vec::new());
    small.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.into_inner())))
}

/// Where a video's first picture is kept: by its path and change time, so
/// a video replaced gets a new one.
fn poster_path(cache: &Path, video: &Path, mtime: u64) -> PathBuf {
    use md5::{Digest, Md5};
    let key = format!("{}#{mtime}", crate::fileops::thumbs::uri(video));
    let hash: String = Md5::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    cache.join("jelly/walls").join(format!("{hash}.png"))
}

/// A video's first picture, kept or made now by `ffmpeg`. No ffmpeg, or a
/// video it cannot read: none, and the video is not offered.
fn poster(video: &Path) -> Option<PathBuf> {
    let cache = crate::files::places::Dirs::from_env().cache;
    let poster = poster_path(&cache, video, crate::fileops::thumbs::mtime(video)?);
    if poster.is_file() {
        return Some(poster);
    }
    std::fs::create_dir_all(poster.parent()?).ok()?;
    // Through a file beside it, so a stopped ffmpeg leaves no half picture.
    let new = poster.with_extension("new.png");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=608:-2"])
        .arg(&new)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if made && std::fs::rename(&new, &poster).is_ok() {
        return Some(poster);
    }
    let _ = std::fs::remove_file(&new);
    log::debug!("no poster for {}", video.display());
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found() {
        let dir = std::env::temp_dir().join(format!("jelly-walls-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("summer")).unwrap();
        for name in ["sea.JPG", "sea-night.png", "notes.txt", ".hidden.png", "waves.MP4"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let found = list(&[dir.clone(), dir.join("nowhere")]);
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["sea-night.png", "sea.JPG", "waves.MP4"], "none hidden");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_video_changed_gets_a_new_poster() {
        let (cache, video) = (Path::new("/c"), Path::new("/w/waves.mp4"));
        let at = poster_path(cache, video, 1);
        assert!(at.starts_with("/c/jelly/walls") && at.extension().unwrap() == "png");
        assert_eq!(at, poster_path(cache, video, 1));
        assert_ne!(at, poster_path(cache, video, 2));
        assert_ne!(at, poster_path(cache, Path::new("/w/other.mp4"), 1));
    }
}
