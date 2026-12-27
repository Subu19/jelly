//! Jelly's own password dialog for programs that need more rights, like
//! `pkexec` and the updater: the shell is the session's polkit agent.
//!
//! polkit asks over the system bus (`BeginAuthentication`); the password goes
//! only to polkit's helper, over its socket, which checks it and tells polkit
//! itself. It never goes over D-Bus, to a file, or to the log.

use std::{
    collections::HashMap,
    ffi::CStr,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
};

use gpui::{Context, FocusHandle, KeyDownEvent, SharedString, Window, div, prelude::*};
use jelly_core::desktop::Action;
use zbus::{
    blocking::{Connection, connection::Builder},
    interface,
    message::Header,
    zvariant::{OwnedValue, Value},
};

use crate::{
    link::{News, Requests, Teller},
    theme::{CAPTION, S2, S3, S4, S6, ink, quiet, sp, tx},
    ui,
};

const POLKIT: &str = "org.freedesktop.PolicyKit1";
const PATH: &str = "/org/jelly/PolicyKit1/AuthenticationAgent";
/// Where polkit 126 and later check passwords for agents.
const HELPER: &str = "/run/polkit/agent-helper.socket";
/// Asked for the password when Jelly cannot be the agent itself.
const OTHERS: [&str; 4] = [
    "/usr/lib/polkit-kde-authentication-agent-1",
    "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
    "/usr/lib/hyprpolkitagent/hyprpolkitagent",
    "/usr/lib/mate-polkit/polkit-mate-authentication-agent-1",
];
/// Longer passwords are cut: the buffer never grows, so never leaves a copy.
const ROOM: usize = 512;
/// It opens this size, then fits what it says.
pub const SIZE: (f32, f32) = (440.0, 252.0);

/// A password, wiped from memory when dropped.
pub struct Secret(Vec<u8>);

impl Secret {
    fn new() -> Secret {
        Secret(Vec::with_capacity(ROOM))
    }

    fn push(&mut self, text: &str) {
        if self.0.len() + text.len() <= ROOM {
            self.0.extend_from_slice(text.as_bytes());
        }
    }

