//! Notifications from apps.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use zbus::{
    blocking::{Connection, connection::Builder},
    fdo::RequestNameFlags,
    interface,
    zvariant::Value,
};

use crate::link::{News, Teller};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// What can be done about it: a name for the app and one for people.
    pub actions: Vec<(String, String)>,
    pub urgent: bool,
    /// `None`: until it is dealt with.
    pub stays: Option<Duration>,
}

#[derive(Clone, Copy)]
pub enum Closed {
    TimedOut = 1,
    Dismissed = 2,
    Asked = 3,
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

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, Value<'_>>,
        expire_timeout: i32,
    ) -> u32 {
        // 0 means "none" to apps, also after four billion of them.
        let new = || self.next.fetch_add(1, Ordering::Relaxed).max(1);
        let id = if replaces_id > 0 { replaces_id } else { new() };
        let urgency = hints.get("urgency").and_then(|value| value.downcast_ref::<u8>().ok());
        let urgent = urgency == Some(2);
        let stays = match expire_timeout {
            0 => None,
            time if time > 0 => Some(Duration::from_millis(time.clamp(1000, 60_000) as u64)),
            _ => (!urgent).then(|| Duration::from_secs(6)),
        };
        let pairs = actions.chunks_exact(2).take(4);
        let notice = Notice {
            id,
            app: plain(app_name, 40),
            title: plain(summary, 120),
            body: plain(body, 300),
            actions: pairs.map(|pair| (pair[0].clone(), plain(&pair[1], 24))).collect(),
            urgent,
            stays,
        };
        let _ = self.tell.unbounded_send(News::Notice(notice));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.tell.unbounded_send(News::CloseNotice(id));
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "persistence"]
    }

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
pub fn report(bus: &Connection, id: u32, action: Option<&str>, closed: Closed) {
    let action =
        action.map(|key| bus.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, key)));
    let closed =
        bus.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, closed as u32));
    if let Err(error) = action.unwrap_or(Ok(())).and(closed) {
        log::warn!("could not answer a notification: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn markup_is_taken_out() {
        assert_eq!(plain("<b>New</b> mail &amp; <a href=\"x\">more</a>", 99), "New mail & more");
        assert_eq!(plain("1 < 2\n\nand 3 > 2", 99), "1 < 2 and 3 > 2");
        assert_eq!(plain("<unclosed", 99), "<unclosed");
        assert_eq!(plain("&amp;lt;", 99), "&lt;");
        assert_eq!(plain("ééééé", 3), "ééé");
    }
}
