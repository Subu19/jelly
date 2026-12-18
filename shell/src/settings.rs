//! The settings app: a list of what is worth changing often, written into
//! `config.toml` with its comments and everything else kept.

use jelly_core::config::Config;
use toml_edit::{DocumentMut, Item, Value};

/// How a setting changes.
pub enum Kind {
    Choice(&'static [&'static str]),
    /// A number from `min` to `max` in steps. `whole` ones are written without
    /// a point, as the config wants them.
    Number {
        min: f64,
        max: f64,
        by: f64,
        whole: bool,
        unit: &'static str,
        zero: &'static str,
    },
    Toggle,
    Color(&'static [&'static str]),
}

pub struct Setting {
    /// Where it is in the file: `["touchpad", "tap"]`.
    pub path: &'static [&'static str],
    pub label: &'static str,
    pub kind: Kind,
    /// Its value now, as the config reads it.
    get: fn(&Config) -> Current,
}

#[derive(Clone, Debug, PartialEq)]
enum Current {
    Number(f64),
    Text(String),
    Bool(bool),
}

const LOOKS: &[&str] = &["liquid", "solid", "minimal"];
const ACCENTS: &[&str] =
    &["#ffb570", "#ff7a8a", "#c68be8", "#6aa7e8", "#6ad1d1", "#8fcf8a", "#e8c46a", "#dfe6ea"];

const fn number(min: f64, max: f64, by: f64, whole: bool, unit: &'static str) -> Kind {
    Kind::Number { min, max, by, whole, unit, zero: "" }
}

const fn minutes() -> Kind {
    Kind::Number { min: 0.0, max: 120.0, by: 5.0, whole: false, unit: " min", zero: "never" }
}

/// Headings, each with its settings.
pub const GROUPS: &[(&str, &[Setting])] = &[
    (
        "Look",
        &[
            Setting {
                path: &["look"],
                label: "Look",
                kind: Kind::Choice(LOOKS),
                get: |c| Current::Text(format!("{:?}", c.look).to_lowercase()),
            },
            Setting {
                path: &["accent"],
                label: "Accent",
                kind: Kind::Color(ACCENTS),
                get: |c| {
                    let [r, g, b] = c.accent;
                    Current::Text(format!("#{r:02x}{g:02x}{b:02x}"))
                },
            },
            Setting {
                path: &["jelly"],
                label: "Jelly",
                kind: number(0.0, 1.0, 0.25, false, ""),
                get: |c| Current::Number(f64::from(c.jelly)),
            },
            Setting {
                path: &["corners"],
                label: "Corners",
                kind: number(0.0, 30.0, 2.0, false, " px"),
                get: |c| Current::Number(f64::from(c.corners)),
            },
            Setting {
                path: &["gap"],
                label: "Gap between windows",
                kind: number(0.0, 32.0, 2.0, true, " px"),
                get: |c| Current::Number(f64::from(c.gap)),
            },
        ],
    ),
    (
        "Keyboard and touchpad",
        &[
            Setting {
                path: &["keyboard", "repeat_rate"],
                label: "Key repeat",
                kind: number(10.0, 80.0, 5.0, true, " a second"),
                get: |c| Current::Number(f64::from(c.keyboard.repeat_rate)),
            },
            Setting {
                path: &["keyboard", "repeat_delay"],
                label: "Repeat after",
                kind: number(150.0, 800.0, 50.0, true, " ms"),
                get: |c| Current::Number(f64::from(c.keyboard.repeat_delay)),
            },
            Setting {
                path: &["touchpad", "tap"],
                label: "Tap to click",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.tap),
            },
            Setting {
                path: &["touchpad", "natural_scroll"],
                label: "Natural scrolling",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.touchpad.natural_scroll),
            },
        ],
    ),
    (
        "When idle",
        &[
            Setting {
                path: &["idle", "screen_off_after"],
                label: "Screen off after",
                kind: minutes(),
                get: |c| Current::Number(f64::from(c.idle.screen_off_after)),
            },
            Setting {
                path: &["idle", "lock_after"],
                label: "Lock after",
                kind: minutes(),
                get: |c| Current::Number(f64::from(c.idle.lock_after)),
            },
            Setting {
                path: &["idle", "lock_before_sleep"],
                label: "Lock before sleep",
                kind: Kind::Toggle,
                get: |c| Current::Bool(c.idle.lock_before_sleep),
            },
        ],
    ),
];

