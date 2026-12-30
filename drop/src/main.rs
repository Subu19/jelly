//! `jelly-dropd`: sends and receives files and texts over the local network,
//! in LocalSend's language, so phones keep the app they have. It has no
//! window: the shell shows it, over D-Bus (bus.rs). See docs/drop.md.
//!
//! It runs unseen on purpose, or a phone could not find this computer. So it
//! sleeps on its sockets: no timer runs unless a question or a transfer does.

mod bus;
mod engine;
mod files;
mod rules;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    pin::pin,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use bus::{Ask, Bus, Reply};
use engine::{Answer, Heard, Inlet, Me, Net, Offer, Parcel, Sender, Step};
use rules::{Nags, Receive, Verdict, judge, path_of, shown, shown_name};

/// No answer for this long is a no.
const ANSWER_IN: Duration = Duration::from_secs(60);
/// How often what moves is told while it moves.
const TELL_EVERY: Duration = Duration::from_millis(500);
/// With receiving off, how long the port stays open after a look around.
const LINGER: Duration = Duration::from_secs(120);
const RECENT: usize = 20;
const NAMES_SHOWN: usize = 20;
/// Nobody sends more at once by hand.
const FILES_MOST: usize = 10_000;

const NOT_NEAR: &str = "That device is not near";

/// `~/.config/jelly/drop.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    receive: Receive,
    /// What others see. Never the user's name unless they put it here.
    name: String,
    /// Where things land; empty is Downloads.
    folder: String,
    trusted: Vec<Trusted>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            receive: Receive::Everyone,
            name: "Jelly".into(),
            folder: String::new(),
            trusted: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Trusted {
    fingerprint: String,
    name: String,
    /// Its own folder; empty is the usual one.
    #[serde(default)]
    folder: String,
}

impl Settings {
    fn trusted(&self, fingerprint: Option<&str>) -> Option<&Trusted> {
        let fingerprint = fingerprint?;
        self.trusted.iter().find(|one| one.fingerprint.eq_ignore_ascii_case(fingerprint))
    }

    fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::read(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                log::error!("{}: {err}", path.display());
                Self::shut()
            }
        }
    }

    /// Settings that cannot be read may have said "off": nobody is let in.
    fn read(text: &str) -> Self {
        serde_json::from_str(text).unwrap_or_else(|err| {
            log::error!("drop.json cannot be read, receiving is off: {err}");
            Self::shut()
        })
    }

    fn shut() -> Self {
        Self { receive: Receive::Off, ..Self::default() }
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, path)
    }
}

pub enum Event {
    Asked(Ask, oneshot::Sender<Reply>),
    Heard(Heard),
    /// A file is in its place, or why it is not.
    Filed {
        session: String,
        result: Result<PathBuf, String>,
    },
    Received {
        session: String,
        bytes: u64,
    },
    Step {
        id: String,
        step: Step,
    },
    Sent {
        id: String,
        result: Result<(), String>,
    },
    /// The networks changed. `moved`: to another one, or awake again.
    Network {
        open: bool,
        moved: bool,
    },
}

/// What is to be sent, and to whom, as it was asked for.
#[derive(Clone)]
struct Parting {
    to: String,
    paths: Vec<PathBuf>,
    text: String,
}

/// Waits for its device to be near again.
/// shortcut: forgotten when the session ends; keep it in a file if that is missed.
struct Later {
    id: String,
    with: String,
    what: String,
    parting: Parting,
}

impl From<Heard> for Event {
    fn from(heard: Heard) -> Self {
        Event::Heard(heard)
    }
}

struct Question {
    id: String,
    from: Sender,
    files: HashMap<String, Offer>,
    text: Option<String>,
    answer: Answer,
    asked: Instant,
    /// The first of the names, safe to show.
    names: Vec<String>,
}

struct Coming {
    id: String,
    from: Sender,
    files: HashMap<String, Offer>,
    folder: PathBuf,
    /// The folders that were sent, by the name they were sent under.
    tops: HashMap<String, PathBuf>,
    landed: Vec<PathBuf>,
    failed: usize,
    under_way: usize,
    /// The engine is done with it, by the sender's wish if true. The files
    /// still being written may not be.
    ended: Option<bool>,
    bytes: u64,
    total: u64,
    /// When a file last ended, for a sender that never comes with the rest.
    since: Instant,
    stop: CancellationToken,
}

struct Going {
    id: String,
    to: String,
    what: String,
    parting: Parting,
    /// It waited for its device: if that is gone again, it waits on.
    later: bool,
    bytes: u64,
    total: u64,
    /// The receiver's address and its name for this, once it said yes.
    session: Option<(String, String)>,
    stop: CancellationToken,
    refused: CancellationToken,
}

