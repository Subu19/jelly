//! What `jelly msg` and the compositor say to each other: one JSON value per
//! line, one reply per request.

use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::desktop::{Action, Adjust};
use crate::outputs::{ModeInfo, OutputConfig, Transform};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Action(Action),
    /// Events follow on this connection, one per line, instead of replies.
    Subscribe,
    FocusWindow(u64),
    /// From the shell: the knobs of the open panel, thumbs of sliders and
    /// switches, the chosen part of a choice and buttons, as
    /// `[x, y, w, h, kind]` from the panel's corner; kind 0 is a thumb, 1 a
    /// held thumb, 2 a clear selection or button, 3 a pressed button, 6 a
    /// live lens (6.4 one barely there, see [`live_shown`]). The compositor
    /// makes them glass.
    Knobs(Vec<[f32; 5]>),
    /// From the shell: the glass on the controls of its window `app` (an app
    /// id), as `[x, y, w, h]` from the window's corner: its floats, and the
    /// lenses of those touched or in motion; empty when none show. Only sent
    /// when [`State::lenses`] says the compositor draws them.
    Lenses {
        app: String,
        lenses: Vec<[f32; 4]>,
        /// How much of each shows, 0 to 1, as it fades in and out with the
        /// control's drawn look; missing (an older shell) is fully.
        #[serde(default)]
        shown: Vec<f32>,
        /// Corner radius of each in layout pixels; missing or negative is a
        /// capsule. Read where [`State::floats`] says so.
        #[serde(default)]
        radius: Vec<f32>,
        /// 0 is Control glass, 1 Panel glass; missing is Control.
        #[serde(default)]
        material: Vec<u8>,
        /// Light where each was pressed, 0 to 1; missing is none.
        #[serde(default)]
        glow: Vec<f32>,
        /// Each one's highlights turned, in radians; missing is none.
        #[serde(default)]
        tilt: Vec<f32>,
        /// How far a hand holding each one has drawn it, in layout pixels
        /// `[x, y]`: a second drop follows the hand, fused to it; missing is
        /// none.
        #[serde(default)]
        pull: Vec<[f32; 2]>,
        /// Where the button this window's closing popover came out of lies
        /// now, `[x, y, w, h]`: the popover's glass goes back into that;
        /// missing is where it was when it opened.
        #[serde(default)]
        home: Option<[f32; 4]>,
    },
    /// What plays now, bass to treble, 0 to 1: the master dances to it.
    Beat([f32; 4]),
    /// From the shell: something ended or went into the island in use, whose
    /// glass wobbles once.
    Nudge,
    /// From the shell: who holds the screens on (D-Bus apps, the portal, a
    /// video in full screen). Sent again now and then; an old list is dropped
    /// so a dead shell cannot keep the screens on for ever.
    KeepAwake(Vec<String>),
    Windows,
    Outputs,
    Perf,
    Version,
    /// Saves a picture of the focused monitor. The file appears when done.
    Screenshot(PathBuf),
    /// A part of a monitor as it is drawn now, in its logical pixels: x, y,
    /// width, height. Goes to the pictures and the clipboard.
    ScreenshotPart {
        monitor: String,
        part: [i32; 4],
    },
    /// Connects (`Some`, with its size) or disconnects a pretend monitor.
    /// Only works in test runs.
    Monitor {
        name: String,
        size: Option<(i32, i32)>,
    },
    /// Presses a key as if on the keyboard. Only works in test runs.
    Key {
        code: u32,
        pressed: bool,
    },
    /// Moves the pointer. Only works in test runs, like the next three.
    Pointer {
        x: f64,
        y: f64,
    },
    Button {
        code: u32,
        pressed: bool,
    },
    /// Three fingers move on the touchpad, until `SwipeEnd`. `ms` is how
    /// long the move took, for how fast the fingers go.
    Swipe {
        dx: f64,
        dy: f64,
        #[serde(default)]
        ms: u64,
    },
    /// The fingers lift `ms` after their last move, or the touchpad gives up
    /// on them (`cancelled`).
    SwipeEnd {
        #[serde(default)]
        cancelled: bool,
        #[serde(default)]
        ms: u64,
    },
    /// Three or more fingers pinched to this scale and let go.
    Pinch(f64),
    /// Lets milliseconds pass for everything that moves. Only works in test
    /// runs.
    Step(u64),
    /// From the shell: where the active workspace sits in the pill of a
    /// monitor, from its left edge, in layout pixels. `None`: nowhere.
    Selector {
        monitor: String,
        at: Option<(f32, f32)>,
    },
    /// Splits this many test drops out of the island, or takes them back
    /// with 0. A place to feel and tune the goo.
    Goo(u32),
    /// Sets monitors this way for a while, by the keys of `[output]`, without
    /// touching the config. The compositor asks on every monitor whether to
    /// keep them, and puts everything back unless `KeepOutputs` or Enter
    /// comes in time.
    TryOutputs(BTreeMap<String, OutputConfig>),
    KeepOutputs,
    RevertOutputs,
    /// Closes (`true`) or opens the laptop's lid. Only works in test runs.
    Lid(bool),
    /// From the shell's screen sharing portal: streams a monitor or a window
    /// to PipeWire. The reply, [`Reply::Cast`], comes once the stream is
    /// there; it ends when this connection closes, and the compositor closes
    /// the connection when what it shows is gone.
    Cast {
        target: CastTarget,
        /// The pointer is drawn into the picture.
        cursor: bool,
    },
    /// Small pictures of every monitor and window, this wide, for the screen
    /// sharing chooser: written a moment later as PNG files into
    /// [`thumbnail_dir`], named `m-MONITOR.png` and `w-ID.png`.
    Thumbnails(u32),
    /// From the shell's input capture portal: when the pointer crosses one
    /// of these, keys and pointer go to the capturing app (Deskflow) instead
    /// of the desktop, until `CaptureRelease`. Empty: nothing captures.
    Capture(Vec<Barrier>),
    /// Gives keys and pointer back to the desktop, the pointer put here if
    /// the app says where.
    CaptureRelease(Option<[f64; 2]>),
    /// Input as if from a device, `ms` into the test, through the same
    /// "off while typing" as libinput's: a key from any keyboard, or from a
    /// touchpad (`touchpad`) or a mouse. Only works in test runs.
    Device {
        ms: u64,
        touchpad: bool,
        input: DeviceInput,
    },
}

