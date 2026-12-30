//! The config file: settings, keys, and how actions are written as text.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use toml::Spanned;

use crate::desktop::{Action, Adjust};
use crate::dwindle::Direction;
use crate::outputs::{Lid, OutputConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    Liquid,
    Solid,
    Minimal,
}

/// Light words on dark glass, or dark words on light glass. Both the
/// compositor's glass and the shell's colours follow it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Dark,
    Light,
}

/// What the Caps Lock key does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Caps {
    #[default]
    Caps,
    /// Ctrl while held, Esc when tapped alone, like keyd's
    /// `overload(control, esc)`.
    CtrlEsc,
    Ctrl,
    Esc,
}

/// How a video wallpaper plays. Before it plays it shows its first
/// picture; played once, it rests on its last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperPlays {
    /// Through once each time the wallpaper comes into sight: unlocked,
    /// the screens woken, an empty workspace gone to.
    Once,
    /// Over and over while it can be seen.
    Loop,
}

/// Whether a wallpaper is a video, by its name: both the compositor and
/// Settings go by this.
pub fn is_video(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some("mp4" | "webm" | "mkv" | "mov" | "m4v"))
}

/// The pointer: Jelly's drop of glass (cursor.rs), or the system's cursor theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pointer {
    Jelly,
    System,
}

/// How much the master in the middle moves to the music.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visualizer {
    Lively,
    Calm,
    Off,
}

impl Visualizer {
    /// As a share of the full motion.
    pub fn amount(self) -> f32 {
        match self {
            Visualizer::Lively => 1.0,
            Visualizer::Calm => 0.5,
            Visualizer::Off => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: String,
    /// Repeats per second.
    pub repeat_rate: i32,
    /// Milliseconds until a held key repeats.
    pub repeat_delay: i32,
    pub caps: Caps,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 30,
            repeat_delay: 300,
            caps: Caps::Caps,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Touchpad {
    pub tap: bool,
    pub natural_scroll: bool,
    /// How fast the pointer goes, from -1 to 1, as libinput takes it.
    pub speed: f64,
    pub acceleration: Acceleration,
    /// How far two fingers scroll: 1 is as libinput has it.
    pub scroll_speed: f64,
    /// The touchpad is off for a moment after a key is typed.
    pub disable_while_typing: bool,
    /// Both buttons pressed together are the middle one.
    pub middle_click: bool,
    /// The same for mice.
    pub mouse_speed: f64,
    pub mouse_acceleration: Acceleration,
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            tap: true,
            natural_scroll: true,
            speed: 0.0,
            acceleration: Acceleration::Adaptive,
            scroll_speed: 1.0,
            disable_while_typing: true,
            middle_click: false,
            mouse_speed: 0.0,
            mouse_acceleration: Acceleration::Adaptive,
        }
    }
}

/// Adaptive goes further the faster it is moved; flat goes as far as moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Acceleration {
    Adaptive,
    Flat,
}

/// Shortcuts to the display. Each can be turned off in case a graphics
/// driver does not get along with it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Display {
    /// Fullscreen apps go to the display without being copied.
    pub direct: bool,
    /// The display waits for fullscreen apps instead of the other way round.
    pub vrr: bool,
    /// Apps and GPU tell each other exactly when a picture is ready.
    pub explicit_sync: bool,
}

impl Default for Display {
    fn default() -> Self {
        Display { direct: true, vrr: true, explicit_sync: true }
    }
}

/// What happens when nobody is there. Times are in minutes, 0 is never.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Idle {
    pub screen_off_after: f32,
    pub lock_after: f32,
    pub lock_before_sleep: bool,
}

impl Default for Idle {
    fn default() -> Self {
        Idle { screen_off_after: 10.0, lock_after: 15.0, lock_before_sleep: true }
    }
}

impl Idle {
    pub fn screen_off(&self) -> Option<Duration> {
        minutes(self.screen_off_after)
    }

    pub fn lock(&self) -> Option<Duration> {
        minutes(self.lock_after)
    }
}

fn minutes(time: f32) -> Option<Duration> {
    // A week is as good as never.
    (time > 0.0).then(|| Duration::from_secs_f32(time.min(10_080.0) * 60.0))
}

/// Apps that float by app id: games and their launchers, which pick their own
/// size, and small tools that come up for a moment.
pub const FLOATING: &[&str] = &[
    // Pickers, passwords and questions.
    "xdg-desktop-portal*",
    "org.freedesktop.impl.portal.*",
    "*polkit*",
    "*pinentry*",
    "gcr-prompter",
    "org.gnome.keyring.*",
    "zenity",
    "yad",
    "org.kde.kdialog",
    "kdialog",
    // Settings that are opened, changed and closed.
    "pavucontrol",
    "org.pulseaudio.pavucontrol",
    "com.saivert.pwvucontrol",
    "nm-connection-editor",
    "blueman-manager",
    ".blueman-manager-wrapped",
    "org.gnome.calculator",
    "qalculate*",
    // Games.
    "steam_app_*",
    "gamescope",
    "*.exe",
    "java",
    "minecraft*",
    "com.mojang.*",
    "modrinth-app",
    "ModrinthApp",
    "org.prismlauncher.PrismLauncher",
    "lutris",
    "heroic",
    "net.lutris.lutris",
    "com.heroicgameslauncher.hgl",
    // The Android emulator keeps its phone's shape at any size it is told, and
    // never says so.
    "emulator",
    "float-me",
    "jelly-settings",
    "jelly-files",
    // Jelly's apps float, so they grow out of the island like the shell's.
    "jelly-reel",
    // Files as an app's Open or Save dialog.
    "jelly-files-picker",
];

/// Windows that float by title.
pub const FLOATING_TITLES: &[&str] = &[
    "picture-in-picture",
    "picture in picture",
    "open file*",
    "open folder*",
    "save file*",
    "save as*",
    "file upload*",
    "choose files*",
];

/// Matches with `*` for any text, case ignored.
fn matches(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.to_lowercase(), text.to_lowercase());
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// The user's own take on the glass: multiples of Jelly's materials, which
/// all change together so a lens stays clearer than a panel. 1 is as
/// designed.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Glass {
    /// Above 1 clearer, below 1 more frosted.
    pub clarity: f32,
    /// How much the edge bends what is behind it.
    pub bend: f32,
    /// The bright rim and its colour fringes.
    pub shine: f32,
    /// How strong the glass's tint is, 0 clear to 1 milky; 0.5 is as designed.
    pub milk: f32,
    /// The colour the glass leans to.
    pub tint: GlassTint,
}