/// What is told over D-Bus.
#[derive(Serialize)]
struct State<'a> {
    version: u32,
    receiving: bool,
    /// Why it is not, though it should be.
    problem: &'a str,
    /// On a Wi-Fi without a password only trusted devices may send.
    open_wifi: bool,
    settings: &'a Settings,
    devices: Vec<DeviceTold>,
    question: Option<QuestionTold>,
    transfers: Vec<TransferTold>,
    waiting: Vec<WaitingTold>,
    recent: &'a VecDeque<Recent>,
}

#[derive(Serialize)]
struct DeviceTold {
    fingerprint: String,
    name: String,
    model: String,
    kind: &'static str,
    trusted: bool,
}

#[derive(Serialize)]
struct QuestionTold {
    id: String,
    from: String,
    /// Only a device that proves who it is can be trusted.
    can_trust: bool,
    /// It has the name of a device that is trusted, and is not it.
    name_taken: bool,
    text: bool,
    count: usize,
    bytes: u64,
    names: Vec<String>,
    room: bool,
}

#[derive(Serialize)]
struct TransferTold {
    id: String,
    with: String,
    what: String,
    sending: bool,
    /// Sending, and not answered yet.
    waiting: bool,
    bytes: u64,
    total: u64,
}

#[derive(Serialize)]
struct WaitingTold {
    id: String,
    to: String,
    with: String,
    what: String,
}

#[derive(Serialize)]
struct Recent {
    id: String,
    with: String,
    sending: bool,
    what: String,
    /// To whom it did not go, to try again.
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    /// What came, a sent folder as one; or what was not sent.
    paths: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

struct Drop {
    to: mpsc::Sender<Event>,
    settings: Settings,
    settings_path: PathBuf,
    identity: PathBuf,
    port: Option<u16>,
    net: Option<Net>,
    problem: String,
    nags: Nags,
    question: Option<Question>,
    coming: Option<Coming>,
    going: Vec<Going>,
    waiting: Vec<Later>,
    recent: VecDeque<Recent>,
    open_wifi: bool,
    /// When it was last asked for something.
    used: Instant,
    /// Off, and nobody wants anything: the program ends.
    done: bool,
    tasks: TaskTracker,
    sent_count: u64,
    /// When to start anew on another network.
    renew: Option<Instant>,
    /// With receiving off: until when the port stays open.
    lingers: Option<Instant>,
}

impl Drop {
    fn me(&self) -> Result<Arc<Me>, String> {
        let name = shown(&self.settings.name, 60);
        let name = if name.is_empty() { "Jelly".into() } else { name };
        Me::load(&self.identity, name, self.port).map(Arc::new)
    }

    async fn start(&mut self) -> Result<(), String> {
        if self.net.is_some() {
            return Ok(());
        }
        let started = match self.me() {
            Ok(me) => Net::start(me, self.to.clone()).await,
            Err(err) => Err(err),
        };
        match started {
            Ok(net) => {
                net.hello();
                self.net = Some(net);
                self.problem.clear();
                Ok(())
            }
            Err(err) => {
                log::error!("Not on the network: {err}");
                let err = match err.contains("in use") {
                    true => {
                        "Another program has Drop's place, LocalSend most likely. Close it".into()
                    }
                    false => err,
                };
                self.problem = err.clone();
                Err(err)
            }
        }
    }

    async fn stop(&mut self) {
        if let Some(net) = self.net.take() {
            net.stop().await;
        }
    }

    /// Not in the middle of something: then once that has ended.
    async fn restart(&mut self) {
        if self.busy() {
            self.renew = Some(Instant::now() + ANSWER_IN);
            return;
        }
        self.renew = None;
        self.stop().await;
        if self.settings.receive != Receive::Off || self.lingers.is_some() {
            let _ = self.start().await;
        }
    }

    fn busy(&self) -> bool {
        self.question.is_some() || self.coming.is_some() || !self.going.is_empty()
    }

    /// The next moment something is due. None, as almost always: it sleeps.
    fn due(&self) -> Option<Instant> {
        let question = self.question.as_ref().map(|question| question.asked + ANSWER_IN);
        let coming = self.coming.as_ref().filter(|coming| coming.under_way == 0);
        let coming = coming.map(|coming| coming.since + files::STALL);
        let off = self.settings.receive == Receive::Off && self.net.is_none() && !self.busy();
        let ends = off.then(|| self.used + LINGER);
        [question, coming, self.renew, self.lingers, ends].into_iter().flatten().min()
    }

    async fn on_due(&mut self, now: Instant) {
        if let Some(question) = self.question.take_if(|question| question.asked + ANSWER_IN <= now)
        {
            self.decline(question);
        }
        let stalled =
            |coming: &mut Coming| coming.under_way == 0 && coming.since + files::STALL <= now;
        if let Some(coming) = self.coming.take_if(stalled) {
            self.stop_coming(coming, Some("It stopped coming".into()));
        }
        if self.lingers.is_some_and(|until| until <= now) {
            self.lingers = self.busy().then(|| now + LINGER);
            if self.lingers.is_none() && self.settings.receive == Receive::Off {
                self.stop().await;
            }
        }
        if self.renew.is_some_and(|at| at <= now) {
            self.restart().await;
        }
        let off = self.settings.receive == Receive::Off && self.net.is_none() && !self.busy();
        self.done = off && self.used + LINGER <= now;
    }

