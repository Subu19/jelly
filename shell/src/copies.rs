//! Remembers what was copied, text, pictures and files, and puts it back on the
//! clipboard when asked. What an app copied stays there after the app has
//! closed. Nothing is written to disk.

use std::{
    borrow::Cow,
    io::{Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::net::UnixStream,
    },
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime},
};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1},
};

use crate::{
    fileops::clip::{self, FileCopy},
    link::{News, Teller},
};

/// Longer texts are not worth a place in the list.
const MOST_TEXT: u64 = 100_000;
/// A large screenshot fits, a raw photo does not.
pub(crate) const MOST_PICTURE: u64 = 40_000_000;
/// How many copies are remembered, and of them how many pictures.
pub const COPIES: usize = 50;
pub const PICTURES: usize = 12;
const KINDS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// What text is offered as, for old and new apps alike.
const TEXT_OFFERS: [&str; 5] =
    ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
const PICTURE_KINDS: [&str; 5] =
    ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];
/// Password managers mark what nobody should remember.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Marks what we put on the clipboard, so we do not read it back.
const OURS: &str = "application/x-jelly-copy";

/// An empty clipboard is left alone this long before the last copy goes back.
/// Browsers empty it just before every copy: put back at once, the old copy
/// would land on top of the new one.
const EMPTY: Duration = Duration::from_millis(250);

/// Something copied.
#[derive(Clone, Debug, PartialEq)]
pub enum Copy {
    Text(String),
    Image {
        picture: Arc<gpui::Image>,
        kind: String,
    },
    /// Files copied or cut in a file manager.
    Files(FileCopy),
}

impl Copy {
    /// Width and height, when the picture says so cheaply.
    pub fn size(&self) -> Option<(u32, u32)> {
        match self {
            Copy::Image { picture, .. } => png_size(&picture.bytes),
            Copy::Text(_) | Copy::Files(_) => None,
        }
    }

    /// What to send when an app asks for it as `kind`.
    pub(crate) fn bytes(&self, kind: &str) -> Cow<'_, [u8]> {
        match self {
            Copy::Text(text) => text.as_bytes().into(),
            Copy::Image { picture, .. } => picture.bytes.as_slice().into(),
            Copy::Files(files) => clip::bytes(files, kind).into(),
        }
    }

    pub(crate) fn offers(&self) -> Vec<&str> {
        match self {
            Copy::Text(_) => TEXT_OFFERS.to_vec(),
            Copy::Image { kind, .. } => vec![kind.as_str()],
            Copy::Files(_) => clip::OFFERS.to_vec(),
        }
    }
}

/// Puts a copy on the clipboard from the thread that watches it.
#[derive(Clone)]
pub struct Keeper {
    asks: mpsc::Sender<Copy>,
    wake: Arc<UnixStream>,
    now: Now,
}

/// What the clipboard holds now, if it is something we can read, with a
/// number that changes whenever it does. A paste that moves files trusts
/// only this: a cut is acted on only while it is still what is there.
type Now = Arc<std::sync::Mutex<(u64, Option<Copy>)>>;

fn set_now(now: &Now, copy: Option<Copy>) {
    let mut now = now.lock().unwrap_or_else(|e| e.into_inner());
    *now = (now.0 + 1, copy);
}

impl Keeper {
    /// What the clipboard holds now, unless that is still the `seen`th.
    pub fn now_since(&self, seen: u64) -> Option<(u64, Option<Copy>)> {
        let now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        (now.0 != seen).then(|| now.clone())
    }

    /// What the clipboard holds now.
    pub fn now(&self) -> Option<Copy> {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).1.clone()
    }

    pub fn keep(&self, copy: Copy) {
        set_now(&self.now, Some(copy.clone()));
        if self.asks.send(copy).is_ok() {
            let _ = (&*self.wake).write(&[1]);
        }
    }
}

