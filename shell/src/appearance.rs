//! Tone, accent and look for any app: the desktop portal's settings
//! (`org.freedesktop.impl.portal.Settings`), on the portal's connection.
//! `org.freedesktop.appearance` is what every toolkit reads;
//! `org.jelly.appearance` is for `jelly-ui`. docs/jelly-ui.md.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, mpsc},
};

use jelly_core::{
    config::{Config, Density, Look, TextSize, Tone, Ui},
    ipc::State,
};
use zbus::{
    blocking::Connection,
    interface,
    zvariant::{OwnedValue, Value},
};

const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.impl.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const JELLY: &str = "org.jelly.appearance";

/// What of the compositor's state these come from. `lenses` is here only
/// because it changes when the look does.
#[derive(Clone, PartialEq)]
struct Input {
    tone: Tone,
    accent: [u8; 3],
    ui: Ui,
    lenses: bool,
}

/// Tells the D-Bus thread what the compositor says.
pub struct Appearance {
    last: Option<Input>,
    send: mpsc::Sender<Input>,
}

impl Appearance {
    /// Never waits: called on the UI thread.
    pub fn show(&mut self, state: &State) {
        let input = Input {
            tone: state.tone,
            accent: state.accent,
            ui: state.ui.clone(),
            lenses: state.lenses,
        };
        if self.last.as_ref() != Some(&input) {
            self.last = Some(input.clone());
            let _ = self.send.send(input);
        }
    }
}