impl Default for Glass {
    fn default() -> Self {
        Glass { clarity: 1.0, bend: 1.0, shine: 1.0, milk: 0.5, tint: GlassTint::Neutral }
    }
}

/// The colour the glass leans to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GlassTint {
    #[default]
    Neutral,
    Accent,
    Warm,
}

impl Glass {
    /// The least and most of each knob: past these words stop reading on the
    /// glass, or it stops looking like glass.
    pub const CLARITY: (f32, f32) = (0.5, 2.0);
    pub const BEND: (f32, f32) = (0.25, 1.5);
    pub const SHINE: (f32, f32) = (0.0, 1.5);
    pub const MILK: (f32, f32) = (0.0, 1.0);

    pub fn clamped(self) -> Self {
        let within =
            |v: f32, (least, most): (f32, f32)| if v.is_nan() { 1.0 } else { v.clamp(least, most) };
        Glass {
            clarity: within(self.clarity, Self::CLARITY),
            bend: within(self.bend, Self::BEND),
            shine: within(self.shine, Self::SHINE),
            milk: if self.milk.is_nan() {
                0.5
            } else {
                self.milk.clamp(Self::MILK.0, Self::MILK.1)
            },
            tint: self.tint,
        }
    }
}

/// How big the words are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    Smaller,
    #[default]
    Default,
    Larger,
}

impl TextSize {
    /// As a multiple of the type scale. Narrow, so rows of fixed height
    /// still hold their words.
    pub fn scale(self) -> f32 {
        match self {
            TextSize::Smaller => 0.92,
            TextSize::Default => 1.0,
            TextSize::Larger => 1.1,
        }
    }
}

/// How much room there is between things.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

impl Density {
    /// As a multiple of the spacing scale.
    pub fn scale(self) -> f32 {
        match self {
            Density::Compact => 0.75,
            Density::Comfortable => 1.0,
        }
    }
}

/// What content cards are made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Cards {
    /// Near solid: long text reads best.
    #[default]
    Solid,
    /// See-through, so the window's glass shows through them.
    Frosted,
}

/// The user's own take on the shell's design tokens: type, space, font,
/// motion and cards. The defaults are Jelly as designed. Unknown keys are
/// left alone: a compositor not yet restarted after an update must not
/// refuse the whole file for a key the new shell wrote.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Ui {
    pub text: TextSize,
    pub density: Density,
    /// A font family; empty is Jelly's own (Inter where it is installed).
    pub font: String,
    /// How quick everything that moves is: above 1 snappier.
    pub motion: f32,
    /// Things fade where they would grow, slide or wobble.
    pub reduce_motion: bool,
    /// Older files: `cards = "frosted"`. Read only through `clear`.
    pub cards: Cards,
    /// How see-through cards are, 0 solid to 1 clear; unset follows `cards`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_clear: Option<f32>,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            text: TextSize::Default,
            density: Density::Comfortable,
            font: String::new(),
            motion: 1.0,
            reduce_motion: false,
            cards: Cards::Solid,
            card_clear: None,
        }
    }
}

impl Ui {
    pub const MOTION: (f32, f32) = (0.5, 2.0);

    pub fn clamped(self) -> Self {
        let motion = if self.motion.is_nan() { 1.0 } else { self.motion };
        let card_clear = self.card_clear.map(|c| if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) });
        Ui { motion: motion.clamp(Self::MOTION.0, Self::MOTION.1), card_clear, ..self }
    }

    /// How see-through cards are, 0 solid to 1 clear. An old file that says
    /// Frosted is a mid value.
    pub fn clear(&self) -> f32 {
        self.card_clear.unwrap_or(if self.cards == Cards::Frosted { 0.6 } else { 0.0 })
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Keys at the top of the file this Jelly does not know: from a newer
    /// one, or mistyped.
    pub unknown: Vec<String>,
    pub look: Look,
    pub tone: Tone,
    pub gap: i32,
    /// 0 is calm, 1 is full jelly.
    pub jelly: f32,
    /// How round the corners of windows are.
    pub corners: f32,
    /// A picture or a video. `None`: our own.
    pub wallpaper: Option<PathBuf>,
    pub wallpaper_plays: WallpaperPlays,
    pub pointer: Pointer,
    /// Marks the window in use, and what is chosen.
    pub accent: [u8; 3],
    pub terminal: String,
    pub launcher: String,
    /// Shown by the dismiss key when nothing is open.
    pub power_menu: String,
    /// Our own bar, launcher and notifications.
    pub shell: bool,
    /// On an empty workspace the master comes down to the middle.
    pub centre: bool,
    pub visualizer: Visualizer,
    /// The pointer in the top left corner opens the overview.
    pub hot_corner: bool,
    /// Warmer colours in the evening and at night.
    pub night_light: bool,
    /// When night starts and ends, in minutes after midnight.
    pub night_from: u32,
    pub night_to: u32,
    /// How warm the night is, in kelvin.
    pub night_kelvin: u32,
    /// Commands that run when the session starts.
    pub startup: Vec<String>,
    /// Apps that float, by app id or title, with `*` for any text. Added to
    /// [`FLOATING`] and [`FLOATING_TITLES`].
    pub float: Vec<String>,
    /// The display device to use instead of the panel's, like
    /// `/dev/dri/card1`.
    pub gpu: Option<PathBuf>,
    pub keyboard: Keyboard,
    pub touchpad: Touchpad,
    pub display: Display,
    pub idle: Idle,
    /// What closing the laptop's lid does.
    pub lid: Lid,
    /// The feel of the drops that come out of the island.
    pub goo: crate::goo::GooTuning,
    pub glass: Glass,
    pub ui: Ui,
    scale: BTreeMap<String, f64>,
    output: BTreeMap<String, OutputConfig>,
    keys: BTreeMap<Chord, Binding>,
}

#[derive(Clone, Debug)]
struct Binding {
    /// The keys as shown on screen.
    label: String,
    action: Action,
}

/// The top of the file as [`File`] reads it.
const KNOWN: &[&str] = &[
    "look",
    "tone",
    "gap",
    "jelly",
    "corners",
    "wallpaper",
    "wallpaper_plays",
    "pointer",
    "accent",
    "terminal",
    "launcher",
    "power_menu",
    "shell",
    "centre",
    "visualizer",
    "hot_corner",
    "night_light",
    "night_light_from",
    "night_light_to",
    "night_light_kelvin",
    "startup",
    "float",
    "gpu",
    "keyboard",
    "touchpad",
    "display",
    "idle",
    "lid",
    "goo",
    "glass",
    "ui",
    "scale",
    "output",
    "keys",
];

