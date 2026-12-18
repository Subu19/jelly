//! Pictures for the desktop: where they are found, and small copies to
//! choose from.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found() {
        let dir = std::env::temp_dir().join(format!("jelly-walls-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("summer")).unwrap();
        for name in ["sea.JPG", "sea-night.png", "notes.txt", ".hidden.png"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let found = list(&[dir.clone(), dir.join("nowhere")]);
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["sea-night.png", "sea.JPG"], "pictures only, none hidden");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
