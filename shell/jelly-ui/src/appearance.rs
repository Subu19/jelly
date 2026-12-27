//! Jelly's tone, accent and text for any app, from the desktop portal's
//! settings: the public way, where the shell hears the compositor itself.
//! On another desktop its own tone and accent come the same way.

use std::collections::HashMap;

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::App;
use jelly_core::config::{Density, TextSize, Tone, Ui};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedValue, Value},
};

use crate::theme;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const JELLY: &str = "org.jelly.appearance";

/// What the portal has said, over what holds until it does.
#[derive(Clone, Debug, PartialEq)]
struct Known {
    tone: Tone,
    accent: [u8; 3],
    ui: Ui,
}

impl Known {
    /// Takes one setting in; false when it says nothing new, or nothing
    /// that is understood.
    fn take(&mut self, namespace: &str, key: &str, value: &Value) -> bool {
        // A setting may come in a variant of its own.
        let value = match value {
            Value::Value(inner) => inner,
            value => value,
        };
        let old = self.clone();
        match (namespace, key, value) {
            (APPEARANCE, "color-scheme", Value::U32(scheme)) => match scheme {
                1 => self.tone = Tone::Dark,
                2 => self.tone = Tone::Light,
                _ => {}
            },
            (APPEARANCE, "accent-color", value) => {
                if let Ok((r, g, b)) = <(f64, f64, f64)>::try_from(value.clone())
                    // Out of range means that none is chosen.
                    && [r, g, b].iter().all(|part| (0.0..=1.0).contains(part))
                {
                    self.accent = [r, g, b].map(|part| (part * 255.0).round() as u8);
                }
            }
            (JELLY, "font", Value::Str(font)) => self.ui.font = font.to_string(),
            (JELLY, "text-size", Value::Str(size)) => {
                self.ui.text = match size.as_str() {
                    "smaller" => TextSize::Smaller,
                    "larger" => TextSize::Larger,
                    _ => TextSize::Default,
                }
            }
            (JELLY, "spacing", Value::Str(spacing)) => {
                self.ui.density = match spacing.as_str() {
                    "compact" => Density::Compact,
                    _ => Density::Comfortable,
                }
            }
            (JELLY, "motion", Value::F64(motion)) if motion.is_finite() => {
                self.ui.motion = (*motion as f32).clamp(0.25, 4.0);
            }
            (JELLY, "reduced-motion", Value::Bool(on)) => self.ui.reduce_motion = *on,
            (JELLY, "card-clear", Value::F64(clear)) if clear.is_finite() => {
                self.ui.card_clear = Some(clear.clamp(0.0, 1.0) as f32);
            }
            _ => {}
        }
        *self != old
    }
}

/// Follows them from now on, for as long as the app runs: call it once, as
/// the app starts, unless it is told Jelly's state itself.
pub fn follow(cx: &mut App) {
    let (tell, mut told) = unbounded();
    let known = Known { tone: theme::tone(), accent: theme::accent_rgb(), ui: Ui::default() };
    // cost: none while nothing changes: it waits in the bus's next signal,
    // and ends with the app.
    std::thread::spawn(move || {
        let bus = match Connection::session() {
            Ok(bus) => bus,
            Err(error) => return log::warn!("no settings to follow: {error}"),
        };
        if let Err(error) = listen(&bus, known, |known| tell.unbounded_send(known).is_ok()) {
            log::warn!("no settings portal: {error}");
        }
    });
    cx.spawn(async move |cx| {
        while let Some(Known { tone, accent, ui }) = told.next().await {
            cx.update(|cx| {
                if theme::set_tone(tone, accent) | theme::set_ui(&ui) {
                    cx.refresh_windows();
                }
            });
        }
    })
    .detach();
}

/// Reads all, then hears each change, until `tell` says that nobody listens.
fn listen(bus: &Connection, mut known: Known, tell: impl Fn(Known) -> bool) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(PORTAL)?
        .interface(SETTINGS)?
        .member("SettingChanged")?
        .path(PATH)?
        .build();
    // Before asking: a change in between is not lost.
    let changes = MessageIterator::for_match_rule(rule, bus, Some(32))?;
    let all =
        bus.call_method(Some(PORTAL), PATH, Some(SETTINGS), "ReadAll", &(vec![APPEARANCE, JELLY],));
    match all {
        Ok(all) => {
            let all: HashMap<String, HashMap<String, OwnedValue>> = all.body().deserialize()?;
            for (namespace, settings) in &all {
                for (key, value) in settings {
                    known.take(namespace, key, value);
                }
            }
        }
        // The portal may still come: its changes are heard then.
        Err(error) => log::warn!("the settings portal does not answer: {error}"),
    }
    if !tell(known.clone()) {
        return Ok(());
    }
    for change in changes {
        let change = change?;
        let body = change.body();
        let Ok((namespace, key, value)) = body.deserialize::<(String, String, Value)>() else {
            continue;
        };
        if known.take(&namespace, &key, &value) && !tell(known.clone()) {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_taken_in_and_nonsense_is_not() {
        let mut known = Known { tone: Tone::Dark, accent: [1, 2, 3], ui: Ui::default() };
        assert!(known.take(APPEARANCE, "color-scheme", &2u32.into()));
        assert!(!known.take(APPEARANCE, "color-scheme", &2u32.into()), "nothing new");
        assert!(!known.take(APPEARANCE, "color-scheme", &0u32.into()), "no preference");
        assert!(known.take(APPEARANCE, "accent-color", &(1.0, 0.0, 0.2).into()));
        assert_eq!((known.tone, known.accent), (Tone::Light, [255, 0, 51]));
        assert!(!known.take(APPEARANCE, "accent-color", &(-1.0, 0.0, 0.0).into()), "unset");
        assert!(!known.take(APPEARANCE, "accent-color", &"red".into()), "no colour");
        let wrapped = Value::Value(Box::new("larger".into()));
        assert!(known.take(JELLY, "text-size", &wrapped));
        assert!(known.take(JELLY, "reduced-motion", &true.into()));
        assert!(!known.take(JELLY, "motion", &f64::NAN.into()));
        assert!(!known.take("org.gnome.desktop.interface", "font", &"X".into()));
        assert_eq!((known.ui.text, known.ui.reduce_motion), (TextSize::Larger, true));
    }
}