/// The file as written. Keys it does not know are left alone, never
/// refused: after an update the old compositor runs on with a config the
/// new shell wrote, until it is restarted. They are named in the log.
#[derive(Deserialize)]
#[serde(default)]
struct File {
    look: Look,
    tone: Tone,
    gap: i32,
    jelly: f32,
    corners: f32,
    wallpaper: Option<PathBuf>,
    wallpaper_plays: WallpaperPlays,
    pointer: Pointer,
    accent: String,
    terminal: String,
    launcher: String,
    power_menu: String,
    shell: bool,
    centre: bool,
    visualizer: Visualizer,
    hot_corner: bool,
    night_light: bool,
    /// Like "20:00".
    night_light_from: String,
    night_light_to: String,
    night_light_kelvin: u32,
    startup: Vec<String>,
    float: Vec<String>,
    gpu: Option<PathBuf>,
    keyboard: Keyboard,
    touchpad: Touchpad,
    display: Display,
    idle: Idle,
    lid: Lid,
    goo: crate::goo::GooTuning,
    glass: Glass,
    ui: Ui,
    /// By the name of the monitor.
    scale: BTreeMap<String, f64>,
    /// By make, model and serial, or make and model, or the name.
    output: BTreeMap<String, OutputConfig>,
    keys: BTreeMap<Spanned<String>, Spanned<String>>,
}

impl Default for File {
    fn default() -> Self {
        File {
            look: Look::Liquid,
            tone: Tone::Dark,
            gap: 8,
            jelly: 1.0,
            corners: crate::theme::WINDOW_RADIUS,
            wallpaper: None,
            wallpaper_plays: WallpaperPlays::Once,
            pointer: Pointer::Jelly,
            accent: "#f2a65a".into(),
            terminal: "alacritty".into(),
            launcher: "rofi -show drun".into(),
            power_menu: POWER_MENU.into(),
            shell: true,
            centre: true,
            visualizer: Visualizer::Lively,
            hot_corner: true,
            night_light: false,
            night_light_from: "20:00".into(),
            night_light_to: "07:00".into(),
            night_light_kelvin: 3400,
            startup: Vec::new(),
            float: Vec::new(),
            gpu: None,
            keyboard: Keyboard::default(),
            touchpad: Touchpad::default(),
            display: Display::default(),
            idle: Idle::default(),
            lid: Lid::default(),
            goo: Default::default(),
            glass: Glass::default(),
            ui: Ui::default(),
            scale: BTreeMap::new(),
            output: BTreeMap::new(),
            keys: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError(String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.trim_end())
    }
}

impl std::error::Error for ConfigError {}

/// A key with its modifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chord {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The xkb number of the key without modifiers.
    pub key: u32,
}

impl Chord {
    /// Reads `Super+Shift+H`. `names` turns xkb key names into numbers.
    pub fn parse(text: &str, names: &impl Fn(&str) -> Option<u32>) -> Result<Chord, String> {
        let mut chord = Chord::default();
        let mut parts = text.split('+').map(str::trim);
        let name = parts.next_back().unwrap_or_default();
        for modifier in parts {
            match modifier.to_ascii_lowercase().as_str() {
                "super" => chord.logo = true,
                "ctrl" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                _ => return Err(format!("unknown modifier `{modifier}`")),
            }
        }
        let mut letters = name.chars();
        let single = letters.next().filter(|c| letters.next().is_none() && c.is_ascii_graphic());
        // For printable ASCII the xkb number is the character code.
        let key = single.map(|c| c.to_ascii_lowercase() as u32).or_else(|| names(name));
        chord.key = key.ok_or_else(|| format!("unknown key `{name}`"))?;
        let free =
            name == "Print" || name.starts_with("XF86") || single.is_none() && is_f_key(name);
        if !(free || chord.logo || chord.ctrl || chord.alt) {
            return Err(format!("`{text}` needs a modifier, or typing it would not work"));
        }
        Ok(chord)
    }
}

fn is_f_key(name: &str) -> bool {
    name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

/// Runs in a shell, with `$JELLY` as our own program. Plan 4 replaces it.
const POWER_MENU: &str = r#"
case "$(printf 'Suspend\nLog out\nRestart\nShut down' | rofi -dmenu -i -no-custom -p Power)" in
    Suspend) systemctl suspend ;;
    "Log out") "$JELLY" msg quit ;;
    Restart) systemctl reboot ;;
    "Shut down") systemctl poweroff ;;
esac"#;

