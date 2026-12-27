//! `org.jelly.Drop`, how the island, Files and Settings reach Drop. All that
//! is to be shown is one JSON text: new fields do not break an older shell.

use tokio::sync::{mpsc, oneshot, watch};
use zbus::{fdo, interface, object_server::SignalEmitter};

use crate::Event;

pub const NAME: &str = "org.jelly.Drop";
pub const PATH: &str = "/org/jelly/Drop";

pub enum Ask {
    Accept { id: String, folder: String, trust: bool },
    Decline { id: String, today: bool },
    Cancel { id: String },
    Look,
    Send { to: String, paths: Vec<String>, text: String },
    SendLater { to: String, paths: Vec<String>, text: String },
    Renew,
    Set { settings: String },
}

pub type Reply = Result<String, String>;

pub struct Bus {
    pub to: mpsc::Sender<Event>,
    pub state: watch::Receiver<String>,
}

impl Bus {
    async fn ask(&self, ask: Ask) -> fdo::Result<String> {
        let gone = || fdo::Error::Failed("Drop is stopping".into());
        let (tx, rx) = oneshot::channel();
        self.to.send(Event::Asked(ask, tx)).await.map_err(|_| gone())?;
        rx.await.map_err(|_| gone())?.map_err(fdo::Error::Failed)
    }
}

#[interface(name = "org.jelly.Drop")]
impl Bus {
    /// Everything there is to show.
    async fn state(&self) -> String {
        self.state.borrow().clone()
    }

    /// Into `folder`, or the usual one if empty. `trust`: from now on, what
    /// this device sends comes in without asking.
    async fn accept(&self, id: String, folder: String, trust: bool) -> fdo::Result<()> {
        self.ask(Ask::Accept { id, folder, trust }).await.map(drop)
    }

    /// `today`: do not let it ask again today.
    async fn decline(&self, id: String, today: bool) -> fdo::Result<()> {
        self.ask(Ask::Decline { id, today }).await.map(drop)
    }

    async fn cancel(&self, id: String) -> fdo::Result<()> {
        self.ask(Ask::Cancel { id }).await.map(drop)
    }

    /// Looks for devices once. They are told in `Changed` as they answer.
    async fn look(&self) -> fdo::Result<()> {
        self.ask(Ask::Look).await.map(drop)
    }

    /// Sends files and folders, or a text, to a device's fingerprint. Gives
    /// the transfer's id.
    async fn send(&self, to: String, paths: Vec<String>, text: String) -> fdo::Result<String> {
        self.ask(Ask::Send { to, paths, text }).await
    }

    /// The same, once that device is near again. Only for a trusted one.
    async fn send_later(
        &self,
        to: String,
        paths: Vec<String>,
        text: String,
    ) -> fdo::Result<String> {
        self.ask(Ask::SendLater { to, paths, text }).await
    }

    /// Starts anew on the networks there are now, as when a hotspot was made.
    async fn renew(&self) -> fdo::Result<()> {
        self.ask(Ask::Renew).await.map(drop)
    }

    /// The whole of `settings` as it is in the state, changed.
    async fn set(&self, settings: String) -> fdo::Result<()> {
        self.ask(Ask::Set { settings }).await.map(drop)
    }

    #[zbus(signal)]
    pub async fn changed(emitter: &SignalEmitter<'_>, state: &str) -> zbus::Result<()>;
}
