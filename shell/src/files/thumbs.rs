//! Thumbnails for pictures, made the freedesktop way so every file manager
//! shares them: `~/.cache/thumbnails/{normal,large}/md5(uri).png`, holding
//! the file's URI and its change time, so a picture edited since gets a new
//! one. Made and checked only off the UI thread, a few at a time, for what
//! is on screen.

use std::{
    io::BufReader,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use md5::{Digest, Md5};

/// The sides the spec names: normal is 128, large 256.
pub fn side(large: bool) -> u32 {
    if large { 256 } else { 128 }
}

/// Pictures bigger than this are not worth decoding just for a thumbnail.
const MOST: u64 = 80_000_000;

/// The file's URI as the spec wants it, escaped like GLib does.
pub fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(&byte);
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Where the thumbnail of a URI is kept.
pub fn cache_path(cache: &Path, uri: &str, large: bool) -> PathBuf {
    let hash: String = Md5::digest(uri.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let size = if large { "large" } else { "normal" };
    cache.join("thumbnails").join(size).join(format!("{hash}.png"))
}

/// Seconds since 1970, as `Thumb::MTime` has it.
pub fn mtime(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// Whether a kept thumbnail still shows this file as it is now.
pub fn fresh(thumb: &Path, uri: &str, mtime: u64) -> bool {
    let Ok(file) = std::fs::File::open(thumb) else { return false };
    let Ok(reader) = png::Decoder::new(BufReader::new(file)).read_info() else { return false };
    let text = &reader.info().uncompressed_latin1_text;
    let get = |key: &str| text.iter().find(|t| t.keyword == key).map(|t| t.text.as_str());
    get("Thumb::URI") == Some(uri) && get("Thumb::MTime") == Some(&mtime.to_string())
}

/// Makes the thumbnail of `source` at `thumb`, through a file beside it.
pub fn make(source: &Path, thumb: &Path, uri: &str, mtime: u64, large: bool) -> Result<(), String> {
    let meta = std::fs::metadata(source).map_err(|e| e.to_string())?;
    // A named pipe would hold the thread until written to.
    if !meta.is_file() {
        return Err("not a file".into());
    }
    let size = meta.len();
    if size > MOST {
        return Err("too big to thumbnail".into());
    }
    let picture = image::ImageReader::open(source)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let side = side(large);
    let small = picture.thumbnail(side, side).into_rgba8();
    let dir = thumb.parent().ok_or("no folder")?;
    create_private(dir).map_err(|e| e.to_string())?;
    let new = thumb.with_extension(format!("{}.new", std::process::id()));
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        let mut encoder =
            png::Encoder::new(std::io::BufWriter::new(file), small.width(), small.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.add_text_chunk("Thumb::URI".into(), uri.into())?;
        encoder.add_text_chunk("Thumb::MTime".into(), mtime.to_string())?;
        encoder.add_text_chunk("Software".into(), "Jelly".into())?;
        let mut writer = encoder.write_header()?;
        writer.write_image_data(small.as_raw())?;
        writer.finish()?;
        std::fs::rename(&new, thumb)?;
        Ok(())
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        e.to_string()
    })
}

/// The spec keeps thumbnails private to their owner.
fn create_private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// The thumbnail to show for a picture: kept, or made now. Slow: only ever
/// called off the UI thread.
pub fn get(cache: &Path, source: &Path, large: bool) -> Option<PathBuf> {
    let uri = uri(source);
    let thumb = cache_path(cache, &uri, large);
    let mtime = mtime(source)?;
    if fresh(&thumb, &uri, mtime) {
        return Some(thumb);
    }
    match make(source, &thumb, &uri, mtime, large) {
        Ok(()) => Some(thumb),
        Err(why) => {
            log::debug!("no thumbnail for {}: {why}", source.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::model::tests::scratch;

    #[test]
    fn uris_and_cache_paths_follow_the_spec() {
        assert_eq!(uri(Path::new("/home/a/My Pic#1.png")), "file:///home/a/My%20Pic%231.png");
        // The spec's own example.
        let path = cache_path(Path::new("/c"), "file:///home/jens/photos/me.png", false);
        assert_eq!(path, Path::new("/c/thumbnails/normal/c6ee772d9e49320e97ec29a7eb5b1697.png"));
        assert!(cache_path(Path::new("/c"), "x", true).starts_with("/c/thumbnails/large"));
    }

    #[test]
    fn a_thumbnail_is_made_once_and_made_again_when_the_picture_changes() {
        let dir = scratch("thumbs");
        let source = dir.join("pic.png");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([200, 30, 30, 255]))
            .save(&source)
            .unwrap();
        let cache = dir.join("cache");
        let thumb = get(&cache, &source, false).unwrap();
        assert!(thumb.starts_with(cache.join("thumbnails/normal")));
        let small = image::open(&thumb).unwrap();
        assert_eq!((small.width(), small.height()), (128, 64), "its shape kept");
        let uri = uri(&source);
        let mtime = mtime(&source).unwrap();
        assert!(fresh(&thumb, &uri, mtime));
        assert!(!fresh(&thumb, &uri, mtime + 1), "a newer picture needs a new one");
        assert!(!fresh(&thumb, "file:///else.png", mtime));
        // Not a picture: none, and nothing left behind.
        std::fs::write(dir.join("not.png"), "hello").unwrap();
        assert!(get(&cache, &dir.join("not.png"), false).is_none());
        let left = std::fs::read_dir(cache.join("thumbnails/normal")).unwrap().count();
        assert_eq!(left, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
