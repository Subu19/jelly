//! The public way to glass: `jelly_glass_v1`, over GPUI's own Wayland
//! connection, so glass and picture land in one commit. Where the compositor
//! has no such door (an older Jelly, another desktop) nothing here does
//! anything, and the caller falls back.

use std::{cell::RefCell, collections::HashMap, mem::ManuallyDrop};

use gpui::{App, Bounds, Pixels, SharedString, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    delegate_noop,
    protocol::{wl_callback, wl_registry, wl_surface::WlSurface},
};

use crate::ui::{self, Lens};

#[allow(non_camel_case_types, non_upper_case_globals, unused, clippy::all)]
mod proto {
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../crates/jelly/proto/jelly-glass-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("../../crates/jelly/proto/jelly-glass-v1.xml");
}
use proto::{
    jelly_glass_manager_v1::{self, JellyGlassManagerV1},
    jelly_glass_region_v1::{JellyGlassRegionV1, Material},
    jelly_glass_v1::{self, JellyGlassV1},
};

/// A piece of glass a popup can come out of.
pub type Region = JellyGlassRegionV1;

thread_local! {
    /// Never dropped: as the program ends GPUI may have closed the display
    /// first, and giving a queue back to that would crash.
    static DOOR: RefCell<Option<ManuallyDrop<Door>>> = const { RefCell::new(None) };
}

struct Door {
    /// Kept: a request on a proxy whose connection is gone is dropped
    /// without a word.
    conn: Connection,
    queue: EventQueue<Heard>,
    heard: Heard,
    windows: HashMap<u64, Pane>,
}

/// The glass of one window, and what its regions were told last.
struct Pane {
    glass: JellyGlassV1,
    regions: Vec<(Region, Lens)>,
    /// Where the button lies that a menu came out of last: a region that does
    /// not show, for the menu alone. The others are told apart by their order,
    /// so one of them is another control's once any comes or goes. With the
    /// place of the glass it follows, where the button has some of its own.
    home: Option<(Region, Option<[f32; 4]>)>,
    /// The parts of its picture that the compositor moves.
    parts: Vec<(Region, Part)>,
}

/// A part of a window's picture: its name, what it shows, and where.
#[derive(Clone, PartialEq)]
pub(crate) struct Part {
    pub name: SharedString,
    pub face: SharedString,
    pub place: [f32; 4],
}

#[derive(Default)]
struct Heard {
    manager: Option<JellyGlassManagerV1>,
    /// The compositor has named all it has.
    all: bool,
    /// What it said last about the look, until told on.
    drawn: Option<bool>,
    /// Where on each popup the glass it pours out of lies.
    mouths: HashMap<u64, [f32; 2]>,
}

/// What became of asking for the door.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Knock {
    /// The compositor has not answered yet: ask again next frame.
    Waiting,
    Open,
    /// There is none.
    None,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Heard {
    fn event(
        heard: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event
            && interface == JellyGlassManagerV1::interface().name
        {
            heard.manager = Some(registry.bind(name, version.min(2), qh, ()));
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        heard.all = true;
    }
}

impl Dispatch<JellyGlassManagerV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &JellyGlassManagerV1,
        event: jelly_glass_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let jelly_glass_manager_v1::Event::Drawn { glass } = event;
        heard.drawn = Some(glass != 0);
    }
}
impl Dispatch<JellyGlassV1, u64> for Heard {
    fn event(
        heard: &mut Self,
        _: &JellyGlassV1,
        event: jelly_glass_v1::Event,
        window: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let jelly_glass_v1::Event::RegionAt { x, y } = event;
        heard.mouths.insert(*window, [x as f32, y as f32]);
    }
}
delegate_noop!(Heard: JellyGlassRegionV1);

impl Door {
    /// Joins GPUI's connection and asks what the compositor has. No round
    /// trip: the answer comes with the events GPUI reads anyway.
    fn knock(window: &Window) -> Option<Door> {
        let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
        let RawDisplayHandle::Wayland(display) = display else { return None };
        // SAFETY: GPUI's display lives as long as the program's windows, and
        // a guest backend never closes it.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        conn.display().sync(&queue.handle(), ());
        Some(Door { conn, queue, heard: Heard::default(), windows: HashMap::new() })
    }

