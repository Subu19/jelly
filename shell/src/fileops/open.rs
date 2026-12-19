//! Which apps open a kind of file, which one opens it by default, and opening
//! files with one: GIO's answer, from the same `mimeapps.list` files and
//! desktop entries every other file manager reads. Apps are named by their
//! desktop file id ("org.gnome.Loupe.desktop"), which is what crosses threads.

use std::path::PathBuf;

use gio::prelude::*;

/// The default app for a type, if one is set or only one opens it.
pub fn default_app(mime: &str) -> Option<String> {
    gio::AppInfo::default_for_type(mime, false)?.id().map(Into::into)
}

/// Apps for "Open With": every app that opens this type, the default first.
pub fn open_with(mime: &str) -> Vec<String> {
    let apps = gio::AppInfo::all_for_type(mime);
    let mut ids: Vec<String> = apps.iter().filter_map(|app| app.id()).map(Into::into).collect();
    if let Some(default) = default_app(mime) {
        ids.retain(|id| *id != default);
        ids.insert(0, default);
    }
    ids
}

/// Opens these files with this app.
pub fn launch(app: &str, files: &[PathBuf]) -> Result<(), String> {
    let found = gio::AppInfo::all().into_iter().find(|info| info.id().as_deref() == Some(app));
    let found = found.ok_or_else(|| format!("“{app}” is not installed"))?;
    let uris: Vec<String> =
        files.iter().map(|file| gio::File::for_path(file).uri().into()).collect();
    let uris: Vec<&str> = uris.iter().map(String::as_str).collect();
    found.launch_uris(&uris, gio::AppLaunchContext::NONE).map_err(|error| error.message().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_app_says_so() {
        let error = launch("no-such-app.desktop", &[PathBuf::from("/a")]).unwrap_err();
        assert!(error.contains("not installed"), "{error}");
        let apps = open_with("text/plain");
        if let Some(default) = default_app("text/plain") {
            assert_eq!(apps[0], default, "the default first");
        }
    }
}
