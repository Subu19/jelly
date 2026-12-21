//! Notifications from apps: the D-Bus server, what a notice is, and where
//! each one is (on screen, in the list, or gone) with what the app is told.
//!
//! A notice the app sent stays open while it is on screen or in the list:
//! leaving the screen is not closing it, so a click in the list can still
//! do what the app offered. It is closed once, when it leaves both.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use zbus::{
    blocking::{Connection, connection::Builder},
    fdo::RequestNameFlags,
    interface,
    zvariant::Value,
};

use crate::{
    apps::AppEntry,
    link::{News, Teller},
};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// On screen at once.
pub const SHOWN: usize = 3;
/// In the list.
pub const KEPT: usize = 50;
/// How long a notice stays on screen when the app leaves it to us.
const STAYS: Duration = Duration::from_secs(6);
/// The largest picture an app may send, across.
const LARGEST: i32 = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    /// Goes to the list without interrupting.
    Low,
    #[default]
    Normal,
    /// Stays until dealt with, also while the user does not want to be disturbed.
    Critical,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    /// A themed name; the installed apps turn it into a file, or nothing.
    Name(String),
    File(PathBuf),
    /// The app's own picture, as a PNG.
    Pixels(Arc<gpui::Image>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// What can be done about it: a name for the app and one for people.
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// How long it stays on screen. `None`: until it is dealt with.
    pub stays: Option<Duration>,
    /// Never kept in the list.
    pub transient: bool,
    /// Stays after one of its actions.
    pub resident: bool,
    /// From 0 to 100.
    pub progress: Option<u8>,
    pub category: String,
    /// The app's desktop file, without `.desktop`.
    pub desktop: String,
    pub icon: Option<Icon>,
    /// Which arrival this copy is, so an old timer does not end a newer one.
    pub turn: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Closed {
    TimedOut = 1,
    Dismissed = 2,
    Asked = 3,
}

/// What an app hears about its notice: an action, then whether it closed.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    pub id: u32,
    pub action: Option<String>,
    pub closed: Option<Closed>,
}