/// The group of the setting at `index` in [`all`].
pub fn group_of(index: usize) -> usize {
    let mut seen = 0;
    for (group, (_, settings)) in GROUPS.iter().enumerate() {
        seen += settings.len();
        if index < seen {
            return group;
        }
    }
    GROUPS.len() - 1
}

/// Where a group starts in [`all`].
pub fn first_of(group: usize) -> usize {
    GROUPS.iter().take(group).map(|(_, settings)| settings.len()).sum()
}

/// Every setting in order, as the list shows them.
pub fn all() -> impl Iterator<Item = &'static Setting> {
    GROUPS.iter().flat_map(|(_, settings)| settings.iter())
}

/// Key names are not checked here; Jelly checks them when it reads the file.
fn any_key(name: &str) -> Option<u32> {
    Some(name.bytes().fold(0x10000u32, |sum, b| sum.wrapping_mul(31).wrapping_add(u32::from(b))))
}

/// Puts the value at the path, making tables on the way, and keeps the
/// comments around a value that was there.
fn set(doc: &mut DocumentMut, path: &[&str], value: Value) {
    let Some((last, tables)) = path.split_last() else { return };
    let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
    for name in tables {
        let item = table.entry(name).or_insert(Item::Table(toml_edit::Table::new()));
        let Some(inner) = item.as_table_like_mut() else { return };
        table = inner;
    }
    match table.get_mut(last).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = value;
            *old.decor_mut() = decor;
        }
        None => {
            table.insert(last, Item::Value(value));
        }
    }
}

/// The config file as text, as Jelly reads it, and as it is being edited.
pub struct Doc {
    doc: DocumentMut,
    config: Config,
}

impl Doc {
    pub fn parse(text: &str) -> Result<Doc, String> {
        let doc = text.parse::<DocumentMut>().map_err(|error| error.to_string())?;
        let config = Config::parse(text, any_key).map_err(|error| error.to_string())?;
        Ok(Doc { doc, config })
    }

    pub fn accent(&self) -> [u8; 3] {
        self.config.accent
    }

    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// The value as shown: `liquid`, `85 ms`, `on`.
    pub fn shown(&self, setting: &Setting) -> String {
        match ((setting.get)(&self.config), &setting.kind) {
            (Current::Bool(on), _) => if on { "on" } else { "off" }.into(),
            (Current::Number(n), Kind::Number { zero, .. }) if n == 0.0 && !zero.is_empty() => {
                zero.to_string()
            }
            (Current::Number(n), Kind::Number { unit, .. }) => {
                let n = (n * 100.0).round() / 100.0;
                format!("{n}{unit}")
            }
            (Current::Number(n), _) => n.to_string(),
            (Current::Text(text), _) => text,
        }
    }