pub const DEFAULT_KEYS: &str = "\
Super+Return = terminal
Super+, = settings
Super+Y = files
Super+Shift+Y = spawn $JELLY_TERMINAL -e yazi
Super+D = launcher
Super+Space = launcher
Super+B = spawn xdg-open http://
Super+W = close
Super+Shift+Q = close
Super+H = focus left
Super+Left = focus left
Super+J = focus down
Super+Down = focus down
Super+K = focus up
Super+Up = focus up
Super+L = focus right
Super+Right = focus right
Super+Shift+H = move left
Super+Shift+Left = move left
Super+Shift+J = move down
Super+Shift+Down = move down
Super+Shift+K = move up
Super+Shift+Up = move up
Super+Shift+L = move right
Super+Shift+Right = move right
Super+Ctrl+H = resize left
Super+Ctrl+J = resize down
Super+Ctrl+K = resize up
Super+Ctrl+L = resize right
Super+R = resize-mode
Super+E = turn-split
Alt+Tab = focus-next
Super+Tab = workspace-next
Super+O = overview
Super+1 = workspace 1
Super+2 = workspace 2
Super+3 = workspace 3
Super+4 = workspace 4
Super+5 = workspace 5
Super+6 = workspace 6
Super+7 = workspace 7
Super+8 = workspace 8
Super+9 = workspace 9
Super+0 = workspace 10
Super+Shift+1 = send 1
Super+Shift+2 = send 2
Super+Shift+3 = send 3
Super+Shift+4 = send 4
Super+Shift+5 = send 5
Super+Shift+6 = send 6
Super+Shift+7 = send 7
Super+Shift+8 = send 8
Super+Shift+9 = send 9
Super+Shift+0 = send 10
Super+F = fullscreen
Super+T = float
Super+Shift+T = focus-layer
Super+S = deck
Super+- = deck
Super+Shift+- = deck-move
Ctrl+Alt+S = deck-move
Super+] = stack-next
Super+[ = stack-prev
Super+Shift+] = stack-into
Super+Shift+[ = stack-out
Super+Escape = dismiss
Super+Shift+P = power
Super+Shift+E = power
Super+Shift+O = lock
Super+/ = keys
Print = screenshot
Super+Print = screenshot
Shift+Print = screenshot area
Alt+Print = screenshot window
Super+Shift+S = screenshot area
Super+V = clipboard
Super+Ctrl+W = wifi
Super+Ctrl+B = bluetooth
Super+. = emoji
Super+N = notices
XF86AudioRaiseVolume = volume up
XF86AudioLowerVolume = volume down
XF86AudioMute = volume mute
XF86AudioMicMute = mic mute
XF86MonBrightnessUp = brightness up
XF86MonBrightnessDown = brightness down
XF86AudioPlay = media play
XF86AudioPause = media play
XF86AudioNext = media next
XF86AudioPrev = media previous";

impl Config {
    /// Whether a window opens floating, by its app id and title.
    pub fn floats(&self, app_id: &str, title: &str) -> bool {
        let own = || self.float.iter().map(String::as_str);
        let by = |mut patterns: Box<dyn Iterator<Item = &str> + '_>, text: &str| {
            !text.is_empty() && patterns.any(|pattern| matches(pattern, text))
        };
        by(Box::new(FLOATING.iter().copied().chain(own())), app_id)
            || by(Box::new(FLOATING_TITLES.iter().copied().chain(own())), title)
    }

    /// Reads a config file. Settings left out keep their defaults, and keys
    /// are added to the default ones. See [`Chord::parse`] for `names`.
    pub fn parse(text: &str, names: impl Fn(&str) -> Option<u32>) -> Result<Config, ConfigError> {
        let file: File = toml::from_str(text).map_err(|error| ConfigError(error.to_string()))?;
        let mut keys = BTreeMap::new();
        for line in DEFAULT_KEYS.lines() {
            let (chord, action) = line.split_once(" = ").expect("default keys are well formed");
            let action = action.parse().expect("default keys have known actions");
            let label = label(chord);
            let chord = Chord::parse(chord, &names).expect("default keys have known names");
            keys.insert(chord, Binding { label, action });
        }
        for (chord, action) in &file.keys {
            let line = text[..chord.span().start].matches('\n').count() + 1;
            let error = |message| ConfigError(format!("{message} at line {line}"));
            let label = label(chord.as_ref());
            let chord = Chord::parse(chord.as_ref(), &names).map_err(error)?;
            if action.as_ref() == "none" {
                keys.remove(&chord);
            } else {
                let action = action.as_ref().parse().map_err(error)?;
                keys.insert(chord, Binding { label, action });
            }
        }
        let Keyboard { repeat_rate, repeat_delay, .. } = file.keyboard;
        let table: toml::Table = toml::from_str(text).unwrap_or_default();
        let unknown = table.keys().filter(|key| !KNOWN.contains(&key.as_str())).cloned().collect();
        Ok(Config {
            unknown,
            look: file.look,
            tone: file.tone,
            gap: file.gap.clamp(0, 64),
            jelly: if file.jelly.is_nan() { 1.0 } else { file.jelly.clamp(0.0, 1.0) },
            corners: if file.corners.is_nan() {
                crate::theme::WINDOW_RADIUS
            } else {
                // Apps draw up to their edges; rounder than this cuts into their content.
                file.corners.clamp(0.0, 20.0)
            },
            wallpaper: file.wallpaper.map(|path| in_home(&path)),
            wallpaper_plays: file.wallpaper_plays,
            pointer: file.pointer,
            accent: color(&file.accent).ok_or_else(|| {
                ConfigError(format!("`{}` is not a color like #ffb570", file.accent))
            })?,
            terminal: file.terminal,
            launcher: file.launcher,
            power_menu: file.power_menu,
            shell: file.shell,
            centre: file.centre,
            visualizer: file.visualizer,
            hot_corner: file.hot_corner,
            night_light: file.night_light,
            night_from: time(&file.night_light_from)?,
            night_to: time(&file.night_light_to)?,
            night_kelvin: file.night_light_kelvin.clamp(1000, crate::night::PLAIN),
            startup: file.startup,
            float: file.float,
            gpu: file.gpu,
            keyboard: Keyboard {
                repeat_rate: repeat_rate.clamp(1, 200),
                repeat_delay: repeat_delay.clamp(100, 2000),
                ..file.keyboard
            },
            touchpad: file.touchpad,
            display: file.display,
            idle: file.idle,
            lid: file.lid,
            goo: file.goo.clamped(),
            glass: file.glass.clamped(),
            ui: file.ui.clamped(),
            scale: file.scale,
            output: file.output,
            keys,
        })
    }

    /// How much things wobble: `jelly`, and none with reduced motion.
    pub fn wobble(&self) -> f32 {
        if self.ui.reduce_motion { 0.0 } else { self.jelly }
    }

    /// How much larger everything is on a monitor, by `[scale]` alone.
    pub fn scale(&self, monitor: &str) -> f64 {
        clamp_scale(self.scale.get(monitor).copied().unwrap_or(1.0))
    }

    /// The `[output]` section for a monitor, by the most exact key there is,
    /// with its scale from `[scale]` if it has none.
    pub fn output(&self, make: &str, model: &str, serial: &str, connector: &str) -> OutputConfig {
        let keys = crate::outputs::keys(make, model, serial, connector);
        let found = keys.iter().find_map(|key| self.output.get(key)).cloned().unwrap_or_default();
        let scale = found.scale.map_or_else(|| self.scale(connector), clamp_scale);
        OutputConfig { scale: Some(scale), ..found }
    }

    pub fn action(&self, chord: Chord) -> Option<&Action> {
        self.keys.get(&chord).map(|binding| &binding.action)
    }

    /// The keys for some actions with a short word for each, to show on
    /// screen. Actions without a key are left out.
    pub fn hints(&self, actions: &[Action]) -> Vec<(String, &'static str)> {
        let hint = |action: &Action| Some((self.label_of(action)?.to_string(), word(action)));
        actions.iter().filter_map(hint).collect()
    }

    /// Every key and what it does, in the order of the keys.
    pub fn bindings(&self) -> impl Iterator<Item = (&str, &Action)> {
        self.keys.values().map(|binding| (binding.label.as_str(), &binding.action))
    }

    /// The easiest keys for an action: few modifiers, and rather a letter.
    fn label_of(&self, action: &Action) -> Option<&str> {
        let letter = |key: u32| char::from_u32(key).is_some_and(|c| c.is_ascii_lowercase());
        let effort = |chord: &Chord| {
            let modifiers = [chord.logo, chord.ctrl, chord.alt, chord.shift];
            (modifiers.iter().filter(|on| **on).count(), !letter(chord.key))
        };
        let found = self.keys.iter().filter(|(_, b)| b.action == *action);
        found.min_by_key(|(chord, _)| effort(chord)).map(|(_, b)| b.label.as_str())
    }

    /// Every key worth knowing with what it does, for the list on screen.
    pub fn key_list(&self) -> Vec<(String, &'static str)> {
        use Action::*;
        use Direction::{Down, Left, Right, Up};
        let rows: [(&[Action], &str); 33] = [
            (&[Terminal], "terminal"),
            (&[Settings], "settings"),
            (&[Files], "files"),
            (&[Launcher], "apps"),
            (&[Close], "close the window"),
            (&[Dismiss], "put away what is open, or power menu"),
            (&[Focus(Left), Focus(Down), Focus(Up), Focus(Right)], "focus"),
            (&[FocusNext], "next window"),
            (&[Move(Left), Move(Down), Move(Up), Move(Right)], "move the window"),
            (&[ResizeMode], "resize"),
            (&[TurnSplit], "side by side, or one above the other"),
            (&[Fullscreen], "fullscreen"),
            (&[Float], "floating window, or tile; a card becomes a tile"),
            (&[FocusLayer], "between floating windows and tiles"),
            (&[Workspace(1), Workspace(2), Workspace(3)], "... go to a workspace"),
            (&[SendToWorkspace(1), SendToWorkspace(2), SendToWorkspace(3)], "... send there"),
            (&[WorkspaceNext], "next workspace"),
            (&[Overview], "all workspaces at once"),
            (&[Deck], "deck, then its next card"),
            (&[DeckMove], "into the deck, or out of it"),
            (&[StackInto], "stack onto the neighbour"),
            (&[StackOut], "take out of the stack"),
            (&[StackPrev, StackNext], "flip through the stack"),
            (&[Clipboard], "what was copied before"),
            (&[Emoji], "emoji"),
            (&[Wifi], "Wi-Fi"),
            (&[Bluetooth], "Bluetooth"),
            (&[Notices], "earlier notifications"),
            (&[Screenshot], "screenshot"),
            (&[ScreenshotArea], "screenshot of a part, or a window"),
            (&[Power], "power menu"),
            (&[Keys], "keep this list open"),
            (&[Quit], "quit Jelly"),
        ];
        let row = |(actions, what): &(&[Action], &'static str)| {
            let labels: Vec<_> = actions.iter().filter_map(|a| self.label_of(a)).collect();
            let (first, rest) = labels.split_first()?;
            let start = &first[..first.rfind('+').map_or(0, |at| at + 1)];
            let mut keys = first.to_string();
            for label in rest {
                keys += " ";
                keys += label.strip_prefix(start).unwrap_or(label);
            }
            Some((keys, *what))
        };
        let mut list: Vec<_> = rows.iter().filter_map(row).collect();
        list.push(("Ctrl+Alt+Backspace".into(), "quit Jelly at once"));
        list.push(("Ctrl+Alt+F1".into(), "back to another session"));
        list
    }
}

