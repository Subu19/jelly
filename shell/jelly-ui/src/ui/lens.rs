//! Live lenses: the compositor's glass on a control while it moves.

use super::*;

/// The compositor draws live lenses: the look bends light.
pub(super) static LENSES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// The lenses of the frame being drawn, by window.
    pub(super) static LIVE: std::cell::RefCell<Vec<(u64, Lens)>> = Default::default();
    pub(super) static COVERED: std::cell::RefCell<std::collections::HashSet<u64>> = Default::default();
    /// What each window told the compositor last.
    pub(super) static SENT: std::cell::RefCell<std::collections::HashMap<u64, Vec<Lens>>> =
        Default::default();
}

pub(super) static POPOVER_GLASS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// The room the compositor says each window of this process has above
    /// and below it on its screen, by app id; none until told, which means
    /// menus open down.
    pub(super) static ROOMS: std::cell::RefCell<std::collections::HashMap<String, [f32; 2]>> =
        Default::default();
    /// The app id each window was opened with: gpui does not give it back.
    pub(super) static APPS: std::cell::RefCell<std::collections::HashMap<u64, &'static str>> =
        Default::default();
}

/// Says which app a window is, as it opens: its menus ask for its own room.
pub fn set_app(window: &Window, app: &'static str) {
    let id = window.window_handle().window_id().as_u64();
    APPS.with_borrow_mut(|apps| apps.insert(id, app));
}

/// Told with every state: reads the room of this process's own windows.
pub fn set_room(windows: &[jelly_core::ipc::WindowName]) {
    ROOMS.set(rooms(windows, std::process::id()));
}

// shortcut: two file choosers at once share one room, tell them apart when that shows.
pub(super) fn rooms(
    windows: &[jelly_core::ipc::WindowName],
    me: u32,
) -> std::collections::HashMap<String, [f32; 2]> {
    let mine = windows.iter().filter(|w| w.pid == Some(me));
    mine.filter_map(|w| Some((w.app_id.clone(), w.room?))).collect()
}

pub(super) fn room(window: &Window) -> Option<[f32; 2]> {
    let id = window.window_handle().window_id().as_u64();
    let app = APPS.with_borrow(|apps| apps.get(&id).copied())?;
    ROOMS.with_borrow(|rooms| rooms.get(app).copied())
}

pub(super) static POPOVER_POURS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// One lens: `[x, y, w, h, shown, radius, material, glow, tilt, pull x, pull y]` from the window's
/// corner; a negative radius is a capsule.
pub type Lens = [f32; 11];

