//! Apps' Open and Save dialogs are Jelly Files: the shell answers the
//! desktop portal's file chooser (`org.freedesktop.impl.portal.FileChooser`)
//! next to its screenshot, on the same name. Firefox, Chromium, Electron
//! apps and GTK apps told to use the portal all ask here; see docs/settings.md.

use std::{collections::HashMap, ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};

use futures::channel::oneshot;
use zbus::{
    blocking::Connection,
    interface,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    fileops::clip::to_uri,
    files::pick::{self, Ask, Choice, Filter, Picked},
    link::{News, Teller},
};

const PATH: &str = "/org/freedesktop/portal/desktop";
/// The portal's answers.
const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

type Options = HashMap<String, OwnedValue>;
type Results = HashMap<String, OwnedValue>;
/// A filter as the portal writes it: a name, and patterns, each a glob (0)
/// or a MIME type (1).
type PortalFilter = (String, Vec<(u32, String)>);
/// An app's question: id, label, options (id, label), the one chosen.
type PortalChoice = (String, String, Vec<(String, String)>, String);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Open,
    Save,
    /// Several files into one folder.
    SaveMany,
}

struct Chooser {
    tell: Teller,
}

// shortcut: the request object at `handle` is not exported, so an app that
// takes its question back leaves the window open until it is answered;
// export org.freedesktop.impl.portal.Request if that ever matters.
#[interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    async fn open_file(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        self.answer(read(Kind::Open, app_id, title, &options)).await
    }

    async fn save_file(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        self.answer(read(Kind::Save, app_id, title, &options)).await
    }

    async fn save_files(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        self.answer(read(Kind::SaveMany, app_id, title, &options)).await
    }
}

impl Chooser {
    /// Shows the chooser and waits, however long the user takes.
    async fn answer(&self, mut ask: Ask) -> (u32, Results) {
        if ask.folder.is_none() {
            let list = pick::last_folders().and_then(|f| std::fs::read_to_string(f).ok());
            ask.folder = list.and_then(|list| pick::remembered(&list, &ask.app));
        }
        let (filters, (send, answer)) = (ask.filters.clone(), oneshot::channel());
        if self.tell.unbounded_send(News::Pick(Box::new(ask), send)).is_err() {
            return (FAILED, Results::new());
        }
        match answer.await {
            Ok(Some(picked)) => (DONE, results(&picked, &filters)),
            _ => (CANCELLED, Results::new()),
        }
    }
}

fn get<T: TryFrom<Value<'static>>>(options: &Options, key: &str) -> Option<T> {
    T::try_from(Value::from(options.get(key)?.try_clone().ok()?)).ok()
}

/// A path as the portal sends it: bytes ending in a nul.
fn path(bytes: Vec<u8>) -> Option<PathBuf> {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
    (!bytes.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(bytes)))
}

fn filter((name, patterns): PortalFilter) -> Filter {
    let of = |kind: u32| patterns.iter().filter(|p| p.0 == kind).map(|p| p.1.clone()).collect();
    Filter { name, globs: of(0), mimes: of(1) }
}

fn portal_filter(filter: &Filter) -> PortalFilter {
    let globs = filter.globs.iter().map(|g| (0, g.clone()));
    let mimes = filter.mimes.iter().map(|m| (1, m.clone()));
    (filter.name.clone(), globs.chain(mimes).collect())
}

/// What an app asks, from the portal's options.
fn read(kind: Kind, app: String, title: String, options: &Options) -> Ask {
    let mut filters: Vec<Filter> = get::<Vec<PortalFilter>>(options, "filters")
        .unwrap_or_default()
        .into_iter()
        .map(filter)
        .collect();
    // The filter to start with is one of them, or alone if there are none.
    let filter = match get::<PortalFilter>(options, "current_filter").map(filter) {
        Some(current) => filters.iter().position(|f| *f == current).unwrap_or_else(|| {
            filters.push(current);
            filters.len() - 1
        }),
        None => 0,
    };
    let choices = get::<Vec<PortalChoice>>(options, "choices").unwrap_or_default();
    let choices = choices.into_iter().map(|(id, label, options, chosen)| Choice {
        id,
        label,
        options,
        chosen,
    });
    let mut ask = Ask {
        app,
        title,
        accept: get(options, "accept_label"),
        filters,
        filter,
        choices: choices.collect(),
        folder: get(options, "current_folder").and_then(path),
        ..Ask::default()
    };
    match kind {
        Kind::Open => {
            ask.multiple = get(options, "multiple").unwrap_or(false);
            ask.folders = get(options, "directory").unwrap_or(false);
        }
        Kind::Save => {
            ask.save = Some(get(options, "current_name").unwrap_or_default());
            // Saving a file again: where it is, under its name.
            if let Some(file) = get(options, "current_file").and_then(path) {
                ask.folder = ask.folder.or_else(|| file.parent().map(PathBuf::from));
                if let Some(name) = file.file_name() {
                    ask.save = Some(name.to_string_lossy().into_owned());
                }
            }
        }
        Kind::SaveMany => {
            let files: Vec<Vec<u8>> = get(options, "files").unwrap_or_default();
            ask.files = files.into_iter().filter_map(path).collect();
        }
    }
    if ask.title.trim().is_empty() {
        ask.title = match kind {
            Kind::Open if ask.folders => "Choose a folder",
            Kind::Open => "Open",
            Kind::Save | Kind::SaveMany => "Save",
        }
        .into();
    }
    ask
}