fn time(text: &str) -> Result<u32, ConfigError> {
    crate::night::parse_time(text)
        .ok_or_else(|| ConfigError(format!("`{text}` is not a time like 20:00")))
}

/// A scale apps can use: 0.5 to 4, in 120ths.
pub fn clamp_scale(scale: f64) -> f64 {
    // Apps count in 120ths.
    if scale.is_finite() { (scale.clamp(0.5, 4.0) * 120.0).round() / 120.0 } else { 1.0 }
}

fn color(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// `~/` is the home folder, as in a shell.
fn in_home(path: &std::path::Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.to_owned(),
    }
}

/// `super+escape` as `Super+Esc`.
fn label(keys: &str) -> String {
    let part = |part: &str| match part.trim() {
        "Escape" => "Esc".into(),
        "Return" => "Enter".into(),
        part => {
            let first = part.chars().take(1).flat_map(char::to_uppercase);
            first.chain(part.chars().skip(1)).collect::<String>()
        }
    };
    keys.split('+').map(part).collect::<Vec<_>>().join("+")
}

fn word(action: &Action) -> &'static str {
    match action {
        Action::Focus(_) => "focus",
        Action::Move(_) => "move",
        Action::Resize(_) => "resize",
        Action::FocusLayer => "tiles or floating",
        Action::FocusNext => "next window",
        Action::WorkspaceNext => "next workspace",
        Action::TurnSplit => "turn the split",
        Action::Power => "power",
        Action::ResizeMode => "resize",
        Action::Keys => "keys",
        Action::Overview => "overview",
        Action::Close => "close",
        Action::Workspace(_) => "workspace",
        Action::SendToWorkspace(_) => "send to workspace",
        Action::Fullscreen => "fullscreen",
        Action::Float => "float",
        Action::Deck => "deck",
        Action::DeckMove => "into or out of deck",
        Action::StackNext => "next in stack",
        Action::StackPrev => "previous in stack",
        Action::StackInto => "stack",
        Action::StackOut => "unstack",
        Action::Dismiss => "put away",
        Action::Terminal => "terminal",
        Action::Settings => "settings",
        Action::Files => "files",
        Action::Launcher => "launcher",
        Action::Screenshot => "screenshot",
        Action::ScreenshotArea => "screenshot of a part",
        Action::ScreenshotWindow => "screenshot of the window",
        Action::Lock => "lock",
        Action::Clipboard => "copied before",
        Action::Emoji => "emoji",
        Action::Wifi => "wifi",
        Action::Bluetooth => "bluetooth",
        Action::Sound => "sound",
        Action::Notices => "notifications",
        Action::Adjust(_) => "sound and light",
        Action::Spawn(_) => "run",
        Action::Quit => "quit",
        Action::Restart => "restart",
        Action::ReloadShell => "restart the bar",
    }
}

const DIRECTIONS: [(&str, Direction); 4] = [
    ("left", Direction::Left),
    ("right", Direction::Right),
    ("up", Direction::Up),
    ("down", Direction::Down),
];

