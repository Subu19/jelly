//! What kind of file something is, as GIO says from shared-mime-info: a MIME
//! type from its name, and a name for people ("PNG image"). Never from what is
//! inside a file, so a listing of a thousand files reads none of them.

use std::{ffi::OsStr, path::Path};

pub const FOLDER: &str = "inode/directory";

/// From the name alone, when GIO is sure of it.
pub fn from_name(name: &OsStr) -> Option<String> {
    let (mime, unsure) = gio::content_type_guess(Some(name), None);
    (!unsure).then(|| mime.into())
}

/// The best guess from the name, sure or not (".ogg" is unsure: audio or video).
pub fn guess_name(name: &OsStr) -> String {
    gio::content_type_guess(Some(name), None).0.into()
}

/// The type of a file: folders are folders, else what its name says.
pub fn guess(path: &Path) -> String {
    if std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return FOLDER.into();
    }
    gio::content_type_guess(path.file_name(), None).0.into()
}

pub fn is_video(mime: &str) -> bool {
    mime.starts_with("video/")
}

pub fn is_audio(mime: &str) -> bool {
    mime.starts_with("audio/")
}

/// What people call it: "PNG image", "Folder".
pub fn name(mime: &str) -> String {
    gio::content_type_get_description(mime).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_come_from_names_only() {
        assert_eq!(from_name(OsStr::new("photo.JPG")).as_deref(), Some("image/jpeg"));
        assert_eq!(
            from_name(OsStr::new("x.tar.gz")).as_deref(),
            Some("application/x-compressed-tar")
        );
        assert_eq!(from_name(OsStr::new("no ending")), None);
        assert!(name("image/png").contains("PNG"), "{}", name("image/png"));
        let dir = std::env::temp_dir();
        assert_eq!(guess(&dir), FOLDER);
        assert_eq!(name(FOLDER), "Folder");
    }
}
