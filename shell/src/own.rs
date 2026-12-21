//! The pictures of Jelly's own apps, kept in the shell so they show even
//! where the icon theme does not have them yet: in notices, and in the
//! launcher's own rows. Every app also installs its full set into the
//! `hicolor` theme (`dist/icons`), which is how desktop entries, "Open with"
//! and other toolkits find them.

use std::sync::{Arc, OnceLock};

use gpui::{Image, ImageFormat};

macro_rules! picture {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../dist/icons/hicolor/128x128/apps/jelly-", $name, ".png"))
                as &[u8],
        )
    };
}

const ICONS: [(&str, &[u8]); 4] =
    [picture!("files"), picture!("settings"), picture!("reel"), picture!("terminal")];

/// The picture of the Jelly app this name belongs to: "Files", "jelly-reel".
/// "Jelly" speaks for updates, which Settings runs.
pub fn icon(app: &str) -> Option<Arc<Image>> {
    static IMAGES: OnceLock<Vec<(&str, Arc<Image>)>> = OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        let image = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()));
        ICONS.iter().map(|(name, bytes)| (*name, image(bytes))).collect()
    });
    let app = app.trim().to_lowercase();
    let name = match app.strip_prefix("jelly-").unwrap_or(&app) {
        "jelly" => "settings",
        name => name,
    };
    images.iter().find(|(known, _)| *known == name).map(|(_, image)| image.clone())
}

/// The picture of the Jelly app a window or desktop id belongs to. Exact ids
/// only: a third-party "Files" is not ours, and a title never decides.
pub fn of_window(app_id: &str) -> Option<Arc<Image>> {
    let app_id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    icon(match app_id {
        "jelly-files" | "jelly-files-picker" => "files",
        "jelly-settings" => "settings",
        "jelly-reel" => "reel",
        "jelly-terminal" => "terminal",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_app_has_a_square_png_of_its_own() {
        for (name, bytes) in ICONS {
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name}");
            let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
            assert_eq!((side(16), side(20)), (128, 128), "{name}");
            assert!(icon(name).is_some(), "{name}");
        }
    }

    #[test]
    fn windows_are_ours_by_their_exact_id_only() {
        assert_eq!(of_window("jelly-files-picker"), icon("files"));
        assert_eq!(of_window("jelly-settings"), icon("settings"));
        assert_eq!(of_window("jelly-reel.desktop"), icon("reel"));
        for other in ["Files", "files", "org.gnome.Files", "jelly-", "jelly", "jelly-files2", ""] {
            assert!(of_window(other).is_none(), "{other}");
        }
    }

    #[test]
    fn apps_are_found_by_their_name_or_window_class() {
        assert!(icon("Files").is_some() && icon("jelly-reel").is_some());
        assert!(icon(" Terminal ").is_some());
        assert_eq!(icon("Jelly"), icon("settings"), "updates are Settings'");
        assert!(icon("Firefox").is_none() && icon("").is_none());
    }
}