/// Actions that are a single word.
const PLAIN: [(&str, Action); 44] = [
    ("clipboard", Action::Clipboard),
    ("sound", Action::Sound),
    ("emoji", Action::Emoji),
    ("wifi", Action::Wifi),
    ("bluetooth", Action::Bluetooth),
    ("notices", Action::Notices),
    ("volume up", Action::Adjust(Adjust::Louder)),
    ("volume down", Action::Adjust(Adjust::Quieter)),
    ("volume mute", Action::Adjust(Adjust::Mute)),
    ("mic mute", Action::Adjust(Adjust::MicMute)),
    ("brightness up", Action::Adjust(Adjust::Brighter)),
    ("brightness down", Action::Adjust(Adjust::Darker)),
    ("media play", Action::Adjust(Adjust::PlayPause)),
    ("media next", Action::Adjust(Adjust::NextTrack)),
    ("media previous", Action::Adjust(Adjust::PreviousTrack)),
    ("overview", Action::Overview),
    ("focus-layer", Action::FocusLayer),
    ("focus-next", Action::FocusNext),
    ("workspace-next", Action::WorkspaceNext),
    ("turn-split", Action::TurnSplit),
    ("power", Action::Power),
    ("resize-mode", Action::ResizeMode),
    ("keys", Action::Keys),
    ("close", Action::Close),
    ("fullscreen", Action::Fullscreen),
    ("float", Action::Float),
    ("deck", Action::Deck),
    ("deck-move", Action::DeckMove),
    ("stack-next", Action::StackNext),
    ("stack-prev", Action::StackPrev),
    ("stack-into", Action::StackInto),
    ("stack-out", Action::StackOut),
    ("dismiss", Action::Dismiss),
    ("terminal", Action::Terminal),
    ("settings", Action::Settings),
    ("files", Action::Files),
    ("launcher", Action::Launcher),
    ("screenshot", Action::Screenshot),
    ("screenshot area", Action::ScreenshotArea),
    ("screenshot window", Action::ScreenshotWindow),
    ("lock", Action::Lock),
    ("quit", Action::Quit),
    ("restart", Action::Restart),
    ("reload-shell", Action::ReloadShell),
];

impl FromStr for Action {
    type Err = String;

    fn from_str(text: &str) -> Result<Action, String> {
        if let Some((_, action)) = PLAIN.iter().find(|(name, _)| *name == text) {
            return Ok(action.clone());
        }
        let (name, rest) = text.split_once(' ').unwrap_or((text, ""));
        let direction = DIRECTIONS.iter().find(|(name, _)| *name == rest).map(|(_, dir)| *dir);
        let number = rest.parse().ok().filter(|n| (1..=99).contains(n));
        let action = match name {
            "focus" => direction.map(Action::Focus),
            "move" => direction.map(Action::Move),
            "resize" => direction.map(Action::Resize),
            "workspace" => number.map(Action::Workspace),
            "send" => number.map(Action::SendToWorkspace),
            "spawn" => Some(rest).filter(|r| !r.is_empty()).map(|r| Action::Spawn(r.into())),
            _ => None,
        };
        action.ok_or_else(|| format!("unknown action `{text}`"))
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |dir| DIRECTIONS.iter().find(|(_, d)| *d == dir).map_or("", |(name, _)| *name);
        match self {
            Action::Focus(dir) => write!(f, "focus {}", name(*dir)),
            Action::Move(dir) => write!(f, "move {}", name(*dir)),
            Action::Resize(dir) => write!(f, "resize {}", name(*dir)),
            Action::Workspace(number) => write!(f, "workspace {number}"),
            Action::SendToWorkspace(number) => write!(f, "send {number}"),
            Action::Spawn(command) => write!(f, "spawn {command}"),
            plain => {
                let found = PLAIN.iter().find(|(_, action)| action == plain);
                f.write_str(found.map_or("", |(name, _)| *name))
            }
        }
    }
}

impl TryFrom<String> for Action {
    type Error = String;

    fn try_from(text: String) -> Result<Action, String> {
        text.parse()
    }
}