/// A line on the edge of a monitor, in layout pixels, that starts input
/// capture when the pointer crosses it. Either flat or upright.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Barrier {
    pub id: u32,
    /// `[x1, y1, x2, y2]`.
    pub line: [i32; 4],
}

impl Barrier {
    /// Where the pointer going from `from` to `to` goes through it, if it
    /// does. Upright ones are crossed when x passes from one side to the
    /// other: `x < at` to `x >= at`, or back, since the pointer stays in
    /// `0..width` on a monitor `width` wide.
    pub fn crossed(&self, from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
        let [x1, y1, x2, y2] = self.line.map(f64::from);
        let (axis, at, span) = match () {
            _ if x1 == x2 => (0, x1, (y1.min(y2), y1.max(y2))),
            _ if y1 == y2 => (1, y1, (x1.min(x2), x1.max(x2))),
            _ => return None,
        };
        let other = 1 - axis;
        let side = |p: [f64; 2]| p[axis] < at;
        if side(from) == side(to) {
            return None;
        }
        let part = (at - from[axis]) / (to[axis] - from[axis]);
        let along = from[other] + (to[other] - from[other]) * part;
        if along < span.0 || along > span.1 {
            return None;
        }
        let mut point = [0.0; 2];
        (point[axis], point[other]) = (at, along);
        Some(point)
    }

    /// Lies on an outer edge of one of the monitors, `[x, y, w, h]`, as the
    /// portal asks: flat or upright, on the edge, no longer than it.
    pub fn fits(&self, zones: &[[i32; 4]]) -> bool {
        let [x1, y1, x2, y2] = self.line;
        zones.iter().any(|&[x, y, w, h]| {
            let within =
                |a: i32, b: i32, from: i32, len: i32| a.min(b) >= from && a.max(b) <= from + len;
            let upright = x1 == x2 && (x1 == x || x1 == x + w) && within(y1, y2, y, h);
            let flat = y1 == y2 && (y1 == y || y1 == y + h) && within(x1, x2, x, w);
            upright || flat
        })
    }
}