    /// Who may send here and now.
    fn receive(&self) -> Receive {
        match self.settings.receive {
            Receive::Everyone if self.open_wifi => Receive::Trusted,
            receive => receive,
        }
    }

    fn folder_for(&self, from: &Sender) -> PathBuf {
        let own = self.settings.trusted(from.fingerprint.as_deref()).map(|one| one.folder.as_str());
        let folder = own.filter(|own| !own.is_empty()).unwrap_or(&self.settings.folder);
        if folder.is_empty() { downloads() } else { folder.into() }
    }

    async fn on(&mut self, event: Event) {
        match event {
            Event::Asked(ask, reply) => {
                self.used = Instant::now();
                let answer = self.asked(ask).await;
                let _ = reply.send(answer);
            }
            Event::Heard(heard) => self.heard(heard).await,
            Event::Received { session, bytes } => {
                if let Some(coming) = self.coming.as_mut().filter(|coming| coming.id == session) {
                    coming.bytes += bytes;
                }
            }
            Event::Filed { session, result } => {
                if let Some(coming) = self.coming.as_mut().filter(|coming| coming.id == session) {
                    coming.under_way -= 1;
                    coming.since = Instant::now();
                    match result {
                        Ok(path) => coming.landed.push(path),
                        Err(err) => {
                            log::warn!("A file did not arrive: {err}");
                            coming.failed += 1;
                        }
                    }
                }
                self.finish();
            }
            Event::Step { id, step } => {
                if let Some(going) = self.going.iter_mut().find(|going| going.id == id) {
                    match step {
                        Step::Accepted { host, session, bytes } => {
                            going.session = Some((host, session));
                            going.total = bytes;
                        }
                        Step::Sent(bytes) => going.bytes += bytes,
                    }
                }
            }
            Event::Sent { id, result } => {
                if let Some(at) = self.going.iter().position(|going| going.id == id) {
                    let going = self.going.remove(at);
                    let away = result.as_ref().is_err_and(|err| err == engine::AWAY);
                    if going.later && away {
                        let Going { id, to: with, what, parting, .. } = going;
                        self.waiting.insert(0, Later { id, with, what, parting });
                        return;
                    }
                    let kept = result.is_err().then_some(going.parting.clone());
                    let (to, paths, text) =
                        kept.map_or((None, Vec::new(), None), |Parting { to, paths, text }| {
                            (Some(to), paths, Some(text).filter(|text| !text.is_empty()))
                        });
                    self.remember(Recent {
                        id,
                        with: going.to,
                        sending: true,
                        what: going.what,
                        to,
                        paths,
                        text,
                        error: result.err(),
                    });
                    // A device takes one at a time.
                    self.send_waiting(&going.parting.to).await;
                }
            }
            // It says so several times over: once it has settled is enough.
            Event::Network { open, moved } => {
                self.open_wifi = open;
                if moved {
                    self.renew = Some(Instant::now() + Duration::from_secs(2));
                }
            }
        }
    }