impl From<Action> for String {
    fn from(action: Action) -> String {
        action.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for xkb: names get made-up numbers.
    fn names(name: &str) -> Option<u32> {
        let known =
            ["Return", "Space", "Tab", "Escape", "Print", "F1", "Left", "Right", "Up", "Down"];
        let media =
            name.strip_prefix("XF86").map(|n| n.bytes().fold(7, |a, b| a * 31 % 9973 + b as u32));
        media.or_else(|| known.iter().position(|k| *k == name).map(|at| 0xff00 + at as u32))
    }

    fn parse(text: &str) -> Result<Config, ConfigError> {
        Config::parse(text, names)
    }

    #[test]
    fn touchpad_and_mouse_feel_is_read() {
        let config = parse("").unwrap();
        assert_eq!((config.touchpad.speed, config.touchpad.disable_while_typing), (0.0, true));
        let text = "[touchpad]\nspeed = -0.5\nacceleration = 'flat'\nmiddle_click = true\nmouse_speed = 0.3\n";
        let pad = parse(text).unwrap().touchpad;
        assert_eq!(
            (pad.speed, pad.acceleration, pad.middle_click),
            (-0.5, Acceleration::Flat, true)
        );
        assert_eq!((pad.mouse_speed, pad.mouse_acceleration), (0.3, Acceleration::Adaptive));
        assert!(parse("[touchpad]\nacceleration = 'wild'\n").is_err());
    }

    fn action(config: &Config, keys: &str) -> Option<Action> {
        let chord = Chord::parse(keys, &names).unwrap();
        config.action(chord).cloned()
    }

    #[test]
    fn empty_config_is_default() {
        let config = parse("").unwrap();
        assert_eq!((config.look, config.gap, config.jelly), (Look::Liquid, 8, 1.0));
        assert_eq!(config.tone, Tone::Dark);
        assert_eq!(config.accent, [0xf2, 0xa6, 0x5a]);
        assert_eq!(config.terminal, "alacritty");
        assert_eq!(action(&config, "Super+H"), Some(Action::Focus(Direction::Left)));
        assert_eq!(action(&config, "Super+Shift+3"), Some(Action::SendToWorkspace(3)));
        assert_eq!(action(&config, "Super+Escape"), Some(Action::Dismiss));
        assert_eq!(action(&config, "Super+0"), Some(Action::Workspace(10)));
        assert_eq!(action(&config, "Super+Q"), None);
        assert_eq!(config.visualizer, Visualizer::Lively);
        assert_eq!(parse("visualizer = 'calm'").unwrap().visualizer, Visualizer::Calm);
        assert!(parse("visualizer = 'wild'").is_err());
        assert_eq!(config.wallpaper_plays, WallpaperPlays::Once);
        assert!(is_video("a/b.MP4".as_ref()) && !is_video("a/b.png".as_ref()));
        assert_eq!(
            parse("wallpaper_plays = 'loop'").unwrap().wallpaper_plays,
            WallpaperPlays::Loop
        );
        assert_eq!(
            (config.pointer, parse("pointer = 'system'").unwrap().pointer),
            (Pointer::Jelly, Pointer::System)
        );
    }

    #[test]
    fn glass_and_ui_knobs_default_to_as_designed_and_are_kept_within_reach() {
        let config = parse("").unwrap();
        assert_eq!((config.glass, config.ui.clone()), (Glass::default(), Ui::default()));
        assert_eq!((config.glass.clarity, config.glass.bend, config.ui.motion), (1.0, 1.0, 1.0));
        let text = "[glass]\nclarity = 9.0\nbend = 0.0\nshine = nan\ntint = 'accent'\n\
                    [ui]\ntext = 'larger'\ndensity = 'compact'\nmotion = 0.1\nfont = 'Cantarell'\n\
                    reduce_motion = true\n";
        let config = parse(text).unwrap();
        let glass = config.glass;
        assert_eq!((glass.clarity, glass.bend, glass.shine), (2.0, 0.25, 1.0));
        assert_eq!(glass.tint, GlassTint::Accent);
        assert_eq!(glass.milk, 0.5, "unset is as designed");
        assert_eq!(parse("[glass]\nmilk = 7.0").unwrap().glass.milk, 1.0);
        assert_eq!(parse("[glass]\nmilk = -1.0").unwrap().glass.milk, 0.0);
        assert_eq!(parse("[glass]\nmilk = nan").unwrap().glass.milk, 0.5);
        assert_eq!((config.ui.text, config.ui.density), (TextSize::Larger, Density::Compact));
        assert_eq!((config.ui.motion, config.ui.font.as_str()), (0.5, "Cantarell"));
        assert!(config.ui.reduce_motion);
        assert!(parse("[glass]\ntint = 'pink'\n").is_err());
        assert!(parse("[ui]\nsparkle = true\n").is_ok(), "a newer shell's key is left alone");
        assert_eq!((TextSize::Default.scale(), Density::Comfortable.scale()), (1.0, 1.0));
    }

    #[test]
    fn user_key_overrides() {
        let config = parse("[keys]\n\"shift+super+h\" = \"spawn foot -e 'top'\"").unwrap();
        assert_eq!(action(&config, "Super+Shift+H"), Some(Action::Spawn("foot -e 'top'".into())));
        assert_eq!(action(&config, "Super+H"), Some(Action::Focus(Direction::Left)));
    }

    #[test]
    fn none_removes_a_key() {
        let config = parse("[keys]\n\"Super+H\" = \"none\"").unwrap();
        assert_eq!(action(&config, "Super+H"), None);
    }

    #[test]
    fn monitors_have_their_own_scale() {
        let config = parse("[scale]\neDP-1 = 1.25\nbad = nan\nhuge = 99\n").unwrap();
        assert_eq!(config.scale("eDP-1"), 1.25);
        assert_eq!((config.scale("DP-1"), config.scale("bad")), (1.0, 1.0));
        assert_eq!(config.scale("huge"), 4.0);
    }

    #[test]
    fn night_light_has_its_hours_and_warmth() {
        let config = parse("").unwrap();
        assert_eq!((config.night_from, config.night_to, config.night_kelvin), (1200, 420, 3400));
        let config = parse("night_light_from = '22:30'\nnight_light_kelvin = 500\n").unwrap();
        assert_eq!((config.night_from, config.night_kelvin), (1350, 1000));
        assert!(parse("night_light_to = 'dawn'").unwrap_err().to_string().contains("not a time"));
    }

    #[test]
    fn monitors_are_set_by_their_most_exact_name() {
        let text = "[scale]\neDP-1 = 1.5\n\
            [output.'Dell U2720Q']\nmode = '3840x2160@60'\n\
            [output.'Dell U2720Q ABC']\nposition = [0, -1080]\ntransform = '90'\n\
            [output.DP-2]\nenabled = false\nscale = 2\n[output.eDP-1]\nprimary = true\n";
        let config = parse(text).unwrap();
        let by_serial = config.output("Dell", "U2720Q", "ABC", "DP-2");
        assert_eq!(by_serial.position, Some([0, -1080]));
        assert_eq!(by_serial.transform, Some(crate::outputs::Transform::R90));
        assert_eq!((by_serial.mode, by_serial.enabled), (None, None), "sections do not mix");
        let by_model = config.output("Dell", "U2720Q", "XYZ", "DP-2");
        assert!(matches!(
            by_model.mode,
            Some(crate::outputs::WantedMode::Size { width: 3840, .. })
        ));
        let by_name = config.output("Other", "Thing", "", "DP-2");
        assert_eq!((by_name.enabled, by_name.scale), (Some(false), Some(2.0)));
        // [scale] still counts where [output] says nothing of it.
        let panel = config.output("Unknown", "Unknown", "Unknown", "eDP-1");
        assert_eq!((panel.scale, panel.primary), (Some(1.5), true));
        assert_eq!(
            config.output("", "", "", "HDMI-A-1"),
            OutputConfig { scale: Some(1.0), ..OutputConfig::default() }
        );
        let error = parse("[output.x]\nmode = 'fast'\n").unwrap_err().to_string();
        assert!(error.contains("not a mode"), "{error}");
        assert!(parse("[output.x]\nrotate = 90\n").is_ok(), "a newer Jelly's key");
    }

    #[test]
    fn colors_are_read_or_refused() {
        let config = |text: &str| Config::parse(text, names);
        assert_eq!(config("accent = '#01Ff80'").unwrap().accent, [1, 255, 128]);
        for wrong in ["red", "#12345", "#12345g", "#é234", "ffffff"] {
            assert!(config(&format!("accent = '{wrong}'")).is_err(), "{wrong}");
        }
    }

    #[test]
    fn mistakes_name_the_line() {
        // A key it does not know is named, not refused: it may be a newer Jelly's.
        assert_eq!(parse("\ngapp = 3").unwrap().unknown, ["gapp"]);
        for (text, line, word) in [
            ("[keys]\n\n\"Super+Nope\" = \"close\"", 3, "Nope"),
            ("[keys]\n\"Super+A\" = \"focus sideways\"", 2, "focus sideways"),
            ("[keys]\n\"Hyper+A\" = \"close\"", 2, "Hyper"),
            ("[keys]\n\"A\" = \"close\"", 2, "modifier"),
            ("[keys]\n\"Super+A\" = \"workspace 0\"", 2, "workspace 0"),
            ("look = \"shiny\"", 1, "shiny"),
            ("tone = \"grey\"", 1, "grey"),
            ("gap = ", 1, ""),
        ] {
            let error = parse(text).unwrap_err().to_string();
            assert!(error.contains(&format!("line {line}")), "{text:?}: {error}");
            assert!(error.contains(word), "{text:?}: {error}");
        }
    }

    #[test]
    fn values_are_clamped() {
        let config = parse("gap = 100000\njelly = -3.0").unwrap();
        assert_eq!((config.gap, config.jelly), (64, 0.0));
        assert_eq!(parse("gap = -1\njelly = nan").unwrap().gap, 0);
        assert_eq!(parse("jelly = nan").unwrap().jelly, 1.0);
        // Keys from a newer Jelly cost nothing else, and are named.
        let config =
            parse("gap = 4\nsparkle = true\n[future]\nx = 1\n[keyboard]\nnew = 1").unwrap();
        assert_eq!((config.gap, config.unknown), (4, vec!["future".into(), "sparkle".into()]));
        // A key a newer shell wrote under [ui] costs nothing else.
        let config = parse("[ui]\ncards = \"frosted\"\nfrom_the_future = 1").unwrap();
        assert_eq!(config.ui.cards, Cards::Frosted);
        assert_eq!(config.ui.clear(), 0.6, "an old Frosted is a mid value");
        assert_eq!(parse("").unwrap().ui.clear(), 0.0, "solid by default");
        let config = parse("[ui]\ncards = \"frosted\"\ncard_clear = 0.0").unwrap();
        assert_eq!(config.ui.clear(), 0.0, "the slider wins over an old key");
        assert_eq!(parse("[ui]\ncard_clear = 9.0").unwrap().ui.clear(), 1.0);
        let config = parse("[keyboard]\nrepeat_rate = 0\nrepeat_delay = 1").unwrap();
        assert_eq!((config.keyboard.repeat_rate, config.keyboard.repeat_delay), (1, 100));
        let goo =
            parse("[goo]\nstagger = 35\ndamping = nan\nresponse = 0\nshake = -1").unwrap().goo;
        assert_eq!((goo.stagger, goo.damping, goo.response, goo.shake), (0.5, 0.72, 0.05, 0.0));
    }

    #[test]
    fn hints_follow_rebinding() {
        let config = parse("").unwrap();
        let hints = config.hints(&[Action::Deck, Action::Dismiss]);
        assert_eq!(hints[0], ("Super+S".to_string(), "deck"));
        assert_eq!(hints[1], ("Super+Esc".to_string(), "put away"));
        let text = "[keys]\n\"Super+Escape\" = \"none\"\n\"super+d\" = \"dismiss\"";
        let hints = parse(text).unwrap().hints(&[Action::Dismiss]);
        assert_eq!(hints, vec![("Super+D".to_string(), "put away")]);
        let none = parse("[keys]\n\"Super+Escape\" = \"none\"").unwrap();
        assert!(none.hints(&[Action::Dismiss]).is_empty());
    }

    #[test]
    fn the_list_names_the_easiest_keys() {
        let find = |config: &str, what: &str| {
            let list = parse(config).unwrap().key_list();
            list.into_iter().find(|(_, w)| *w == what).map(|(keys, _)| keys)
        };
        assert_eq!(find("", "close the window").unwrap(), "Super+W");
        assert_eq!(find("", "apps").unwrap(), "Super+D");
        assert_eq!(find("", "focus").unwrap(), "Super+H J K L");
        assert_eq!(find("", "screenshot").unwrap(), "Print");
        assert_eq!(find("[keys]\n\"Super+Tab\" = \"none\"", "next workspace"), None);
        let moved =
            "[keys]\n\"Super+H\" = \"none\"\n\"Super+Left\" = \"none\"\n\"Alt+A\" = \"focus left\"";
        assert_eq!(find(moved, "focus").unwrap(), "Alt+A Super+J Super+K Super+L");
    }

    #[test]
    fn every_action_has_a_default_key() {
        let config = parse("").unwrap();
        let dirs = [Direction::Left, Direction::Right, Direction::Up, Direction::Down];
        let mut wanted = vec![
            Action::FocusLayer,
            Action::FocusNext,
            Action::WorkspaceNext,
            Action::TurnSplit,
            Action::Power,
            Action::ResizeMode,
            Action::Keys,
            Action::Close,
            Action::Fullscreen,
            Action::Float,
            Action::Deck,
            Action::DeckMove,
            Action::StackNext,
            Action::StackPrev,
            Action::StackInto,
            Action::StackOut,
            Action::Dismiss,
            Action::Terminal,
            Action::Launcher,
            Action::Screenshot,
            Action::ScreenshotArea,
            Action::ScreenshotWindow,
            Action::Lock,
        ];
        for dir in dirs {
            wanted.extend([Action::Focus(dir), Action::Move(dir), Action::Resize(dir)]);
        }
        for n in 1..=10 {
            wanted.extend([Action::Workspace(n), Action::SendToWorkspace(n)]);
        }
        for action in wanted {
            assert!(
                !config.hints(std::slice::from_ref(&action)).is_empty(),
                "{action:?} has no key"
            );
        }
    }

    #[test]
    fn no_default_key_is_used_twice() {
        assert_eq!(parse("").unwrap().keys.len(), DEFAULT_KEYS.lines().count());
    }

    #[test]
    fn games_and_named_apps_float() {
        let config = parse("float = ['Foo*', 'a*b*c']").unwrap();
        let ids = ["foobar", "FOO", "steam_app_1234", "Game.exe", "gamescope", "float-me", "abxbc"];
        for id in ids.into_iter().chain([
            "xdg-desktop-portal-gtk",
            "pavucontrol",
            "zenity",
            "jelly-files",
            "jelly-reel",
            "jelly-files-picker",
            "Emulator",
        ]) {
            assert!(config.floats(id, "x"), "{id}");
        }
        for id in ["", "alacritty", "barfoo", "steam", "game.exe.log", "abx", "ac", "firefox"] {
            assert!(!config.floats(id, "Mozilla Firefox"), "{id}");
        }
        assert!(config.floats("zen", "Picture-in-Picture"));
        assert!(config.floats("gimp", "Save As"));
        assert!(config.floats("anything", "foo window"), "the user's names count for titles too");
        assert!(!config.floats("zen", ""));
    }

    #[test]
    fn actions_survive_text() {
        for line in DEFAULT_KEYS.lines() {
            let text = line.split_once('=').unwrap().1.trim();
            assert_eq!(text.parse::<Action>().unwrap().to_string(), text);
        }
    }

    #[test]
    fn restart_is_an_action_of_its_own() {
        assert_eq!("restart".parse::<Action>(), Ok(Action::Restart));
        assert_eq!(Action::Restart.to_string(), "restart");
        assert_eq!("reload-shell".parse::<Action>(), Ok(Action::ReloadShell));
        assert_eq!(Action::ReloadShell.to_string(), "reload-shell");
    }
}