/// Newest first, no copy twice, and only so many pictures.
pub fn remember(list: &mut Vec<(Copy, SystemTime)>, copy: Copy, at: SystemTime) {
    list.retain(|(known, _)| *known != copy);
    list.insert(0, (copy, at));
    let mut pictures = 0;
    list.retain(|(known, _)| {
        pictures += usize::from(matches!(known, Copy::Image { .. }));
        !matches!(known, Copy::Image { .. }) || pictures <= PICTURES
    });
    list.truncate(COPIES);
}

/// Which of the offered kinds to read: text before pictures. Secrets and
/// what we offered ourselves are left alone.
pub(crate) fn pick(kinds: &[String]) -> Option<&'static str> {
    if kinds.iter().any(|kind| kind == SECRET || kind == OURS) {
        return None;
    }
    let has = |kind: &&str| kinds.iter().any(|offered| offered == kind);
    KINDS.into_iter().find(has).or_else(|| PICTURE_KINDS.into_iter().find(has))
}

/// Width and height from the header of a PNG.
pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.get(..24)?;
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
    (header.starts_with(b"\x89PNG\r\n\x1a\n") && &header[12..16] == b"IHDR")
        .then(|| (number(16), number(20)))
}

fn format(kind: &str) -> gpui::ImageFormat {
    match kind {
        "image/jpeg" => gpui::ImageFormat::Jpeg,
        "image/webp" => gpui::ImageFormat::Webp,
        "image/gif" => gpui::ImageFormat::Gif,
        "image/bmp" => gpui::ImageFormat::Bmp,
        _ => gpui::ImageFormat::Png,
    }
}

/// A copy of what was read as `kind`, one of those `pick` chooses.
pub(crate) fn from_bytes(kind: &str, bytes: Vec<u8>) -> Option<Copy> {
    if KINDS.contains(&kind) {
        let text = String::from_utf8(bytes).ok()?;
        return (!text.trim().is_empty()).then_some(Copy::Text(text));
    }
    let picture = Arc::new(gpui::Image::from_bytes(format(kind), bytes));
    Some(Copy::Image { picture, kind: kind.into() })
}

struct Watcher {
    tell: Teller,
    manager: ZwlrDataControlManagerV1,
    device: Option<ZwlrDataControlDeviceV1>,
    /// The newest offer with the kinds of data it has.
    offer: Option<(ZwlrDataControlOfferV1, Vec<String>)>,
    /// What we offer, while it is on the clipboard.
    ours: Option<(ZwlrDataControlSourceV1, Copy)>,
    /// The last thing copied, to keep when its app goes.
    last: Option<Copy>,
    /// When to put the last copy back, while the clipboard is empty.
    put_back: Option<Instant>,
    now: Now,
}

/// Starts watching the clipboard. The keeper puts things back on it.
pub fn watch(tell: Teller) -> Keeper {
    let (asks, asked) = mpsc::channel();
    let (wake, woken) = UnixStream::pair().expect("a pair of sockets");
    let _ = woken.set_nonblocking(true);
    let now = Now::default();
    let watched = now.clone();
    std::thread::spawn(move || {
        if let Err(error) = listen(tell, asked, woken, watched) {
            log::warn!("no memory of copies: {error}");
        }
    });
    Keeper { asks, wake: Arc::new(wake), now }
}