/// What a screen share shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CastTarget {
    Monitor(String),
    Window(u64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Ok,
    Error(String),
    Windows(Vec<WindowInfo>),
    Outputs(Vec<OutputInfo>),
    Perf(PerfInfo),
    Version(String),
    Cast(CastInfo),
}

/// A screen share that streams now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CastInfo {
    /// The PipeWire node to connect to.
    pub node: u32,
    /// In logical pixels.
    pub size: [i32; 2],
    /// Where a monitor sits in the layout; windows have none.
    pub position: Option<[i32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub focused: bool,
    /// It asked for attention and has not been looked at since.
    pub urgent: bool,
    /// `tile`, `float`, `card`, `edge`, `fullscreen` or `hidden`.
    pub role: String,
    /// Where it is on screen: x, y, width, height.
    pub rect: Option<[i32; 4]>,
    /// The size the app has drawn itself at.
    pub size: [i32; 2],
    /// How often the app was told to draw.
    pub frames: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub focused: bool,
    pub workspace: u8,
    pub rect: [i32; 4],
    /// Not turned off because nobody is there.
    pub on: bool,
    /// In thousandths of a hertz.
    pub refresh: i32,
    /// A fullscreen window that rests may go straight to the display.
    #[serde(default)]
    pub covered: bool,
    /// Glass on it is drawn at its best right now.
    #[serde(default)]
    pub full_glass: bool,
    #[serde(flatten)]
    pub details: MonitorDetails,
}

/// What a monitor is and how it is set, for the display settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorDetails {
    /// From the monitor itself; empty when it does not say.
    pub make: String,
    pub model: String,
    pub serial: String,
    /// Width and height of the picture in millimetres, 0 when unknown.
    pub size_mm: [i32; 2],
    pub modes: Vec<ModeInfo>,
    pub mode: Option<ModeInfo>,
    pub scale: f64,
    pub transform: Transform,
    /// The top left corner, in logical pixels.
    pub position: [i32; 2],
    /// Its refresh rate can follow a fullscreen app.
    pub vrr_supported: bool,
    /// And it is allowed to.
    pub vrr: bool,
    pub enabled: bool,
    /// The laptop's own panel.
    pub builtin: bool,
    /// The one the bar and island are meant for, when only one has them.
    pub primary: bool,
}

/// The sort of thing a drag carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Carried {
    Files,
    Picture,
    Text,
    /// A window of the desktop itself.
    Window,
    Other,
}

impl Carried {
    /// By the types it is offered as. A password manager's text is `Other`:
    /// nothing offers it a place.
    pub fn of(kinds: &[String]) -> Carried {
        let has = |start: &str| kinds.iter().any(|kind| kind.starts_with(start));
        match () {
            _ if has("x-kde-passwordManagerHint") => Carried::Other,
            // Browsers offer the address of a picture or a link as files too.
            _ if picture_in(kinds).is_some() => Carried::Picture,
            _ if has("text/x-moz-url") => Carried::Text,
            _ if has("text/uri-list") => Carried::Files,
            _ if has("text/") || has("UTF8_STRING") => Carried::Text,
            _ => Carried::Other,
        }
    }
}