impl Told {
    fn closed(id: u32, closed: Closed) -> Told {
        Told { id, action: None, closed: Some(closed) }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Added {
    /// The pill grows to show it.
    pub peek: bool,
    /// Leaves the screen after this, unless a newer copy came: see `expire`.
    pub timer: Option<(Duration, u64)>,
    pub told: Vec<Told>,
}

/// Every open notice.
#[derive(Default)]
pub struct Shelf {
    /// On screen, the newest first.
    pub shown: Vec<Notice>,
    /// The list, the newest first. Also has the ones on screen, unless
    /// they are transient.
    pub past: Vec<Notice>,
    turns: u64,
}

impl Shelf {
    fn open(&self, id: u32) -> bool {
        self.shown.iter().chain(&self.past).any(|notice| notice.id == id)
    }

    fn find(&self, id: u32) -> Option<&Notice> {
        self.shown.iter().chain(&self.past).find(|notice| notice.id == id)
    }

    /// `Expired` if it is in neither place any more.
    fn gone(&self, id: u32) -> Option<Told> {
        (!self.open(id)).then(|| Told::closed(id, Closed::TimedOut))
    }

    /// A new notice, or a newer copy of one with the same number.
    pub fn add(&mut self, mut notice: Notice, quiet: bool) -> Added {
        let mut added = Added::default();
        let id = notice.id;
        self.turns += 1;
        notice.turn = self.turns;
        let on_screen = self.shown.iter().position(|known| known.id == id);
        // Same title: a counter or a bar moved. On screen it changes in
        // place; off screen only a moving bar stays out of the way, as a
        // download would otherwise come back every few seconds.
        let calm = self.find(id).is_some_and(|old| {
            old.title == notice.title && (on_screen.is_some() || notice.progress.is_some())
        });
        let shows =
            notice.urgency == Urgency::Critical || (!quiet && notice.urgency != Urgency::Low);
        if notice.transient {
            self.past.retain(|known| known.id != id);
        } else if let Some(kept) = self.past.iter_mut().find(|known| known.id == id) {
            *kept = notice.clone();
        } else {
            self.past.insert(0, notice.clone());
        }
        let timer = notice.stays.map(|stays| (stays, notice.turn));
        match on_screen {
            // A newer copy of what is on screen changes it in place, and
            // it stays its full time again.
            Some(at) if calm || !shows => {
                self.shown[at] = notice;
                added.timer = timer;
            }
            _ if calm || !shows => {}
            at => {
                if let Some(at) = at {
                    self.shown.remove(at);
                }
                self.shown.insert(0, notice);
                (added.peek, added.timer) = (true, timer);
            }
        }
        added.told.extend(self.gone(id));
        while self.shown.len() > SHOWN {
            // Critical ones give way last; the oldest first.
            let last = self.shown.len() - 1;
            let at = self.shown.iter().rposition(|n| n.urgency != Urgency::Critical);
            let left = self.shown.remove(at.unwrap_or(last)).id;
            added.told.extend(self.gone(left));
        }
        while self.past.len() > KEPT {
            let shown = &self.shown;
            let off = self.past.iter().rposition(|n| !shown.iter().any(|s| s.id == n.id));
            let left = self.past.remove(off.unwrap_or(KEPT)).id;
            added.told.extend(self.gone(left));
        }
        added
    }

    /// Its time on screen is up. It stays in the list.
    pub fn expire(&mut self, id: u32, turn: u64) -> Option<Told> {
        let at = self.shown.iter().position(|n| n.id == id && n.turn == turn)?;
        self.shown.remove(at);
        self.gone(id)
    }

    /// Takes it away from the screen and the list.
    pub fn close(&mut self, id: u32, closed: Closed) -> Option<Told> {
        let open = self.open(id);
        self.shown.retain(|n| n.id != id);
        self.past.retain(|n| n.id != id);
        open.then(|| Told::closed(id, closed))
    }

    /// The user chose one of its actions. Done with it, unless it is resident.
    pub fn act(&mut self, id: u32, key: &str) -> Option<Told> {
        let resident = self.find(id)?.resident;
        let closed = if resident { None } else { self.close(id, Closed::Dismissed)?.closed };
        Some(Told { id, action: Some(key.into()), closed })
    }

    /// A click on the notice itself: its `default` action if it has one.
    pub fn click(&mut self, id: u32) -> Option<Told> {
        let notice = self.find(id)?;
        if notice.actions.iter().any(|(key, _)| key == "default") {
            self.act(id, "default")
        } else {
            self.close(id, Closed::Dismissed)
        }
    }

    /// Empties the list; transient ones on screen stay.
    pub fn clear(&mut self) -> Vec<Told> {
        let ids: Vec<u32> = self.past.iter().map(|n| n.id).collect();
        ids.into_iter().filter_map(|id| self.close(id, Closed::Dismissed)).collect()
    }
}

struct Server {
    tell: Teller,
    next: AtomicU32,
}

/// Text without tags, and without more lines or letters than fit.
fn plain(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        // Only what looks like a tag: `a < b` stays.
        let tag = rest[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match rest[at..].find('>').filter(|_| tag) {
            Some(end) => rest = &rest[at + end + 1..],
            None => {
                out.push('<');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    for (from, to) in
        [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")]
    {
        out = out.replace(from, to);
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    words.join(" ").chars().take(most).collect()
}

/// Apps send numbers and yes-or-no in whatever type they like:
/// `notify-send -h int:transient:1` is as common as a boolean.
fn number(value: &Value) -> Option<i64> {
    match value {
        Value::U8(n) => Some((*n).into()),
        Value::Bool(b) => Some((*b).into()),
        Value::I16(n) => Some((*n).into()),
        Value::U16(n) => Some((*n).into()),
        Value::I32(n) => Some((*n).into()),
        Value::U32(n) => Some((*n).into()),
        Value::I64(n) => Some(*n),
        Value::U64(n) => i64::try_from(*n).ok(),
        Value::Value(inner) => number(inner),
        _ => None,
    }
}

/// A name, a path, or a `file://` address.
fn icon_named(text: &str) -> Option<Icon> {
    let path = text.strip_prefix("file://").unwrap_or(text);
    match path {
        "" => None,
        _ if path.starts_with('/') => Some(Icon::File(path.into())),
        _ => Some(Icon::Name(path.into())),
    }
}

/// `(iiibiiay)`: width, height, bytes a row, alpha, bits, channels, bytes.
/// Comes from any app, so every number is checked before use.
fn pixels(value: &Value) -> Option<Icon> {
    let Value::Structure(image) = value else { return None };
    let [w, h, stride, alpha, bits, channels, Value::Array(data)] = image.fields() else {
        return None;
    };
    let (w, h, stride) = (number(w)?, number(h)?, number(stride)?);
    let (alpha, bits, channels) = (number(alpha)? != 0, number(bits)?, number(channels)?);
    let largest = i64::from(LARGEST);
    if !(1..=largest).contains(&w) || !(1..=largest).contains(&h) || bits != 8 {
        return None;
    }
    if channels != if alpha { 4 } else { 3 } || stride < w * channels {
        return None;
    }
    let bytes = data.inner();
    if (bytes.len() as i64) < (h - 1) * stride + w * channels {
        return None;
    }
    let byte = |at: i64| match bytes[at as usize] {
        Value::U8(b) => Some(b),
        _ => None,
    };
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = y * stride + x * channels;
            for c in 0..3 {
                rgba.push(byte(at + c)?);
            }
            rgba.push(if alpha { byte(at + 3)? } else { 255 });
        }
    }
    rgba_icon(w as u32, h as u32, &rgba)
}

/// A picture from its pixels, as a PNG.
pub fn rgba_icon(w: u32, h: u32, rgba: &[u8]) -> Option<Icon> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut out| out.write_image_data(rgba)).ok()?;
    Some(Icon::Pixels(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png))))
}

/// A notice from what the app sent.
#[allow(clippy::too_many_arguments)]
pub fn notice_from(
    id: u32,
    app_name: &str,
    app_icon: &str,
    summary: &str,
    body: &str,
    actions: &[String],
    hints: &HashMap<String, Value>,
    expire_timeout: i32,
) -> Notice {
    let hint = |name: &str| hints.get(name);
    let text = |name: &str| hint(name).and_then(|v| <&str>::try_from(v).ok()).unwrap_or("");
    let yes = |name: &str| hint(name).and_then(number).is_some_and(|n| n != 0);
    let urgency = match hint("urgency").and_then(number) {
        Some(0) => Urgency::Low,
        Some(2) => Urgency::Critical,
        _ => Urgency::Normal,
    };
    let stays = match expire_timeout {
        // Critical ones wait for the user, whatever the app asked.
        _ if urgency == Urgency::Critical => None,
        0 => None,
        time if time > 0 => Some(Duration::from_millis(time.clamp(1000, 60_000) as u64)),
        _ => Some(STAYS),
    };
    // The order the spec gives: the picture of the moment first, then the
    // app's icon, then the oldest way of sending one.
    let picture = ["image-data", "image_data"].into_iter().find_map(|n| hint(n).and_then(pixels));
    let path = ["image-path", "image_path"].into_iter().find_map(|n| icon_named(text(n)));
    let icon = picture
        .or(path)
        .or_else(|| icon_named(app_icon))
        .or_else(|| hint("icon_data").and_then(pixels));
    let pairs = actions.as_chunks::<2>().0.iter().take(4);
    Notice {
        id,
        app: plain(app_name, 40),
        title: plain(summary, 120),
        body: plain(body, 300),
        actions: pairs.map(|[key, name]| (key.clone(), plain(name, 24))).collect(),
        urgency,
        stays,
        transient: yes("transient"),
        resident: yes("resident"),
        progress: hint("value").and_then(number).map(|n| n.clamp(0, 100) as u8),
        category: plain(text("category"), 40),
        desktop: plain(text("desktop-entry"), 120).trim_end_matches(".desktop").into(),
        icon,
        turn: 0,
    }
}

/// A themed name becomes the file of the installed app it belongs to, or
/// nothing; with no icon, the app's desktop file gives one.
pub fn find_icon(notice: &mut Notice, apps: &[AppEntry]) {
    let by_name = |name: &str| {
        let app = apps.iter().find(|app| {
            let stem = app.icon.as_ref().and_then(|icon| icon.file_stem());
            app.id.strip_suffix(".desktop") == Some(name) || stem.is_some_and(|s| s == name)
        });
        app.and_then(|app| app.icon.clone()).map(Icon::File)
    };
    let desktop = by_name(&notice.desktop).filter(|_| !notice.desktop.is_empty());
    notice.icon = match notice.icon.take() {
        Some(Icon::Name(name)) => by_name(&name).or(desktop),
        None => desktop,
        known => known,
    };
    // An app that sends only its name: the installed app of that name, else
    // one of Jelly's own.
    if notice.icon.is_none() {
        let named = apps.iter().find(|app| app.name.eq_ignore_ascii_case(&notice.app));
        notice.icon = named
            .and_then(|app| app.icon.clone())
            .map(Icon::File)
            .or_else(|| crate::own::icon(&notice.app).map(Icon::Pixels));
    }
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, Value<'_>>,
        expire_timeout: i32,
    ) -> u32 {
        // 0 means "none" to apps, also after four billion of them.
        // The shell's own notices are never an app's to replace.
        let new = || self.next.fetch_add(1, Ordering::Relaxed).clamp(1, crate::update::NOTICE - 1);
        let ours = replaces_id == crate::update::NOTICE;
        let id = if replaces_id > 0 && !ours { replaces_id } else { new() };
        let notice =
            notice_from(id, app_name, app_icon, summary, body, &actions, &hints, expire_timeout);
        let _ = self.tell.unbounded_send(News::Notice(notice));
        id
    }