fn listen(
    tell: Teller,
    asked: mpsc::Receiver<Copy>,
    mut woken: UnixStream,
    now: Now,
) -> Result<(), Box<dyn std::error::Error>> {
    // The private connection belongs to the windows, this is a second one.
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("WAYLAND_DISPLAY is not set")?;
    let stream = UnixStream::connect(std::path::Path::new(&dir).join(display))?;
    let connection = Connection::from_socket(stream)?;
    let (globals, mut queue) = registry_queue_init::<Watcher>(&connection)?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let manager: ZwlrDataControlManagerV1 = globals.bind(&handle, 1..=2, ())?;
    let device = manager.get_data_device(&seat, &handle, ());
    let mut watcher = Watcher {
        tell,
        manager,
        device: Some(device),
        offer: None,
        ours: None,
        last: None,
        put_back: None,
        now,
    };
    loop {
        queue.dispatch_pending(&mut watcher)?;
        connection.flush()?;
        let Some(guard) = queue.prepare_read() else { continue };
        // Asleep until the compositor or the keeper has something.
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd { fd: woken.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        // cost: one wake, only after the clipboard was emptied; no event says
        // that no new copy follows. Otherwise it sleeps without end.
        let wait = watcher.put_back.map_or(-1, |at| {
            at.saturating_duration_since(Instant::now()).as_millis() as libc::c_int
        });
        // SAFETY: two valid descriptors, and the array lives through the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) };
        if ready < 0 {
            drop(guard);
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if ready == 0 {
            // Still empty: the app that had the clipboard is gone.
            drop(guard);
            watcher.put_back = None;
            if let Some(copy) = watcher.last.clone() {
                watcher.own(copy, &handle);
            }
            continue;
        }
        if fds[0].revents != 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.into()),
            }
        } else {
            drop(guard);
        }
        if fds[1].revents != 0 {
            let _ = woken.read(&mut [0; 64]);
            while let Ok(copy) = asked.try_recv() {
                watcher.own(copy, &handle);
            }
        }
    }
}

impl Watcher {
    /// Reads the offer as one kind.
    fn receive(&self, connection: &Connection, kind: &str, most: u64) -> Option<Vec<u8>> {
        let (offer, _) = self.offer.as_ref()?;
        let (ours, its) = UnixStream::pair().ok()?;
        offer.receive(kind.into(), its.as_fd());
        connection.flush().ok()?;
        drop(its);
        // An app that hangs must not stop us forever.
        ours.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut bytes = Vec::new();
        ours.take(most + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= most && !bytes.is_empty()).then_some(bytes)
    }

    fn read(&self, connection: &Connection) -> Option<Copy> {
        let (_, kinds) = self.offer.as_ref()?;
        // Files first: file managers offer their paths as text too.
        let files = clip::read(kinds, |kind| self.receive(connection, kind, MOST_TEXT));
        if let Some(files) = files {
            return Some(Copy::Files(files));
        }
        let kind = pick(kinds)?;
        let most = if KINDS.contains(&kind) { MOST_TEXT } else { MOST_PICTURE };
        from_bytes(kind, self.receive(connection, kind, most)?)
    }

