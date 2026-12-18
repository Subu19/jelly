//! Pictures for the desktop: where they are found, small copies to choose
//! from, and a path typed with Tab completing it.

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

/// Every picture in these folders, by name.
pub fn list(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_picture(path))
        .filter(|path| !path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// A small copy to choose by. Slow for a big picture: never on the UI thread.
pub fn thumb(path: &Path) -> Option<Arc<gpui::Image>> {
    let picture = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let small = picture.resize_to_fill(THUMB.0, THUMB.1, image::imageops::FilterType::Triangle);
    let mut png = std::io::Cursor::new(Vec::new());
    small.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.into_inner())))
}

/// `~/` as the home folder.
pub fn expand(typed: &str) -> PathBuf {
    match (typed.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(typed),
    }
}

/// Tab after a path: as far as every name that fits goes alike, and a `/`
/// after a folder that is the only one.
pub fn complete(typed: &str) -> String {
    let path = expand(typed);
    let (folder, start) = match typed.ends_with('/') || typed.is_empty() {
        true => (path.as_path(), ""),
        false => (
            path.parent().unwrap_or(Path::new("/")),
            path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
        ),
    };
    let Ok(entries) = std::fs::read_dir(folder) else { return typed.into() };
    let names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            name.starts_with(start) && (start.starts_with('.') || !name.starts_with('.'))
        })
        .collect();
    let Some(first) = names.first() else { return typed.into() };
    let mut common = first.clone();
    for name in &names[1..] {
        let alike = common.chars().zip(name.chars()).take_while(|(a, b)| a == b).count();
        common = common.chars().take(alike).collect();
    }
    let mut done = typed.to_string() + &common[start.len()..];
    if names.len() == 1 && folder.join(&common).is_dir() {
        done.push('/');
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found_and_paths_complete() {
        let dir = std::env::temp_dir().join(format!("jelly-walls-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("summer")).unwrap();
        for name in ["sea.JPG", "sea-night.png", "notes.txt", ".hidden.png"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let found = list(&[dir.clone(), dir.join("nowhere")]);
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["sea-night.png", "sea.JPG"], "pictures only, none hidden");

        let at = |rest: &str| format!("{}/{rest}", dir.display());
        assert_eq!(complete(&at("se")), at("sea"), "as far as both go alike");
        assert_eq!(complete(&at("su")), at("summer/"), "a folder gets its slash");
        assert_eq!(complete(&at("sea.")), at("sea.JPG"));
        assert_eq!(complete(&at("zz")), at("zz"), "nothing fits: as typed");
        assert_eq!(complete(&at(".h")), at(".hidden.png"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
