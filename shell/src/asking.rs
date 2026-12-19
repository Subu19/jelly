//! The portal's other questions, so no GTK dialog ever shows: which app
//! opens a file (`AppChooser`), whether an app may do something (`Access`,
//! asked for the camera, the location and the like), and whether it may have
//! the user's name and picture (`Account`). Served on the jelly portal's
//! connection beside the file chooser; each opens a glass dialog.

use std::{collections::HashMap, path::PathBuf};

use futures::channel::oneshot;
use zbus::{
    blocking::Connection,
    fdo, interface,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use crate::{
    fileops::clip::to_uri,
    link::{News, Teller},
    share::{Asked, Consenting, Opening},
};

const PATH: &str = "/org/freedesktop/portal/desktop";
const DONE: u32 = 0;
const CANCELLED: u32 = 1;
const FAILED: u32 = 2;

type Options = HashMap<String, OwnedValue>;
type Results = HashMap<String, OwnedValue>;

fn get(options: &Options, key: &str) -> Option<String> {
    String::try_from(options.get(key)?.try_clone().ok()?).ok().filter(|s| !s.is_empty())
}

fn put(results: &mut Results, key: &str, value: &str) {
    if let Ok(value) = OwnedValue::try_from(Value::from(value)) {
        results.insert(key.into(), value);
    }
}

/// GTK apps send mnemonics: `_Allow`.
fn label(options: &Options, key: &str) -> Option<String> {
    get(options, key).map(|l| l.replace('_', "")).filter(|l| !l.trim().is_empty())
}

/// Allow or Deny, however long the user takes. Not shown (another dialog
/// is up) or put away unanswered is an error, not a no: the portal stores a
/// no for good, and only the user may say it.
async fn consent(tell: &Teller, app: String, asked: Asked) -> fdo::Result<u32> {
    let (answer, heard) = oneshot::channel();
    let _ = tell.unbounded_send(News::Consent(Consenting { app, asked, answer }));
    match heard.await {
        Ok(allowed) => Ok(if allowed { DONE } else { CANCELLED }),
        Err(_) => Err(fdo::Error::Failed("not answered".into())),
    }
}

struct AppChooser(Teller);
struct Access(Teller);
struct Account(Teller);

// shortcut: like the file chooser, the request at `handle` is not exported,
// so an app that takes its question back leaves the dialog up until answered.
#[interface(name = "org.freedesktop.impl.portal.AppChooser")]
impl AppChooser {
    async fn choose_application(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        choices: Vec<String>,
        options: Options,
    ) -> (u32, Results) {
        let (answer, heard) = oneshot::channel();
        let opening = Opening {
            app: app_id,
            choices,
            last: get(&options, "last_choice"),
            what: get(&options, "filename").or_else(|| get(&options, "content_type")),
            answer,
        };
        if self.0.unbounded_send(News::OpenWith(opening)).is_err() {
            return (FAILED, Results::new());
        }
        let Ok(Some(choice)) = heard.await else { return (CANCELLED, Results::new()) };
        let mut results = Results::new();
        put(&mut results, "choice", &choice);
        // The app is started by the portal; its token may bring it forward.
        if let Some(token) = get(&options, "activation_token") {
            put(&mut results, "activation_token", &token);
        }
        (DONE, results)
    }

    // shortcut: apps installed while the chooser is up do not show in it
    // until it is opened again; keep the open dialog by handle if that matters.
    async fn update_choices(&self, _handle: OwnedObjectPath, _choices: Vec<String>) {}
}

#[interface(name = "org.freedesktop.impl.portal.Access")]
impl Access {
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        subtitle: String,
        body: String,
        options: Options,
    ) -> fdo::Result<(u32, Results)> {
        // shortcut: the `icon` and the app's own `choices` (check boxes) are
        // not shown, and no choices are answered, so the portal keeps its
        // defaults; draw them in the dialog if an app comes to need them.
        let asked = Asked::Access {
            title,
            subtitle,
            body,
            deny: label(&options, "deny_label"),
            grant: label(&options, "grant_label"),
        };
        Ok((consent(&self.0, app_id, asked).await?, Results::new()))
    }
}

#[interface(name = "org.freedesktop.impl.portal.Account")]
impl Account {
    async fn get_user_information(
        &self,
        _handle: OwnedObjectPath,
        app_id: String,
        _window: String,
        options: Options,
    ) -> fdo::Result<(u32, Results)> {
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let Some((login, full)) = crate::polkit::user_of(uid) else {
            return Ok((FAILED, Results::new()));
        };
        let name = if full.is_empty() { login.clone() } else { full };
        let picture = picture(&login);
        let asked = Asked::Account {
            reason: get(&options, "reason"),
            name: name.clone(),
            picture: picture.clone(),
        };
        let response = consent(&self.0, app_id, asked).await?;
        if response != DONE {
            return Ok((response, Results::new()));
        }
        Ok((DONE, account(&login, &name, picture.as_deref())))
    }
}

/// The user's picture: their own `~/.face`, else the one AccountsService keeps.
fn picture(login: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = home.map(|home| home.join(".face"));
    let kept = PathBuf::from("/var/lib/AccountsService/icons").join(login);
    own.into_iter().chain([kept]).find(|path| path.is_file())
}

/// What the app is given: the picture only if there is one.
fn account(login: &str, name: &str, picture: Option<&std::path::Path>) -> Results {
    let mut results = Results::new();
    put(&mut results, "id", login);
    put(&mut results, "name", name);
    if let Some(picture) = picture {
        put(&mut results, "image", &to_uri(picture));
    }
    results
}

/// Serves the three on the portal's connection.
pub fn serve(bus: Option<&Connection>, tell: Teller) {
    let Some(bus) = bus else { return };
    let server = bus.object_server();
    let served = server
        .at(PATH, AppChooser(tell.clone()))
        .and_then(|_| server.at(PATH, Access(tell.clone())))
        .and_then(|_| server.at(PATH, Account(tell)));
    if let Err(error) = served {
        log::warn!("no app chooser, access or account portal: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_mnemonics_and_the_picture_goes_only_if_there() {
        let owned = |s: &str| OwnedValue::try_from(Value::from(s)).unwrap();
        let options = Options::from([
            ("grant_label".into(), owned("_Allow")),
            ("deny_label".into(), owned("_")),
            ("icon".into(), owned("")),
        ]);
        assert_eq!(label(&options, "grant_label").as_deref(), Some("Allow"));
        assert_eq!(label(&options, "deny_label"), None, "nothing left is no label");
        assert_eq!(get(&options, "icon"), None);
        let text = |r: &Results, key: &str| String::try_from(r[key].try_clone().unwrap()).unwrap();
        let given = account("u", "U Ser", Some(std::path::Path::new("/home/u/.face")));
        assert_eq!(
            (text(&given, "id"), text(&given, "name"), text(&given, "image")),
            ("u".into(), "U Ser".into(), "file:///home/u/.face".into())
        );
        assert!(!account("u", "u", None).contains_key("image"));
    }
}