/// What the shell shows and does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    State(State),
    Open(Panel),
    /// Opens the Files window, or brings the open one forward.
    Files,
    Adjust(Adjust),
    /// An app's drag began, and what sort of thing it carries: no more is
    /// told until it comes over something of the shell's. `None`: it ended.
    Dragging(Option<Carried>),
    /// The place in the island a dragged picture or text is over, by the name
    /// of its part; files are told of by the drag itself.
    Over(Option<String>),
    /// The place in the island the next `Caught` was let go on. That one is
    /// told of once it was read, when another drag may be under way.
    CaughtOn(String),
    /// A picture or text let go over the island: now this file. `None`: its
    /// app did not give it.
    Caught(Option<PathBuf>),
    /// Where the screenshot that is told of next was saved.
    PictureAt(PathBuf),
    /// A screenshot is in the pictures and the clipboard.
    PictureSaved,
    /// A screenshot did not get to both: why, in a few words for the user.
    PictureFailed(String),
    /// Caps Lock went on or off.
    CapsLock(bool),
    /// The focused monitor was pictured for the screenshot tool: show it,
    /// frozen, from this file.
    Frozen(PathBuf),
    /// Monitor settings that were tried are kept (`true`) or were put back.
    OutputsKept(bool),
    /// Something Jelly itself has to say, for the island: a title and a body.
    Notice(String, String),
    /// Input capture began (`Some`) or ended.
    Capture(Option<Captured>),
}

/// Input capture began: at this barrier, the pointer here, counted so.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Captured {
    pub barrier: u32,
    pub at: [f64; 2],
    pub activation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Panel {
    Launcher,
    Power,
    Clipboard,
    Emoji,
    Notices,
    Wifi,
    Bluetooth,
    Sound,
    /// The shell opens it by itself: no key of the compositor's does.
    Nearby,
    /// A window of the shell's, not a panel: nothing waits for a panel.
    Settings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub monitors: Vec<MonitorState>,
    pub windows: Vec<WindowName>,
    /// Cards in the deck.
    pub deck: usize,
    pub accent: [u8; 3],
    /// Missing from an older compositor, which means dark.
    #[serde(default)]
    pub tone: crate::config::Tone,
    pub terminal: String,
    /// Missing from an older compositor.
    #[serde(default)]
    pub look: Option<crate::config::Look>,
    /// The compositor draws [`Request::Lenses`] and lens knobs: the look
    /// bends light. Missing from an older compositor, which means no.
    #[serde(default)]
    pub lenses: bool,
    /// The compositor lays Panel glass behind the popovers of the shell's
    /// windows. Missing from an older compositor, which means no: popovers
    /// then carry a solid fill.
    #[serde(default)]
    pub popovers: bool,
    /// The compositor pours a menu out of its button when the menu's popup
    /// covers that button. Missing from an older one: menus hang under.
    #[serde(default)]
    pub pours: bool,
    /// The compositor reads the radius and material of each lens, and keeps
    /// enough of them for a window's floats. Missing from an older one: the
    /// shell floats nothing new.
    #[serde(default)]
    pub floats: bool,
    /// The compositor tells which place in the island a picture or text of an
    /// app is let go on. Missing from an older one: it is only held.
    #[serde(default)]
    pub places: bool,
    /// The visualizer is off: the master in the middle does not move to sound.
    #[serde(default)]
    pub still: bool,
    /// Nothing can be seen: the screens are off, or locked.
    #[serde(default)]
    pub unseen: bool,
    /// The user's type, space, font and motion. Missing from an older
    /// compositor, which means Jelly's own.
    #[serde(default)]
    pub ui: crate::config::Ui,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MonitorState {
    pub name: String,
    pub focused: bool,
    pub workspace: u8,
    /// By a fullscreen window.
    pub covered: bool,
    /// Those with windows, and the one on screen.
    pub workspaces: Vec<u8>,
    /// The master is down in the middle: what opens here grows out of it.
    #[serde(default)]
    pub bare: bool,
    /// Wide, in logical pixels: where beside the pill is.
    #[serde(default)]
    pub width: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(flatten)]
    pub details: MonitorDetails,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowName {
    pub id: u64,
    pub app_id: String,
    pub title: String,
    /// The process that drew it: whose sound is whose. Every X11 window
    /// has the X11 bridge's. Missing from an older compositor.
    #[serde(default)]
    pub pid: Option<u32>,
    /// On a workspace on screen and not under a fullscreen window: what in
    /// it can be seen. Missing from an older compositor, which means it
    /// may be: take it as shown.
    #[serde(default)]
    pub shown: Option<bool>,
    /// The room its screen leaves above and below it, for the shell's own
    /// windows: where a menu has room to open. Missing from an older
    /// compositor, and for other apps' windows: menus open down.
    #[serde(default)]
    pub room: Option<[f32; 2]>,
}

impl WindowName {
    /// Whether it can be seen, as far as the compositor says.
    pub fn seen(&self) -> bool {
        self.shown != Some(false)
    }
}

/// Where the compositor of a Wayland display listens.
pub fn socket_path(display: &std::ffi::OsStr) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join(format!("jelly-{}.sock", display.to_string_lossy())))
}