    /// The window's glass, made when first asked for.
    fn pane(&mut self, window: &Window, cx: &App) -> Option<&mut Pane> {
        let id = window.window_handle().window_id().as_u64();
        if !self.windows.contains_key(&id) {
            // Closed windows never say so.
            let open: Vec<u64> = cx.windows().iter().map(|w| w.window_id().as_u64()).collect();
            self.heard.mouths.retain(|of, _| open.contains(of));
            self.windows.retain(|of, pane| {
                let keep = open.contains(of);
                if !keep {
                    pane.regions.iter().for_each(|(region, _)| region.destroy());
                    pane.home.iter().for_each(|(region, _)| region.destroy());
                    pane.parts.iter().for_each(|(region, _)| region.destroy());
                    pane.glass.destroy();
                }
                keep
            });
            let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
            let RawWindowHandle::Wayland(surface) = surface else { return None };
            // SAFETY: the surface is this window's, which is being drawn.
            let surface = unsafe {
                ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()).ok()?
            };
            let surface = WlSurface::from_id(&self.conn, surface).ok()?;
            let glass = self.heard.manager.as_ref()?.get_glass(&surface, &self.queue.handle(), id);
            self.windows
                .insert(id, Pane { glass, regions: Vec::new(), home: None, parts: Vec::new() });
        }
        self.windows.get_mut(&id)
    }
}

/// Hears what the compositor said since, and whether the door is there.
/// Called while a window paints.
pub(crate) fn knock(window: &Window, cx: &mut App) -> Knock {
    let (knock, drawn) = DOOR.with_borrow_mut(|door| {
        if door.is_none() {
            *door = Door::knock(window).map(ManuallyDrop::new);
        }
        let Some(door) = door else { return (Knock::None, None) };
        let Door { queue, heard, .. } = &mut **door;
        if queue.dispatch_pending(heard).is_err() {
            return (Knock::None, None);
        }
        let knock = match (&door.heard.manager, door.heard.all) {
            (Some(_), true) => Knock::Open,
            (None, true) => Knock::None,
            _ => Knock::Waiting,
        };
        (knock, door.heard.drawn.take())
    });
    if let Some(drawn) = drawn {
        // Every one of them is told: no `||` that stops at the first.
        let changed = [
            ui::set_lenses(drawn),
            ui::set_floats(drawn),
            ui::set_popover_glass(drawn),
            ui::set_popover_pours(drawn),
        ];
        if changed.contains(&true) {
            cx.refresh_windows();
        }
    }
    knock
}

/// The compositor has the door: known once a window has drawn.
pub(crate) fn is_open() -> bool {
    DOOR.with_borrow(|door| {
        door.as_ref().is_some_and(|door| door.heard.manager.is_some() && door.heard.all)
    })
}

/// The compositor moves the named parts of a picture itself: known once a
/// window has drawn.
pub(crate) fn moves() -> bool {
    DOOR.with_borrow(|door| {
        let manager = door.as_ref().and_then(|door| door.heard.manager.as_ref());
        manager.is_some_and(|manager| manager.version() >= 2)
    })
}

/// Names the parts of the picture of `window` being drawn.
pub(crate) fn name(window: &Window, parts: Vec<Part>, cx: &App) {
    DOOR.with_borrow_mut(|door| {
        let Some(door) = door else { return };
        let qh = door.queue.handle();
        let Some(pane) = door.pane(window, cx) else { return };
        pane.parts.retain(|(region, old)| {
            let stays = parts.iter().any(|part| part.name == old.name);
            if !stays {
                region.destroy();
            }
            stays
        });
        for part in parts {
            let at = pane.parts.iter().position(|(_, old)| old.name == part.name);
            let (region, old) = match at {
                Some(at) => (&pane.parts[at].0, Some(&pane.parts[at].1)),
                None => (&pane.glass.create_region(&qh, ()), None),
            };
            if old.is_none_or(|old| old.face != part.face) {
                region.set_part(part.name.to_string(), part.face.to_string());
            }
            let [x, y, w, h] = part.place;
            if old.is_none_or(|old| old.place != part.place) && w > 0.0 && h > 0.0 {
                region.set_place(x.into(), y.into(), w.into(), h.into());
            }
            let region = region.clone();
            match at {
                Some(at) => pane.parts[at] = (region, part),
                None => pane.parts.push((region, part)),
            }
        }
    });
}

/// Lays `lenses` on `window` with the picture being drawn. A pop-up's place
/// (its material is [`ui::HOME`]) is a region that does not show.
pub(crate) fn lay(window: &Window, lenses: &[Lens], cx: &App) {
    DOOR.with_borrow_mut(|door| {
        let Some(door) = door else { return };
        let qh = door.queue.handle();
        let Some(pane) = door.pane(window, cx) else { return };
        for (region, _) in pane.regions.drain(lenses.len().min(pane.regions.len())..) {
            region.destroy();
        }
        for (at, lens) in lenses.iter().enumerate() {
            let known = pane.regions.get(at).map(|(_, old)| *old);
            if known == Some(*lens) {
                continue;
            }
            if known.is_none() {
                pane.regions.push((pane.glass.create_region(&qh, ()), *lens));
            }
            let (region, told) = &mut pane.regions[at];
            *told = *lens;
            tell(region, lens, known.as_ref());
        }
        // The button may have moved: a little at a time, so it is the one
        // nearest to where it was.
        if let Some((region, Some(was))) = &mut pane.home
            && let Some(now) = nearest(lenses, *was)
            && now != *was
        {
            *was = now;
            region.set_place(now[0].into(), now[1].into(), now[2].into(), now[3].into());
        }
    });
}