    /// Takes away the last letter, wiping it.
    fn pop(&mut self) {
        while let Some(last) = self.0.len().checked_sub(1) {
            let byte = std::mem::take(&mut self.0[last]);
            self.0.truncate(last);
            // Not the middle of a letter of several bytes.
            if byte & 0xC0 != 0x80 {
                break;
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for byte in self.0.iter_mut() {
            // SAFETY: a plain write to a byte we own; volatile, so it stays.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

/// What the dialog hears about one request.
pub enum Asking {
    /// Show the dialog. Answers go back by `answers`; when the dialog goes
    /// away, so does `answers`, and the request is cancelled.
    Open {
        message: String,
        heading: String,
        answers: Sender<Secret>,
    },
    /// Something to say, like a wrong password; then it may be typed again.
    Note(String),
    Close,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    /// The user put the dialog away: `pkexec` tells this from a refusal.
    Cancelled(String),
    Failed(String),
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Success,
    /// `asked`: whether there was a password to be wrong; `said`: the last
    /// thing the system said, like how long the account stays locked.
    Failure {
        asked: bool,
        said: Option<String>,
    },
    Cancelled,
}

struct Agent {
    tell: Teller,
    helper: PathBuf,
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        _action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<(), Error> {
        polkit_asks(bus, &header).await?;
        let uids = identities.iter().filter(|(kind, _)| kind == "unix-user");
        let uids: Vec<u32> =
            uids.filter_map(|(_, details)| u32::try_from(&**details.get("uid")?).ok()).collect();
        // SAFETY: always succeeds.
        let me = unsafe { libc::getuid() };
        let uid = uids.iter().copied().find(|uid| *uid == me).or(uids.first().copied());
        let Some(user) = uid.and_then(name_of) else {
            return Err(Error::Failed("no one to ask for a password".into()));
        };
        let shown = (uid != Some(me)).then(|| user.clone());
        let (tell, helper) = (self.tell.clone(), self.helper.clone());
        let (done, answer) = futures::channel::oneshot::channel();
        // Talking to the helper blocks: not on the bus's own thread.
        std::thread::spawn(move || {
            let _ = done.send(authenticate(&helper, &user, &cookie, message, shown, &tell));
        });
        answer.await.unwrap_or(Err(Error::Failed("the dialog went away".into())))
    }

    async fn cancel_authentication(
        &self,
        cookie: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<(), Error> {
        polkit_asks(bus, &header).await?;
        // The dialog closes; then the request ends as cancelled.
        let _ = self.tell.unbounded_send(News::Ask(cookie, Asking::Close));
        Ok(())
    }
}

/// Only polkit itself may ask for a password.
async fn polkit_asks(bus: &zbus::Connection, header: &Header<'_>) -> Result<(), Error> {
    let name = zbus::names::BusName::try_from(POLKIT).map_err(zbus::Error::from)?;
    let owner = zbus::fdo::DBusProxy::new(bus).await?.get_name_owner(name).await;
    match (header.sender(), owner) {
        (Some(sender), Ok(owner)) if sender.as_str() == owner.as_str() => Ok(()),
        _ => Err(Error::Failed("only polkit may ask".into())),
    }
}

/// Only the desktop portal may ask for the screen, input or the clipboard:
/// any other caller could name an app the user allowed before.
pub async fn portal_calls(bus: &zbus::Connection, header: &Header<'_>) -> zbus::fdo::Result<()> {
    owner_calls(bus, header, &["org.freedesktop.portal.Desktop"]).await
}

/// Whether the caller is the process that owns one of `names`. By process,
/// not connection: a program may own its name on another connection.
pub async fn owner_calls(
    bus: &zbus::Connection,
    header: &Header<'_>,
    names: &[&str],
) -> zbus::fdo::Result<()> {
    let refused = || zbus::fdo::Error::AccessDenied("not for this caller".into());
    let sender = header.sender().ok_or_else(refused)?;
    let dbus = zbus::fdo::DBusProxy::new(bus).await?;
    let caller = dbus.get_connection_unix_process_id(sender.clone().into()).await?;
    for name in names {
        let Ok(name) = zbus::names::BusName::try_from(*name) else { continue };
        if dbus.get_connection_unix_process_id(name).await.is_ok_and(|pid| pid == caller) {
            return Ok(());
        }
    }
    Err(refused())
}

fn name_of(uid: u32) -> Option<String> {
    user_of(uid).map(|(name, _)| name)
}

/// A user's login name and the name they go by, which is empty if unset.
pub fn user_of(uid: u32) -> Option<(String, String)> {
    let mut buffer = vec![0 as libc::c_char; 4096];
    // SAFETY: all zero is a valid empty record, filled in below.
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is to memory of the size given, alive meanwhile.
    let looked = unsafe {
        libc::getpwuid_r(uid, &mut record, buffer.as_mut_ptr(), buffer.len(), &mut found)
    };
    if looked != 0 || found.is_null() {
        return None;
    }
    // SAFETY: on success the fields point into `buffer`, each ending in a zero.
    let text =
        |field: *mut libc::c_char| unsafe { CStr::from_ptr(field) }.to_string_lossy().into_owned();
    // The full name is the gecos field up to its first comma.
    let gecos = if record.pw_gecos.is_null() { String::new() } else { text(record.pw_gecos) };
    let full = gecos.split(',').next().unwrap_or_default().trim().to_string();
    Some((text(record.pw_name), full))
}

/// Asks until the password is right or the dialog goes away. Each try is a
/// new talk with the helper, as polkit's own agents do it, and starts only
/// once a password was typed: a talk that ends unanswered counts as a wrong
/// password (pam_faillock), so a dialog put away would lock the account.
fn authenticate(
    helper: &Path,
    user: &str,
    cookie: &str,
    message: String,
    shown: Option<String>,
    tell: &Teller,
) -> Result<(), Error> {
    let say = |asking| {
        let _ = tell.unbounded_send(News::Ask(cookie.to_string(), asking));
    };
    let (answers, typed) = channel();
    let heading = match shown {
        Some(user) => format!("Enter the password of {user}"),
        None => "Enter your password".into(),
    };
    say(Asking::Open { message, heading, answers });
    // The dialog went away before a password: PAM never hears of it.
    while let Ok(password) = typed.recv() {
        let talked = UnixStream::connect(helper)
            .and_then(|helper| converse(helper, user, cookie, password, &typed, &say));
        match talked {
            Ok(Outcome::Success) => {
                say(Asking::Close);
                return Ok(());
            }
            Ok(Outcome::Failure { asked: true, said }) => {
                let said = said.map(|said| jelly_core::locked_out(&said).unwrap_or(said));
                say(Asking::Note(said.unwrap_or_else(|| "That was not it".into())));
            }
            Ok(Outcome::Cancelled) => break,
            Ok(Outcome::Failure { asked: false, .. }) | Err(_) => {
                say(Asking::Close);
                log::warn!("polkit's helper could not check a password: {talked:?}");
                return Err(Error::Failed("the password could not be checked".into()));
            }
        }
    }
    Err(Error::Cancelled("dismissed".into()))
}

/// One talk with polkit's helper: who and which request, then it asks and
/// says things, and ends with SUCCESS or FAILURE. The first ask takes the
/// password already typed: one Enter is one try.
fn converse(
    helper: UnixStream,
    user: &str,
    cookie: &str,
    password: Secret,
    typed: &Receiver<Secret>,
    say: &dyn Fn(Asking),
) -> std::io::Result<Outcome> {
    let mut writer = helper.try_clone()?;
    writer.write_all(format!("{user}\n{cookie}\n").as_bytes())?;
    let (mut password, mut asked, mut said) = (Some(password), false, None);
    for line in BufReader::new(helper).lines() {
        let line = compress(&line?);
        if let Some(prompt) =
            line.strip_prefix("PAM_PROMPT_ECHO_OFF ").or(line.strip_prefix("PAM_PROMPT_ECHO_ON "))
        {
            let answer = match password.take() {
                Some(password) => password,
                // Asked once more in the same talk, like for a new password:
                // the dialog says what, and waits for it.
                None => {
                    say(Asking::Note(said.take().unwrap_or_else(|| prompt.to_string())));
                    let Ok(answer) = typed.recv() else { return Ok(Outcome::Cancelled) };
                    answer
                }
            };
            writer.write_all(&answer.0)?;
            writer.write_all(b"\n")?;
            asked = true;
        } else if let Some(text) =
            line.strip_prefix("PAM_ERROR_MSG ").or(line.strip_prefix("PAM_TEXT_INFO "))
        {
            said = Some(text.to_string());
        } else if line.starts_with("SUCCESS") {
            return Ok(Outcome::Success);
        } else {
            return Ok(Outcome::Failure { asked, said });
        }
    }
    Ok(Outcome::Failure { asked, said })
}

/// The helper escapes its lines as `g_strescape` does.
fn compress(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        out.push(match (c, c == '\\') {
            (_, false) => c,
            (_, true) => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => '\\',
            },
        });
    }
    out
}

fn serve_on(bus: Builder, tell: Teller, helper: PathBuf) -> zbus::Result<Connection> {
    bus.serve_at(PATH, Agent { tell, helper })?.build()
}

/// Becomes the session's agent, or starts another one if it cannot. A new
/// shell starts next to the old one, which is still the agent until it
/// ends: so a refused registration is tried again until the old one lets
/// go, or the session would be left with no password dialog at all.
pub fn serve(tell: Teller, requests: Requests) {
    let start = move || {
        // Older polkit checks passwords only with a setuid program.
        if !Path::new(HELPER).exists() {
            return Err((false, zbus::Error::Failure(format!("{HELPER} is missing"))));
        }
        let session = std::env::var("XDG_SESSION_ID")
            .map_err(|_| (false, zbus::Error::Failure("no XDG_SESSION_ID".into())))?;
        let bus = serve_on(Builder::system().map_err(|e| (true, e))?, tell.clone(), HELPER.into())
            .map_err(|e| (true, e))?;
        let subject = ("unix-session", HashMap::from([("session-id", Value::from(session))]));
        let locale = std::env::var("LANG").unwrap_or_else(|_| "C".into());
        bus.call_method(
            Some(POLKIT),
            "/org/freedesktop/PolicyKit1/Authority",
            Some("org.freedesktop.PolicyKit1.Authority"),
            "RegisterAuthenticationAgent",
            &(subject, locale, PATH),
        )
        .map_err(|e| (true, e))?;
        Ok(bus)
    };
    std::thread::spawn(move || {
        // The old shell ends once the new one has drawn: well within this.
        'again: loop {
            for attempt in 0..AGENT_TRIES {
                match start() {
                    Ok(bus) => {
                        if attempt > 0 {
                            log::info!("Jelly is the password dialog again");
                        }
                        // The agent lives as long as its bus connection, and
                        // as long as this polkit: a new one knows no agent.
                        polkit_restarted(&bus);
                        log::info!("polkit started again: asking to be its password dialog");
                        continue 'again;
                    }
                    Err((again, error)) if again && attempt + 1 < AGENT_TRIES => {
                        log::debug!("not the password dialog yet: {error}");
                        // cost: every 500 ms for at most a minute, while the old shell lets go.
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    Err((_, error)) => {
                        log::warn!("Jelly is not the password dialog: {error}");
                        if let Some(other) = OTHERS.iter().find(|path| Path::new(path).is_file()) {
                            requests.act(Action::Spawn(other.to_string()));
                        }
                        return;
                    }
                }
            }
            return;
        }
    });
}

/// Waits until polkit is started again, as by an update; for ever if the
/// bus cannot say.
fn polkit_restarted(bus: &Connection) {
    let changes = zbus::blocking::fdo::DBusProxy::new(bus)
        .and_then(|proxy| proxy.receive_name_owner_changed_with_args(&[(0, POLKIT)]));
    if let Ok(changes) = changes {
        for change in changes {
            if change.args().is_ok_and(|args| args.new_owner().is_some()) {
                return;
            }
        }
    }
    loop {
        std::thread::park();
    }
}

/// Half-second tries: a minute for the old shell to let go.
const AGENT_TRIES: u32 = 120;

/// The dialog, on the panel's glass, holding the keys.
pub struct AskView {
    pub cookie: String,
    message: String,
    heading: String,
    typed: Secret,
    /// Letters typed, for the dots.
    count: usize,
    /// Sent, waiting to hear whether it was right.
    checking: bool,
    note: Option<String>,
    answers: Sender<Secret>,
    focus: FocusHandle,
}

impl AskView {
    pub fn new(
        cookie: String,
        (message, heading, answers): (String, String, Sender<Secret>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (typed, count, checking, note) = (Secret::new(), 0, false, None);
        AskView { cookie, message, heading, typed, count, checking, note, answers, focus }
    }

    pub fn hear(&mut self, asking: Asking, window: &mut Window, cx: &mut Context<Self>) {
        match asking {
            Asking::Note(text) => {
                (self.note, self.checking, self.count) = (Some(text), false, 0);
                self.typed = Secret::new();
            }
            Asking::Close => window.remove_window(),
            // One at a time: the model never opens a second.
            Asking::Open { .. } => {}
        }
        cx.notify();
    }

    /// What was typed goes to be checked: Return, or the main button.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.checking || self.typed.is_empty() {
            return;
        }
        let typed = std::mem::replace(&mut self.typed, Secret::new());
        if self.answers.send(typed).is_err() {
            return window.remove_window();
        }
        (self.checking, self.count) = (true, 0);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Esc, Super+W and a click away all close it: the request is cancelled.
        match event.keystroke.key.as_str() {
            "escape" => return window.remove_window(),
            _ if self.checking => return,
            "enter" | "return" => return self.send(window, cx),
            "backspace" => {
                self.typed.pop();
                self.count = self.count.saturating_sub(1);
            }
            _ => {
                let held = event.keystroke.modifiers;
                let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                if !held.control && !held.platform && !typed.contains(char::is_control) {
                    self.typed.push(typed);
                    self.count = String::from_utf8_lossy(&self.typed.0).chars().count();
                }
            }
        }
        cx.notify();
    }
}

impl Render for AskView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dots: SharedString = "•".repeat(self.count).into();
        let ask = if self.checking { "Checking…" } else { "Password" };
        // Only what is worth reading: a wrong password, or what PAM says.
        let note = self.note.clone().map(|note| {
            div().text_size(tx(CAPTION)).text_color(quiet()).child(SharedString::from(note))
        });
        let cancel = ui::Button::new("cancel", "Cancel")
            .on_click(cx.listener(|_, _, window, _| window.remove_window()));
        let go = ui::Button::primary("go", "Continue")
            .on_click(cx.listener(|view, _, window, cx| view.send(window, cx)));
        let content = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .p(sp(S6))
            .child(ui::dialog_head(self.heading.clone(), self.message.clone()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(S2))
                    // The field is given only dots, never what was typed.
                    .child(
                        ui::Field::password("password", ask)
                            .value(dots)
                            .caret(Some(self.count))
                            .size(ui::Size::Large),
                    )
                    .children(note),
            )
            .child(div().flex().justify_end().gap(sp(S3)).child(cancel).child(go));
        // As tall as the message needs: polkit's and the keyring's run long.
        ui::fit_height(content)
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .text_color(ink())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{os::unix::net::UnixListener, process::Stdio, thread::JoinHandle};

    use futures::{StreamExt, channel::mpsc::unbounded, executor::block_on};

    use super::*;

    #[test]
    fn a_password_is_wiped_letter_by_letter() {
        let mut secret = Secret::new();
        secret.push("pä");
        secret.pop();
        assert_eq!(secret.0, b"p");
        // The bytes of the letter taken away are zero, not just out of reach.
        // SAFETY: within the capacity, which never changed.
        let gone = unsafe { std::slice::from_raw_parts(secret.0.as_ptr(), 3) };
        assert_eq!(gone, [b'p', 0, 0]);
        secret.push(&"x".repeat(ROOM));
        assert_eq!(secret.0.len(), 1, "too long, never grows");
        assert_eq!(secret.0.capacity(), ROOM);
    }

    #[test]
    fn the_helpers_lines_are_unescaped() {
        assert_eq!(compress(r"PAM_TEXT_INFO a\nb \\ c"), "PAM_TEXT_INFO a\nb \\ c");
    }

    /// polkit's helper, played: the right password is "right".
    fn helper(dir: &Path, tries: usize) -> (PathBuf, JoinHandle<Vec<String>>) {
        let path = dir.join("helper.socket");
        let listener = UnixListener::bind(&path).unwrap();
        let played = std::thread::spawn(move || {
            let mut heard = Vec::new();
            for stream in listener.incoming().take(tries) {
                let stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let mut writer = stream;
                heard.push(lines.next().unwrap().unwrap());
                heard.push(lines.next().unwrap().unwrap());
                writer.write_all(b"PAM_PROMPT_ECHO_OFF Password: \n").unwrap();
                let Some(Ok(password)) = lines.next() else { continue };
                let right = password == "right";
                writer.write_all(if right { b"SUCCESS\n" } else { b"FAILURE\n" }).unwrap();
            }
            heard
        });
        (path, played)
    }

    pub(crate) fn typed(text: &str) -> Secret {
        let mut secret = Secret::new();
        secret.push(text);
        secret
    }

    #[test]
    fn a_wrong_password_is_asked_again() {
        let dir = std::env::temp_dir().join(format!("jelly-polkit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (path, played) = helper(&dir, 2);
        let (tell, mut news) = unbounded();
        let asked = std::thread::spawn(move || {
            authenticate(&path, "someone", "cookie-1", "Install".into(), None, &tell)
        });
        let Some(News::Ask(cookie, Asking::Open { answers, .. })) = block_on(news.next()) else {
            panic!("no dialog")
        };
        assert_eq!(cookie, "cookie-1");
        answers.send(typed("wrong")).unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(_, Asking::Note(_)))));
        answers.send(typed("right")).unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(_, Asking::Close))));
        assert!(asked.join().unwrap().is_ok());
        let heard = played.join().unwrap();
        assert_eq!(heard, ["someone", "cookie-1", "someone", "cookie-1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jelly-polkit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A dialog put away unanswered never reaches PAM: that would count as a
    /// wrong password, and three lock the account.
    #[test]
    fn a_dialog_put_away_never_reaches_pam() {
        let dir = folder("away");
        let path = dir.join("helper.socket");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (tell, mut news) = unbounded();
        let asked = std::thread::spawn(move || {
            authenticate(&path, "someone", "cookie-1", "Scan".into(), None, &tell)
        });
        let Some(News::Ask(_, Asking::Open { answers, .. })) = block_on(news.next()) else {
            panic!("no dialog")
        };
        drop(answers);
        assert!(matches!(asked.join().unwrap(), Err(Error::Cancelled(_))));
        let touched = listener.accept();
        assert!(touched.is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One Enter is one try: a wrong password is never sent again by itself.
    #[test]
    fn a_wrong_password_is_one_try() {
        let dir = folder("once");
        // A second talk would find no helper, and end as a failure.
        let (path, played) = helper(&dir, 1);
        let (tell, mut news) = unbounded();
        let asked = std::thread::spawn(move || {
            authenticate(&path, "someone", "cookie-1", "Install".into(), None, &tell)
        });
        let Some(News::Ask(_, Asking::Open { answers, .. })) = block_on(news.next()) else {
            panic!("no dialog")
        };
        answers.send(typed("wrong")).unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(_, Asking::Note(_)))));
        assert_eq!(played.join().unwrap(), ["someone", "cookie-1"]);
        drop(answers);
        assert!(matches!(asked.join().unwrap(), Err(Error::Cancelled(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bus of the test's own, never the session's or the system's.
    struct Bus(std::process::Child, String);

    impl Bus {
        fn start() -> Option<Bus> {
            let started = std::process::Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn();
            let Ok(mut daemon) = started else {
                eprintln!("no dbus-daemon: the bus test is skipped");
                return None;
            };
            let mut address = String::new();
            BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
            Some(Bus(daemon, address.trim().to_string()))
        }

        fn connect(&self) -> Builder<'static> {
            Builder::address(self.1.as_str()).unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    const AGENT: &str = "org.freedesktop.PolicyKit1.AuthenticationAgent";

    fn begin(polkit: &Connection, agent: &str, cookie: &str) -> zbus::Result<()> {
        // SAFETY: always succeeds.
        let uid = OwnedValue::from(unsafe { libc::getuid() });
        let identities = vec![("unix-user", HashMap::from([("uid", uid)]))];
        let details: HashMap<String, String> = HashMap::new();
        let asked = ("act", "Install Jelly", "", details, cookie, identities);
        polkit
            .call_method(Some(agent), PATH, Some(AGENT), "BeginAuthentication", &asked)
            .map(|_| ())
    }

    #[test]
    fn polkit_asks_and_cancels_over_the_bus() {
        let Some(bus) = Bus::start() else { return };
        let dir = std::env::temp_dir().join(format!("jelly-polkit-bus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (path, _played) = helper(&dir, 2);
        let (tell, mut news) = unbounded();
        let agent = serve_on(bus.connect(), tell, path).unwrap();
        let name = agent.unique_name().unwrap().to_string();

        // Someone else than polkit is refused, and nothing shows.
        let stranger = bus.connect().build().unwrap();
        let refused = begin(&stranger, &name, "c0");
        assert!(refused.is_err(), "a stranger was let in");
        assert!(news.try_recv().is_err(), "a dialog for a stranger");

        let polkit = bus.connect().build().unwrap();
        polkit.request_name(POLKIT).unwrap();
        // Right the first time.
        let right = std::thread::spawn({
            let (polkit, name) = (polkit.clone(), name.clone());
            move || begin(&polkit, &name, "c1")
        });
        let Some(News::Ask(_, Asking::Open { answers, heading, .. })) = block_on(news.next())
        else {
            panic!("no dialog")
        };
        assert_eq!(heading, "Enter your password", "it asks for the user's own password");
        answers.send(typed("right")).unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(_, Asking::Close))));
        assert!(right.join().unwrap().is_ok());

        // Cancelled by polkit while the dialog waits: the dialog closes, and
        // the request ends as cancelled.
        let waiting = std::thread::spawn({
            let (polkit, name) = (polkit.clone(), name.clone());
            move || begin(&polkit, &name, "c2")
        });
        let Some(News::Ask(_, Asking::Open { answers, .. })) = block_on(news.next()) else {
            panic!("no dialog")
        };
        polkit
            .call_method(Some(name.as_str()), PATH, Some(AGENT), "CancelAuthentication", &("c2",))
            .unwrap();
        assert!(matches!(block_on(news.next()), Some(News::Ask(c, Asking::Close)) if c == "c2"));
        // What the model does on Close: the dialog, and its answers, go.
        drop(answers);
        let Err(zbus::Error::MethodError(name, _, _)) = waiting.join().unwrap() else {
            panic!("not an error")
        };
        assert_eq!(name.as_str(), "org.freedesktop.PolicyKit1.Error.Cancelled");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