/// Where apps that may take input (`capture`) or send it through the portal
/// connect, by libei. Only the shell is let in; it hands the connection on.
pub fn eis_path(display: &std::ffi::OsStr, capture: bool) -> Option<PathBuf> {
    let kind = if capture { "capture.eis" } else { "control.eis" };
    socket_path(display).map(|path| path.with_extension(kind))
}

/// Where the pictures for the screen sharing chooser go.
pub fn thumbnail_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join("jelly-thumbnails"))
}

/// Surfaces of the shell are named after what they are. The pill of a
/// monitor has the monitor's name behind it.
pub const PILL: &str = "jelly-pill:";
/// Left of the bar, and right of it, beside the pill.
pub const WORKSPACES: &str = "jelly-workspaces:";
pub const STATUS: &str = "jelly-status:";
/// Apps in the background: their own drop, left of the status icons.
pub const TRAY: &str = "jelly-tray:";
/// The clock on the master in the middle of an empty workspace.
pub const CENTRE: &str = "jelly-centre:";
/// A second activity, in a round drop beside the pill.
pub const BUBBLE: &str = "jelly-bubble:";
pub const PANEL: &str = "jelly-panel";
/// The type to ask for a dragged picture in, the best first, and what its
/// file ends in.
pub fn picture_in(kinds: &[String]) -> Option<(&str, &'static str)> {
    const ENDS: [(&str, &str); 7] = [
        ("png", "png"),
        ("jpeg", "jpg"),
        ("jpg", "jpg"),
        ("webp", "webp"),
        ("avif", "avif"),
        ("gif", "gif"),
        ("bmp", "bmp"),
    ];
    let named = |kind: &str, end: &str| {
        let kind = kind.to_ascii_lowercase();
        // Chromium gives the file itself, by its name.
        let file = kind.strip_prefix("application/octet-stream;name=");
        let file = file.and_then(|name| name.trim_matches('"').rsplit_once('.'));
        kind.strip_prefix("image/") == Some(end) || file.is_some_and(|(_, has)| has == end)
    };
    ENDS.iter().find_map(|(end, file)| {
        kinds.iter().find(|kind| named(kind, end)).map(|kind| (kind.as_str(), *file))
    })
}

/// Where the shelf keeps pictures and texts, in the state folder.
pub const SHELF: &str = "jelly/held";
pub const DROP: &str = "jelly-drop";
/// The screenshot tool: the frozen screen, and the glass toolbar over it.
pub const SHOT: &str = "jelly-shot:";
pub const TOOLS: &str = "jelly-tools:";

/// The monitor a piece of the bar belongs to, from its name.
pub fn monitor_of(namespace: &str) -> Option<&str> {
    [PILL, WORKSPACES, STATUS, TRAY, CENTRE, BUBBLE, SHOT, TOOLS]
        .iter()
        .find_map(|prefix| namespace.strip_prefix(prefix))
}

/// Whether a surface is one of the small pieces beside the pill.
pub fn is_beside(namespace: &str) -> bool {
    [WORKSPACES, STATUS, TRAY, BUBBLE, TOOLS].iter().any(|prefix| namespace.starts_with(prefix))
}

