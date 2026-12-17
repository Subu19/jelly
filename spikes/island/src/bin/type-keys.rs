//! Throwaway. Types "jelly" on a Wayland socket through a virtual keyboard,
//! so no key ever reaches the real desktop. Usage: type-keys KEYMAP_FILE

use std::{fs::File, os::fd::AsFd, time::Duration};

use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);

fn main() -> anyhow::Result<()> {
    let keymap = File::open(std::env::args().nth(1).expect("keymap file"))?;
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let handle = queue.handle();
    let seat: WlSeat = globals.bind(&handle, 1..=5, ())?;
    let manager: ZwpVirtualKeyboardManagerV1 = globals.bind(&handle, 1..=1, ())?;
    let keyboard = manager.create_virtual_keyboard(&seat, &handle, ());
    keyboard.keymap(1, keymap.as_fd(), keymap.metadata()?.len() as u32);
    // evdev codes of j e l l y
    for (i, key) in [36, 18, 38, 38, 21].into_iter().enumerate() {
        for state in [1, 0] {
            keyboard.key(i as u32 * 40, key, state);
            queue.roundtrip(&mut State)?;
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