    fn close_notification(&self, id: u32) {
        if id == crate::update::NOTICE {
            return;
        }
        let _ = self.tell.unbounded_send(News::CloseNotice(id));
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    /// 1.2: `ActivationToken` is not sent, which the spec allows ("clients
    /// should not assume the server will generate this signal").
    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("jelly", "jelly", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

/// `None` if there is no session bus. If another program has the job, it
/// becomes ours once that one leaves.
pub fn serve(tell: Teller) -> Option<Connection> {
    let server = Server { tell, next: AtomicU32::new(1) };
    let start = || {
        let bus = Builder::session()?.serve_at(PATH, server)?.build()?;
        bus.request_name_with_flags(NAME, RequestNameFlags::ReplaceExisting.into())?;
        zbus::Result::Ok(bus)
    };
    start().inspect_err(|error| log::warn!("no notifications: {error}")).ok()
}

/// Tells the app what became of its notice.
pub fn report(bus: &Connection, told: &Told) {
    let id = told.id;
    let action = told
        .action
        .as_ref()
        .map(|key| bus.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key)));
    let closed = told.closed.map(|closed| {
        bus.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, closed as u32))
    });
    if let Err(error) = action.unwrap_or(Ok(())).and(closed.unwrap_or(Ok(()))) {
        log::warn!("could not answer a notification: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_taken_out() {
        assert_eq!(plain("<b>New</b> mail &amp; <a href=\"x\">more</a>", 99), "New mail & more");
        assert_eq!(plain("1 < 2\n\nand 3 > 2", 99), "1 < 2 and 3 > 2");
        assert_eq!(plain("<unclosed", 99), "<unclosed");
        assert_eq!(plain("&amp;lt;", 99), "&lt;");
        assert_eq!(plain("ééééé", 3), "ééé");
    }

    fn sent(hints: Vec<(&str, Value<'static>)>, timeout: i32) -> Notice {
        let hints = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let actions = ["default".to_string(), "Open".to_string()];
        notice_from(7, "Mail", "", "New mail", "<b>hi</b>", &actions, &hints, timeout)
    }

    fn notice(id: u32, title: &str, urgency: Urgency) -> Notice {
        // As `notice_from` makes them: critical ones wait.
        let stays = (urgency != Urgency::Critical).then_some(STAYS);
        Notice { id, title: title.into(), urgency, stays, ..Notice::default() }
    }

    fn closed(id: u32, closed: Closed) -> Told {
        Told::closed(id, closed)
    }

    #[test]
    fn hints_are_read_in_any_type() {
        let n = sent(vec![], -1);
        assert_eq!((n.urgency, n.stays, n.body.as_str()), (Urgency::Normal, Some(STAYS), "hi"));
        assert_eq!(n.actions, [("default".into(), "Open".into())]);
        assert_eq!(sent(vec![("urgency", Value::U8(0))], -1).urgency, Urgency::Low);
        assert_eq!(sent(vec![("urgency", Value::I32(2))], -1).urgency, Urgency::Critical);
        let n = sent(
            vec![
                ("transient", Value::I32(1)),
                ("resident", Value::Bool(true)),
                ("value", Value::I32(140)),
                ("category", Value::from("email.arrived")),
                ("desktop-entry", Value::from("org.gnome.Evolution.desktop")),
            ],
            -1,
        );
        assert!(n.transient && n.resident);
        assert_eq!(n.progress, Some(100));
        assert_eq!(n.category, "email.arrived");
        assert_eq!(n.desktop, "org.gnome.Evolution");
        assert_eq!(sent(vec![("value", Value::U32(40))], -1).progress, Some(40));
        assert!(!sent(vec![("transient", Value::Bool(false))], -1).transient);
    }

    #[test]
    fn timeouts() {
        assert_eq!(sent(vec![], -1).stays, Some(STAYS));
        assert_eq!(sent(vec![], 0).stays, None);
        assert_eq!(sent(vec![], 3000).stays, Some(Duration::from_secs(3)));
        assert_eq!(sent(vec![], 5).stays, Some(Duration::from_secs(1)));
        assert_eq!(sent(vec![], i32::MAX).stays, Some(Duration::from_secs(60)));
        assert_eq!(sent(vec![], -7).stays, Some(STAYS));
        let critical = vec![("urgency", Value::U8(2))];
        assert_eq!(sent(critical, 3000).stays, None);
    }

    #[test]
    fn icons_in_the_order_the_spec_gives() {
        let named = |app_icon: &str, hints: Vec<(&str, Value<'static>)>| {
            let hints = hints.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            notice_from(1, "", app_icon, "", "", &[], &hints, -1).icon
        };
        assert_eq!(named("firefox", vec![]), Some(Icon::Name("firefox".into())));
        assert_eq!(named("file:///a/b.png", vec![]), Some(Icon::File("/a/b.png".into())));
        assert_eq!(named("", vec![]), None);
        let path = vec![("image-path", Value::from("/c.png"))];
        assert_eq!(named("firefox", path), Some(Icon::File("/c.png".into())));
        // Two by one, no alpha, a padded row.
        let data: Vec<u8> = vec![1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
        let image = |data: Vec<u8>, w: i32| {
            Value::from(
                zbus::zvariant::StructureBuilder::new()
                    .add_field(w)
                    .add_field(2i32)
                    .add_field(8i32)
                    .add_field(false)
                    .add_field(8i32)
                    .add_field(3i32)
                    .add_field(data)
                    .build()
                    .unwrap(),
            )
        };
        let picture = named("firefox", vec![("image-data", image(data.clone(), 2))]);
        assert!(matches!(picture, Some(Icon::Pixels(_))));
        // Says it is wider than its bytes: ignored, not a crash.
        let wrong = named("firefox", vec![("image-data", image(data, 3))]);
        assert_eq!(wrong, Some(Icon::Name("firefox".into())));
        let huge = named("", vec![("image-data", image(vec![0; 6], 100_000))]);
        assert_eq!(huge, None);
    }

    #[test]
    fn icons_are_found_through_the_apps() {
        let app = AppEntry {
            id: "org.mozilla.firefox.desktop".into(),
            name: "Firefox".into(),
            about: String::new(),
            keywords: String::new(),
            command: String::new(),
            class: String::new(),
            terminal: false,
            icon: Some("/icons/firefox.svg".into()),
            mimes: Vec::new(),
        };
        let apps = [app];
        let mut n = Notice { icon: Some(Icon::Name("firefox".into())), ..Notice::default() };
        find_icon(&mut n, &apps);
        assert_eq!(n.icon, Some(Icon::File("/icons/firefox.svg".into())));
        let mut n = Notice { desktop: "org.mozilla.firefox".into(), ..Notice::default() };
        find_icon(&mut n, &apps);
        assert_eq!(n.icon, Some(Icon::File("/icons/firefox.svg".into())));
        let mut n =
            Notice { icon: Some(Icon::Name("dialog-information".into())), ..Default::default() };
        find_icon(&mut n, &apps);
        assert_eq!(n.icon, None);
    }

    #[test]
    fn an_app_that_sends_only_its_name_still_has_its_picture() {
        let firefox = AppEntry {
            id: "org.mozilla.firefox.desktop".into(),
            name: "Firefox".into(),
            about: String::new(),
            keywords: String::new(),
            command: String::new(),
            class: String::new(),
            terminal: false,
            icon: Some("/icons/firefox.svg".into()),
            mimes: Vec::new(),
        };
        let from = |app: &str| Notice { app: app.into(), ..Notice::default() };
        let (mut installed, mut ours, mut other) = (from("firefox"), from("Reel"), from("Mail"));
        for n in [&mut installed, &mut ours, &mut other] {
            find_icon(n, std::slice::from_ref(&firefox));
        }
        assert_eq!(installed.icon, Some(Icon::File("/icons/firefox.svg".into())));
        assert!(matches!(ours.icon, Some(Icon::Pixels(_))), "Jelly's own apps");
        assert_eq!(other.icon, None, "the bell, for what is not known");
        // What an app sent is never replaced.
        let mut sent = Notice { icon: Some(Icon::File("/mine.png".into())), ..from("Reel") };
        find_icon(&mut sent, &[]);
        assert_eq!(sent.icon, Some(Icon::File("/mine.png".into())));
    }

    #[test]
    fn low_goes_to_the_list_only() {
        let mut shelf = Shelf::default();
        let added = shelf.add(notice(1, "a", Urgency::Low), false);
        assert!(!added.peek && added.timer.is_none() && added.told.is_empty());
        assert!(shelf.shown.is_empty());
        assert_eq!(shelf.past.len(), 1);
    }

    #[test]
    fn leaving_the_screen_is_not_closing() {
        let mut shelf = Shelf::default();
        let added = shelf.add(notice(1, "a", Urgency::Normal), false);
        assert!(added.peek);
        let (_, turn) = added.timer.unwrap();
        assert_eq!(shelf.expire(1, turn), None);
        assert!(shelf.shown.is_empty());
        // From the list it still does what the app offered, once.
        shelf.past[0].actions = vec![("default".into(), "Open".into())];
        let told = Told { id: 1, action: Some("default".into()), closed: Some(Closed::Dismissed) };
        assert_eq!(shelf.click(1), Some(told));
        assert_eq!(shelf.click(1), None);
        assert_eq!(shelf.close(1, Closed::Asked), None);
    }

    #[test]
    fn closed_exactly_once_with_its_reason() {
        let mut shelf = Shelf::default();
        for id in 1..=3 {
            shelf.add(notice(id, "a", Urgency::Normal), false);
        }
        assert_eq!(shelf.close(1, Closed::Asked), Some(closed(1, Closed::Asked)));
        assert_eq!(shelf.close(1, Closed::Asked), None);
        assert_eq!(shelf.click(2), Some(closed(2, Closed::Dismissed)));
        assert_eq!(shelf.clear(), [closed(3, Closed::Dismissed)]);
        assert!(shelf.clear().is_empty());
        // Unknown ones are not answered.
        assert_eq!(shelf.close(9, Closed::Asked), None);
        assert_eq!(shelf.act(9, "x"), None);
    }

    #[test]
    fn resident_stays_after_an_action() {
        let mut shelf = Shelf::default();
        shelf.add(Notice { resident: true, ..notice(1, "a", Urgency::Normal) }, false);
        let told = Told { id: 1, action: Some("play".into()), closed: None };
        assert_eq!(shelf.act(1, "play"), Some(told));
        assert_eq!(shelf.shown.len(), 1);
        shelf.add(notice(2, "b", Urgency::Normal), false);
        let told = Told { id: 2, action: Some("x".into()), closed: Some(Closed::Dismissed) };
        assert_eq!(shelf.act(2, "x"), Some(told));
        assert!(shelf.find(2).is_none());
    }

    #[test]
    fn transient_is_never_kept() {
        let mut shelf = Shelf::default();
        let added = shelf.add(Notice { transient: true, ..notice(1, "a", Urgency::Normal) }, false);
        assert!(shelf.past.is_empty());
        assert_eq!(shelf.shown.len(), 1);
        // Off the screen it is gone.
        let (_, turn) = added.timer.unwrap();
        assert_eq!(shelf.expire(1, turn), Some(closed(1, Closed::TimedOut)));
        // One that would not show is gone at once.
        let added = shelf.add(Notice { transient: true, ..notice(2, "a", Urgency::Low) }, false);
        assert_eq!(added.told, [closed(2, Closed::TimedOut)]);
        assert!(!shelf.open(2));
    }

    #[test]
    fn critical_gives_way_last() {
        let mut shelf = Shelf::default();
        shelf.add(notice(1, "a", Urgency::Critical), false);
        for id in 2..=4 {
            let added = shelf.add(notice(id, "a", Urgency::Normal), false);
            assert!(added.told.is_empty(), "pushed off the screen is not closed");
        }
        let ids: Vec<u32> = shelf.shown.iter().map(|n| n.id).collect();
        assert_eq!(ids, [4, 3, 1]);
        assert_eq!(shelf.past.len(), 4);
        for id in 5..=7 {
            shelf.add(notice(id, "a", Urgency::Critical), false);
        }
        let ids: Vec<u32> = shelf.shown.iter().map(|n| n.id).collect();
        assert_eq!(ids, [7, 6, 5]);
    }

    #[test]
    fn the_list_keeps_fifty_and_closes_the_oldest() {
        let mut shelf = Shelf::default();
        for id in 1..=KEPT as u32 {
            shelf.add(notice(id, "a", Urgency::Low), false);
        }
        let added = shelf.add(notice(99, "a", Urgency::Low), false);
        assert_eq!(added.told, [closed(1, Closed::TimedOut)]);
        assert_eq!(shelf.past.len(), KEPT);
    }

    #[test]
    fn a_moving_bar_is_quiet() {
        let mut shelf = Shelf::default();
        let bar = |n: u8| Notice { progress: Some(n), ..notice(1, "Copying", Urgency::Normal) };
        let first = shelf.add(bar(10), false);
        assert!(first.peek);
        let next = shelf.add(bar(40), false);
        assert!(!next.peek, "a new value does not grow the pill again");
        // It stays its full time again, and the old timer does nothing.
        let (_, turn) = next.timer.unwrap();
        assert_eq!(shelf.expire(1, first.timer.unwrap().1), None);
        assert_eq!(shelf.shown.len(), 1);
        assert_eq!((shelf.shown[0].id, shelf.shown[0].progress), (1, Some(40)));
        assert_eq!(shelf.past.len(), 1);
        assert_eq!(shelf.past[0].progress, Some(40));
        // Off screen, the bar moves in the list only.
        shelf.expire(1, turn);
        let later = shelf.add(bar(80), false);
        assert!(!later.peek && shelf.shown.is_empty());
        assert_eq!(shelf.past[0].progress, Some(80));
        // A new title is news.
        let done = shelf.add(notice(1, "Copied", Urgency::Normal), false);
        assert!(done.peek && done.told.is_empty());
        assert_eq!(shelf.shown[0].title, "Copied");
    }

    #[test]
    fn off_screen_news_comes_back() {
        let mut shelf = Shelf::default();
        let first = shelf.add(notice(1, "Alice", Urgency::Normal), false);
        shelf.expire(1, first.timer.unwrap().1);
        let again = shelf.add(
            Notice { body: "2 messages".into(), ..notice(1, "Alice", Urgency::Normal) },
            false,
        );
        assert!(again.peek);
        assert_eq!(shelf.shown.len(), 1);
    }

    #[test]
    fn do_not_disturb() {
        let mut shelf = Shelf::default();
        let calm = shelf.add(notice(1, "a", Urgency::Normal), true);
        assert!(!calm.peek && shelf.shown.is_empty() && shelf.past.len() == 1);
        let loud = shelf.add(notice(2, "b", Urgency::Critical), true);
        assert!(loud.peek && loud.timer.is_none());
        assert_eq!(shelf.shown[0].id, 2);
        // On screen from before: a newer copy changes it, it stays.
        shelf.add(notice(3, "c", Urgency::Normal), false);
        let update = shelf.add(notice(3, "c2", Urgency::Normal), true);
        assert!(!update.peek);
        assert_eq!(shelf.find(3).map(|n| n.title.as_str()), Some("c2"));
        assert!(shelf.shown.iter().any(|n| n.id == 3 && n.title == "c2"));
        // In the list only: the stored copy changes.
        shelf.add(notice(1, "a2", Urgency::Normal), true);
        assert_eq!(shelf.past.iter().find(|n| n.id == 1).unwrap().title, "a2");
    }

    /// The whole way on a bus of its own, never the user's, where it would
    /// show: `JELLY_PRIVATE_BUS=1 dbus-run-session -- cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn on_a_private_bus() {
        use futures::StreamExt;
        let private = std::env::var("JELLY_PRIVATE_BUS");
        assert_eq!(private.as_deref(), Ok("1"), "run it under dbus-run-session");
        let (tell, mut news) = futures::channel::mpsc::unbounded();
        let bus = serve(tell).expect("a bus");
        let client = Connection::session().unwrap();
        let proxy = zbus::blocking::Proxy::new(&client, NAME, PATH, NAME).unwrap();
        let mut invoked = proxy.receive_signal("ActionInvoked").unwrap();
        let mut closed = proxy.receive_signal("NotificationClosed").unwrap();
        let caps: Vec<String> = proxy.call("GetCapabilities", &()).unwrap();
        assert_eq!(caps, ["actions", "body", "icon-static", "persistence"]);
        let image = zbus::zvariant::StructureBuilder::new()
            .add_field(1i32)
            .add_field(1i32)
            .add_field(4i32)
            .add_field(true)
            .add_field(8i32)
            .add_field(4i32)
            .add_field(vec![255u8, 0, 0, 255])
            .build()
            .unwrap();
        let hints = HashMap::from([
            ("value", Value::I32(40)),
            ("desktop-entry", Value::from("org.example.Files")),
            ("image-data", Value::from(image)),
        ]);
        let actions = vec!["default", "Open"];
        let sent = ("Files", 0u32, "", "Copying", "", actions, hints, -1i32);
        let id: u32 = proxy.call("Notify", &sent).unwrap();
        let Some(News::Notice(notice)) = futures::executor::block_on(news.next()) else {
            panic!("no notice came")
        };
        assert_eq!((notice.id, notice.progress), (id, Some(40)));
        assert_eq!(notice.desktop, "org.example.Files");
        assert!(matches!(notice.icon, Some(Icon::Pixels(_))));
        let mut shelf = Shelf::default();
        shelf.add(notice, false);
        report(&bus, &shelf.click(id).unwrap());
        let action: (u32, String) = invoked.next().unwrap().body().deserialize().unwrap();
        assert_eq!(action, (id, "default".into()));
        let why: (u32, u32) = closed.next().unwrap().body().deserialize().unwrap();
        assert_eq!(why, (id, Closed::Dismissed as u32));
    }
}