/// Counters since the start, and times over the last few hundred frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PerfInfo {
    /// Frames that changed something on screen.
    pub frames: u64,
    /// Frames that came later than the next refresh while drawing nonstop.
    pub missed: u64,
    /// Times the whole layout was redone.
    #[serde(default)]
    pub refreshes: u64,
    /// Those of them that came while something of Jelly's own moved. The
    /// rest came while only apps drew, under the best glass.
    #[serde(default)]
    pub missed_moving: u64,
    /// Times Jelly itself heard of a new frame late: it was busy, or the
    /// machine gave it no time. No glass is to blame for these.
    #[serde(default)]
    pub stalls: u64,
    /// Frames the display read straight from a fullscreen app's picture,
    /// with nothing drawn by Jelly.
    #[serde(default)]
    pub scanout_frames: u64,
    pub cpu_ms_p50: f32,
    pub cpu_ms_p95: f32,
    pub gpu_ms_p50: f32,
    pub gpu_ms_p95: f32,
    /// Something is in motion right now.
    pub moving: bool,
    /// All workspaces are shown.
    pub overview: bool,
    pub locked: bool,
}

/// What [`Request::Device`] sends.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum DeviceInput {
    Key { code: u32, pressed: bool },
    Motion { dx: f64, dy: f64 },
    Button { code: u32, pressed: bool },
    Scroll(f64),
}

/// A live lens knob's kind for one that shows `shown` (0 to 1): 6 when
/// fully, up to 6.4 as it fades, so it still rounds to 6.
pub fn live_kind(shown: f32) -> f32 {
    6.0 + 0.4 * (1.0 - shown.clamp(0.0, 1.0))
}