    /// Puts a copy on the clipboard, offered by us.
    fn own(&mut self, copy: Copy, handle: &QueueHandle<Self>) {
        let Some(device) = &self.device else { return };
        self.put_back = None;
        let source = self.manager.create_data_source(handle, ());
        for kind in copy.offers() {
            source.offer(kind.into());
        }
        source.offer(OURS.into());
        device.set_selection(Some(&source));
        if let Some((old, _)) = self.ours.replace((source, copy.clone())) {
            old.destroy();
        }
        set_now(&self.now, Some(copy.clone()));
        self.last = Some(copy);
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for Watcher {
    fn event(
        watcher: &mut Self,
        _: &ZwlrDataControlDeviceV1,
        event: device::Event,
        _: &(),
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => {
                if let Some((old, _)) = watcher.offer.replace((id, Vec::new())) {
                    old.destroy();
                }
            }
            device::Event::Selection { id: Some(id) } => {
                watcher.put_back = None;
                let newest = watcher.offer.as_ref().filter(|(offer, _)| *offer == id);
                let Some((_, kinds)) = newest else { return };
                if kinds.iter().any(|kind| kind == OURS) {
                    return;
                }
                if kinds.iter().any(|kind| kind == SECRET) {
                    // Not kept after the password manager clears it.
                    watcher.last = None;
                    return set_now(&watcher.now, None);
                }
                let copy = watcher.read(connection);
                set_now(&watcher.now, copy.clone());
                if let Some(copy) = copy {
                    watcher.last = Some(copy.clone());
                    let _ = watcher.tell.unbounded_send(News::Copied(copy));
                }
            }
            // The app that had the clipboard is gone, and what it copied stays;
            // or it is about to copy something else. A moment tells.
            device::Event::Selection { id: None } => match watcher.last {
                Some(_) => watcher.put_back = Some(Instant::now() + EMPTY),
                None => set_now(&watcher.now, None),
            },
            device::Event::Finished => watcher.device = None,
            _ => {}
        }
    }

    event_created_child!(Watcher, ZwlrDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for Watcher {
    fn event(
        watcher: &mut Self,
        offer: &ZwlrDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Some((newest, kinds)) = &mut watcher.offer
            && newest.id() == offer.id()
        {
            kinds.push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for Watcher {
    fn event(
        watcher: &mut Self,
        source: &ZwlrDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ours = watcher.ours.as_ref().filter(|(known, _)| known == source);
        match event {
            source::Event::Send { mime_type, fd } => {
                let Some((_, copy)) = ours else { return };
                if mime_type == OURS {
                    return;
                }
                // A slow reader must not hold the clipboard up.
                let copy = copy.clone();
                std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(&copy.bytes(&mime_type));
                });
            }
            source::Event::Cancelled => {
                if ours.is_some() {
                    watcher.ours = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

macro_rules! ignore {
    ($($kind:ty => $data:ty),*) => {$(
        impl Dispatch<$kind, $data> for Watcher {
            fn event(
                _: &mut Self, _: &$kind, _: <$kind as Proxy>::Event, _: &$data,
                _: &Connection, _: &QueueHandle<Self>,
            ) {}
        }
    )*};
}
ignore!(wl_registry::WlRegistry => GlobalListContents, WlSeat => (), ZwlrDataControlManagerV1 => ());

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(all: &[&str]) -> Vec<String> {
        all.iter().map(|kind| kind.to_string()).collect()
    }

    #[test]
    fn text_comes_first_then_pictures_and_secrets_and_our_own_never() {
        assert_eq!(pick(&kinds(&["text/html", "text/plain"])), Some("text/plain"));
        assert_eq!(pick(&kinds(&["text/html", "image/png"])), Some("image/png"));
        assert_eq!(pick(&kinds(&["image/jpeg", "image/png"])), Some("image/png"));
        assert_eq!(pick(&kinds(&["text/plain", SECRET])), None);
        assert_eq!(pick(&kinds(&["text/plain", OURS])), None, "what we put there ourselves");
        assert_eq!(pick(&kinds(&["text/uri-list"])), None);
    }

    #[test]
    fn a_png_tells_its_size_from_its_header() {
        let mut png = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13];
        png.extend(b"IHDR");
        png.extend(1920u32.to_be_bytes());
        png.extend(1080u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((1920, 1080)));
        assert_eq!(png_size(b"not a picture at all, no"), None);
    }

    #[test]
    fn the_same_copy_moves_up_and_pictures_are_kept_fewer() {
        let at = SystemTime::UNIX_EPOCH;
        let text = |t: &str| Copy::Text(t.into());
        let mut list = Vec::new();
        remember(&mut list, text("a"), at);
        remember(&mut list, text("b"), at);
        remember(&mut list, text("a"), at);
        let texts: Vec<_> = list.iter().map(|(c, _)| c.clone()).collect();
        assert_eq!(texts, [text("a"), text("b")]);
        for n in 0..PICTURES + 5 {
            let bytes = vec![n as u8; 4];
            let picture = Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes));
            remember(&mut list, Copy::Image { picture, kind: "image/png".into() }, at);
        }
        let pictures = list.iter().filter(|(c, _)| matches!(c, Copy::Image { .. })).count();
        assert_eq!(pictures, PICTURES);
        assert_eq!(list.len(), PICTURES + 2, "texts stay");
        for n in 0..COPIES + 10 {
            remember(&mut list, text(&n.to_string()), at);
        }
        assert_eq!(list.len(), COPIES);
    }
}