/// The portal's results: the files as `file://` URIs, with the filter and
/// the choices in use.
fn results(picked: &Picked, filters: &[Filter]) -> Results {
    let mut results = Results::new();
    let mut put = |key: &str, value: Value<'_>| {
        if let Ok(value) = OwnedValue::try_from(value) {
            results.insert(key.into(), value);
        }
    };
    let uris: Vec<String> = picked.paths.iter().map(|p| to_uri(p)).collect();
    put("uris", Value::from(uris));
    if !picked.choices.is_empty() {
        put("choices", Value::from(picked.choices.clone()));
    }
    if let Some(filter) = picked.filter.and_then(|at| filters.get(at)) {
        put("current_filter", Value::from(portal_filter(filter)));
    }
    results
}

/// Serves the chooser on the portal's connection, beside the screenshot.
pub fn serve(bus: Option<&Connection>, tell: Teller) {
    let Some(bus) = bus else { return };
    if let Err(error) = bus.object_server().at(PATH, Chooser { tell }) {
        log::warn!("no file chooser portal: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(value: impl Into<Value<'static>>) -> OwnedValue {
        OwnedValue::try_from(value.into()).unwrap()
    }

    fn filters() -> Vec<PortalFilter> {
        vec![
            ("Images".into(), vec![(0, "*.png".into()), (1, "image/jpeg".into())]),
            ("Text".into(), vec![(0, "*.txt".into())]),
        ]
    }

    #[test]
    fn an_open_dialog_is_read_with_its_filters_and_choices() {
        let options = Options::from([
            ("multiple".into(), owned(true)),
            ("accept_label".into(), owned("_Upload")),
            ("filters".into(), owned(filters())),
            ("current_filter".into(), owned(filters().remove(1))),
            ("current_folder".into(), owned(b"/home/u/My Files\0".to_vec())),
            (
                "choices".into(),
                owned(vec![(
                    "encoding".to_string(),
                    "Encoding".to_string(),
                    vec![("utf8".to_string(), "Unicode".to_string())],
                    "utf8".to_string(),
                )]),
            ),
        ]);
        let ask = read(Kind::Open, "org.mozilla.firefox".into(), "File Upload".into(), &options);
        assert!(ask.multiple && !ask.folders && !ask.saving());
        assert_eq!(ask.accept_word(), "Upload");
        assert_eq!(ask.filters.len(), 2);
        assert_eq!(ask.filters[0].globs, ["*.png"]);
        assert_eq!(ask.filters[0].mimes, ["image/jpeg"]);
        assert_eq!(ask.filter, 1, "the current filter is the app's second");
        assert_eq!(ask.folder, Some(PathBuf::from("/home/u/My Files")));
        assert_eq!(ask.choices[0].chosen, "utf8");

        // A current filter that is not among them is added.
        let alone = Options::from([("current_filter".into(), owned(filters().remove(0)))]);
        let ask = read(Kind::Open, String::new(), String::new(), &alone);
        assert_eq!((ask.filters.len(), ask.filter, ask.title.as_str()), (1, 0, "Open"));
        // Nothing understood is nothing asked for.
        let odd = Options::from([("multiple".into(), owned("yes"))]);
        assert!(!read(Kind::Open, String::new(), String::new(), &odd).multiple);
    }

    #[test]
    fn saving_starts_from_the_name_or_the_file_given() {
        let named = Options::from([("current_name".into(), owned("Untitled.odt"))]);
        let ask = read(Kind::Save, String::new(), "Save As".into(), &named);
        assert_eq!(ask.save.as_deref(), Some("Untitled.odt"));
        let again = Options::from([
            ("current_name".into(), owned("x")),
            ("current_file".into(), owned(b"/home/u/caf\xe9 notes.txt\0".to_vec())),
        ]);
        let ask = read(Kind::Save, String::new(), String::new(), &again);
        assert_eq!(ask.folder, Some(PathBuf::from("/home/u")));
        assert_eq!(ask.save.as_deref(), Some("caf\u{fffd} notes.txt"));
        let many = Options::from([(
            "files".into(),
            owned(vec![b"a.txt\0".to_vec(), b"b c.txt\0".to_vec()]),
        )]);
        let ask = read(Kind::SaveMany, String::new(), String::new(), &many);
        assert_eq!(ask.files, [PathBuf::from("a.txt"), PathBuf::from("b c.txt")]);
        assert_eq!(ask.accept_word(), "Save");
    }

    #[test]
    fn the_answer_is_uris_with_the_filter_and_choices() {
        let filters: Vec<Filter> = filters().into_iter().map(filter).collect();
        let odd = PathBuf::from(OsStr::from_bytes(b"/tmp/caf\xe9"));
        let picked = Picked {
            paths: vec!["/home/u/My Files/a b.txt".into(), odd],
            filter: Some(1),
            choices: vec![("encoding".into(), "utf8".into())],
        };
        let got = results(&picked, &filters);
        let uris: Vec<String> = got["uris"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(uris, ["file:///home/u/My%20Files/a%20b.txt", "file:///tmp/caf%E9"]);
        let current: PortalFilter = got["current_filter"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(current, ("Text".to_string(), vec![(0, "*.txt".to_string())]));
        let choices: Vec<(String, String)> =
            got["choices"].try_clone().unwrap().try_into().unwrap();
        assert_eq!(choices, [("encoding".to_string(), "utf8".to_string())]);
        // The images filter goes back as it came, globs then MIME types.
        assert_eq!(portal_filter(&filters[0]), filters_first());
        let none = results(&Picked::default(), &[]);
        assert!(none.contains_key("uris") && !none.contains_key("current_filter"));
    }

    fn filters_first() -> PortalFilter {
        filters().remove(0)
    }
}