/// How much a live lens knob of `kind` shows: [`live_kind`] undone.
pub fn live_shown(kind: f32) -> f32 {
    (1.0 - (kind - 6.0) / 0.4).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn barriers_catch_the_pointer_leaving_an_edge() {
        // The right edge of a 1920 by 1080 monitor.
        let right = Barrier { id: 1, line: [1920, 0, 1920, 1079] };
        assert_eq!(right.crossed([1919.0, 500.0], [1924.0, 510.0]), Some([1920.0, 502.0]));
        assert_eq!(right.crossed([1900.0, 500.0], [1919.5, 500.0]), None, "not there yet");
        assert_eq!(right.crossed([1919.0, 1079.0], [1925.0, 1200.0]), None, "past its end");
        // The left edge: the pointer sits at 0 and pushes out.
        let left = Barrier { id: 2, line: [0, 0, 0, 1079] };
        assert_eq!(left.crossed([0.0, 40.0], [-3.0, 40.0]), Some([0.0, 40.0]));
        assert_eq!(left.crossed([0.0, 40.0], [3.0, 40.0]), None, "moving in");
        // The top edge, either way round.
        let top = Barrier { id: 3, line: [1919, 0, 0, 0] };
        assert_eq!(top.crossed([100.0, 0.0], [100.0, -1.0]), Some([100.0, 0.0]));
        // Slanted lines are no barriers.
        assert_eq!(Barrier { id: 4, line: [0, 0, 5, 5] }.crossed([0.0, 3.0], [9.0, 3.0]), None);
    }

    #[test]
    fn barriers_must_lie_on_an_edge() {
        let zones = [[0, 0, 1920, 1080], [1920, 0, 2560, 1440]];
        let fits = |line| Barrier { id: 0, line }.fits(&zones);
        assert!(fits([0, 0, 0, 1079]));
        assert!(fits([4480, 0, 4480, 1440]));
        assert!(fits([1920, 1440, 4480, 1440]), "bottom of the second");
        assert!(!fits([100, 0, 100, 1079]), "inside a monitor");
        assert!(!fits([0, 0, 0, 1300]), "longer than the edge");
        assert!(!fits([0, 0, 10, 10]), "slanted");
    }

    #[test]
    fn bar_pieces_name_their_monitor() {
        assert_eq!(monitor_of("jelly-pill:eDP-1"), Some("eDP-1"));
        assert_eq!(monitor_of("jelly-workspaces:HDMI-A-1"), Some("HDMI-A-1"));
        assert_eq!(monitor_of("jelly-status:eDP-1"), Some("eDP-1"));
        assert_eq!(monitor_of("jelly-panel"), None);
        assert!(is_beside("jelly-status:x") && !is_beside("jelly-pill:x"));
        // A second activity floats beside the pill as a round drop.
        assert!(is_beside("jelly-bubble:eDP-1"));
        assert_eq!(monitor_of("jelly-bubble:eDP-1"), Some("eDP-1"));
        // The screenshot tool: the frozen screen on its monitor, and its
        // glass toolbar, which buds like the pieces beside the pill.
        assert_eq!(monitor_of("jelly-shot:eDP-1"), Some("eDP-1"));
        assert!(is_beside("jelly-tools:eDP-1") && !is_beside("jelly-shot:eDP-1"));
        assert_eq!(monitor_of("jelly-tools:eDP-1"), Some("eDP-1"));
    }
    use crate::dwindle::Direction;

    #[test]
    fn messages_round_trip_as_one_line() {
        let requests = [
            Request::Action(Action::Focus(Direction::Left)),
            Request::Action(Action::Spawn("echo 'a\nb'".into())),
            Request::Windows,
            Request::Key { code: 30, pressed: true },
            Request::ScreenshotPart { monitor: "eDP-1".into(), part: [10, 20, 300, 200] },
            Request::Cast { target: CastTarget::Monitor("eDP-1".into()), cursor: true },
            Request::Cast { target: CastTarget::Window(7), cursor: false },
            Request::Thumbnails(256),
        ];
        for request in requests {
            let line = serde_json::to_string(&request).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
        }
        for reply in [
            Reply::Error("no \"such\" thing".into()),
            Reply::Cast(CastInfo { node: 42, size: [1920, 1080], position: Some([0, 0]) }),
        ] {
            let line = serde_json::to_string(&reply).unwrap();
            assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        }
        assert!(serde_json::from_str::<Request>("{\"Action\":\"fly\"}").is_err());
        for event in [
            Event::Frozen("/run/user/1000/jelly-frozen.png".into()),
            Event::PictureFailed("copied, but not saved: permission denied".into()),
        ] {
            let line = serde_json::to_string(&event).unwrap();
            assert_eq!(serde_json::from_str::<Event>(&line).unwrap(), event);
        }
    }

    #[test]
    fn a_state_without_a_tone_is_dark() {
        let old = r#"{"monitors":[],"windows":[],"deck":0,"accent":[1,2,3],"terminal":"foot"}"#;
        let state: State = serde_json::from_str(old).unwrap();
        assert_eq!(state.tone, crate::config::Tone::Dark);
        assert_eq!(state.ui, crate::config::Ui::default(), "Jelly's own type and motion");
        let light = State { tone: crate::config::Tone::Light, ..state };
        let line = serde_json::to_string(&light).unwrap();
        assert!(line.contains(r#""tone":"light""#), "{line}");
    }

    #[test]
    fn a_live_knob_says_how_much_it_shows_and_stays_a_kind_6() {
        assert_eq!(live_shown(6.0), 1.0, "an older shell's: fully");
        assert!((live_shown(live_kind(0.3)) - 0.3).abs() < 1e-5);
        assert_eq!(live_kind(0.0).round(), 6.0);
    }

    #[test]
    fn a_drag_is_told_by_its_types() {
        let of = |kinds: &[&str]| {
            Carried::of(&kinds.iter().map(|kind| kind.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(of(&["text/uri-list", "text/plain"]), Carried::Files);
        let web = ["text/x-moz-url", "text/uri-list", "text/html", "image/png"];
        assert_eq!((of(&web), of(&web[..3])), (Carried::Picture, Carried::Text));
        let file = |name: &str| format!("application/octet-stream;name=\"{name}\"");
        let chromium = |name| of(&["text/x-moz-url", "text/plain", &file(name)]);
        assert_eq!(chromium("a.b.PNG"), Carried::Picture);
        assert_eq!(chromium("notes.pdf"), Carried::Text);
        let both = [file("cat.jpeg"), "image/png".to_string()];
        assert_eq!(picture_in(&both), Some(("image/png", "png")));
        assert_eq!(picture_in(&both[..1]), Some((both[0].as_str(), "jpg")));
        assert_eq!(of(&["UTF8_STRING"]), Carried::Text);
        assert_eq!(of(&["text/plain", "x-kde-passwordManagerHint"]), Carried::Other);
        assert_eq!(of(&["application/x-tab"]), Carried::Other);
    }
}