    async fn heard(&mut self, heard: Heard) {
        match heard {
            Heard::Device(fingerprint) => self.send_waiting(&fingerprint).await,
            // What is told next leaves out who has gone.
            Heard::Looked => {}
            Heard::Question { id, from, files, text, answer } => {
                if files.len() > FILES_MOST {
                    return answer.decline();
                }
                let who = keys(&from);
                let trusted = self.settings.trusted(from.fingerprint.as_deref()).is_some();
                let muted = self.nags.muted(&who, Instant::now());
                let near = rules::near(from.ip, &own_v6());
                let mut names: Vec<_> =
                    files.values().map(|file| shown_name(&file.name, 60)).collect();
                names.sort();
                names.truncate(NAMES_SHOWN);
                let asked = Instant::now();
                let question = Question { id, from, files, text, answer, asked, names };
                match judge(self.receive(), trusted, muted, near) {
                    Verdict::Refuse => question.answer.decline(),
                    Verdict::Take => {
                        let folder = self.folder_for(&question.from);
                        if let Err(why) = self.take(question, folder).await {
                            log::warn!("Asking instead: {why}");
                        }
                    }
                    Verdict::Ask => self.question = Some(question),
                }
            }
            Heard::Withdrawn { id } => {
                // It asked, all the same: hanging up is no way to go on asking.
                if let Some(question) = self.question.take_if(|question| question.id == id) {
                    self.nags.refused(&keys(&question.from), Instant::now());
                }
            }
            Heard::File { session, file, inlet } => self.file(session, file, inlet).await,
            Heard::Ended { session, cancelled } => {
                if let Some(coming) = self.coming.as_mut().filter(|coming| coming.id == session) {
                    coming.ended = Some(cancelled);
                    if cancelled {
                        coming.stop.cancel();
                    }
                }
                self.finish();
            }
            Heard::Refused { host, session } => {
                for going in &self.going {
                    if going.session.as_ref().is_some_and(|(h, s)| *h == host && *s == session) {
                        going.refused.cancel();
                    }
                }
            }
            Heard::Deaf(why) => {
                log::warn!("{why}");
                self.renew = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    }

    /// Says yes. Where it cannot, the question stays and waits for another answer.
    async fn take(&mut self, question: Question, folder: PathBuf) -> Result<(), String> {
        let with = shown(&question.from.name, 60);
        if let Some(text) = question.text {
            if question.answer.accept_text() {
                let (id, what) = (question.id, "Text".into());
                let recent = Recent {
                    id,
                    with,
                    sending: false,
                    what,
                    to: None,
                    paths: Vec::new(),
                    text: Some(text),
                    error: None,
                };
                self.remember(recent);
            }
            return Ok(());
        }
        let total = total(&question.files);
        if let Err(err) = tokio::fs::create_dir_all(&folder).await {
            self.question = Some(question);
            return Err(format!("{}: {err}", folder.display()));
        }
        if !files::has_room(&folder, total) {
            self.question = Some(question);
            return Err("There is not enough room on the disk".into());
        }
        if question.answer.accept(question.files.keys().cloned().collect()) {
            // One that has ended, its last file about to be told.
            if let Some(old) = self.coming.take() {
                self.came(old, None);
            }
            self.coming = Some(Coming {
                id: question.id,
                from: question.from,
                files: question.files,
                folder,
                tops: HashMap::new(),
                landed: Vec::new(),
                failed: 0,
                under_way: 0,
                ended: None,
                bytes: 0,
                total,
                since: Instant::now(),
                stop: CancellationToken::new(),
            });
        }
        Ok(())
    }

    fn decline(&mut self, question: Question) {
        self.nags.refused(&keys(&question.from), Instant::now());
        question.answer.decline();
    }

    async fn file(&mut self, session: String, file: String, inlet: Inlet) {
        // One that is not expected: letting go of the inlet refuses it.
        let Some(coming) = self.coming.as_mut().filter(|coming| coming.id == session) else {
            return;
        };
        let Some(offer) = coming.files.get(&file) else { return };
        let mut parts = path_of(&offer.name);
        let name = parts.pop().unwrap_or_default();
        let folder = match place(&coming.folder, &mut coming.tops, &parts).await {
            Ok(folder) => folder,
            Err(err) => {
                log::error!("{}: {err}", coming.folder.display());
                coming.failed += 1;
                return;
            }
        };
        let Some((chunks, outcome)) = inlet.open() else { return };
        coming.under_way += 1;
        let expected = files::Expected { name, size: offer.size, sha256: offer.sha256.clone() };
        let (to, stop) = (self.to.clone(), coming.stop.clone());
        self.tasks.spawn(async move {
            let mut tell = Pace::default();
            let result = files::receive(&folder, &expected, chunks, &stop, |bytes| {
                if let Some(bytes) = tell.add(bytes) {
                    tell.give_back(
                        to.try_send(Event::Received { session: session.clone(), bytes }).is_err(),
                        bytes,
                    );
                }
            })
            .await;
            let said = result.as_ref().map(|_| ()).map_err(String::clone);
            let _ = to.send(Event::Received { session: session.clone(), bytes: tell.rest() }).await;
            // Before the engine knows: it may end the whole transfer on this.
            let _ = to.send(Event::Filed { session, result }).await;
            outcome.tell(said);
        });
    }

    /// Tells how it went, once the last file is written or given up.
    fn finish(&mut self) {
        let done = |coming: &mut Coming| coming.ended.is_some() && coming.under_way == 0;
        if let Some(coming) = self.coming.take_if(done) {
            let error = match (coming.ended, coming.failed) {
                (Some(true), _) => Some("The other side stopped it".into()),
                (_, 0) => None,
                (_, failed) => Some(format!("{failed} of {} did not arrive", coming.files.len())),
            };
            self.came(coming, error);
        }
    }

    fn stop_coming(&mut self, coming: Coming, why: Option<String>) {
        coming.stop.cancel();
        if let Some(net) = &self.net {
            net.cancel(coming.id.clone(), coming.from.clone());
        }
        self.came(coming, why);
    }

    fn came(&mut self, coming: Coming, error: Option<String>) {
        let with = shown(&coming.from.name, 60);
        let what = what(coming.files.values().map(|file| file.name.as_str()));
        let mut paths: Vec<PathBuf> = Vec::new();
        for path in coming.landed {
            let top = coming.tops.values().find(|top| path.starts_with(top));
            let path = top.cloned().unwrap_or(path);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        self.remember(Recent {
            id: coming.id,
            with,
            sending: false,
            what,
            to: None,
            paths,
            text: None,
            error,
        });
    }

    fn remember(&mut self, recent: Recent) {
        self.recent.push_front(recent);
        self.recent.truncate(RECENT);
    }

    async fn asked(&mut self, ask: Ask) -> Reply {
        let done = Ok(String::new());
        match ask {
            Ask::Accept { id, folder, trust } => {
                let question =
                    self.question.take_if(|question| question.id == id).ok_or("That has passed")?;
                let own = question.from.fingerprint.clone();
                let folder =
                    if folder.is_empty() { self.folder_for(&question.from) } else { folder.into() };
                let (name, who) = (shown(&question.from.name, 60), keys(&question.from));
                self.take(question, folder).await?;
                self.nags.forget(&who);
                if let Some(fingerprint) =
                    own.filter(|own| trust && self.settings.trusted(Some(own)).is_none())
                {
                    self.settings.trusted.push(Trusted {
                        fingerprint,
                        name,
                        folder: String::new(),
                    });
                    self.settings.save(&self.settings_path).map_err(|err| err.to_string())?;
                }
                done
            }
            Ask::Decline { id, today } => {
                let question =
                    self.question.take_if(|question| question.id == id).ok_or("That has passed")?;
                if today {
                    self.nags.mute(&keys(&question.from), Instant::now() + rules::A_DAY);
                }
                self.decline(question);
                done
            }
            Ask::Cancel { id } => {
                if let Some(coming) = self.coming.take_if(|coming| coming.id == id) {
                    self.stop_coming(coming, Some("Cancelled".into()));
                } else if let Some(going) = self.going.iter().find(|going| going.id == id) {
                    going.stop.cancel();
                } else {
                    self.waiting.retain(|later| later.id != id);
                }
                done
            }
            Ask::Look => {
                self.linger();
                self.start().await?;
                if let Some(net) = &self.net {
                    net.look();
                }
                done
            }
            Ask::Send { to, paths, text } => {
                self.linger();
                self.start().await?;
                let paths = paths.into_iter().map(PathBuf::from).collect();
                self.send(Parting { to, paths, text }, None).await
            }
            Ask::SendLater { to, paths, text } => {
                let with = self.settings.trusted(Some(&to)).ok_or("Only for a device you trust")?;
                let with = with.name.clone();
                if self.settings.receive == Receive::Off {
                    return Err("Drop is off, so it would not hear that device".into());
                }
                if paths.is_empty() && text.is_empty() {
                    return Err("There is nothing to send".into());
                }
                let what = match paths.is_empty() {
                    true => "Text".into(),
                    false => what(paths.iter().map(|path| path.rsplit('/').next().unwrap_or(path))),
                };
                self.sent_count += 1;
                let id = format!("send-{}", self.sent_count);
                let paths = paths.into_iter().map(PathBuf::from).collect();
                let parting = Parting { to, paths, text };
                self.waiting.push(Later { id: id.clone(), with, what, parting });
                Ok(id)
            }
            Ask::Renew => {
                self.restart().await;
                done
            }
            Ask::Set { settings } => {
                let new: Settings =
                    serde_json::from_str(&settings).map_err(|err| err.to_string())?;
                if !new.folder.is_empty() && !Path::new(&new.folder).is_absolute() {
                    return Err("The folder needs its whole path".into());
                }
                new.save(&self.settings_path).map_err(|err| err.to_string())?;
                let old = std::mem::replace(&mut self.settings, new);
                if self.settings.receive == Receive::Off {
                    if let Some(question) = self.question.take() {
                        question.answer.decline();
                    }
                    if let Some(coming) = self.coming.take() {
                        self.stop_coming(coming, Some("Cancelled".into()));
                    }
                    // Off, it hears no device come near, and soon ends.
                    for later in std::mem::take(&mut self.waiting) {
                        self.not_sent(later, "Drop was turned off".into());
                    }
                }
                if (old.receive == Receive::Off) != (self.settings.receive == Receive::Off)
                    || old.name != self.settings.name
                {
                    self.restart().await;
                }
                done
            }
        }
    }

    /// What waited for this device goes to it, the oldest first.
    async fn send_waiting(&mut self, fingerprint: &str) {
        let same = |to: &str| to.eq_ignore_ascii_case(fingerprint);
        if self.going.iter().any(|going| same(&going.parting.to)) {
            return;
        }
        let Some(at) = self.waiting.iter().position(|later| same(&later.parting.to)) else {
            return;
        };
        let later = self.waiting.remove(at);
        if let Err(err) = self.send(later.parting.clone(), Some(later.id.clone())).await {
            if err == NOT_NEAR {
                return self.waiting.insert(at, later);
            }
            self.not_sent(later, err);
        }
    }

    /// What waited will not go: it is said, with what it takes to try again.
    fn not_sent(&mut self, later: Later, err: String) {
        let Parting { to, paths, text } = later.parting;
        self.remember(Recent {
            id: later.id,
            with: later.with,
            sending: true,
            what: later.what,
            to: Some(to),
            paths,
            text: Some(text).filter(|text| !text.is_empty()),
            error: Some(err),
        });
    }

    /// Gives the transfer's id: `waited`, if it already has one.
    async fn send(&mut self, parting: Parting, waited: Option<String>) -> Reply {
        let near = self.net.as_ref().and_then(|net| net.device(&parting.to)).ok_or(NOT_NEAR)?;
        let me = self.me()?;
        let (parcel, what, total) = if parting.paths.is_empty() {
            let text = parting.text.clone();
            if text.is_empty() {
                return Err("There is nothing to send".into());
            }
            let total = text.len() as u64;
            (Parcel::Text(text), "Text".to_string(), total)
        } else {
            let paths = parting.paths.clone();
            let found = tokio::task::spawn_blocking(move || files::gather(&paths)).await;
            let found = found.map_err(|err| err.to_string())?.map_err(|err| err.to_string())?;
            if found.is_empty() {
                return Err("There is nothing to send".into());
            }
            let total = found.iter().map(|file| file.2).sum();
            let what = what(found.iter().map(|file| file.1.as_str()));
            (Parcel::Files(found), what, total)
        };
        let later = waited.is_some();
        let id = waited.unwrap_or_else(|| {
            self.sent_count += 1;
            format!("send-{}", self.sent_count)
        });
        let going = Going {
            id: id.clone(),
            to: shown(near.name(), 60),
            what,
            parting,
            later,
            bytes: 0,
            total,
            session: None,
            stop: CancellationToken::new(),
            refused: CancellationToken::new(),
        };
        let (stop, refused, events, name) =
            (going.stop.clone(), going.refused.clone(), self.to.clone(), id.clone());
        self.going.push(going);
        self.tasks.spawn(async move {
            let (steps, step_id) = (events.clone(), name.clone());
            let pace = Arc::new(std::sync::Mutex::new(Pace::default()));
            let step = move |step| {
                let id = step_id.clone();
                match step {
                    // Only the picture of it: a full queue may drop one.
                    Step::Sent(bytes) => {
                        let mut pace = pace.lock().unwrap_or_else(|err| err.into_inner());
                        let Some(bytes) = pace.add(bytes) else { return };
                        let _ = steps.try_send(Event::Step { id, step: Step::Sent(bytes) });
                    }
                    // Without its session, the other side could not cancel it.
                    step => {
                        let steps = steps.clone();
                        tokio::spawn(async move { steps.send(Event::Step { id, step }).await });
                    }
                }
            };
            let result = engine::send(me, near, parcel, stop, refused, step).await;
            let _ = events.send(Event::Sent { id: name, result }).await;
        });
        Ok(id)
    }

    fn linger(&mut self) {
        if self.settings.receive == Receive::Off {
            self.lingers = Some(Instant::now() + LINGER);
        }
    }

    fn told(&self) -> String {
        let trusted = |print: &str| self.settings.trusted(Some(print)).is_some();
        let devices = self.net.as_ref().map(|net| net.devices(trusted)).unwrap_or_default();
        let devices = devices.iter().map(|near| DeviceTold {
            fingerprint: near.fingerprint().into(),
            name: shown(near.name(), 60),
            model: shown(near.model(), 60),
            kind: near.kind(),
            trusted: self.settings.trusted(Some(near.fingerprint())).is_some(),
        });
        let question = self.question.as_ref().map(|question| {
            let bytes = total(&question.files);
            let name = shown(&question.from.name, 60);
            let same = |one: &&Trusted| one.name.trim().eq_ignore_ascii_case(name.trim());
            let trusted = self.settings.trusted(question.from.fingerprint.as_deref()).is_some();
            QuestionTold {
                id: question.id.clone(),
                name_taken: !trusted && self.settings.trusted.iter().any(|one| same(&one)),
                from: name,
                can_trust: question.from.fingerprint.is_some(),
                text: question.text.is_some(),
                count: question.files.len(),
                bytes,
                names: question.names.clone(),
                room: question.text.is_some()
                    || files::has_room(&self.folder_for(&question.from), bytes),
            }
        });
        let coming = self.coming.iter().map(|coming| TransferTold {
            id: coming.id.clone(),
            with: shown(&coming.from.name, 60),
            what: what(coming.files.values().map(|file| file.name.as_str())),
            sending: false,
            waiting: false,
            bytes: coming.bytes,
            total: coming.total,
        });
        let going = self.going.iter().map(|going| TransferTold {
            id: going.id.clone(),
            with: going.to.clone(),
            what: going.what.clone(),
            sending: true,
            waiting: going.session.is_none(),
            bytes: going.bytes,
            total: going.total,
        });
        let waiting = self.waiting.iter().map(|later| WaitingTold {
            id: later.id.clone(),
            to: later.parting.to.clone(),
            with: later.with.clone(),
            what: later.what.clone(),
        });
        let state = State {
            version: 1,
            receiving: self.net.is_some() && self.settings.receive != Receive::Off,
            problem: &self.problem,
            open_wifi: self.open_wifi,
            settings: &self.settings,
            devices: devices.collect(),
            question,
            transfers: coming.chain(going).collect(),
            waiting: waiting.collect(),
            recent: &self.recent,
        };
        serde_json::to_string(&state).unwrap_or_default()
    }
}

/// Gathers small amounts, so what moves is told twice a second and not for
/// every chunk.
#[derive(Default)]
struct Pace {
    gathered: u64,
    told: Option<Instant>,
}

impl Pace {
    fn add(&mut self, bytes: u64) -> Option<u64> {
        self.gathered += bytes;
        if self.told.is_some_and(|told| told.elapsed() < TELL_EVERY) {
            return None;
        }
        self.told = Some(Instant::now());
        Some(self.rest())
    }

    fn give_back(&mut self, lost: bool, bytes: u64) {
        if lost {
            self.gathered += bytes;
        }
    }

    fn rest(&mut self) -> u64 {
        std::mem::take(&mut self.gathered)
    }
}

/// What one sender is known by: its certificate, which costs nothing to make
/// anew, and its address.
fn keys(from: &Sender) -> Vec<String> {
    from.fingerprint.clone().into_iter().chain([from.ip.to_string()]).collect()
}

fn own_v6() -> Vec<std::net::Ipv6Addr> {
    rules::own_v6(&std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default())
}

fn total(files: &HashMap<String, Offer>) -> u64 {
    files.values().fold(0, |sum, file| sum.saturating_add(file.size))
}

/// "photo.jpg", or "3 items".
fn what<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let tops: HashSet<String> = names.map(|name| path_of(name).swap_remove(0)).collect();
    match tops.len() {
        1 => tops.into_iter().next().map(|name| shown(&name, 80)).unwrap_or_default(),
        count => format!("{count} items"),
    }
}

/// The folder a file goes into. A sent folder is always a new one.
async fn place(
    folder: &Path,
    tops: &mut HashMap<String, PathBuf>,
    parts: &[String],
) -> std::io::Result<PathBuf> {
    let Some((top, below)) = parts.split_first() else { return Ok(folder.into()) };
    let made = match tops.get(top) {
        Some(made) => made.clone(),
        None => {
            let made = files::new_folder(folder, top).await?;
            tops.insert(top.clone(), made.clone());
            made
        }
    };
    let place = below.iter().fold(made, |path, part| path.join(part));
    tokio::fs::create_dir_all(&place).await?;
    Ok(place)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn base(name: &str, usual: &str) -> PathBuf {
    let set = std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    set.unwrap_or_else(|| home().join(usual))
}

/// Downloads, as `user-dirs.dirs` names it in the user's language.
fn downloads() -> PathBuf {
    let text = std::fs::read_to_string(base("XDG_CONFIG_HOME", ".config").join("user-dirs.dirs"))
        .unwrap_or_default();
    let named = text.lines().find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="));
    let named =
        named.map(|value| value.trim_matches('"').replace("$HOME", &home().to_string_lossy()));
    named
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join("Downloads"))
}

const NM: &str = "org.freedesktop.NetworkManager";

/// NetworkManager tells when the network is another one, and after sleep.
async fn watch_network(to: mpsc::Sender<Event>) -> zbus::Result<()> {
    let bus = zbus::Connection::system().await?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NM)?
        .path("/org/freedesktop/NetworkManager")?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut changes = zbus::MessageStream::for_match_rule(rule, &bus, None).await?;
    let mut moved = false;
    // NetworkManager is there: when it then does not tell, careful.
    let mut answers = false;
    loop {
        let open = match open_wifi(&bus).await {
            Ok(open) => open,
            Err(err) => {
                log::info!("Whether the Wi-Fi has a password is not told: {err}");
                answers
            }
        };
        if to.send(Event::Network { open, moved }).await.is_err() {
            return Ok(());
        }
        loop {
            let Some(change) = changes.next().await else { return Ok(()) };
            let change = change?;
            answers = true;
            type Changed<'a> = (String, HashMap<String, zbus::zvariant::Value<'a>>, Vec<String>);
            let body = change.body();
            let Ok((_, changed, _)) = body.deserialize::<Changed>() else { continue };
            moved = changed.contains_key("PrimaryConnection");
            if moved || changed.contains_key("ActiveConnections") {
                break;
            }
        }
    }
}

/// On a Wi-Fi that anyone may join.
async fn open_wifi(bus: &zbus::Connection) -> zbus::Result<bool> {
    use zbus::zvariant::OwnedObjectPath;
    let at = |path: OwnedObjectPath, kind: &'static str| async move {
        zbus::Proxy::new(bus, NM, path, format!("{NM}{kind}")).await
    };
    let nm = zbus::Proxy::new(bus, NM, "/org/freedesktop/NetworkManager", NM).await?;
    for active in nm.get_property::<Vec<OwnedObjectPath>>("ActiveConnections").await? {
        let active = at(active, ".Connection.Active").await?;
        if active.get_property::<String>("Type").await? != "802-11-wireless" {
            continue;
        }
        let point: OwnedObjectPath = active.get_property("SpecificObject").await?;
        // This computer's own hotspot joined no one's.
        if point.as_str() == "/" {
            continue;
        }
        let open = async {
            let point = at(point, ".AccessPoint").await?;
            let flags: u32 = point.get_property("Flags").await?;
            let wpa: u32 = point.get_property("WpaFlags").await?;
            let rsn: u32 = point.get_property("RsnFlags").await?;
            zbus::Result::Ok(rules::open(flags, wpa | rsn))
        };
        // Not told: careful.
        if open.await.unwrap_or(true) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// One thread carries it all: it waits far more than it works.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // For the updater: one that cannot even start is not installed.
    if std::env::args().nth(1).is_some_and(|arg| arg == "--version") {
        println!("jelly-dropd {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let settings_path = base("XDG_CONFIG_HOME", ".config").join("jelly/drop.json");
    let (to, mut events) = mpsc::channel(64);
    let mut drop = Drop {
        to: to.clone(),
        settings: Settings::load(&settings_path),
        settings_path,
        identity: base("XDG_STATE_HOME", ".local/state").join("jelly/drop"),
        // For tests, and two of them on one computer.
        port: std::env::var("JELLY_DROP_PORT").ok().and_then(|port| port.parse().ok()),
        net: None,
        problem: String::new(),
        nags: Nags::default(),
        question: None,
        coming: None,
        going: Vec::new(),
        waiting: Vec::new(),
        open_wifi: false,
        used: Instant::now(),
        done: false,
        recent: VecDeque::new(),
        tasks: TaskTracker::new(),
        sent_count: 0,
        renew: None,
        lingers: None,
    };
    let (told, state) = watch::channel(drop.told());
    // A second one finds the name taken and ends here.
    let bus = zbus::connection::Builder::session()?
        .serve_at(bus::PATH, Bus { to: to.clone(), state })?
        .name(bus::NAME)?
        .build()
        .await?;
    let shown = bus.object_server().interface::<_, Bus>(bus::PATH).await?;

    // Before anyone can ask. Without NetworkManager nothing is known, and it asks.
    let network = async { open_wifi(&zbus::Connection::system().await?).await };
    let network = tokio::time::timeout(Duration::from_secs(3), network).await;
    drop.open_wifi = matches!(network, Ok(Ok(true)));
    if drop.settings.receive != Receive::Off {
        let _ = drop.start().await;
    }
    tokio::spawn(async move {
        if let Err(err) = watch_network(to).await {
            log::info!("Changes of the network are not told: {err}");
        }
    });

    let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = pin!(tokio::signal::ctrl_c());
    loop {
        let now = drop.told();
        if *told.borrow() != now {
            let _ = Bus::changed(shown.signal_emitter(), &now).await;
            told.send_replace(now);
        }
        let due = drop.due();
        tokio::select! {
            Some(event) = events.recv() => drop.on(event).await,
            // cost: one deadline, only while a question, a transfer or a new network waits.
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now).into()), if due.is_some() => {
                drop.on_due(Instant::now()).await;
                if drop.done {
                    break;
                }
            }
            _ = stop.recv() => break,
            _ = &mut interrupt => break,
        }
    }

    // What is half done is taken away before it ends.
    if let Some(coming) = drop.coming.take() {
        drop.stop_coming(coming, None);
    }
    drop.going.iter().for_each(|going| going.stop.cancel());
    events.close();
    drop.tasks.close();
    let _ = tokio::time::timeout(Duration::from_secs(3), drop.tasks.wait()).await;
    drop.stop().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_cannot_be_read_let_nobody_in() {
        assert_eq!(Settings::read("{ not json").receive, Receive::Off);
        assert_eq!(Settings::read(r#"{"receive":"sometimes"}"#).receive, Receive::Off);
        assert_eq!(Settings::read("{}").receive, Receive::Everyone);
        assert_eq!(Settings::read(r#"{"receive":"trusted","later":1}"#).receive, Receive::Trusted);
    }

    #[test]
    fn what_comes_is_named_in_a_word() {
        assert_eq!(what(["a.jpg"].into_iter()), "a.jpg");
        assert_eq!(what(["trip/a.jpg", "trip/b.jpg"].into_iter()), "trip");
        assert_eq!(what(["a.jpg", "b.jpg", "c.jpg"].into_iter()), "3 items");
    }

    #[tokio::test]
    async fn a_sent_folder_is_a_new_one_even_beside_a_link() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/", dir.path().join("trip")).unwrap();
        let mut tops = HashMap::new();
        let parts = ["trip".to_string(), "day".to_string()];
        let into = place(dir.path(), &mut tops, &parts).await.unwrap();
        assert_eq!(into, dir.path().join("trip (2)/day"));
        assert_eq!(
            place(dir.path(), &mut tops, &parts[..1]).await.unwrap(),
            dir.path().join("trip (2)")
        );
    }
}