/// Tells a region what is new since `old`.
fn tell(region: &Region, lens: &Lens, old: Option<&Lens>) {
    let new = |at: std::ops::Range<usize>| old.is_none_or(|old| old[at.clone()] != lens[at]);
    let [x, y, w, h, shown, radius, material, glow, tilt, px, py] = lens.map(f64::from);
    if new(0..4) && w > 0.0 && h > 0.0 {
        region.set_place(x, y, w, h);
    }
    if new(4..5) {
        region.set_shown(shown);
    }
    if new(5..6) {
        region.set_radius(radius);
    }
    if new(6..7) {
        region.set_material(if material == 1.0 { Material::Panel } else { Material::Control });
    }
    if new(7..8) {
        region.set_press(glow);
    }
    if new(8..9) {
        region.set_turn(tilt);
    }
    if new(9..11) {
        region.set_pull(px, py);
    }
}

/// The place of the control of `lenses` that lay at `was`: the nearest whose
/// middle is still about there.
fn nearest(lenses: &[Lens], was: [f32; 4]) -> Option<[f32; 4]> {
    let off = |lens: &&Lens| {
        let x = (lens[0] + lens[2] / 2.0) - (was[0] + was[2] / 2.0);
        let y = (lens[1] + lens[3] / 2.0) - (was[1] + was[3] / 2.0);
        x.hypot(y)
    };
    let near = lenses.iter().min_by(|a, b| off(a).total_cmp(&off(b)))?;
    (off(&near) <= was[2].max(was[3])).then(|| [near[0], near[1], near[2], near[3]])
}

/// A place for a menu to come out of: the glass `window` has on `button`,
/// which it follows, or else the button as it lies there. Counts from the window's next picture on.
pub(crate) fn home(window: &Window, button: Bounds<Pixels>) -> Option<Region> {
    let id = window.window_handle().window_id().as_u64();
    DOOR.with_borrow_mut(|door| {
        let door = door.as_mut()?;
        let qh = door.queue.handle();
        let pane = door.windows.get_mut(&id)?;
        let on = |(_, lens): &&(Region, Lens)| {
            let [x, y, w, h, ..] = *lens;
            button.contains(&gpui::point(gpui::px(x + w / 2.0), gpui::px(y + h / 2.0)))
        };
        // The later lies on the earlier.
        let lens = pane.regions.iter().rev().find(on).map(|(_, l)| [l[0], l[1], l[2], l[3]]);
        let [x, y, w, h] = lens.unwrap_or_else(|| {
            let (at, size) = (button.origin, button.size);
            [at.x, at.y, size.width, size.height].map(f32::from)
        });
        let region = pane.glass.create_region(&qh, ());
        region.set_shown(0.0);
        region.set_place(x.into(), y.into(), w.into(), h.into());
        if let Some((old, _)) = pane.home.replace((region.clone(), lens)) {
            old.destroy();
        }
        Some(region)
    })
}

/// Asks for glass behind the popup `window`, coming out of `from`: in the
/// commit of its first picture.
pub(crate) fn pour(window: &Window, from: Option<&Region>, cx: &App) {
    DOOR.with_borrow_mut(|door| {
        let Some(door) = door.as_mut().filter(|door| door.heard.manager.is_some()) else { return };
        let id = window.window_handle().window_id().as_u64();
        if door.windows.contains_key(&id) {
            return;
        }
        if let (Some(pane), Some(from)) = (door.pane(window, cx), from) {
            pane.glass.pour_from(from);
        }
    });
}

/// Where on the popup `window` the glass it pours out of lies, as far as the
/// compositor has said by now.
pub(crate) fn mouth(window: &Window) -> Option<[f32; 2]> {
    let id = window.window_handle().window_id().as_u64();
    DOOR.with_borrow_mut(|door| {
        let door = door.as_mut()?;
        let door: &mut Door = door;
        door.queue.dispatch_pending(&mut door.heard).ok()?;
        door.heard.mouths.get(&id).copied()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menus_button_is_found_again_whatever_else_comes_and_goes() {
        let lens = |x: f32, y: f32| {
            let mut lens = [0.0; 11];
            lens[..4].copy_from_slice(&[x, y, 40.0, 40.0]);
            lens
        };
        let was = [100.0, 10.0, 40.0, 40.0];
        let all = [lens(20.0, 10.0), lens(104.0, 10.0), lens(160.0, 10.0)];
        assert_eq!(nearest(&all, was), Some([104.0, 10.0, 40.0, 40.0]));
        assert_eq!(nearest(&all[..1], was), None, "gone: it stays where it was");
    }
}