    /// Moves it one step on, or back with `by` below 0. Keeps the file as
    /// it was if Jelly would not take the result.
    pub fn change(&mut self, setting: &Setting, by: i32) -> Result<(), String> {
        let round = |list: &[&str], now: &str| {
            let at = list.iter().position(|item| *item == now).map_or(-1, |at| at as i32);
            let next = if at < 0 && by > 0 { 0 } else { (at + by).rem_euclid(list.len() as i32) };
            Value::from(list[next as usize])
        };
        let value = match ((setting.get)(&self.config), &setting.kind) {
            (Current::Bool(on), _) => Value::from(!on),
            (Current::Text(now), Kind::Choice(list) | Kind::Color(list)) => round(list, &now),
            (Current::Number(n), Kind::Number { min, max, by: step, whole, .. }) => {
                let next = ((n / step).round() + f64::from(by)) * step;
                let next = next.clamp(*min, *max);
                if *whole { Value::from(next as i64) } else { Value::from(next) }
            }
            _ => return Err(format!("{} cannot change", setting.label)),
        };
        let before = self.doc.clone();
        set(&mut self.doc, setting.path, value);
        let text = self.doc.to_string();
        match Config::parse(&text, any_key) {
            Ok(config) => {
                self.config = config;
                Ok(())
            }
            Err(error) => {
                self.doc = before;
                Err(error.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(label: &str) -> &'static Setting {
        all().find(|s| s.label == label).unwrap()
    }

    #[test]
    fn every_setting_has_its_group() {
        let count = all().count();
        assert_eq!(group_of(0), 0);
        assert_eq!(group_of(count - 1), GROUPS.len() - 1);
        for group in 0..GROUPS.len() {
            assert_eq!(group_of(first_of(group)), group);
        }
        let second = GROUPS[0].1.len();
        assert_eq!(first_of(1), second);
        assert_eq!(group_of(second - 1), 0);
        assert_eq!(group_of(count + 5), GROUPS.len() - 1, "past the end stays in the last");
    }

    #[test]
    fn defaults_show_without_a_file() {
        let doc = Doc::parse("").unwrap();
        assert_eq!(doc.shown(find("Look")), "liquid");
        assert_eq!(doc.shown(find("Gap between windows")), "8 px");
        assert_eq!(doc.shown(find("Tap to click")), "on");
        assert_eq!(doc.shown(find("Screen off after")), "10 min");
    }

    #[test]
    fn changes_keep_comments_and_the_rest() {
        let text = "# my setup\nlook = 'solid' # plain\n\n[keys]\n\"Super+Y\" = \"spawn foot\"\n";
        let mut doc = Doc::parse(text).unwrap();
        doc.change(find("Look"), 1).unwrap();
        doc.change(find("Tap to click"), 1).unwrap();
        doc.change(find("Gap between windows"), 1).unwrap();
        let out = doc.text();
        assert!(out.starts_with("# my setup\nlook = \"minimal\" # plain\n"), "{out}");
        assert!(out.contains("\"Super+Y\" = \"spawn foot\""), "{out}");
        assert!(out.contains("gap = 10\n"), "whole numbers stay whole: {out}");
        assert!(out.contains("[touchpad]\ntap = false"), "{out}");
        assert_eq!(doc.shown(find("Look")), "minimal");
        assert!(Doc::parse(&out).is_ok());
    }

    #[test]
    fn numbers_stop_at_their_ends_and_zero_has_a_name() {
        let mut doc = Doc::parse("[idle]\nlock_after = 5.0\n").unwrap();
        doc.change(find("Lock after"), -1).unwrap();
        assert_eq!(doc.shown(find("Lock after")), "never");
        doc.change(find("Lock after"), -1).unwrap();
        assert_eq!(doc.shown(find("Lock after")), "never");
        let mut doc = Doc::parse("jelly = 1.0\n").unwrap();
        doc.change(find("Jelly"), 1).unwrap();
        assert_eq!(doc.shown(find("Jelly")), "1");
    }

    #[test]
    fn choices_go_round() {
        let mut doc = Doc::parse("").unwrap();
        doc.change(find("Look"), -1).unwrap();
        assert_eq!(doc.shown(find("Look")), "minimal");
        doc.change(find("Accent"), 1).unwrap();
        assert_eq!(doc.shown(find("Accent")), "#ff7a8a");
    }

    #[test]
    fn a_broken_file_is_not_made_worse() {
        assert!(Doc::parse("look = 'shiny'\n").is_err());
        assert!(Doc::parse("look = \n").is_err());
    }
}
