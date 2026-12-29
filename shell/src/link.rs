//! The connection to the compositor, and everything else that tells the shell
//! something new.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    sync::mpsc::{Receiver, Sender, channel},
};

use futures::channel::mpsc::UnboundedSender;
use jelly_core::{
    desktop::{Action, Adjust},
    ipc::{Event, OutputInfo, Panel, Reply, Request, State, socket_path},
};

use crate::{
    apps::AppEntry,
    device::{Battery, Flash},
    media::Track,
    notices::Notice,
};

pub enum News {
    /// The apps that record from a microphone now, by name.
    Listening(Vec<String>),
    /// The apps that look through a camera now, by the name of their program.
    Filming(Vec<String>),
    /// The app that plays sound now, by name, besides music or without it.
    /// The app heard loudest, and its window's app id when one was found.
    Sounding(Option<(String, Option<String>)>),
    State(State),
    Open(Panel),
    /// Open the Files window, or bring it forward.
    Files,
    /// Show these in Files: folders, or with `items` files in theirs.
    ShowFiles {
        paths: Vec<std::path::PathBuf>,
        items: bool,
    },
    /// Ask in Files whether to install this AppImage, or to take it out.
    Offer(std::path::PathBuf, crate::appimage::Offer),
    /// An app asks for a file: Files answers, in a window of its own.
    Pick(Box<crate::files::pick::Ask>, crate::files::pick::Answer),
    Adjust(Adjust),
    Clock(String),
    Battery(Battery),
    Flash(Flash),
    Track(Option<Track>),
    Notice(Notice),
    CloseNotice(u32),
    Copied(crate::copies::Copy),
    /// Put this on the clipboard, and say so.
    Copy(crate::copies::Copy),
    Apps(Vec<AppEntry>),
    /// What NetworkManager or BlueZ said, or a job's end.
    Radio(crate::radio::Heard),
    System(crate::system::System),
    /// polkit asks for a password, by the request's cookie.
    Ask(String, crate::polkit::Asking),
    /// The update of Jelly moved on.
    Update(crate::update::Update),
    Audio(crate::audio::Levels),
    /// The screen is frozen in this picture for the screenshot tool.
    Frozen(std::path::PathBuf),
    /// A drag began or ended.
    Dragging(Option<jelly_core::ipc::Carried>),
    /// The place in the island a picture or text is dragged over.
    Over(Option<String>),
    /// The place the next one caught was let go on.
    CaughtOn(String),
    /// A picture or text the island holds now, as a file, or could not get.
    Caught(Option<std::path::PathBuf>),
    /// Where the screenshot told of next is.
    PictureAt(std::path::PathBuf),
    /// A file job moved on.
    Work(Box<crate::fileops::JobInfo>),
    /// The user wants a timer.
    Timer(std::time::Duration),
    /// A screenshot was taken, or why it was not, or not all of it.
    Picture(Option<String>),
    /// Every monitor, off ones too, as the compositor answered.
    Outputs(Vec<OutputInfo>),
    /// Monitor settings that were tried are kept, or were put back.
    OutputsKept(bool),
    /// An app asks to share the screen: the user chooses what.
    Choose(crate::share::Choosing),
    /// What is shared now, by every app.
    Sharing(Vec<jelly_core::ipc::CastTarget>),
    /// An app asks for something, the user allows or not: keys and pointer,
    /// the camera, the user's name.
    Consent(crate::share::Consenting),
    /// An app asks which app should open something.
    OpenWith(crate::share::Opening),
    /// Some app takes or sends keys and pointer now.
    Inputs(bool),
    /// The compositor began or ended an input capture.
    Captured(Option<jelly_core::ipc::Captured>),
    /// What Drop says of itself; `None` when it has ended.
    Near(Option<crate::nearby::State>),
    /// The apps in the tray, as they are now.
    Tray(Vec<crate::tray::Item>),
}

pub type Teller = UnboundedSender<News>;

/// Sends what the user wants done.
#[derive(Clone)]
pub struct Requests(Sender<Request>);

impl Requests {
    pub fn act(&self, action: Action) {
        self.send(Request::Action(action));
    }

    pub fn send(&self, request: Request) {
        let _ = self.0.send(request);
    }

    /// Requests that go nowhere.
    #[cfg(test)]
    pub fn nowhere() -> Self {
        Requests(channel().0)
    }
}

pub fn connect() -> std::io::Result<UnixStream> {
    let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
    let path = socket_path(&display).ok_or(std::io::ErrorKind::NotFound)?;
    UnixStream::connect(path)
}

pub fn start(tell: Teller) -> std::io::Result<Requests> {
    let answers = tell.clone();
    let mut events = connect()?;
    events.write_all(b"\"Subscribe\"\n")?;
    std::thread::spawn(move || {
        for line in BufReader::new(events).lines() {
            let news = match line.map(|line| serde_json::from_str(&line)) {
                Ok(Ok(Event::State(state))) => News::State(state),
                Ok(Ok(Event::Frozen(path))) => News::Frozen(path),
                Ok(Ok(Event::Open(panel))) => News::Open(panel),
                Ok(Ok(Event::Files)) => News::Files,
                Ok(Ok(Event::Adjust(adjust))) => News::Adjust(adjust),
                Ok(Ok(Event::Dragging(what))) => News::Dragging(what),
                Ok(Ok(Event::Over(place))) => News::Over(place),
                Ok(Ok(Event::CaughtOn(place))) => News::CaughtOn(place),
                Ok(Ok(Event::Caught(path))) => News::Caught(path),
                Ok(Ok(Event::PictureAt(path))) => News::PictureAt(path),
                Ok(Ok(Event::PictureSaved)) => News::Picture(None),
                Ok(Ok(Event::PictureFailed(why))) => News::Picture(Some(why)),
                Ok(Ok(Event::CapsLock(on))) => News::Flash(Flash {
                    icon: crate::theme::icons::CAPS,
                    level: None,
                    text: if on { "caps lock on" } else { "caps lock off" }.into(),
                }),
                Ok(Ok(Event::OutputsKept(kept))) => News::OutputsKept(kept),
                Ok(Ok(Event::Capture(captured))) => News::Captured(captured),
                // About restarting Jelly, so in the update's place.
                Ok(Ok(Event::Notice(title, body))) => News::Notice(Notice {
                    id: crate::update::NOTICE,
                    app: "Jelly".into(),
                    title,
                    body,
                    ..Notice::default()
                }),
                Ok(Err(error)) => {
                    log::warn!("did not understand the compositor: {error}");
                    continue;
                }
                Err(_) => break,
            };
            if tell.unbounded_send(news).is_err() {
                return;
            }
        }
        // The compositor is gone, and the session with it.
        std::process::exit(0);
    });
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        if let Err(error) = send(&requests, &answers) {
            log::warn!("cannot reach the compositor: {error}");
        }
    });
    Ok(Requests(sender))
}

fn send(requests: &Receiver<Request>, tell: &Teller) -> std::io::Result<()> {
    let mut stream = BufReader::new(connect()?);
    for request in requests {
        let line = serde_json::to_string(&request)? + "\n";
        stream.get_mut().write_all(line.as_bytes())?;
        let mut reply = String::new();
        stream.read_line(&mut reply)?;
        if reply.contains("Error") {
            log::warn!("the compositor refused: {}", reply.trim());
        }
        // The only answer anyone waits for: the monitors, for Settings.
        if let Ok(Reply::Outputs(outputs)) = serde_json::from_str(&reply) {
            let _ = tell.unbounded_send(News::Outputs(outputs));
        }
    }
    Ok(())
}
