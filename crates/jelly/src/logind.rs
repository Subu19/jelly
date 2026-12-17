//! The system's own session keeper: it says when the laptop goes to sleep,
//! and `loginctl` can lock and unlock through it.

use std::time::Duration;

use smithay::reexports::calloop::{
    channel::{self, Event},
    timer::{TimeoutAction, Timer},
};
use tracing::{info, warn};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedFd, OwnedObjectPath},
};

use crate::state::Jelly;

const NAME: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

enum Told {
    /// With what keeps it awake until we are done.
    Sleep(Option<OwnedFd>),
    Awake,
    Lock,
    Unlock,
}

fn hold(bus: &Connection) -> Option<OwnedFd> {
    let why = ("sleep", "Jelly", "Locking the screen", "delay");
    let reply = bus.call_method(Some(NAME), PATH, Some(MANAGER), "Inhibit", &why);
    let held = reply.and_then(|reply| reply.body().deserialize());
    held.inspect_err(|error| warn!("sleep may come before the lock: {error}")).ok()
}

fn listen(tell: &channel::Sender<Told>) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    let session: OwnedObjectPath = bus
        .call_method(Some(NAME), PATH, Some(MANAGER), "GetSession", &(id,))?
        .body()
        .deserialize()?;
    let rule = MatchRule::builder().msg_type(Type::Signal).sender(NAME)?.build();
    let signals = MessageIterator::for_match_rule(rule, &bus, None)?;
    let mut held = hold(&bus);
    for message in signals {
        let message = message?;
        let header = message.header();
        let ours = header.path().is_some_and(|path| *path == *session);
        let told = match header.member().map(|name| name.as_str()) {
            Some("PrepareForSleep") if message.body().deserialize::<bool>()? => {
                Told::Sleep(held.take())
            }
            Some("PrepareForSleep") => {
                held = hold(&bus);
                Told::Awake
            }
            Some("Lock") if ours => Told::Lock,
            Some("Unlock") if ours => Told::Unlock,
            _ => continue,
        };
        if tell.send(told).is_err() {
            break;
        }
    }
    Ok(())
}

pub fn start(jelly: &mut Jelly) {
    let (tell, told) = channel::channel();
    std::thread::spawn(move || {
        if let Err(error) = listen(&tell) {
            warn!("will not lock before sleep: {error}");
        }
    });
    let added = jelly.handle.insert_source(told, |event, _, jelly| match event {
        Event::Msg(Told::Sleep(held)) => {
            if jelly.config.idle.lock_before_sleep {
                jelly.lock();
            }
            // ponytail: long enough for the lock to be on screen. Wait for the
            // page flip itself if a window ever flashes up after sleep.
            let later = Timer::from_duration(Duration::from_millis(250));
            let added = jelly.handle.insert_source(later, move |_, _, _| {
                let _ = &held;
                TimeoutAction::Drop
            });
            if let Err(error) = added {
                warn!("could not set a timer: {error}");
            }
        }
        Event::Msg(Told::Awake) => {
            jelly.user_active();
            jelly.next_minute();
            jelly.queue_redraw();
        }
        Event::Msg(Told::Lock) => jelly.lock(),
        Event::Msg(Told::Unlock) => {
            info!("unlocked by the system");
            jelly.unlock();
        }
        Event::Closed => {}
    });
    if let Err(error) = added {
        warn!("cannot hear about sleep: {error}");
    }
}