pub(super) static FLOATS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Told by the compositor whether it draws floats.
pub fn set_floats(on: bool) -> bool {
    FLOATS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

pub(super) fn floats_drawn() -> bool {
    FLOATS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Where a menu or dialog asks for glass behind its own popup, coming out of
/// `from`, a control's glass in the window it hangs from.
pub(super) fn poured_from(from: Option<door::Region>) -> impl IntoElement {
    canvas(|_, _, _| {}, move |_, _, window, cx| door::pour(window, from.as_ref(), cx))
        .absolute()
        .size_0()
}

/// The message that lays `lenses` on the window of app `app`.
pub fn lens_request(app: &str, lenses: &[Lens]) -> jelly_core::ipc::Request {
    let home = lenses.iter().find(|l| l[6] == HOME).map(|&[x, y, w, h, ..]| [x, y, w, h]);
    let lenses: Vec<_> = lenses.iter().filter(|l| l[6] != HOME).collect();
    jelly_core::ipc::Request::Lenses {
        app: app.into(),
        home,
        lenses: lenses.iter().map(|&&[x, y, w, h, ..]| [x, y, w, h]).collect(),
        shown: lenses.iter().map(|l| l[4]).collect(),
        radius: lenses.iter().map(|l| l[5]).collect(),
        material: lenses.iter().map(|l| l[6] as u8).collect(),
        glow: lenses.iter().map(|l| l[7]).collect(),
        tilt: lenses.iter().map(|l| l[8]).collect(),
        pull: lenses.iter().map(|l| [l[9], l[10]]).collect(),
    }
}

/// Told by the compositor whether it pours a menu out of its button.
pub fn set_popover_pours(on: bool) -> bool {
    POPOVER_POURS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// Popups have glass behind them: menus and dialogs pour.
pub fn popover_glass() -> bool {
    POPOVER_GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Told by the compositor whether it lays glass behind popovers.
pub fn set_popover_glass(on: bool) -> bool {
    POPOVER_GLASS.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// Told by the compositor whether it draws live lenses.
pub fn set_lenses(on: bool) -> bool {
    LENSES.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

pub(super) fn lenses_drawn() -> bool {
    LENSES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The look is Liquid: glass lies behind the shell's windows. The
/// compositor says so with the lenses it draws, which only Liquid has.
pub fn liquid() -> bool {
    lenses_drawn()
}

/// Lenses are drawn in `window`: it has a [`lenses`] at its root, which
/// has run. Elsewhere a moving control keeps its drawn glass.
pub(super) fn lenses_here(window: &Window) -> bool {
    let id = window.window_handle().window_id().as_u64();
    lenses_drawn() && !covered(id) && SENT.with_borrow(|sent| sent.contains_key(&id))
}

/// Where a control in motion lies, for its real lens, which shows so much
/// (0 to 1): its place goes to the compositor through [`lenses`].
pub(super) fn lens_spot(shown: f32, radius: Option<f32>, material: Material) -> impl IntoElement {
    pressed_spot(shown, radius, material, [0.0; 2], [0.0; 2])
}

/// A [`lens_spot`] lit by a press, `[glow, tilt]`.
pub(super) fn pressed_spot(
    shown: f32,
    radius: Option<f32>,
    material: Material,
    [glow, tilt]: [f32; 2],
    pull: [f32; 2],
) -> impl IntoElement {
    let (radius, material) = (radius.unwrap_or(-1.0), f32::from(material as u8));
    canvas(
        move |bounds, window, _| {
            let (x, y, w, h) = (bounds.left(), bounds.top(), bounds.size.width, bounds.size.height);
            let mask = window.content_mask().bounds;
            let mask = [mask.left(), mask.top(), mask.size.width, mask.size.height];
            if let Some(lens) = clip([x, y, w, h].map(f32::from), mask.map(f32::from)) {
                let id = window.window_handle().window_id().as_u64();
                let [x, y, w, h] = lens;
                let lens = [x, y, w, h, shown, radius, material, glow, tilt, pull[0], pull[1]];
                LIVE.with_borrow_mut(|live| live.push((id, lens)));
            }
        },
        |_, _, _, _| {},
    )
    // Pinned to the corner: unpinned, it starts inside its parent's padding.
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A lens only where it can be seen: gone once its middle is scrolled out
/// of sight, and cut to the edge before that.
pub(super) fn clip([x, y, w, h]: [f32; 4], [sx, sy, sw, sh]: [f32; 4]) -> Option<[f32; 4]> {
    let (mx, my) = (x + w / 2.0, y + h / 2.0);
    if mx < sx || mx > sx + sw || my < sy || my > sy + sh {
        return None;
    }
    let (left, top) = (x.max(sx), y.max(sy));
    let (right, bottom) = ((x + w).min(sx + sw), (y + h).min(sy + sh));
    Some([left, top, right - left, bottom - top])
}

/// The lenses of window `id` this frame, if they differ from what it sent
/// last; its first frame always sends, to clear what an earlier one left.
/// Also says whether this is the window's first frame.
pub(super) fn lenses_to_send(id: u64) -> (Option<Vec<Lens>>, bool) {
    let now: Vec<_> = LIVE.with_borrow_mut(|live| {
        let mine = live.iter().filter(|(of, _)| *of == id);
        // Half pixels, and how much it shows in 64ths: a spring's last
        // creep is not worth a message.
        let round = |[x, y, w, h, shown, radius, material, glow, tilt, px, py]: Lens| {
            let [x, y, w, h, px, py] = [x, y, w, h, px, py].map(|v| (v * 2.0).round() / 2.0);
            let [shown, glow, tilt] = [shown, glow, tilt].map(|v| (v * 64.0).round() / 64.0);
            [x, y, w, h, shown, radius, material, glow, tilt, px, py]
        };
        let mine = mine.filter(|_| !covered(id)).map(|(_, lens)| round(*lens)).collect();
        live.clear();
        mine
    });
    let last = SENT.with_borrow_mut(|sent| {
        forget_closed(sent);
        sent.insert(id, now.clone())
    });
    let first = last.is_none();
    ((last.as_ref() != Some(&now)).then_some(now), first)
}

/// Use for: once, last in a window's root, where the window's controls can
/// turn to real glass: lays it over Wayland with the picture. Where an older
/// Jelly has no `jelly_glass_v1`, hands `send` their lenses whenever they
/// change, each a [`Lens`], and an empty list once none show.
pub fn lenses(send: impl Fn(Vec<Lens>) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            // Painted after every part has said where it is.
            let id = window.window_handle().window_id().as_u64();
            let door = door::knock(window, cx);
            if door == Knock::Waiting {
                // For the one frame or two until the compositor has answered.
                LIVE.with_borrow_mut(|live| live.retain(|(of, _)| *of != id));
                return window.request_animation_frame();
            }
            let (now, first) = lenses_to_send(id);
            match now {
                Some(now) if door == Knock::Open => door::lay(window, &now, cx),
                Some(now) if lenses_drawn() => send(now),
                _ => {}
            }
            // Its controls drew without lenses, not knowing of this yet.
            if first {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .size_0()
}

/// The maps below keep one entry per window, and closed windows never say
/// so: past a few dozen they start over, which costs a resend or a blink.
pub(super) fn forget_closed<V>(map: &mut std::collections::HashMap<u64, V>) {
    if map.len() > 32 {
        map.clear();
    }
}