type Setting = (&'static str, &'static str, Value<'static>);

fn settings(input: &Input, look: Look) -> [Setting; 9] {
    let [r, g, b] = input.accent.map(|part| f64::from(part) / 255.0);
    let scheme = match input.tone {
        Tone::Dark => 1u32,
        Tone::Light => 2,
    };
    let look = match look {
        Look::Liquid => "liquid",
        Look::Solid => "solid",
        Look::Minimal => "minimal",
    };
    let text = match input.ui.text {
        TextSize::Smaller => "smaller",
        TextSize::Default => "default",
        TextSize::Larger => "larger",
    };
    let spacing = match input.ui.density {
        Density::Compact => "compact",
        Density::Comfortable => "comfortable",
    };
    [
        (APPEARANCE, "color-scheme", scheme.into()),
        (APPEARANCE, "accent-color", (r, g, b).into()),
        // Jelly has no high contrast: no preference.
        (APPEARANCE, "contrast", 0u32.into()),
        (JELLY, "look", look.into()),
        (JELLY, "font", input.ui.font.clone().into()),
        (JELLY, "text-size", text.into()),
        (JELLY, "spacing", spacing.into()),
        (JELLY, "motion", f64::from(input.ui.motion).into()),
        (JELLY, "reduced-motion", input.ui.reduce_motion.into()),
    ]
}

/// Empty until the compositor has said: the portal then answers with the
/// next backend's values.
type Now = Arc<Mutex<Vec<Setting>>>;

fn lock(now: &Now) -> MutexGuard<'_, Vec<Setting>> {
    now.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The portal's rule: no filter or an empty one matches all, and a trailing
/// `*` matches what starts with the rest.
fn wanted(namespace: &str, filters: &[String]) -> bool {
    filters.is_empty()
        || filters.iter().any(|filter| match filter.strip_suffix('*') {
            _ if filter.is_empty() => true,
            Some(start) => namespace.starts_with(start),
            None => namespace == filter,
        })
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.portal.Error")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotFound(String),
}

struct Settings(Now);

#[interface(name = "org.freedesktop.impl.portal.Settings")]
impl Settings {
    fn read(&self, namespace: &str, key: &str) -> Result<OwnedValue, Error> {
        lock(&self.0)
            .iter()
            .find(|(ns, name, _)| *ns == namespace && *name == key)
            .and_then(|(_, _, value)| value.try_to_owned().ok())
            .ok_or_else(|| Error::NotFound("Requested setting not found".into()))
    }

    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedValue>> {
        let mut all: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
        for (namespace, key, value) in lock(&self.0).iter() {
            if wanted(namespace, &namespaces)
                && let Ok(value) = value.try_to_owned()
            {
                all.entry(namespace.to_string()).or_default().insert(key.to_string(), value);
            }
        }
        all
    }

    // The portal spec spells it in lower case; zbus would say `Version`.
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

/// The look is not in `State`, so the config file says it. A file that does
/// not parse leaves the look as it was, as Jelly does.
// shortcut: `solid` and `minimal` give the same `State`, so a change between
// them is told with the next change of anything else; fix with a look in
// `State`.
fn look(config: Option<&PathBuf>, was: Look) -> Look {
    let Some(text) = config.and_then(|path| std::fs::read_to_string(path).ok()) else { return was };
    Config::parse(&text, crate::settings::any_key).map_or(was, |config| config.look)
}

/// Serves the settings on the portal's connection, if there is one. The
/// thread sleeps until the compositor says something new about them.
pub fn serve(bus: Option<&Connection>, config: Option<PathBuf>) -> Option<Appearance> {
    let bus = bus?.clone();
    let now = Now::default();
    if let Err(error) = bus.object_server().at(PATH, Settings(now.clone())) {
        log::warn!("no settings portal: {error}");
        return None;
    }
    let (send, changes) = mpsc::channel::<Input>();
    std::thread::spawn(move || {
        let mut seen = Look::Liquid;
        for input in changes {
            seen = look(config.as_ref(), seen);
            let new = settings(&input, seen);
            let old = std::mem::replace(&mut *lock(&now), new.to_vec());
            // The first time, every key: an app that started while the shell
            // was away has the next backend's values.
            for setting in new.iter().filter(|setting| !old.contains(setting)) {
                let (namespace, key, value) = setting;
                let body = (namespace, key, value);
                if let Err(error) =
                    bus.emit_signal(None::<()>, PATH, INTERFACE, "SettingChanged", &body)
                {
                    log::warn!("apps were not told of {key}: {error}");
                }
            }
        }
    });
    Some(Appearance { last: None, send })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zbus::{MatchRule, blocking::MessageIterator, message::Type};

    use super::*;
    use crate::fakebus::Bus;

    fn state() -> State {
        State { accent: [255, 0, 51], tone: Tone::Light, lenses: true, ..State::default() }
    }

    fn input(state: &State) -> Input {
        Input { tone: state.tone, accent: state.accent, ui: state.ui.clone(), lenses: state.lenses }
    }

    #[test]
    fn settings_become_the_portals_values() {
        let mut state = state();
        state.ui = Ui {
            text: TextSize::Larger,
            density: Density::Compact,
            font: "Cantarell".into(),
            motion: 1.5,
            reduce_motion: true,
            ..Ui::default()
        };
        let got = settings(&input(&state), Look::Minimal).map(|(_, key, value)| (key, value));
        let want: [(&str, Value); 9] = [
            ("color-scheme", 2u32.into()),
            ("accent-color", (1.0, 0.0, 0.2).into()),
            ("contrast", 0u32.into()),
            ("look", "minimal".into()),
            ("font", "Cantarell".into()),
            ("text-size", "larger".into()),
            ("spacing", "compact".into()),
            ("motion", 1.5.into()),
            ("reduced-motion", true.into()),
        ];
        assert_eq!(got, want);
        state.tone = Tone::Dark;
        assert_eq!(settings(&input(&state), Look::Solid)[0].2, Value::from(1u32));
    }

    #[test]
    fn namespaces_match_as_the_portal_says() {
        let ask = |filters: &[&str]| {
            wanted(JELLY, &filters.iter().map(|f| f.to_string()).collect::<Vec<_>>())
        };
        assert!(ask(&[]) && ask(&[""]) && ask(&["org.jelly.*"]) && ask(&["*"]) && ask(&[JELLY]));
        assert!(!ask(&["org.freedesktop.*"]) && !ask(&["org.jelly"]));
    }

    #[test]
    fn apps_read_them_and_are_told_what_changed() {
        let bus = Bus::new();
        let (served, app) = (bus.connect(), bus.connect());
        let name = served.unique_name().unwrap().to_string();
        let mut told = MessageIterator::for_match_rule(
            MatchRule::builder().msg_type(Type::Signal).interface(INTERFACE).unwrap().build(),
            &app,
            Some(32),
        )
        .unwrap();
        let mut appearance = serve(Some(&served), None).unwrap();
        let call = |method: &str, namespace: &str, key: &str| {
            app.call_method(Some(name.as_str()), PATH, Some(INTERFACE), method, &(namespace, key))
        };
        let error = call("Read", APPEARANCE, "color-scheme").unwrap_err().to_string();
        assert!(error.contains("org.freedesktop.portal.Error.NotFound"), "{error}");

        let (heard, signals) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Some(Ok(message)) = told.next() {
                let body = message.body();
                let (_, key, value): (String, String, OwnedValue) = body.deserialize().unwrap();
                if heard.send((key, value)).is_err() {
                    return;
                }
            }
        });
        let next = || signals.recv_timeout(Duration::from_secs(10)).unwrap();

        appearance.show(&state());
        let all: Vec<String> = (0..9).map(|_| next().0).collect();
        assert_eq!((all[0].as_str(), all[8].as_str()), ("color-scheme", "reduced-motion"));
        let value: OwnedValue = call("Read", JELLY, "look").unwrap().body().deserialize().unwrap();
        assert_eq!(*value, Value::from("liquid"));
        assert!(call("Read", JELLY, "nothing").is_err());

        let reply = app
            .call_method(
                Some(name.as_str()),
                PATH,
                Some(INTERFACE),
                "ReadAll",
                &(vec!["org.freedesktop.*"],),
            )
            .unwrap();
        let read: HashMap<String, HashMap<String, OwnedValue>> =
            reply.body().deserialize().unwrap();
        assert_eq!((read.len(), read[APPEARANCE].len()), (1, 3));

        appearance.show(&state());
        appearance.show(&State { tone: Tone::Dark, ..state() });
        assert_eq!(next(), ("color-scheme".into(), OwnedValue::from(1u32)));
        assert!(signals.recv_timeout(Duration::from_millis(200)).is_err(), "only what changed");
    }
}
