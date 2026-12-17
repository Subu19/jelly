//! Remembers text that was copied. Nothing is written to disk.

use std::{
    io::Read,
    os::{fd::AsFd, unix::net::UnixStream},
    time::Duration,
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
};

use crate::link::{News, Teller};

/// Longer texts are not worth a place in the list.
const MOST: u64 = 100_000;
const KINDS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// Password managers mark what nobody should remember.
const SECRET: &str = "x-kde-passwordManagerHint";

struct Watcher {
    tell: Teller,
    /// The newest offer with the kinds of data it has.
    offer: Option<(ZwlrDataControlOfferV1, Vec<String>)>,
}

pub fn watch(tell: Teller) {
    std::thread::spawn(move || {
        if let Err(error) = listen(tell) {
            log::warn!("no memory of copied text: {error}");
        }
    });
}

fn listen(tell: Teller) -> Result<(), Box<dyn std::error::Error>> {
    // The private connection belongs to the windows, this is a second one.
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("WAYLAND_DISPLAY is not set")?;
    let stream = UnixStream::connect(std::path::Path::new(&dir).join(display))?;
    let connection = Connection::from_socket(stream)?;
    let (globals, mut queue) = registry_queue_init::<Watcher>(&connection)?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=1, ())?;
    let manager: ZwlrDataControlManagerV1 = globals.bind(&handle, 1..=2, ())?;
    let _device = manager.get_data_device(&seat, &handle, ());
    let mut watcher = Watcher { tell, offer: None };
    loop {
        queue.blocking_dispatch(&mut watcher)?;
    }
}

impl Watcher {
    fn read(&self, connection: &Connection) -> Option<String> {
        let (offer, kinds) = self.offer.as_ref()?;
        if kinds.iter().any(|kind| kind == SECRET) {
            return None;
        }
        let kind = KINDS.into_iter().find(|kind| kinds.iter().any(|has| has == kind))?;
        let (ours, its) = UnixStream::pair().ok()?;
        offer.receive(kind.into(), its.as_fd());
        connection.flush().ok()?;
        drop(its);
        // An app that hangs must not stop us forever.
        ours.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut bytes = Vec::new();
        ours.take(MOST + 1).read_to_end(&mut bytes).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        (text.len() as u64 <= MOST && !text.trim().is_empty()).then_some(text)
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
                let newest = watcher.offer.as_ref().is_some_and(|(offer, _)| *offer == id);
                if let Some(text) = watcher.read(connection).filter(|_| newest) {
                    let _ = watcher.tell.unbounded_send(News::Copied(text));
                }
            }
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
