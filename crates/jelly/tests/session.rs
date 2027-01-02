//! Whole sessions, without a display: real windows, real keys, real sockets.

mod common;

use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    process::Command,
    time::{Duration, Instant},
};

use common::{App, SUPER, Session, code, idle, read_all, wait};
use jelly_core::{
    desktop::Adjust,
    ipc::{Barrier, Captured, CastTarget, Event, Panel, Reply, Request},
    outputs::Transform,
};
use smithay::reexports::reis::{
    ei,
    event::{DeviceCapability, EiEvent},
};

const RED: [u8; 3] = [200, 60, 60];

macro_rules! session {
    ($($args:expr),*) => {
        match Session::start($($args),*) {
            Some(session) => session,
            None => return,
        }
    };
}

// Windows

#[test]
fn tiles_fill_the_output() {
    let mut s = session!("gap = 10");
    let mut app = App::connect(&s);
    for title in ["one", "two", "three"] {
        app.window(&mut s, title);
    }
    // The first window was asked to make room after it had opened.
    wait(&mut [&mut app], || {
        s.windows().iter().all(|w| w.rect.is_some_and(|rect| rect[2..] == w.size))
    });
    let windows = s.windows();
    assert!(windows.iter().all(|w| w.role == "tile"), "{windows:?}");
    let covered: i32 = windows.iter().map(|w| w.size[0] * w.size[1]).sum();
    // Everything but the gaps, inside and around.
    let (w, h) = (1600 - 20, 900 - 20);
    assert_eq!(covered, w * h - 10 * h - 10 * (w - 10) / 2);
    assert_eq!(s.focused(), "three");
    let shot = s.screenshot();
    for window in windows {
        let [x, y, w, h] = window.rect.unwrap();
        for (x, y) in [(x, y), (x + w - 1, y), (x, y + h - 1), (x + w - 1, y + h - 1)] {
            // Windows without focus sit back in a little shade.
            let [r, g, b] = shot.at(x, y);
            let red = r > 150 && r <= 200 && g < 70 && b < 70;
            assert!(red, "{} at {x},{y}: {:?}", window.title, [r, g, b]);
        }
    }
}

#[test]
fn a_window_opens_at_its_final_size() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    app.window(&mut s, "one");
    let second = app.window(&mut s, "two");
    let window = s.window("two");
    assert_eq!(window.rect.unwrap()[2..], window.size);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert_eq!(app.data.windows[second].configures, 1, "no second try at the size");
}

#[test]
fn dialogs_float_at_their_own_size() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "main");
    let dialog = app.prepare("dialog");
    app.set_parent(dialog, 0);
    app.show(&mut s, dialog, "dialog");
    let window = s.window("dialog");
    assert_eq!((window.role.as_str(), window.size), ("float", [400, 300]));
    assert_eq!(window.rect, Some([600, 300, 400, 300]), "in the middle");
    app.set_own_size(dialog, (500, 200));
    app.redraw(dialog);
    wait(&mut [&mut app], || s.window("dialog").rect == Some([550, 350, 500, 200]));
}

#[test]
fn passing_windows_float_and_browsers_do_not() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "main");
    // Browsers give a largest size too; that alone does not make a float.
    let browser = app.prepare("browser");
    app.toplevel(browser).set_max_size(16384, 16384);
    app.show(&mut s, browser, "browser");
    assert_eq!(s.window("browser").role, "tile");
    // A browser's small player.
    let player = app.prepare("Picture-in-Picture");
    app.show(&mut s, player, "Picture-in-Picture");
    assert_eq!(s.window("Picture-in-Picture").role, "float");
    // Says only once it draws that it will never be as big as the screen,
    // after it was told a tile's size: Cloudflare's app.
    let small = app.prepare("small");
    app.commit(small);
    app.toplevel(small).set_max_size(710, 760);
    app.show(&mut s, small, "small");
    assert_eq!(s.window("small").role, "float");
    let plain = app.prepare("plain");
    app.show(&mut s, plain, "plain");
    assert_eq!(s.window("plain").role, "tile");
}

#[test]
fn a_window_can_hide_and_come_back() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    app.unmap(1);
    wait(&mut [&mut app], || s.windows().len() == 1);
    assert_eq!(s.focused(), "one");
    // Hiding makes a window forget its title, so it has to say it again.
    app.toplevel(1).set_title("two".into());
    app.show(&mut s, 1, "two");
    assert_eq!(s.focused(), "two");
}

#[test]
fn see_through_apps_get_glass_behind_them() {
    let mut s = session!("look = 'liquid'");
    let mut app = App::open(&mut s, "clear");
    app.frost(0, false);
    s.rest(&mut [&mut app]);
    let [x, y, w, h] = s.window("clear").rect.unwrap();
    let (cx, cy) = (x + w / 2, y + h / 2);
    let plain = s.screenshot();
    app.frost(0, true);
    s.rest(&mut [&mut app]);
    let frosted = s.screenshot();
    let differs = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 4);
    assert!(differs(plain.at(cx, cy), frosted.at(cx, cy)), "glass behind: {:?}", plain.at(cx, cy));
    app.frost(0, false);
    s.rest(&mut [&mut app]);
    assert_eq!(s.screenshot().at(cx, cy), plain.at(cx, cy), "gone when it stops asking");
}

#[test]
fn focus_fades_the_shade_but_not_the_glass() {
    // Time stands still, so each screenshot is one frame of the fade.
    let Some(mut s) = Session::start_with("look = 'liquid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::open(&mut s, "clear");
    app.frost(0, true);
    app.window(&mut s, "plain");
    idle(&mut [&mut app], Duration::from_millis(100));
    s.step(2000);
    idle(&mut [&mut app], Duration::from_millis(100));
    let [x, y, w, h] = s.window("plain").rect.unwrap();
    s.pointer(x + w / 2, y + h / 2);
    s.step(2000);
    let [x, y, w, h] = s.window("clear").rect.unwrap();
    let (cx, cy) = (x + w / 2, y + h / 2);
    let mut seen = vec![s.screenshot().at(cx, cy)];
    s.pointer(cx, cy);
    assert_eq!(s.focused(), "clear");
    for _ in 0..30 {
        s.step(16);
        assert!(s.outputs()[0].full_glass, "glass keeps its quality");
        seen.push(s.screenshot().at(cx, cy));
    }
    let light = |c: &[u8; 3]| c.iter().map(|v| u32::from(*v)).sum::<u32>();
    let (dim, lit) = (light(&seen[0]), light(seen.last().unwrap()));
    assert!(lit > dim + 4, "focus lifts the shade: {seen:?}");
    // Only the shade fades: no other change on the way, in either direction.
    for pair in seen.windows(2) {
        assert!(light(&pair[1]) + 2 >= light(&pair[0]), "one way only: {seen:?}");
    }
}

#[test]
fn no_glass_behind_apps_without_the_liquid_look() {
    let mut s = session!("look = 'solid'");
    let mut app = App::open(&mut s, "clear");
    app.frost(0, false);
    s.rest(&mut [&mut app]);
    let [x, y, w, h] = s.window("clear").rect.unwrap();
    let plain = s.screenshot().at(x + w / 2, y + h / 2);
    app.frost(0, true);
    s.rest(&mut [&mut app]);
    assert_eq!(s.screenshot().at(x + w / 2, y + h / 2), plain);
}

#[test]
fn apps_get_jelly_colors() {
    let s = session!("accent = '#40c0a0'");
    let file = s.dir.join("alacritty.toml");
    wait(&mut [], || file.exists());
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("cursor = \"#40c0a0\""), "{text}");
    let yazi = std::fs::read_to_string(s.dir.join("yazi/theme.toml")).unwrap();
    assert!(yazi.contains("#40c0a0"));
    // A new accent is written again.
    std::fs::write(s.dir.join("config.toml"), "look = 'minimal'\naccent = '#ff0000'\n").unwrap();
    wait(&mut [], || std::fs::read_to_string(&file).unwrap().contains("#ff0000"));
}

#[test]
fn focus_follows_the_pointer() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    s.rest(&mut [&mut app]);
    assert_eq!(s.focused(), "two");
    let [x, y, w, h] = s.window("one").rect.unwrap();
    s.pointer(x + w / 2, y + h / 2);
    assert_eq!(s.focused(), "one", "moving onto a window focuses it");
    let [x, y, ..] = s.window("two").rect.unwrap();
    s.pointer(x + 20, y + 20);
    assert_eq!(s.focused(), "two");
}

/// Jelly's pointer is a drop of glass with its tip on the hotspot; the
/// system's is the theme's arrow. Neither lies on what is aimed at.
/// Screen sharing shows either. A still pointer draws nothing.
#[test]
fn the_pointer_is_jellys_or_the_systems() {
    let mut looks = Vec::new();
    for pointer in ["jelly", "system"] {
        let mut s = session!(&format!("pointer = '{pointer}'"));
        let mut call = App::connect(&s);
        let watcher = call.watch_screen_and_pointer();
        let picture = |s: &mut Session, call: &mut App, at: (i32, i32)| {
            s.pointer(at.0, at.1);
            s.rest(&mut [&mut *call]);
            call.want_picture(&watcher);
            idle(&mut [&mut *call], Duration::from_millis(200));
            assert_eq!(call.data.shot, Some(true), "{pointer}");
            call.picture(&watcher)
        };
        let (x, y) = (400, 400);
        let away = picture(&mut s, &mut call, (1200, 600));
        let here = picture(&mut s, &mut call, (x, y));
        let frames = s.perf().frames;
        idle(&mut [&mut call], Duration::from_millis(300));
        assert_eq!(s.perf().frames, frames, "{pointer}: a still pointer draws nothing");
        let differs = |dx: i32, dy: i32| here.at(x + dx, y + dy) != away.at(x + dx, y + dy);
        assert!(!differs(-4, -4), "{pointer}: clear up and left of the hotspot");
        assert!(differs(3, 6), "{pointer}: drawn below and right of it");
        looks.push((0..24 * 24).map(|n| here.at(x + n % 24, y + n / 24)).collect::<Vec<_>>());
    }
    assert_ne!(looks[0], looks[1], "Jelly's own is not the theme's");
}

/// Jelly's pointer on stripes, dark tone above light: at rest, on its way,
/// pressed, and as other kinds. Six times as big, to `JELLY_POINTER_OUT` or
/// /tmp/jelly-pointer.png.
#[test]
#[ignore]
fn picture_of_the_pointer() {
    use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
    const KINDS: [Shape; 8] = [
        Shape::Pointer,
        Shape::Text,
        Shape::NwseResize,
        Shape::Grab,
        Shape::Progress,
        Shape::Copy,
        Shape::Help,
        Shape::NotAllowed,
    ];
    const R: i32 = 28;
    const ZOOM: u32 = 6;
    let out = std::env::var("JELLY_POINTER_OUT").unwrap_or("/tmp/jelly-pointer.png".into());
    let wall = std::env::temp_dir().join(format!("jelly-stripes-{}.png", std::process::id()));
    let stripes = image::RgbImage::from_fn(1600, 900, |x, _| match x / 9 % 3 {
        0 => image::Rgb([240, 240, 240]),
        1 => image::Rgb([30, 30, 40]),
        _ => image::Rgb([230, 120, 60]),
    });
    stripes.save(&wall).unwrap();
    let side = R as u32 * 2 * ZOOM;
    let mut sheet = image::RgbImage::new(side * (3 + KINDS.len() as u32), side * 2);
    for (row, tone) in ["dark", "light"].into_iter().enumerate() {
        let config = format!("look = 'liquid'\ntone = '{tone}'\nwallpaper = '{}'", wall.display());
        let mut s = session!(&config);
        let mut app = App::connect(&s);
        app.watch_pointer();
        let watcher = app.watch_screen_and_pointer();
        let mut column = 0;
        let mut shoot = |app: &mut App, (x, y): (i32, i32)| {
            app.want_picture(&watcher);
            idle(&mut [&mut *app], Duration::from_millis(30));
            let shot = app.picture(&watcher);
            for (px, py) in (0..side).flat_map(|x| (0..side).map(move |y| (x, y))) {
                let at = (x - R + (px / ZOOM) as i32, y - R + (py / ZOOM) as i32);
                let to = (column * side + px, row as u32 * side + py);
                sheet.put_pixel(to.0, to.1, image::Rgb(shot.at(at.0, at.1)));
            }
            column += 1;
        };
        s.pointer(400, 400);
        s.rest(&mut [&mut app]);
        shoot(&mut app, (400, 400));
        // On its way the belly swings behind the tip.
        s.pointer(470, 420);
        shoot(&mut app, (470, 420));
        s.rest(&mut [&mut app]);
        s.button(0x110, true);
        s.rest(&mut [&mut app]);
        shoot(&mut app, (470, 420));
        s.button(0x110, false);
        // A window says which kind.
        app.window(&mut s, "kinds");
        let [x, y, w, h] = s.window("kinds").rect.unwrap();
        let at = (x + w / 2, y + h / 2);
        s.pointer(at.0, at.1);
        wait(&mut [&mut app], || s.window("kinds").focused);
        for kind in KINDS {
            app.point_as(kind);
            idle(&mut [&mut app], Duration::from_millis(500));
            shoot(&mut app, at);
        }
    }
    sheet.save(&out).unwrap();
    let _ = std::fs::remove_file(wall);
}

/// One kind of pointer turning into the next, a row each, a frame of a 120 Hz
/// screen per column. Five times as big, to `JELLY_MORPH_OUT` or
/// /tmp/jelly-morph.png.
#[test]
#[ignore]
fn picture_of_the_pointer_changing() {
    use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
    const WAYS: [(Shape, Shape); 6] = [
        (Shape::Default, Shape::Pointer),
        (Shape::Default, Shape::Text),
        (Shape::Text, Shape::Default),
        (Shape::Default, Shape::NwseResize),
        (Shape::Default, Shape::Grab),
        (Shape::Grab, Shape::Grabbing),
    ];
    const R: i32 = 26;
    const ZOOM: u32 = 5;
    const FRAMES: u32 = 14;
    let out = std::env::var("JELLY_MORPH_OUT").unwrap_or("/tmp/jelly-morph.png".into());
    let side = R as u32 * 2 * ZOOM;
    let mut sheet = image::RgbImage::new(side * FRAMES, side * WAYS.len() as u32);
    // Time stands still, so each picture is one frame of the change.
    let Some(mut s) = Session::start_with("look = 'liquid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    app.watch_pointer();
    let watcher = app.watch_screen_and_pointer();
    app.window(&mut s, "kinds");
    let [x, y, w, h] = s.window("kinds").rect.unwrap();
    let (x, y) = (x + w / 2, y + h / 2);
    s.pointer(x, y);
    s.step(2000);
    wait(&mut [&mut app], || s.window("kinds").focused);
    app.want_picture(&watcher);
    idle(&mut [&mut app], Duration::from_millis(200));
    assert_eq!(app.data.shot, Some(true));
    let mut shot = app.picture(&watcher);
    app.want_picture(&watcher);
    for (row, (from, to)) in WAYS.into_iter().enumerate() {
        app.point_as(from);
        s.step(2000);
        app.point_as(to);
        for column in 0..FRAMES {
            // A picture comes once something changed: until then the last holds.
            idle(&mut [&mut app], Duration::from_millis(25));
            if app.data.shot == Some(true) {
                shot = app.picture(&watcher);
                app.want_picture(&watcher);
            }
            for (px, py) in (0..side).flat_map(|x| (0..side).map(move |y| (x, y))) {
                let at = (x - R + (px / ZOOM) as i32, y - R + (py / ZOOM) as i32);
                let to = (column * side + px, row as u32 * side + py);
                sheet.put_pixel(to.0, to.1, image::Rgb(shot.at(at.0, at.1)));
            }
            s.step(8);
        }
    }
    sheet.save(&out).unwrap();
}

/// Files' More menu pouring out of its button and back, a frame each 24 ms,
/// to `JELLY_MENU_OUT` or /tmp/jelly-menu.png. Needs `JELLY_TEST_SHELL`.
#[test]
#[ignore]
fn picture_of_a_menu_pouring() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var("JELLY_MENU_OUT").unwrap_or("/tmp/jelly-menu.png".into());
    let xdg = std::env::temp_dir().join(format!("jelly-pour-xdg-{}", std::process::id()));
    std::fs::create_dir_all(&xdg).unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
        ("XDG_DATA_HOME", xdg.to_str().unwrap()),
        ("XDG_STATE_HOME", xdg.to_str().unwrap()),
    ];
    let config = "look = 'liquid'\nterminal = 'true'";
    let Some(mut s) = Session::start_with(config, &["--manual-time"], &env) else { return };
    let files = |s: &mut Session| s.windows().into_iter().find(|w| w.app_id == "jelly-files");
    let wait_real = |s: &mut Session, ms: u64| {
        for _ in 0..ms / 50 {
            std::thread::sleep(Duration::from_millis(50));
            s.step(50);
        }
    };
    let started = Instant::now();
    while files(&mut s).is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files window\n{}", s.log());
        s.act("files");
        wait_real(&mut s, 500);
    }
    wait_real(&mut s, 2000);
    let [left, top, w, _] = files(&mut s).unwrap().rect.unwrap();
    let (x, y) = (left + w - 52, top + 45);
    const W: u32 = 300;
    const H: u32 = 260;
    const FRAMES: u32 = 10;
    let mut sheet = image::RgbImage::new(W * FRAMES, H * 2);
    for row in 0..2 {
        s.pointer(x - 1, y);
        s.pointer(x, y);
        wait_real(&mut s, 200);
        s.button(0x110, true);
        std::thread::sleep(Duration::from_millis(50));
        s.button(0x110, false);
        for column in 0..FRAMES {
            // The popup is another process's: give it real time, no steps.
            std::thread::sleep(Duration::from_millis(if column < 3 { 120 } else { 30 }));
            let shot = s.screenshot();
            for (px, py) in (0..W).flat_map(|x| (0..H).map(move |y| (x, y))) {
                let at = (x - 250 + px as i32, y - 40 + py as i32);
                sheet.put_pixel(column * W + px, row * H + py, image::Rgb(shot.at(at.0, at.1)));
            }
            s.step(24);
        }
        wait_real(&mut s, 1000);
    }
    sheet.save(&out).unwrap();
    drop(s);
    let _ = std::fs::remove_dir_all(xdg);
}

/// Files growing out of the island, to `JELLY_OPEN_OUT` or
/// /tmp/jelly-open.png: sixteen frames, a quarter as big. Needs
/// `JELLY_TEST_SHELL`.
#[test]
#[ignore]
fn picture_of_files_opening() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var("JELLY_OPEN_OUT").unwrap_or("/tmp/jelly-open.png".into());
    let xdg = std::env::temp_dir().join(format!("jelly-open-xdg-{}", std::process::id()));
    std::fs::create_dir_all(&xdg).unwrap();
    let wall = xdg.join("wall.png");
    let paint =
        |x: u32, y: u32| image::Rgb([(x / 7) as u8, (y / 4) as u8, 150 + (x / 40 % 2 * 80) as u8]);
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
        ("XDG_DATA_HOME", xdg.to_str().unwrap()),
        ("XDG_STATE_HOME", xdg.to_str().unwrap()),
    ];
    let config = format!("look = 'liquid'\nterminal = 'true'\nwallpaper = '{}'", wall.display());
    let Some(mut s) = Session::start_with(&config, &["--manual-time"], &env) else { return };
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        s.step(100);
    }
    let mut sheet = image::RgbImage::new(400 * 4, 225 * 4);
    s.act("files");
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.app_id == "jelly-files") {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files window\n{}", s.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    for n in 0..16u32 {
        std::thread::sleep(Duration::from_millis(if n < 3 { 200 } else { 60 }));
        let shot = s.screenshot();
        for (px, py) in (0..400).flat_map(|x| (0..225).map(move |y| (x, y))) {
            let to = (n % 4 * 400 + px, n / 4 * 225 + py);
            sheet.put_pixel(to.0, to.1, image::Rgb(shot.at(px as i32 * 4, py as i32 * 4)));
        }
        s.step(40);
    }
    sheet.save(&out).unwrap();
    drop(s);
    let _ = std::fs::remove_dir_all(xdg);
}

#[test]
fn a_dead_app_leaves_nothing_behind() {
    let mut s = session!("");
    let mut one = App::open(&mut s, "one");
    let two = App::open(&mut s, "two");
    drop(two);
    wait(&mut [&mut one], || s.windows().len() == 1);
    assert_eq!(s.focused(), "one");
}

#[test]
fn deck_shows_and_goes() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    for (index, title) in ["tile", "notes", "music"].into_iter().enumerate() {
        app.prepare(title);
        app.set_color(index, [[30, 30, 200], [200, 200, 30], [30, 200, 30]][index]);
        app.show(&mut s, index, title);
        if title != "tile" {
            s.act("deck-move");
        }
    }
    let role = |s: &mut Session, title: &str| s.window(title).role;
    s.act("dismiss");
    assert_eq!(role(&mut s, "music"), "hidden");
    assert_eq!(s.focused(), "tile");
    s.act("deck");
    let top = s.focused();
    assert_eq!(role(&mut s, &top), "card");
    let card = s.window(&top).rect.unwrap();
    wait(&mut [&mut app], || s.window(&top).size == card[2..]);
    let middle = (card[0] + card[2] / 2, card[1] + card[3] / 2);
    let color = s.screenshot().at(middle.0, middle.1);
    assert_eq!(color, if top == "notes" { [200, 200, 30] } else { [30, 200, 30] });
    s.act("deck");
    let next = s.focused();
    assert_ne!(next, top, "the next card comes up");
    assert_eq!(role(&mut s, &top), "edge");
    wait(&mut [&mut app], || s.window(&next).size == card[2..]);
    assert_ne!(s.screenshot().at(middle.0, middle.1), color);
    s.act("dismiss");
    assert_eq!(s.focused(), "tile");
    assert_eq!(s.screenshot().at(middle.0, middle.1), [30, 30, 200]);
}

#[test]
fn the_open_deck_dims_what_is_under_it() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    for title in ["left", "right", "card"] {
        app.window(&mut s, title);
    }
    s.act("deck-move");
    s.act("focus left");
    s.act("focus right");
    s.rest(&mut [&mut app]);
    // Without focus before and after, so only the deck can change it.
    let [x, y, _, h] = s.window("left").rect.unwrap();
    let (x, y) = (x + 40, y + h / 2);
    let before = s.screenshot().at(x, y);
    s.act("deck");
    s.rest(&mut [&mut app]);
    let card = s.window("card").rect.unwrap();
    assert!(x < card[0], "the point is beside the card: {card:?}");
    let dimmed = s.screenshot().at(x, y);
    assert!((0..3).all(|c| dimmed[c] < before[c]) && dimmed[0] > 60, "{before:?} {dimmed:?}");
    s.act("dismiss");
    s.rest(&mut [&mut app]);
    assert_eq!(s.focused(), "right");
    assert_eq!(s.screenshot().at(x, y), before);
}

#[test]
fn a_see_through_card_never_shows_the_card_behind_it() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    for (index, title) in ["solid", "clear"].into_iter().enumerate() {
        app.prepare(title);
        if title == "clear" {
            app.set_color(index, [30, 30, 200]);
            app.set_alpha(index, 128);
        }
        app.show(&mut s, index, title);
        s.act("deck-move");
    }
    let settle = |s: &mut Session, app: &mut App| {
        idle(&mut [app], Duration::from_millis(60));
        // Twice: some motion only starts once another has ended.
        s.step(2000);
        s.step(2000);
        idle(&mut [app], Duration::from_millis(60));
    };
    s.act("deck");
    if s.focused() != "solid" {
        s.act("deck");
    }
    settle(&mut s, &mut app);
    let [x, y, w, h] = s.window("solid").rect.unwrap();
    let (x, y) = (x + w / 2, y + h / 2);
    let before = s.screenshot().at(x, y);
    s.act("deck");
    assert_eq!(s.focused(), "clear");
    let mut seen = Vec::new();
    for ms in (16..=800).step_by(16) {
        idle(&mut [&mut app], Duration::from_millis(5));
        s.step(16);
        seen.push((ms, s.screenshot().at(x, y)));
    }
    settle(&mut s, &mut app);
    let rest = s.screenshot().at(x, y);
    assert!(rest[2] > rest[0] + 40, "the clear card is in front: {rest:?}");
    // The solid card fades out in front of the clear one, so the color goes
    // from the one towards the other and never past it: what is past it
    // came through the clear card from behind.
    for (ms, color) in seen {
        let past = (0..3).any(|c| color[c].abs_diff(before[c]) > rest[c].abs_diff(before[c]) + 4);
        assert!(!past, "{ms} ms: {color:?}, from {before:?} to {rest:?}");
    }
}

/// Plain red, green and blue cards in the open deck, over a flat wallpaper,
/// at rest. Time moves only when told.
fn deck_of_colors(look: &str) -> Option<(Session, App)> {
    let wall = std::env::temp_dir().join(format!("jelly-deck-wall-{}.png", std::process::id()));
    image::RgbImage::from_pixel(1600, 900, image::Rgb([90, 90, 90])).save(&wall).unwrap();
    let config = format!("look = '{look}'\nwallpaper = '{}'", wall.display());
    let mut s = Session::start_with(&config, &["--manual-time"], &[])?;
    let mut app = App::connect(&s);
    for (index, title) in DECK_COLORS.iter().map(|(t, _)| *t).enumerate() {
        app.prepare(title);
        app.set_color(index, DECK_COLORS[index].1);
        app.show(&mut s, index, title);
        s.act("deck-move");
    }
    s.act("deck");
    settle(&mut s, &mut app);
    Some((s, app))
}

const DECK_COLORS: [(&str, [u8; 3]); 3] =
    [("red", [220, 30, 30]), ("green", [30, 220, 30]), ("blue", [30, 30, 220])];

fn settle(s: &mut Session, app: &mut App) {
    idle(&mut [app], Duration::from_millis(60));
    // Twice: some motion only starts once another has ended.
    s.step(2000);
    s.step(2000);
    idle(&mut [app], Duration::from_millis(60));
}

/// Where each card shows: its top, left and right, or `None` if hidden or
/// all but hidden.
fn card_edges(shot: &common::Picture) -> Vec<Option<[i32; 3]>> {
    let h = shot.pixels.len() as i32 / 4 / shot.w;
    let mut edges = vec![None::<[i32; 3]>; DECK_COLORS.len()];
    let mut seen = [0; DECK_COLORS.len()];
    for y in (0..h).step_by(2) {
        for x in (0..shot.w).step_by(2) {
            let c = shot.at(x, y);
            let Some(at) = (0..3).find(|&i| c[i] > 120 && (0..3).all(|j| j == i || c[j] < 70))
            else {
                continue;
            };
            seen[at] += 1;
            let e = edges[at].get_or_insert([y, x, x]);
            *e = [e[0].min(y), e[1].min(x), e[2].max(x)];
        }
    }
    // A corner peeping out is not where the card is.
    edges.into_iter().zip(seen).map(|(e, n)| e.filter(|_| n >= 200)).collect()
}

/// Takes the frames of 16 ms until `ms` have passed, running `then` once at
/// `at` ms.
fn deck_frames(
    s: &mut Session,
    app: &mut App,
    ms: u64,
    mut then: impl FnMut(&mut Session, u64),
) -> Vec<common::Picture> {
    let mut frames = vec![s.screenshot()];
    for at in (16..=ms).step_by(16) {
        then(s, at);
        idle(&mut [app], Duration::from_millis(5));
        s.step(16);
        frames.push(s.screenshot());
    }
    frames
}

#[test]
fn cards_travel_to_their_place_without_a_jump() {
    let Some((mut s, mut app)) = deck_of_colors("solid") else { return };
    // The next card, then the next again half way.
    let frames = deck_frames(&mut s, &mut app, 640, |s, at| {
        if at == 16 || at == 160 {
            s.act("deck");
        }
    });
    let edges: Vec<_> = frames.iter().map(card_edges).collect();
    for card in 0..DECK_COLORS.len() {
        let (mut last, mut hidden) = (None::<(usize, [i32; 3])>, 0);
        for (frame, now) in edges.iter().enumerate() {
            let Some(now) = now[card] else {
                // Two cards are one picture as they pass; no longer than that.
                hidden += 1;
                assert!(hidden <= 3, "{}: hidden at frame {frame}", DECK_COLORS[card].0);
                continue;
            };
            hidden = 0;
            if let Some((then, was)) = last {
                let most = (0..3).map(|i| now[i].abs_diff(was[i])).max().unwrap();
                let frames = (frame - then) as u32;
                assert!(
                    most <= 24 * frames,
                    "{}: jumps {most} px at frame {frame}: {was:?} to {now:?}\n{edges:?}",
                    DECK_COLORS[card].0
                );
            }
            last = Some((frame, now));
        }
    }
    settle(&mut s, &mut app);
    let front = s.focused();
    let card = s.window(&front).rect.unwrap();
    let rest = card_edges(&s.screenshot());
    assert!(rest.iter().all(Option::is_some), "all show at rest: {rest:?}");
    assert!(rest.iter().flatten().all(|e| e[0] < card[1] + 4), "{rest:?} {card:?}");
}

#[test]
fn the_float_key_makes_a_card_a_tile() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "tile");
    app.window(&mut s, "card");
    s.act("deck-move");
    s.act("deck");
    assert_eq!(s.window("card").role, "card");
    s.press("super+t");
    assert_eq!(s.focused(), "card");
    assert_eq!(s.window("card").role, "tile");
    assert_eq!(s.windows().iter().filter(|w| w.role == "tile").count(), 2, "none in the deck");
}

#[test]
fn a_card_goes_fullscreen_and_back() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "tile");
    app.window(&mut s, "card");
    s.act("deck-move");
    s.act("deck");
    s.press("super+f");
    assert_eq!(s.window("card").role, "fullscreen");
    wait(&mut [&mut app], || s.window("card").size == [1600, 900]);
    assert_eq!(s.focused(), "card");
    s.press("super+f");
    assert_eq!(s.window("card").role, "card");
    let card = s.window("card").rect.unwrap();
    wait(&mut [&mut app], || s.window("card").size == card[2..]);
}

/// Frame strips of the deck, for the eye: every 16 ms of a switch, a switch
/// mid-way, opening, closing and a card made a tile. To `JELLY_DECK_OUT`, or
/// /tmp/jelly-deck.
#[test]
#[ignore]
fn pictures_of_the_deck() {
    let out = std::env::var("JELLY_DECK_OUT").unwrap_or("/tmp/jelly-deck".into());
    std::fs::create_dir_all(&out).unwrap();
    for look in ["solid", "liquid"] {
        let Some((mut s, mut app)) = deck_of_colors(look) else { return };
        let plays: [(&str, &[(u64, &str)]); 5] = [
            ("switch", &[(16, "deck")]),
            ("switch-twice", &[(16, "deck"), (160, "deck")]),
            ("close", &[(16, "dismiss")]),
            ("open", &[(16, "deck")]),
            ("tile", &[(16, "float")]),
        ];
        for (name, acts) in plays {
            let frames = deck_frames(&mut s, &mut app, 512, |s, at| {
                for (when, action) in acts {
                    if *when == at {
                        s.act(action);
                    }
                }
            });
            settle(&mut s, &mut app);
            strip(&frames, &format!("{out}/{look}-{name}.png"));
        }
    }
}

/// Frames side by side, 8 to a row, each a quarter of the screen.
fn strip(frames: &[common::Picture], path: &str) {
    let (w, h) = (frames[0].w as u32, frames[0].pixels.len() as u32 / 4 / frames[0].w as u32);
    let (fw, fh) = (w / 4, h / 4);
    let rows = frames.len().div_ceil(8) as u32;
    let mut sheet = image::RgbImage::new(fw * 8, fh * rows);
    for (n, frame) in frames.iter().enumerate() {
        let full = image::RgbaImage::from_raw(w, h, frame.pixels.clone()).unwrap();
        let small = image::imageops::thumbnail(&full, fw, fh);
        let (x, y) = ((n as u32 % 8) * fw, (n as u32 / 8) * fh);
        for (px, py, p) in small.enumerate_pixels() {
            sheet.put_pixel(x + px, y + py, image::Rgb([p[0], p[1], p[2]]));
        }
    }
    sheet.save(path).unwrap();
}

#[test]
fn a_new_wallpaper_shows_at_once() {
    let wall = |name: &str, color| {
        let path =
            std::env::temp_dir().join(format!("jelly-new-wall-{name}-{}.png", std::process::id()));
        image::RgbImage::from_pixel(1600, 900, image::Rgb(color)).save(&path).unwrap();
        path
    };
    let (one, two) = (wall("one", [200, 30, 30]), wall("two", [30, 30, 200]));
    let mut s = session!(&format!("wallpaper = '{}'", one.display()));
    let (x, y) = (100, 600);
    wait(&mut [], || s.screenshot().at(x, y)[0] > 100);
    let mut call = App::connect(&s);
    let watcher = call.watch_screen();
    call.want_picture(&watcher);
    idle(&mut [&mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(true));
    // As before, so that only the wallpaper changes.
    let new = s.dir.join("new");
    let config = format!("look = 'minimal'\ncentre = false\nwallpaper = '{}'", two.display());
    std::fs::write(&new, config).unwrap();
    std::fs::rename(new, s.dir.join("config.toml")).unwrap();
    // Only what changed is copied: without the wallpaper in it, none comes.
    let mut seen = Vec::new();
    for _ in 0..20 {
        call.want_picture(&watcher);
        idle(&mut [&mut call], Duration::from_millis(200));
        if call.data.shot == Some(true) {
            seen.push(call.picture(&watcher).at(x, y));
        }
        if seen.last().is_some_and(|c| c[2] > 100) {
            return;
        }
    }
    panic!("the new wallpaper never showed: {seen:?}");
}

#[test]
fn a_closed_deck_comes_to_rest() {
    for look in ["liquid", "solid"] {
        let mut s = session!(&format!("look = '{look}'"));
        let mut app = App::open(&mut s, "tile");
        for title in ["one", "two", "three"] {
            app.window(&mut s, title);
            s.act("deck-move");
        }
        s.act("deck");
        s.act("deck");
        s.act("deck");
        idle(&mut [&mut app], Duration::from_millis(50));
        s.act("dismiss");
        s.rest(&mut [&mut app]);
        idle(&mut [&mut app], Duration::from_millis(100));
        let frames = s.perf().frames;
        idle(&mut [&mut app], Duration::from_millis(500));
        assert_eq!(s.perf().frames, frames, "{look}: the screen rests");
        assert_eq!(s.focused(), "tile");
    }
}

#[test]
fn stuck_app_blocks_nothing() {
    let mut s = session!("");
    let mut good = App::open(&mut s, "good");
    // Never answers again from here on.
    let _stuck = App::open(&mut s, "stuck");
    let started = Instant::now();
    good.window(&mut s, "new");
    s.act("focus left");
    assert_eq!(s.focused(), "good");
    s.act("close");
    idle(&mut [&mut good], Duration::from_millis(50));
    assert!(good.data.windows[0].close_asked);
    good.close(0);
    wait(&mut [&mut good], || s.windows().len() == 2);
    s.act("fullscreen");
    s.act("fullscreen");
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    // It stays in its place, whatever size it still has.
    let stuck = s.window("stuck");
    assert_ne!(stuck.rect.unwrap()[2..], stuck.size);
}

#[test]
fn close_only_asks() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "unsaved work");
    s.act("close");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[0].close_asked);
    assert_eq!(s.windows().len(), 1);
    app.close(0);
    wait(&mut [&mut app], || s.windows().is_empty());
}

#[test]
fn hidden_windows_are_quiet() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "busy");
    app.data.windows[0].animate = true;
    app.redraw(0);
    idle(&mut [&mut app], Duration::from_millis(300));
    assert!(app.data.windows[0].frames > 10, "it runs while visible");
    s.act("deck-move");
    s.act("dismiss");
    idle(&mut [&mut app], Duration::from_millis(100));
    let (heard, drawn) = (app.data.windows[0].frames, s.perf().frames);
    idle(&mut [&mut app], Duration::from_secs(1));
    assert_eq!(app.data.windows[0].frames, heard);
    assert_eq!(s.perf().frames, drawn, "and the screen rests");
    s.act("deck");
    wait(&mut [&mut app], || s.window("busy").frames > u64::from(heard) + 5);
}

#[test]
fn an_idle_session_sleeps() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "still");
    idle(&mut [&mut app], Duration::from_millis(300));
    let before = (s.perf().frames, s.wakeups());
    assert!(before.0 > 0);
    idle(&mut [&mut app], Duration::from_secs(1));
    let woken = s.wakeups() - before.1;
    assert!(woken < 10, "woke up {woken} times");
    assert_eq!(s.perf().frames, before.0);
}

#[test]
fn windows_survive_without_any_monitor() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    let before = s.window("one").rect;
    s.monitor("test-1", None);
    assert!(s.outputs().is_empty());
    s.act("focus left");
    app.window(&mut s, "born in the dark");
    app.close(2);
    s.monitor("test-1", Some((1600, 900)));
    wait(&mut [&mut app], || s.windows().len() == 2);
    assert_eq!(s.window("one").rect, before);
    assert_ne!(s.focused(), "");
}

#[test]
fn a_second_monitor_gets_its_windows_back() {
    let mut s = session!("");
    s.monitor("desk", Some((2560, 1440)));
    let mut app = App::open(&mut s, "here");
    let here = s.window("here").rect.unwrap();
    s.monitor("desk", None);
    idle(&mut [&mut app], Duration::from_millis(50));
    s.monitor("desk", Some((2560, 1440)));
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.window("here").rect, Some(here));
    assert_eq!(s.outputs()[1].rect, [1600, 0, 2560, 1440]);
}

#[test]
fn a_launcher_takes_the_keys_and_gives_them_back() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let panel = app.exclusive_panel();
    let mut panel_has_it = false;
    for _ in 0..2000 {
        app.run();
        panel_has_it = app.has_keyboard(panel);
        if panel_has_it {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(panel_has_it);
    assert!(s.window("below").rect.unwrap()[1] >= 60, "the tile made room");
    s.press("super+escape");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[panel].close_asked);
    app.close(panel);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.has_keyboard(0));
}

/// Close with a panel on top closes the panel, not the window behind it.
#[test]
fn close_closes_the_panel_before_the_window_behind() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let panel = app.exclusive_panel();
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.has_keyboard(panel));
    s.press("super+w");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[panel].close_asked);
    assert!(!app.data.windows[0].close_asked, "the window behind was left alone");
    app.close(panel);
    idle(&mut [&mut app], Duration::from_millis(50));
    s.press("super+w");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[0].close_asked, "the next Close reaches the window");
}

/// A bar draws a new picture every frame. That must not redo the layout, but
/// a change of what it reserves still must.
#[test]
fn a_panel_that_only_draws_does_not_redo_the_layout() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let panel = app.on_demand_panel();
    idle(&mut [&mut app], Duration::from_millis(100));
    let y = s.window("below").rect.unwrap()[1];
    assert!(y >= 60, "the tile made room");
    let before = s.perf().refreshes;
    for _ in 0..5 {
        app.redraw(panel);
    }
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.perf().refreshes, before, "a new picture is not a new layout");
    app.set_exclusive_zone(panel, 120);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(s.perf().refreshes > before);
    assert!(s.window("below").rect.unwrap()[1] >= y + 50, "the tile made more room");
}

/// The shell answers a request for another panel by drawing the panel it
/// already has. That answer must still count, or Jelly kills a healthy shell.
#[test]
fn a_panel_drawn_again_answers_the_request_for_another() {
    use std::{io::Write, os::unix::net::UnixStream};
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    idle(&mut [&mut app], Duration::from_millis(100));
    let mut shell = UnixStream::connect(s.dir.join(format!("jelly-{}.sock", s.display))).unwrap();
    shell.write_all(b"\"Subscribe\"\n").unwrap();
    idle(&mut [&mut app], Duration::from_millis(100));
    s.act("wifi");
    app.redraw(panel);
    idle(&mut [&mut app], Duration::from_millis(3500));
    assert!(!s.log().contains("hangs"), "{}", s.log());
}

/// Settings is a window of the shell's: no panel comes, and none is waited
/// for, so asking for it never makes Jelly think the shell hangs.
#[test]
fn settings_is_a_window_nobody_waits_for() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    event(&mut shell);
    s.act("settings");
    assert_eq!(opened(&mut shell), Panel::Settings);
    std::thread::sleep(Duration::from_millis(3500));
    assert!(!s.log().contains("hangs"), "{}", s.log());
}

/// Rofi asks for all shortcuts while it is open.
#[test]
fn the_launcher_key_also_closes_it() {
    let mut s = session!("launcher = 'touch $HOME/second'");
    let mut app = App::open(&mut s, "below");
    for keys in ["super+d", "super+shift+p"] {
        let panel = app.exclusive_panel();
        app.inhibit(panel);
        idle(&mut [&mut app], Duration::from_millis(50));
        assert!(app.has_keyboard(panel));
        s.press(keys);
        idle(&mut [&mut app], Duration::from_millis(50));
        assert!(app.data.windows[panel].close_asked, "{keys}");
        app.close(panel);
        idle(&mut [&mut app], Duration::from_millis(50));
    }
    assert!(!s.dir.join("second").exists());
}

#[test]
fn a_launcher_that_ignores_us_goes_anyway() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let mut rude = App::connect(&s);
    let panel = rude.exclusive_panel();
    idle(&mut [&mut app, &mut rude], Duration::from_millis(100));
    assert!(rude.has_keyboard(panel));
    s.press("super+escape");
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(app.has_keyboard(0), "the keys are back at once");
    std::thread::sleep(Duration::from_secs(1));
    assert!(!rude.connected(), "and it does not linger unseen");
    app.window(&mut s, "fine");
}

/// Rofi does this.
#[test]
fn a_launcher_that_opens_again_at_once_goes_too() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "below");
    let mut rude = App::connect(&s);
    let panel = rude.exclusive_panel();
    idle(&mut [&mut app, &mut rude], Duration::from_millis(100));
    s.press("super+escape");
    idle(&mut [&mut app, &mut rude], Duration::from_millis(20));
    rude.close(panel);
    rude.exclusive_panel();
    let _ = rude.connected();
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(!rude.connected());
    assert!(app.has_keyboard(0));
}

#[test]
fn apps_are_told_about_this_session_only() {
    let env = [("QT_QPA_PLATFORM", "xcb"), ("GDK_BACKEND", "x11"), ("DISPLAY", ":77")];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    s.act("spawn env > $HOME/part; mv $HOME/part $HOME/env");
    let path = s.dir.join("env");
    wait(&mut [], || path.exists());
    let env = std::fs::read_to_string(path).unwrap();
    for wrong in ["xcb", "x11", ":77"] {
        assert!(!env.contains(wrong), "{wrong} in {env}");
    }
    assert!(env.contains(&format!("WAYLAND_DISPLAY={}\n", s.display)), "{env}");
}

// Keys

#[test]
fn every_default_key_acts() {
    let mut s = session!(
        "terminal = 'touch $HOME/terminal'\nlauncher = 'touch $HOME/launcher'\npower_menu = 'true'"
    );
    s.press("super+return");
    s.press("super+space");
    let dir = s.dir.clone();
    wait(&mut [], || dir.join("terminal").exists() && dir.join("launcher").exists());

    let mut app = App::open(&mut s, "left");
    app.window(&mut s, "right");
    let place = |s: &mut Session, title: &str| s.window(title).rect.unwrap_or_default();
    s.press("super+h");
    assert_eq!(s.focused(), "left");
    s.press("super+l");
    assert_eq!(s.focused(), "right");
    s.press("super+shift+h");
    assert!(place(&mut s, "right")[0] < place(&mut s, "left")[0]);
    s.press("super+shift+l");
    assert!(place(&mut s, "right")[0] > place(&mut s, "left")[0]);
    let before = place(&mut s, "right")[2];
    s.press("super+ctrl+h");
    assert_ne!(place(&mut s, "right")[2], before);
    s.press("super+ctrl+l");
    assert_eq!(place(&mut s, "right")[2], before);

    s.press("super+f");
    assert_eq!(place(&mut s, "right"), [0, 0, 1600, 900]);
    s.press("super+f");
    s.press("super+t");
    assert_eq!(s.window("right").role, "float");
    s.press("super+shift+t");
    assert_eq!(s.focused(), "left");
    s.press("super+shift+t");
    s.press("super+t");
    assert_eq!(s.window("right").role, "tile");

    s.press("super+shift+3");
    assert_eq!((s.window("right").role.as_str(), s.focused().as_str()), ("hidden", "left"));
    s.press("super+3");
    assert_eq!((s.outputs()[0].workspace, s.focused().as_str()), (3, "right"));
    s.press("super+shift+1");
    s.press("super+1");
    assert_eq!(s.outputs()[0].workspace, 1);

    s.press("super+s");
    s.press("super+escape");
    s.press("super+h");
    s.press("super+shift+]");
    assert!(s.windows().iter().any(|w| w.role == "edge"), "{:?}", s.windows());
    let top = s.focused();
    s.press("super+]");
    assert_ne!(s.focused(), top);
    s.press("super+[");
    assert_eq!(s.focused(), top);
    s.press("super+shift+[");
    assert!(s.windows().iter().all(|w| w.role == "tile"));

    let top = s.focused();
    s.press("super+shift+-");
    s.press("super+escape");
    assert_eq!(s.window(&top).role, "hidden");
    s.press("super+s");
    assert_eq!(s.window(&top).role, "card");

    s.press("super+shift+s");
    s.press("space");
    let saved = |entry: std::fs::DirEntry| entry.file_name().to_string_lossy().ends_with(".png");
    wait(&mut [], || std::fs::read_dir(&dir).unwrap().flatten().any(saved));

    s.press("super+w");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.windows.iter().filter(|w| w.close_asked).count(), 1);
    s.key(common::CTRL, true);
    s.key(common::ALT, true);
    s.key(code("backspace"), true);
    let started = Instant::now();
    while s.running() {
        assert!(started.elapsed() < Duration::from_secs(5), "it quits");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn app_never_sees_a_used_chord() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.key(SUPER, true);
    s.key(code("h"), true);
    // The other way round than most people would.
    s.key(SUPER, false);
    s.key(code("h"), false);
    idle(&mut [&mut app], Duration::from_millis(50));
    let keys: Vec<u32> = app.data.keys.iter().map(|(key, _)| *key).collect();
    assert!(!keys.contains(&code("h")), "{keys:?}");
}

#[test]
fn plain_typing_reaches_the_app() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.press("h");
    s.press("shift+q");
    idle(&mut [&mut app], Duration::from_millis(50));
    let (h, q, shift) = (code("h"), code("q"), common::SHIFT);
    let expected = [(h, true), (h, false), (shift, true), (q, true), (q, false), (shift, false)];
    assert_eq!(app.data.keys, expected);
}

#[test]
fn caps_lock_is_ctrl_held_and_esc_tapped() {
    let mut s = session!("[keyboard]\ncaps = \"ctrl-esc\"");
    let mut app = App::open(&mut s, "one");
    let (caps, c, ctrl, esc) = (58, code("c"), common::CTRL, 1);
    s.key(caps, true);
    s.key(caps, false);
    s.key(caps, true);
    s.key(c, true);
    s.key(c, false);
    s.key(caps, false);
    idle(&mut [&mut app], Duration::from_millis(50));
    let expected = [
        (ctrl, true),
        (ctrl, false),
        (esc, true),
        (esc, false),
        (ctrl, true),
        (c, true),
        (c, false),
        (ctrl, false),
    ];
    assert_eq!(app.data.keys, expected);
    // xkb's Control, so apps see Ctrl+C.
    assert!(app.data.modifiers.contains(&4), "{:?}", app.data.modifiers);
}

#[test]
fn typed_keys_repeat_and_stop() {
    let mut s = session!("[keyboard]\nrepeat_delay = 100\nrepeat_rate = 50");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    s.key(SUPER, true);
    s.key(common::CTRL, true);
    let before = s.window("two").rect.unwrap()[2];
    s.key(code("h"), true);
    idle(&mut [&mut app], Duration::from_millis(400));
    s.key(code("h"), false);
    let step = s.window("two").rect.unwrap()[2];
    assert!(step.abs_diff(before) > 200, "held resize goes on: {before} to {step}");
    idle(&mut [&mut app], Duration::from_millis(200));
    assert_eq!(s.window("two").rect.unwrap()[2], step, "and stops");
}

#[test]
fn bad_config_keeps_the_old_one() {
    let mut s = session!("[keys]\n'Super+X' = 'workspace 5'");
    std::fs::write(s.dir.join("config.toml"), "gap = 8\n[keys]\n'Super+X' = 'fly'").unwrap();
    let path = s.dir.join("log");
    let log = || std::fs::read_to_string(&path).unwrap();
    wait(&mut [], || log().contains("keeping the old config"));
    assert!(log().contains("line 3"), "{}", log());
    s.press("super+x");
    assert_eq!(s.outputs()[0].workspace, 5);
}

#[test]
fn a_broken_config_at_the_start_means_defaults() {
    let mut s = session!("gap = [");
    assert!(s.log().contains("using the default config"));
    s.press("super+4");
    assert_eq!(s.outputs()[0].workspace, 4);
}

#[test]
fn rebinding_applies_on_save() {
    let mut s = session!("");
    // Editors write a new file and move it over the old one.
    let new = s.dir.join("new");
    std::fs::write(&new, "[keys]\n'Super+X' = 'workspace 7'\n'Super+2' = 'none'").unwrap();
    std::fs::rename(new, s.dir.join("config.toml")).unwrap();
    let path = s.dir.join("log");
    wait(&mut [], || std::fs::read_to_string(&path).unwrap().contains("config reloaded"));
    s.press("super+x");
    assert_eq!(s.outputs()[0].workspace, 7);
    s.press("super+2");
    assert_eq!(s.outputs()[0].workspace, 7);
}

#[test]
fn super_esc_takes_the_shortcuts_back() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "vm");
    app.inhibit(0);
    let soon = Duration::from_millis(50);
    idle(&mut [&mut app], soon);
    assert!(app.data.inhibits);
    s.press("super+5");
    assert_eq!(s.outputs()[0].workspace, 1, "the app gets it");
    s.press("super+escape");
    idle(&mut [&mut app], soon);
    assert!(!app.data.inhibits);
    s.press("super+5");
    assert_eq!(s.outputs()[0].workspace, 5);
    s.press("super+1");
    idle(&mut [&mut app], soon);
    assert!(app.data.inhibits, "it gets another chance when used again");
}

#[test]
fn only_the_app_in_use_holds_the_pointer() {
    let mut s = session!("");
    // The pointer starts in the middle, so the left one has to be wider.
    let mut game = App::open(&mut s, "game");
    let mut chat = App::open(&mut s, "chat");
    s.act("focus left");
    for _ in 0..5 {
        s.act("resize right");
    }
    game.lock_pointer(0);
    let soon = Duration::from_millis(50);
    idle(&mut [&mut game, &mut chat], soon);
    assert!(game.data.locked);
    s.press("super+l");
    idle(&mut [&mut game, &mut chat], soon);
    assert_eq!(s.focused(), "chat");
    assert!(!game.data.locked);
    s.press("super+h");
    idle(&mut [&mut game, &mut chat], soon);
    assert!(game.data.locked, "back in the game");
    s.press("super+escape");
    idle(&mut [&mut game, &mut chat], soon);
    assert!(!game.data.locked);
}

#[test]
fn super_esc_puts_away_first_and_then_shows_the_power_menu() {
    let mut s = session!("power_menu = 'echo \"$JELLY\" >> $HOME/menu'");
    let menu = s.dir.join("menu");
    let shown = || std::fs::read_to_string(&menu).map_or(0, |text| text.lines().count());
    let mut app = App::open(&mut s, "tile");
    app.window(&mut s, "card");
    s.act("deck-move");
    s.act("deck");
    s.press("super+escape");
    idle(&mut [&mut app], Duration::from_millis(200));
    assert_eq!((s.window("card").role.as_str(), shown()), ("hidden", 0), "only the deck goes");
    s.press("super+escape");
    wait(&mut [&mut app], || shown() == 1);
    let program = std::fs::read_to_string(&menu).unwrap();
    assert_eq!(program.trim(), env!("CARGO_BIN_EXE_jelly"), "the menu can log out");
    s.act("dismiss");
    idle(&mut [&mut app], Duration::from_millis(100));
    assert_eq!(shown(), 1, "a message only puts away");
}

#[test]
fn the_i3_keys_work() {
    let mut s = session!("launcher = 'true'\npower_menu = 'touch $HOME/power'");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    app.window(&mut s, "three");
    let soon = Duration::from_millis(50);

    s.press("super+left");
    assert_eq!(s.focused(), "one");
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..3 {
        s.press("alt+tab");
        seen.push(s.focused());
    }
    assert_eq!(seen, ["two", "three", "one"]);

    s.press("super+0");
    assert_eq!(s.outputs()[0].workspace, 10);
    s.press("super+tab");
    assert_eq!(s.outputs()[0].workspace, 1);

    let before = s.window("one").rect.unwrap();
    s.press("super+e");
    let turned = s.window("one").rect.unwrap();
    assert!(turned[2] > before[2] && turned[3] < before[3], "{before:?} {turned:?}");
    s.press("super+e");
    assert_eq!(s.window("one").rect.unwrap(), before);

    s.press("ctrl+alt+s");
    assert_eq!(s.window("one").role, "hidden");
    s.press("super+-");
    assert_eq!(s.window("one").role, "card");
    s.press("super+-");
    assert_eq!(s.window("one").role, "hidden");

    s.press("super+shift+p");
    let power = s.dir.join("power");
    wait(&mut [&mut app], || power.exists());
    s.press("super+shift+q");
    idle(&mut [&mut app], soon);
    assert_eq!(app.data.windows.iter().filter(|w| w.close_asked).count(), 1);
}

#[test]
fn resize_mode_takes_plain_keys_until_enter() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "left");
    app.window(&mut s, "right");
    let soon = Duration::from_millis(50);
    let width = |s: &mut Session| s.window("right").rect.unwrap()[2];
    let start = width(&mut s);
    s.press("super+r");
    s.press("left");
    assert!(width(&mut s) > start);
    s.press(";");
    assert_eq!(width(&mut s), start);
    s.press("return");
    idle(&mut [&mut app], soon);
    let typed = |app: &App| {
        let plain = [code("left"), code(";"), code("return")];
        app.data.keys.iter().filter(|(code, _)| plain.contains(code)).count()
    };
    assert_eq!(typed(&app), 0, "the app sees none of it");
    s.press("left");
    idle(&mut [&mut app], soon);
    assert_eq!(width(&mut s), start);
    assert_eq!(typed(&app), 2, "typing works again");
}

#[test]
fn super_slash_shows_the_keys_and_holding_super_does_not() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "tile");
    let mut look = |s: &mut Session| {
        idle(&mut [&mut app], Duration::from_millis(50));
        s.screenshot()
    };
    let plain = look(&mut s);
    s.key(common::SUPER, true);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(look(&mut s).changed(&plain), 0, "holding Super shows nothing");
    s.key(common::SUPER, false);

    // Super+/ keeps it open. Esc closes it and goes no further.
    s.press("super+/");
    assert!(look(&mut s).changed(&plain) > 50_000);
    s.press("super+/");
    assert_eq!(look(&mut s).changed(&plain), 0);
    s.press("super+/");
    s.press("escape");
    assert_eq!(look(&mut s).changed(&plain), 0);
}

// Looks

#[test]
fn windows_have_round_corners_and_the_wallpaper_shows() {
    let mut s = session!("look = 'solid'");
    let mut app = App::open(&mut s, "one");
    s.rest(&mut [&mut app]);
    let shot = s.screenshot();
    let [x, y, w, h] = s.window("one").rect.unwrap();
    for (x, y) in [(x, y), (x + w - 1, y), (x, y + h - 1), (x + w - 1, y + h - 1)] {
        assert_ne!(shot.at(x, y), RED, "the corner at {x},{y}");
    }
    for (x, y) in [(x + 20, y), (x, y + 20), (x + w - 1, y + h - 20), (x + 6, y + 6)] {
        assert_eq!(shot.at(x, y), RED, "{x},{y}");
    }
    s.act("fullscreen");
    s.rest(&mut [&mut app]);
    let shot = s.screenshot();
    assert_eq!((shot.at(0, 0), shot.at(1599, 899)), (RED, RED), "nothing round in fullscreen");
}

#[test]
fn windows_move_and_fade_in_time() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::open(&mut s, "one");
    s.step(2000);
    app.prepare("two");
    app.set_color(1, [30, 200, 30]);
    app.show(&mut s, 1, "two");
    let soon = Duration::from_millis(60);
    idle(&mut [&mut app], soon);
    s.step(40);
    let early = s.screenshot();
    let [x, y, w, h] = s.window("two").rect.unwrap();
    let middle = early.at(x + w / 2, y + h / 2);
    assert!(middle != [30, 200, 30] && middle[1] > 60, "half there: {middle:?}");
    s.step(2000);
    let there = s.screenshot();
    assert_eq!(there.at(x + w / 2, y + h / 2), [30, 200, 30]);

    // Keys count at once, whatever is still on its way.
    s.act("focus left");
    assert_eq!(s.focused(), "one");
    app.close(1);
    wait(&mut [&mut app], || s.windows().len() == 1);
    idle(&mut [&mut app], soon);
    s.step(30);
    let fading = s.screenshot().at(x + w - 60, y + h / 2);
    assert!(fading[1] > fading[0] && fading != [30, 200, 30], "still fading: {fading:?}");
    s.step(2000);
    assert_eq!(s.screenshot().at(x + w - 60, y + h / 2), RED, "the other took the space");
}

/// The shell's own windows (Settings, Files) grow down out of the island,
/// their content coming once the glass is mostly there, and go back up
/// into it; anyone else's open where they go.
#[test]
fn the_shells_own_window_grows_out_of_the_island_and_back() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    app.pill(&format!("{}test", jelly_core::ipc::PILL), (300, 36));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(2000);
    let wall = s.screenshot();
    let window = app.prepare("files");
    app.toplevel(window).set_app_id("jelly-files".into());
    app.show(&mut s, window, "files");
    let [x, y, w, h] = s.window("files").rect.unwrap();
    let (middle, low) = ((x + w / 2, y + h / 2), (x + w / 2, y + h - 30));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(30);
    let early = s.screenshot();
    assert_eq!(early.at(low.0, low.1), wall.at(low.0, low.1), "it starts up at the island");
    assert_ne!(early.at(middle.0, middle.1), RED, "its content waits for its glass");
    s.step(2000);
    assert_eq!(s.screenshot().at(middle.0, middle.1), RED, "and then it is all there");
    app.close(window);
    wait(&mut [&mut app], || s.windows().is_empty());
    idle(&mut [&mut app], Duration::from_millis(30));
    s.step(60);
    // What it showed fades where it is, as a panel's words do...
    assert_ne!(s.screenshot().at(middle.0, middle.1), RED, "its content goes first");
    // ...while its glass, the island's now, flows up into it.
    s.step(400);
    let going = s.screenshot();
    assert_eq!(going.at(low.0, low.1), wall.at(low.0, low.1), "it goes up, not out where it was");
    s.step(2000);
    assert_eq!(s.screenshot().at(middle.0, middle.1), wall.at(middle.0, middle.1), "gone");
}

/// Another app's window that floats, a file picker here, grows out of the
/// island and goes back into it, as the shell's windows do.
#[test]
fn a_floating_window_grows_out_of_the_island_and_back() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    app.pill(&format!("{}test", jelly_core::ipc::PILL), (300, 36));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(2000);
    let wall = s.screenshot();
    let picker = app.window(&mut s, "Open File");
    assert_eq!(s.window("Open File").role, "float", "floats by the default rules");
    let [x, y, w, h] = s.window("Open File").rect.unwrap();
    let (middle, low) = ((x + w / 2, y + h / 2), (x + w / 2, y + h - 30));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(30);
    let early = s.screenshot();
    assert_eq!(early.at(low.0, low.1), wall.at(low.0, low.1), "it starts up at the island");
    assert_ne!(early.at(middle.0, middle.1), RED, "its content waits for its glass");
    s.step(2000);
    assert_eq!(s.screenshot().at(middle.0, middle.1), RED, "and then it is all there");
    app.close(picker);
    wait(&mut [&mut app], || s.windows().is_empty());
    idle(&mut [&mut app], Duration::from_millis(30));
    s.step(60);
    assert_ne!(s.screenshot().at(middle.0, middle.1), RED, "its content goes first");
    s.step(400);
    let going = s.screenshot();
    assert_eq!(going.at(low.0, low.1), wall.at(low.0, low.1), "it goes up, not out where it was");
    s.step(2000);
    assert_eq!(s.screenshot().at(middle.0, middle.1), wall.at(middle.0, middle.1), "gone");
}

/// A menu of the shell's own window has glass behind it, grown out of
/// what opened it, and goes back into it; another app's menu is drawn as it
/// is.
#[test]
fn the_shells_own_menus_have_glass_behind_them() {
    let Some(mut s) = Session::start_with("look = 'liquid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    let files = app.prepare("files");
    app.toplevel(files).set_app_id("jelly-files".into());
    app.show(&mut s, files, "files");
    let other = app.window(&mut s, "other");
    let settle = |s: &mut Session, app: &mut App| {
        idle(&mut [app], Duration::from_millis(60));
        s.step(2000);
        idle(&mut [app], Duration::from_millis(60));
    };
    settle(&mut s, &mut app);
    // A see-through menu 200 by 160, centred on a button at (100, 100).
    let (button, size) = ((100, 100, 40, 20), (200, 160));
    let spots = |s: &mut Session, title: &str| {
        let [x, y, ..] = s.window(title).rect.unwrap();
        // Its middle, and in it beside the button, where the glass is
        // only once it has grown.
        ((x + 120, y + 110), (x + 35, y + 110))
    };
    let before = s.screenshot();

    let (middle, _) = spots(&mut s, "other");
    let menu = app.popup(other, button, size);
    settle(&mut s, &mut app);
    assert_eq!(s.screenshot().at(middle.0, middle.1), before.at(middle.0, middle.1), "as it is");
    app.close(menu);
    settle(&mut s, &mut app);

    let (middle, side) = spots(&mut s, "files");
    let menu = app.popup(files, button, size);
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(16);
    let early = s.screenshot();
    assert_eq!(early.at(side.0, side.1), before.at(side.0, side.1), "it starts at the button");
    s.step(2000);
    let open = s.screenshot();
    let differs = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 4);
    for (x, y) in [middle, side] {
        assert!(differs(open.at(x, y), before.at(x, y)), "glass behind it at {x},{y}");
    }
    app.close(menu);
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(2000);
    assert_eq!(s.screenshot().at(middle.0, middle.1), before.at(middle.0, middle.1), "gone");
}

/// A film made by `ffmpeg` from the lavfi source `what`, in the session's
/// folder; none where there is no `ffmpeg`.
fn film(s: &Session, name: &str, what: &str) -> Option<std::path::PathBuf> {
    let film = s.dir.join(name);
    let made = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi", "-i", what])
        .args(["-t", "60", "-pix_fmt", "yuv420p"])
        .arg(&film)
        .status();
    if !made.is_ok_and(|made| made.success()) {
        eprintln!("skipped: no ffmpeg to make a film with");
        return None;
    }
    Some(film)
}

/// Reel started on `file` in the session, once its window is up.
fn reel(s: &mut Session, program: &std::ffi::OsStr, file: &std::path::Path) -> std::process::Child {
    let child = std::process::Command::new(program)
        .args(std::env::var("JELLY_TEST_REEL_ARG").ok())
        .arg(file)
        .env("WAYLAND_DISPLAY", &s.display)
        .env("XDG_RUNTIME_DIR", &s.dir)
        .env("HOME", &s.dir)
        .env("PIPEWIRE_ALSA", "{}")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("DISPLAY")
        .spawn()
        .unwrap();
    wait(&mut [], || s.windows().iter().any(|w| w.app_id == "jelly-reel"));
    child
}

fn reels_window(s: &mut Session) -> jelly_core::ipc::WindowInfo {
    s.windows().into_iter().find(|w| w.app_id == "jelly-reel").expect("Reel's window")
}

/// Whether the picture on screen changes by itself: the film is playing.
/// Window commits do not say so, a film's frames are a surface's of their own.
fn moving(s: &mut Session) -> bool {
    let before = s.screenshot();
    std::thread::sleep(Duration::from_millis(300));
    s.screenshot().changed(&before) > 2000
}

/// A film of upright stripes, red and blue, 16 pixels each: what is bent,
/// frosted or covered over it shows.
const STRIPES: &str = "nullsrc=size=960x540:rate=24,format=rgb24,\
    geq=r='255*mod(floor(X/16)\\,2)':g=0:b='255*(1-mod(floor(X/16)\\,2))'";

/// The film fills Reel's window to its edges, the window in its shape, and
/// the controls are glass over it: what lies under them is the film, bent
/// and frosted. Needs what [`reel_is_an_app_like_any_other`] does.
#[test]
fn reels_film_lies_under_its_controls_glass() {
    let Some(program) = std::env::var_os("JELLY_TEST_REEL") else {
        return eprintln!("skipped: JELLY_TEST_REEL names no jelly-reel");
    };
    let Some(mut s) = Session::start_with("look = 'liquid'", &[], &[]) else { return };
    let Some(film) = film(&s, "stripes.mp4", STRIPES) else { return };
    let mut child = reel(&mut s, &program, &film);
    // The window takes the film's shape.
    wait(&mut [], || {
        let [.., w, h] = reels_window(&mut s).rect.unwrap();
        (w * 9 - h * 16).abs() < 32 && reels_window(&mut s).frames > 30
    });
    std::thread::sleep(Duration::from_millis(1500));
    let [x, y, w, h] = reels_window(&mut s).rect.unwrap();
    // Held still, the controls stay.
    s.pointer(x + w / 2, y + h / 2);
    s.press("space");
    std::thread::sleep(Duration::from_millis(900));
    s.pointer(x + w / 2 + 5, y + h / 2);
    std::thread::sleep(Duration::from_millis(900));
    let shot = s.screenshot();
    // Red or blue as the film is, and nothing else over or through it.
    let raw = |p: [u8; 3]| p[1] < 60 && (p[0] > 190 && p[2] < 70 || p[2] > 190 && p[0] < 70);
    // No padding, no corner of its own, no bars: the film is at every edge.
    let edge = |along: &mut dyn Iterator<Item = (i32, i32)>| {
        let all: Vec<_> = along.map(|(x, y)| shot.at(x, y)).collect();
        let seen = all.iter().filter(|p| raw(**p)).count();
        assert!(seen * 10 > all.len() * 8, "{seen} of {} are film: {:?}", all.len(), &all[..8]);
    };
    edge(&mut (y + h / 4..y + h / 2).map(|y| (x + 1, y)));
    edge(&mut (y + h / 4..y + h / 2).map(|y| (x + w - 2, y)));
    edge(&mut (x + w / 2..x + w - 40).map(|x| (x, y + 1)));
    edge(&mut (x + 40..x + w - 40).map(|x| (x, y + h / 4)));
    // The pane: at most 860 across, 12 from the bottom, 48 tall.
    let wide = (w - 24).min(860);
    let (left, top) = (x + (w - wide) / 2, y + h - 12 - 48);
    let row = |at: i32| (left + 30..left + wide - 30).map(move |x| (x, at));
    let under: Vec<_> = row(top + 4).map(|(x, y)| shot.at(x, y)).collect();
    let above: Vec<_> = row(top - 40).map(|(x, y)| shot.at(x, y)).collect();
    let count = |all: &[[u8; 3]]| all.iter().filter(|p| raw(**p)).count();
    assert!(count(&above) * 10 > under.len() * 8, "raw film above the pane");
    assert!(count(&under) * 10 < under.len(), "not raw film under it: {}", count(&under));
    // Still the film's colours and no other: not what is behind the window,
    // nor a fill of the pane's own.
    let mean = |at: usize| under.iter().map(|p| u32::from(p[at])).sum::<u32>() / under.len() as u32;
    let (red, green, blue) = (mean(0), mean(1), mean(2));
    assert!(red > green + 20 && blue > green + 20, "frosted film: {red} {green} {blue}");
    // Bent: at the pane's two ends the film is seen from further in, so
    // stripes lie where they do not above it.
    let moved = (2..10)
        .flat_map(|n| [left + n, left + wide - 1 - n])
        .filter(|x| {
            let (bent, raw) = (shot.at(*x, top + 24), shot.at(*x, top - 40));
            (bent[0] > bent[2]) != (raw[0] > raw[2])
        })
        .count();
    assert!(moved >= 4, "bent at its ends: {moved} of 16");
    // Frosted: the stripes' swing is far less than the film's.
    let swing = |all: &[[u8; 3]]| {
        let reds = all.iter().map(|p| i32::from(p[0]));
        reds.clone().max().unwrap() - reds.min().unwrap()
    };
    assert!(swing(&under) * 2 < swing(&above), "{} of {}", swing(&under), swing(&above));
    child.kill().unwrap();
    child.wait().unwrap();
}

/// Reel, a program of its own that the compositor does not know: it plays,
/// opens its menu, and stops drawing once it cannot be seen. Needs a built
/// `jelly-reel` in `JELLY_TEST_REEL` and `ffmpeg`; skipped without them.
/// `JELLY_SHOTS` keeps its pictures.
#[test]
fn reel_is_an_app_like_any_other() {
    let Some(reel_program) = std::env::var_os("JELLY_TEST_REEL") else {
        return eprintln!("skipped: JELLY_TEST_REEL names no jelly-reel");
    };
    let Some(mut s) = Session::start_with("look = 'liquid'", &[], &[]) else { return };
    let Some(film) = film(&s, "film.mp4", "testsrc2=size=960x540:rate=24") else { return };
    let mut child = reel(&mut s, &reel_program, &film);
    let window = reels_window;
    assert_eq!(window(&mut s).role, "float");
    let frames = |s: &mut Session| window(s).frames;
    wait(&mut [], || frames(&mut s) > 30);
    // The controls, once their coming is over, would be still: the film is not.
    std::thread::sleep(Duration::from_millis(1000));
    wait(&mut [], || moving(&mut s));
    // The controls, with the film held still.
    let [x, y, w, h] = window(&mut s).rect.unwrap();
    s.pointer(x + w / 2, y + h / 2);
    s.press("space");
    std::thread::sleep(Duration::from_millis(1500));
    s.pointer(x + w / 2 + 5, y + h / 2);
    std::thread::sleep(Duration::from_millis(500));
    let before = s.screenshot();
    // "More", the last of the controls, at the pane's end.
    let [x, y, w, h] = window(&mut s).rect.unwrap();
    let end = x + (w + (w - 24).min(860)) / 2;
    s.pointer(end - 22, y + h - 36);
    s.button(0x110, true);
    s.button(0x110, false);
    std::thread::sleep(Duration::from_millis(900));
    let menu = s.screenshot();
    // Its lines alone would leave most of the film as it was.
    let square = (0..50).flat_map(|n| (0..100).map(move |m| (end - 60 + n, y + h - 300 + m)));
    let glass = square.filter(|(x, y)| menu.at(*x, *y) != before.at(*x, *y)).count();
    assert!(glass > 4000, "its menu has no glass behind it: {glass} of 5000");
    s.press("escape");
    // Once the menu is back in its button that is a bare glyph, lit by the
    // pointer: never, on any frame, a disc of glass with nothing on it.
    let button = (end - 22, y + h - 36);
    let off = |now: &common::Picture, (dx, dy): (i32, i32)| {
        let (x, y) = (button.0 + dx, button.1 + dy);
        now.at(x, y).iter().zip(before.at(x, y)).map(|(a, b)| a.abs_diff(b)).max().unwrap()
    };
    let mut back = 0;
    for _ in 0..12 {
        let now = s.screenshot();
        if off(&now, (0, -40)) == 0 {
            back += 1;
            let left = [(0, 17), (-17, 0), (-10, 8), (9, 9)].map(|at| off(&now, at));
            assert!(left.iter().all(|off| *off < 40), "glass left on its button: {left:?}");
        }
    }
    assert!(back > 2, "the menu went back in");
    std::thread::sleep(Duration::from_millis(600));
    // Playing on a workspace nobody looks at, it draws nothing.
    s.press("space");
    wait(&mut [], || moving(&mut s));
    s.act("workspace 2");
    std::thread::sleep(Duration::from_millis(1000));
    // Decoding would take far more of the processor than this.
    let busy = |pid: u32| -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let after = stat.rsplit_once(')').unwrap().1;
        after.split_whitespace().skip(11).take(2).map(|n| n.parse::<u64>().unwrap()).sum()
    };
    let (hidden, spent) = (frames(&mut s), busy(child.id()));
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(frames(&mut s), hidden, "nothing is drawn unseen");
    let spent = busy(child.id()) - spent;
    assert!(spent <= 3, "nor decoded: {spent} ticks of the processor in a second");
    s.act("workspace 1");
    std::thread::sleep(Duration::from_millis(1000));
    wait(&mut [], || moving(&mut s));
    child.kill().unwrap();
    child.wait().unwrap();
}

/// The public door: an app nobody knows places glass, which shows with its
/// next commit and not before, and a menu flows out of it and back into
/// where it lies by then.
#[test]
fn any_app_can_have_glass_and_a_menu_that_pours_out_of_it() {
    let config = "look = 'liquid'";
    let Some(mut s) = Session::start_with(config, &["--manual-time"], &[]) else { return };
    let mut app = App::connect(&s);
    let win = app.window(&mut s, "stranger");
    let settle = |s: &mut Session, app: &mut App| {
        idle(&mut [app], Duration::from_millis(60));
        s.step(2000);
        idle(&mut [app], Duration::from_millis(60));
    };
    settle(&mut s, &mut app);
    let [x, y, w, _] = s.window("stranger").rect.unwrap();
    // The rim of the glass is what a flat red window cannot have.
    let rim = |s: &mut Session, left: i32| {
        let shot = s.screenshot();
        (0..60).any(|at| {
            let there = shot.at(x + left - 10 + at, y + 120);
            there.iter().zip(RED).any(|(a, b)| a.abs_diff(b) > 12)
        })
    };
    let glass = app.glass(win);
    let button = app.region(&glass, [100.0, 100.0, 40.0, 40.0]);
    // Off the edge: cut, and never drawn beside the window.
    let outside = app.region(&glass, [f64::from(w) + 5.0, 100.0, 60.0, 60.0]);
    settle(&mut s, &mut app);
    assert_eq!(app.data.glass_drawn, Some(1), "told that the look has glass");
    let before = s.screenshot();
    assert!(!rim(&mut s, 100), "nothing before the commit");
    app.redraw(win);
    settle(&mut s, &mut app);
    assert!(rim(&mut s, 100), "glass with the commit");
    let there = (x + w + 35, y + 130);
    assert_eq!(s.screenshot().at(there.0, there.1), before.at(there.0, there.1), "only on it");
    outside.destroy();

    // A menu beside it, poured from it.
    let menu = app.popup(win, (160, 226, 1, 1), (200, 160));
    app.glass(menu).pour_from(&button);
    // Its first picture waits for its place.
    idle(&mut [&mut app], Duration::from_millis(60));
    app.redraw(menu);
    idle(&mut [&mut app], Duration::from_millis(60));
    let [mx, my, mw, mh] = [x + 60, y + 146, 200, 160];
    let differs = |s: &mut Session, dx: i32, dy: i32| {
        let now = s.screenshot().at(mx + dx, my + dy);
        now.iter().zip(before.at(mx + dx, my + dy)).any(|(a, b)| a.abs_diff(b) > 4)
    };
    s.step(16);
    assert!(!differs(&mut s, 12, mh - 12), "it starts in its button");
    s.step(2000);
    assert!(differs(&mut s, 30, mh - 20), "glass behind the menu");
    assert!(differs(&mut s, mw - 20, mh - 20), "all of it");
    idle(&mut [&mut app], Duration::from_millis(30));
    assert_eq!(app.data.region_at, Some([40.0, -46.0]), "told where the button is on it");
    // The button moves while the menu is up, and the menu goes.
    button.set_place(300.0, 100.0, 40.0, 40.0);
    app.redraw(win);
    app.close(menu);
    settle(&mut s, &mut app);
    assert!(!differs(&mut s, 30, mh - 20), "gone");
    assert!(rim(&mut s, 300) && !rim(&mut s, 100), "the glass is where the button is");

    std::fs::write(s.dir.join("config.toml"), "look = 'solid'").unwrap();
    let log = s.dir.join("log");
    wait(&mut [&mut app], || std::fs::read_to_string(&log).unwrap().contains("config reloaded"));
    settle(&mut s, &mut app);
    assert_eq!(app.data.glass_drawn, Some(0), "told that it has none now");
    assert!(!rim(&mut s, 300), "and none is drawn");
}

/// A menu is a part of the button it pours out of: its first frame and its
/// last are the button as it was at rest, whether that is a round lens, a
/// wide one, or no lens at all but what its app draws (a bare glyph).
#[test]
fn a_menu_starts_and_ends_as_its_button() {
    for (shown, wide) in [(1.0, 40.0), (1.0, 120.0), (0.0, 40.0), (0.0, 120.0)] {
        let config = "look = 'liquid'";
        let Some(mut s) = Session::start_with(config, &["--manual-time"], &[]) else { return };
        let mut app = App::connect(&s);
        let win = app.window(&mut s, "stranger");
        let glass = app.glass(win);
        let button = app.region(&glass, [100.0, 100.0, wide, 40.0]);
        button.set_shown(shown);
        app.redraw(win);
        idle(&mut [&mut app], Duration::from_millis(60));
        s.step(2000);
        idle(&mut [&mut app], Duration::from_millis(60));
        let [x, y, ..] = s.window("stranger").rect.unwrap();
        let off = |a: &common::Picture, b: &common::Picture| {
            let row = |dy| (0..wide as i32 + 20).map(move |dx| (x + 90 + dx, y + 90 + dy));
            let worst =
                |(x, y)| a.at(x, y).iter().zip(b.at(x, y)).map(|(a, b)| a.abs_diff(b)).max();
            (0..60).flat_map(row).filter_map(worst).max().unwrap()
        };
        let rest = s.screenshot();
        let menu = app.popup(win, (160, 226, 1, 1), (200, 160));
        app.glass(menu).pour_from(&button);
        idle(&mut [&mut app], Duration::from_millis(60));
        app.redraw(menu);
        idle(&mut [&mut app], Duration::from_millis(60));
        s.step(1);
        let first = off(&s.screenshot(), &rest);
        s.step(2000);
        let out = off(&s.screenshot(), &rest);
        app.close(menu);
        idle(&mut [&mut app], Duration::from_millis(60));
        let mut last = u8::MAX;
        for _ in 0..150 {
            s.step(8);
            let now = off(&s.screenshot(), &rest);
            if now == 0 {
                break;
            }
            last = now;
        }
        let which = format!("lens {shown}, {wide} wide: {first} first, {out} out, {last} last");
        eprintln!("{which}");
        assert!(first <= 12 && out > 20 && last <= 12, "{which}");
    }
}

#[test]
fn a_dead_app_fades_out_too() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::open(&mut s, "only");
    s.step(2000);
    let full = s.screenshot();
    assert_eq!(full.at(800, 450), RED);
    let mut watcher = App::connect(&s);
    app.toplevel(0).set_title("bye".into());
    app.run();
    drop(app);
    wait(&mut [&mut watcher], || s.windows().is_empty());
    s.step(30);
    let half = s.screenshot().at(800, 450);
    assert!(half != RED && half[0] > 80, "{half:?}");
    s.step(2000);
    assert!(s.screenshot().at(800, 450) != half);
}

/// Over what plays, the pill grows under the pointer, and its glass takes a
/// moment to follow. The pointer must stay on it all along: let go while
/// the glass is on its way, the pill shrank back, took the pointer again
/// and grew, over and over.
#[test]
fn the_pill_keeps_the_pointer_that_grows_it() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    app.watch_pointer();
    // Top middle of 1600 wide: 650..950 across, 0..36 down.
    let pill = app.pill(&format!("{}test", jelly_core::ipc::PILL), (300, 36));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(2000);
    // Near its lower edge, where the hand rests on the border.
    s.pointer(800, 33);
    idle(&mut [&mut app], Duration::from_millis(30));
    assert_eq!(app.data.pointer_enters, 1, "the pointer came onto the pill");
    // What the shell does on hover while something plays.
    app.resize_panel(pill, (380, 120));
    idle(&mut [&mut app], Duration::from_millis(30));
    for frame in 0..40 {
        s.step(16);
        // A hand on a mouse is never quite still.
        if frame % 4 == 0 {
            s.pointer(800 + frame % 8 / 4, 33);
        }
        idle(&mut [&mut app], Duration::from_millis(5));
    }
    let seen = (app.data.pointer_enters, app.data.pointer_leaves);
    assert_eq!(seen, (1, 0), "entered once and never left");
}

#[test]
fn the_first_picture_comes_by_itself() {
    let mut s = session!("");
    std::thread::sleep(Duration::from_millis(300));
    assert!(s.perf().frames > 0);
}

#[test]
fn all_looks_rest_when_nothing_happens() {
    for look in ["liquid", "solid"] {
        let mut s = session!(&format!("look = '{look}'"));
        let mut app = App::open(&mut s, "one");
        app.window(&mut s, "two");
        s.act("deck-move");
        s.act("deck");
        s.rest(&mut [&mut app]);
        // After slow frames one more is drawn, with the best glass.
        wait(&mut [&mut app], || look != "liquid" || s.outputs()[0].full_glass);
        idle(&mut [&mut app], Duration::from_millis(100));
        let before = (s.perf().frames, s.wakeups());
        idle(&mut [&mut app], Duration::from_secs(1));
        let woken = s.wakeups() - before.1;
        assert!(woken < 10, "{look}: woke up {woken} times");
        assert_eq!(s.perf().frames, before.0, "{look}");
    }
}

#[test]
fn motion_on_one_monitor_leaves_the_other_alone() {
    // Time stands still, so what moves keeps moving.
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    s.monitor("desk", Some((1600, 900)));
    let mut app = App::open(&mut s, "game");
    s.act("fullscreen");
    s.act("focus right");
    s.step(2000);
    idle(&mut [&mut app], Duration::from_millis(100));
    app.window(&mut s, "there");
    assert!(s.window("there").rect.unwrap()[0] >= 1600, "it opens on the desk");
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(16);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(s.perf().moving);
    assert!(s.outputs()[0].covered, "the game may still go straight to the display");
    let (game, there) = (s.window("game").frames, s.window("there").frames);
    idle(&mut [&mut app], Duration::from_millis(300));
    assert!(s.window("there").frames > there + 5, "the desk draws its motion");
    assert_eq!(s.window("game").frames, game, "the game's monitor rests");
}

#[test]
fn input_leaves_a_fullscreen_window_on_the_display() {
    // Every input wakes the master in the middle, but it is not drawn here.
    let mut s = session!("centre = true\nlook = 'liquid'");
    let mut app = App::open(&mut s, "game");
    s.act("fullscreen");
    s.rest(&mut [&mut app]);
    assert!(s.outputs()[0].covered);
    for x in [300, 600, 900] {
        s.pointer(x, 400);
        idle(&mut [&mut app], Duration::from_millis(30));
    }
    assert!(!s.perf().moving);
    assert!(s.outputs()[0].covered);
}

#[test]
fn nothing_is_drawn_behind_a_fullscreen_window() {
    // So the display can show the game's own picture, with no work of ours.
    let mut s = session!("look = 'solid'");
    let mut app = App::connect(&s);
    let game = app.prepare("game");
    app.set_alpha(game, 0);
    app.show(&mut s, game, "game");
    s.rest(&mut [&mut app]);
    let wall = s.screenshot().at(800, 450);
    s.act("fullscreen");
    s.rest(&mut [&mut app]);
    let shot = s.screenshot();
    // The plain background, which no one draws.
    let near = |[r, g, b]: [u8; 3]| r.abs_diff(14) + g.abs_diff(15) + b.abs_diff(22) <= 4;
    assert!(!near(wall), "the wallpaper shows through a clear window: {wall:?}");
    for (x, y) in [(0, 0), (800, 450), (1599, 899)] {
        assert!(near(shot.at(x, y)), "at {x},{y}: {:?}", shot.at(x, y));
    }
}

#[test]
fn a_fullscreen_game_draws_the_monitors_own_pixels() {
    // At 125 % the screen is 1280 by 720 points of 1600 by 900 pixels. A
    // sharp app is told so and draws all of them: the display could read
    // that picture itself.
    let mut s = session!("[scale]\ntest-1 = 1.25");
    let mut app = App::connect(&s);
    let game = app.prepare("game");
    app.fractional(game);
    app.show(&mut s, game, "game");
    s.act("fullscreen");
    s.rest(&mut [&mut app]);
    assert_eq!(app.data.windows[game].preferred, 150, "told 1.25, in 120ths");
    wait(&mut [&mut app], || s.window("game").size == [1280, 720]);
    assert_eq!(s.window("game").rect, Some([0, 0, 1280, 720]));
    let shot = s.screenshot();
    for (x, y) in [(0, 0), (800, 450), (1599, 899)] {
        assert_eq!(shot.at(x, y), RED, "at {x},{y}");
    }
}

#[test]
fn monitors_can_be_scaled() {
    let mut s = session!("[scale]\ntest-1 = 1.5");
    let mut app = App::open(&mut s, "one");
    let [x, y, w, h] = s.window("one").rect.unwrap();
    assert_eq!((w, h), (1067 - 16, 600 - 16));
    let shot = s.screenshot();
    assert_eq!(shot.at((x + w) * 3 / 2 - 4, (y + h) * 3 / 2 - 4), RED);
    assert_ne!(shot.at(4, 4), RED);
    std::fs::write(s.dir.join("config.toml"), "look = 'minimal'").unwrap();
    wait(&mut [&mut app], || s.window("one").size == [1584, 884]);
}

#[test]
fn the_config_places_turns_and_scales_each_monitor() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.monitor("desk", Some((1600, 900)));
    assert_eq!(s.outputs()[1].rect, [1600, 0, 1600, 900]);
    // The desk stands on end above the laptop, which is twice as large.
    let config = "look = 'minimal'\n[output.desk]\nposition = [0, -1600]\ntransform = '90'\n\
        primary = true\n[output.'Jelly test-1']\nscale = 2\n";
    std::fs::write(s.dir.join("config.toml"), config).unwrap();
    wait(&mut [&mut app], || s.outputs()[1].rect == [0, 0, 900, 1600]);
    let outputs = s.outputs();
    assert_eq!(outputs[0].rect, [0, 1600, 800, 450]);
    assert_eq!(outputs[1].details.transform, Transform::R90);
    assert!(outputs[1].details.primary && !outputs[0].details.primary);
    // Its window went along.
    wait(&mut [&mut app], || s.window("one").rect.unwrap()[1] >= 1600);
    // The pointer finds each window where its monitor now is.
    s.act("focus up");
    app.window(&mut s, "two");
    wait(&mut [&mut app], || s.window("two").rect.is_some_and(|r| r[1] < 1600));
    s.pointer(400, 1800);
    assert_eq!(s.focused(), "one");
    s.pointer(450, 800);
    assert_eq!(s.focused(), "two");
}

#[test]
fn monitors_say_what_they_are_and_how_they_are_set() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    s.monitor("desk", Some((2560, 1440)));
    let outputs = s.outputs();
    let (first, desk) = (&outputs[0].details, &outputs[1].details);
    assert_eq!(
        (desk.make.as_str(), desk.model.as_str(), desk.serial.as_str()),
        ("Jelly", "desk", "")
    );
    let sizes: Vec<_> = desk.modes.iter().map(|m| (m.width, m.height, m.refresh)).collect();
    assert_eq!(
        sizes,
        [
            (2560, 1440, 60_000),
            (1280, 720, 30_000),
            (1920, 1080, 60_000),
            (1600, 900, 60_000),
            (1366, 768, 60_000)
        ]
    );
    assert!(desk.modes[0].preferred && !desk.modes[1].preferred);
    assert!(!desk.modes[1].scaled && desk.modes[2..].iter().all(|m| m.scaled));
    assert_eq!(desk.mode, Some(desk.modes[0]));
    assert_eq!((desk.position, desk.scale, desk.transform), ([1600, 0], 1.0, Transform::Normal));
    assert!(desk.enabled && first.enabled && !desk.builtin && !desk.vrr_supported);
    assert!(first.primary && !desk.primary);
    // The shell hears the same.
    loop {
        let Event::State(state) = event(&mut shell) else { continue };
        if state.monitors.len() == 2 {
            assert_eq!(&state.monitors[1].details, desk);
            break;
        }
    }
}

#[test]
fn monitors_change_mode_and_turn_off_and_on_as_the_config_says() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.monitor("desk", Some((1600, 900)));
    s.act("focus right");
    app.window(&mut s, "two");
    let write = |s: &Session, text: &str| {
        std::fs::write(s.dir.join("config.toml"), format!("look = 'minimal'\n{text}")).unwrap()
    };
    // A smaller mode: the laptop and its window shrink, the desk moves up.
    write(&s, "[output.test-1]\nmode = '800x450@30'\n");
    wait(&mut [&mut app], || s.outputs()[0].rect == [0, 0, 800, 450]);
    let outputs = s.outputs();
    assert_eq!((outputs[0].refresh, outputs[1].rect), (30_000, [800, 0, 1600, 900]));
    wait(&mut [&mut app], || s.window("one").rect.unwrap()[2] <= 800);
    s.act("focus left");
    assert_eq!(s.screenshot().w, 800, "drawn at the new size");
    // The desk off: it is still listed, and its window comes over.
    write(&s, "[output.desk]\nenabled = false\n");
    wait(&mut [&mut app], || !s.outputs()[1].details.enabled);
    let outputs = s.outputs();
    assert_eq!(outputs[0].rect, [0, 0, 1600, 900], "back to its own mode");
    assert!(outputs[0].details.enabled && !outputs[1].on);
    wait(&mut [&mut app], || s.window("two").rect.is_none_or(|r| r[0] < 1600));
    // And back on, with its window.
    write(&s, "");
    wait(&mut [&mut app], || s.outputs()[1].details.enabled);
    wait(&mut [&mut app], || s.window("two").rect.is_some_and(|r| r[0] >= 1600));
}

#[test]
fn a_scaled_resolution_is_a_real_screen_of_that_size() {
    // Saved in the config, so the desk starts at 1920 x 1080, drawn at that
    // size and stretched over its own 2560 x 1440.
    let mut s = session!("[output.desk]\nmode = '1920x1080@60'\n");
    let mut app = App::open(&mut s, "one");
    s.monitor("desk", Some((2560, 1440)));
    let desk = &s.outputs()[1];
    assert_eq!(desk.rect, [1600, 0, 1920, 1080]);
    let mode = desk.details.mode.unwrap();
    assert!(mode.scaled && (mode.width, mode.height, mode.refresh) == (1920, 1080, 60_000));
    // A game made fullscreen there is told it has all of 1920 x 1080.
    s.act("focus right");
    app.window(&mut s, "game");
    s.act("fullscreen");
    wait(&mut [&mut app], || s.window("game").size == [1920, 1080]);
    s.rest(&mut [&mut app]);
    assert!(!s.log().contains("could not draw"), "{}", s.log());
    // And back at its own size.
    std::fs::write(s.dir.join("config.toml"), "").unwrap();
    wait(&mut [&mut app], || s.outputs()[1].rect == [1600, 0, 2560, 1440]);
    wait(&mut [&mut app], || s.window("game").size == [2560, 1440]);
}

#[test]
fn the_last_monitor_on_is_never_turned_off() {
    let mut s = session!("[output.test-1]\nenabled = false\n");
    let outputs = s.outputs();
    assert!(outputs.len() == 1 && outputs[0].details.enabled);
    assert!(s.log().contains("test-1 stays on"), "{}", s.log());
}

fn try_outputs(s: &mut Session, json: &str) {
    assert_eq!(s.ask(&Request::TryOutputs(serde_json::from_str(json).unwrap())), Reply::Ok);
}

/// The next word on whether tried monitor settings were kept.
fn kept(from: &mut BufReader<UnixStream>) -> bool {
    loop {
        if let Event::OutputsKept(kept) = event(from) {
            return kept;
        }
    }
}

#[test]
fn tried_monitor_settings_go_back_unless_kept() {
    let Some(mut s) = Session::start_with("", &["--manual-time"], &[]) else { return };
    let mut shell = subscribe(&s);
    let mut app = App::open(&mut s, "one");
    try_outputs(&mut s, r#"{"test-1": {"mode": "800x450@30"}}"#);
    assert_eq!(s.outputs()[0].rect, [0, 0, 800, 450]);
    // The question is in the middle, on a dark band over the red window.
    idle(&mut [&mut app], Duration::from_millis(100));
    let dark = |[r, g, b]: [u8; 3]| r < 40 && g < 40 && b < 40;
    assert!(dark(s.screenshot().at(400, 225 - 22)), "the band");
    // Unanswered, it goes back when the time is up, and not before.
    s.step(14_000);
    assert_eq!(s.outputs()[0].rect, [0, 0, 800, 450]);
    s.step(1_000);
    assert_eq!(s.outputs()[0].rect, [0, 0, 1600, 900]);
    assert!(!kept(&mut shell));
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(!dark(s.screenshot().at(800, 450 - 22)), "the question is gone");
    // Kept, it stays.
    try_outputs(&mut s, r#"{"test-1": {"mode": "800x450@30"}}"#);
    assert_eq!(s.ask(&Request::KeepOutputs), Reply::Ok);
    assert!(kept(&mut shell));
    s.step(20_000);
    assert_eq!(s.outputs()[0].rect, [0, 0, 800, 450]);
    // Escape puts back what was there before the try.
    try_outputs(&mut s, r#"{"test-1": {"mode": "800x450@30", "scale": 2}}"#);
    assert_eq!(s.outputs()[0].rect, [0, 0, 400, 225]);
    s.press("escape");
    assert_eq!(s.outputs()[0].rect, [0, 0, 800, 450]);
    assert!(!kept(&mut shell));
    assert!(matches!(s.ask(&Request::RevertOutputs), Reply::Error(_)));
}

#[test]
fn a_monitor_off_in_the_config_can_be_tried_on() {
    let Some(mut s) =
        Session::start_with("[output.desk]\nenabled = false\n", &["--manual-time"], &[])
    else {
        return;
    };
    s.monitor("desk", Some((1600, 900)));
    assert!(!s.outputs()[1].details.enabled);
    // The Displays page turns it on to try, and Escape turns it off again.
    try_outputs(&mut s, r#"{"desk": {"enabled": true}}"#);
    assert!(s.outputs()[1].details.enabled, "{:#?}", s.outputs());
    assert_eq!(s.ask(&Request::RevertOutputs), Reply::Ok);
    assert!(!s.outputs()[1].details.enabled);
}

#[test]
fn a_closed_lid_turns_the_panel_off_beside_another_monitor_and_locks_alone() {
    let mut s = session!("lid = 'lock'");
    let mut app = App::open(&mut s, "one");
    s.monitor("eDP-1", Some((1600, 900)));
    s.act("focus right");
    app.window(&mut s, "panel");
    assert_eq!(s.ask(&Request::Lid(true)), Reply::Ok);
    let outputs = s.outputs();
    assert!(outputs[0].details.enabled && !outputs[1].details.enabled, "{outputs:#?}");
    wait(&mut [&mut app], || s.window("panel").rect.is_none_or(|r| r[0] < 1600));
    assert!(!s.perf().locked);
    assert_eq!(s.ask(&Request::Lid(false)), Reply::Ok);
    assert!(s.outputs()[1].details.enabled);
    wait(&mut [&mut app], || s.window("panel").rect.is_some_and(|r| r[0] >= 1600));
    // The panel alone: closing locks, as the config says.
    s.monitor("test-1", None);
    assert_eq!(s.ask(&Request::Lid(true)), Reply::Ok);
    assert!(s.outputs()[0].details.enabled && s.perf().locked);
}

// The shell

/// Listens like the shell does.
fn subscribe(s: &Session) -> BufReader<UnixStream> {
    let mut stream = UnixStream::connect(s.dir.join(format!("jelly-{}.sock", s.display))).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    stream.write_all(b"\"Subscribe\"\n").unwrap();
    BufReader::new(stream)
}

fn event(from: &mut BufReader<UnixStream>) -> Event {
    let mut line = String::new();
    from.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn the_shell_hears_what_changes() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    let Event::State(state) = event(&mut shell) else { panic!() };
    assert_eq!((state.monitors.len(), state.windows.len(), state.deck), (1, 0, 0));
    let _app = App::open(&mut s, "one");
    let mut last = state;
    while last.windows.is_empty() {
        let Event::State(state) = event(&mut shell) else { panic!() };
        last = state;
    }
    assert_eq!(last.windows[0].title, "one");
    s.act("workspace 3");
    let Event::State(state) = event(&mut shell) else { panic!() };
    assert_eq!((state.monitors[0].workspace, &state.monitors[0].workspaces[..]), (3, &[1, 3][..]));
    s.press("super+v");
    assert_eq!(event(&mut shell), Event::Open(Panel::Clipboard));
    // Files is a window of the shell's, not a panel: no panel to close.
    s.press("super+y");
    assert_eq!(event(&mut shell), Event::Files);
    s.act("volume up");
    assert_eq!(event(&mut shell), Event::Adjust(Adjust::Louder));
    // It picks a window by its number.
    let id = last.windows[0].id;
    assert_eq!(s.ask(&Request::FocusWindow(id)), Reply::Ok);
    assert_eq!(s.workspace(), 1);
    assert!(matches!(s.ask(&Request::FocusWindow(999)), Reply::Error(_)));
}

/// The next panel the shell is asked to open.
fn opened(from: &mut BufReader<UnixStream>) -> Panel {
    loop {
        if let Event::Open(panel) = event(from) {
            return panel;
        }
    }
}

#[test]
fn another_panel_key_switches_the_panel() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    let mut app = App::open(&mut s, "below");
    s.press("super+ctrl+w");
    assert_eq!(opened(&mut shell), Panel::Wifi);
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.has_keyboard(panel));
    s.press("super+ctrl+b");
    assert_eq!(opened(&mut shell), Panel::Bluetooth, "it changes to the other one");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(!app.data.windows[panel].close_asked);
    s.press("super+ctrl+b");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[panel].close_asked, "its own key closes it");
}

/// A panel that grows, as when Bluetooth turns on and its devices come, or
/// the pointer moves to the next status icon, keeps showing what it shows
/// and its knobs while the glass grows after it: it never blinks.
#[test]
fn a_panel_that_changes_size_never_blinks() {
    let Some(mut s) = Session::start_with("look = 'solid'", &["--manual-time"], &[]) else {
        return;
    };
    const GREEN: [u8; 3] = [30, 200, 30];
    let mut app = App::connect(&s);
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    app.set_color(panel, GREEN);
    app.set_layer_size(panel, (500, 160));
    idle(&mut [&mut app], Duration::from_millis(50));
    // A switch's thumb, where the shell drew it in the panel.
    let knob = [20.0, 20.0, 28.0, 22.0, 0.0];
    assert_eq!(s.ask(&Request::Knobs(vec![knob])), Reply::Ok);
    s.step(2000);
    // In the middle at the top: 550 from the left.
    let (content, thumb) = ((800, 120), (584, 31));
    let shot = s.screenshot();
    assert_eq!(shot.at(content.0, content.1), GREEN, "it opened");
    assert!(shot.at(thumb.0, thumb.1)[0] > 150, "a white thumb: {:?}", shot.at(thumb.0, thumb.1));
    // Much taller than the glass, which follows on a spring, and the
    // switch flipped at the same time: its thumb slides 14 to the right.
    app.set_layer_size(panel, (500, 300));
    idle(&mut [&mut app], Duration::from_millis(50));
    let flipped = [34.0, 20.0, 28.0, 22.0, 0.0];
    assert_eq!(s.ask(&Request::Knobs(vec![flipped])), Reply::Ok);
    // Covered by the thumb before and after; only after.
    let (both, after) = ((thumb.0 + 7, thumb.1), (thumb.0 + 24, thumb.1));
    for frame in 0..40 {
        s.step(8);
        let shot = s.screenshot();
        let (seen, knob) = (shot.at(content.0, content.1), shot.at(both.0, both.1));
        assert_eq!(seen, GREEN, "frame {frame}: the content faded");
        assert!(knob[0] > 150, "frame {frame}: the thumb went: {knob:?}");
        if frame == 0 {
            let ahead = shot.at(after.0, after.1);
            assert!(ahead[0] < 150, "the thumb slides, it does not jump: {ahead:?}");
        }
    }
    assert!(s.screenshot().at(after.0, after.1)[0] > 150, "and gets there");
    assert_eq!(s.screenshot().at(800, 280), GREEN, "the new row shows");
}

/// A control the shell moves is real glass while it moves: a lens in front
/// of the window it lies on, and gone once the shell clears it.
#[test]
fn a_live_lens_lies_on_a_window_while_its_control_moves() {
    let mut s = session!("look = 'liquid'");
    let mut app = App::open(&mut s, "lensed");
    s.rest(&mut [&mut app]);
    let plain = s.screenshot();
    let lens = |lenses| Request::Lenses {
        app: "test".into(),
        lenses,
        shown: vec![],
        radius: vec![],
        material: vec![],
        glow: vec![],
        tilt: vec![],
        pull: vec![],
        home: None,
    };
    assert_eq!(s.ask(&lens(vec![[40.0, 40.0, 40.0, 26.0]])), Reply::Ok);
    s.rest(&mut [&mut app]);
    // The lens and its small shadow, nothing more.
    let changed = s.screenshot().changed(&plain);
    assert!((100..6000).contains(&changed), "{changed}");
    let faded = Request::Lenses {
        app: "test".into(),
        lenses: vec![[40.0; 4]],
        shown: vec![0.0],
        radius: vec![],
        material: vec![],
        glow: vec![],
        tilt: vec![],
        pull: vec![],
        home: None,
    };
    assert_eq!(s.ask(&faded), Reply::Ok);
    s.rest(&mut [&mut app]);
    assert_eq!(s.screenshot().changed(&plain), 0, "faded all the way: unseen");
    assert_eq!(s.ask(&lens(vec![])), Reply::Ok);
    s.rest(&mut [&mut app]);
    assert_eq!(s.screenshot().changed(&plain), 0, "cleared: gone");
}

/// A float says its corner and its material: glass in the corners of a
/// rounded one, where a capsule has none.
#[test]
fn a_float_has_the_corner_it_asks_for() {
    let mut s = session!("look = 'liquid'");
    let mut app = App::open(&mut s, "floated");
    s.rest(&mut [&mut app]);
    let plain = s.screenshot();
    let mut shot = |radius: f32| {
        let float = Request::Lenses {
            app: "test".into(),
            lenses: vec![[40.0, 40.0, 120.0, 120.0]],
            shown: vec![],
            radius: vec![radius],
            material: vec![0],
            glow: vec![],
            tilt: vec![],
            pull: vec![],
            home: None,
        };
        assert_eq!(s.ask(&float), Reply::Ok);
        s.rest(&mut [&mut app]);
        s.screenshot()
    };
    let (square, capsule) = (shot(8.0), shot(-1.0));
    // The square-ish one covers the corners a capsule leaves out.
    let (square_area, capsule_area) = (square.changed(&plain), capsule.changed(&plain));
    assert!(capsule_area > 5000, "a capsule of glass is there: {capsule_area}");
    assert!(square_area > capsule_area + 500, "{square_area} against {capsule_area}");
    // A Panel lies behind what the window draws: unseen under an opaque one.
    let panel = Request::Lenses {
        app: "test".into(),
        lenses: vec![[40.0, 40.0, 120.0, 120.0]],
        shown: vec![],
        radius: vec![8.0],
        material: vec![1],
        glow: vec![],
        tilt: vec![],
        pull: vec![],
        home: None,
    };
    assert_eq!(s.ask(&panel), Reply::Ok);
    s.rest(&mut [&mut app]);
    assert_eq!(s.screenshot().changed(&plain), 0);
}

/// A pressed control's glass is lit where the pointer is.
#[test]
fn a_press_lights_the_glass_where_it_fell() {
    let mut s = session!("look = 'liquid'");
    let mut app = App::open(&mut s, "pressed");
    s.rest(&mut [&mut app]);
    s.pointer(100, 100);
    let mut shot = |glow: f32| {
        let lens = Request::Lenses {
            app: "test".into(),
            lenses: vec![[40.0, 40.0, 160.0, 120.0]],
            shown: vec![],
            radius: vec![],
            material: vec![],
            glow: vec![glow],
            tilt: vec![],
            pull: vec![],
            home: None,
        };
        assert_eq!(s.ask(&lens), Reply::Ok);
        s.rest(&mut [&mut app]);
        s.screenshot()
    };
    let (dark, lit) = (shot(0.0), shot(1.0));
    assert!(lit.changed(&dark) > 500, "{}", lit.changed(&dark));
}

/// A quick panel's controls turn to the same glass as a window's, with the
/// commit that carries their picture: a slider's bead was only see-through.
#[test]
fn a_panel_places_glass_on_its_own_controls() {
    let Some(mut s) = Session::start_with("look = 'liquid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    app.set_color(panel, [30, 200, 30]);
    app.set_layer_size(panel, (500, 160));
    idle(&mut [&mut app], Duration::from_millis(50));
    s.step(2000);
    let plain = s.screenshot();
    let glass = app.glass(panel);
    let bead = app.region(&glass, [20.0, 20.0, 40.0, 26.0]);
    app.redraw(panel);
    idle(&mut [&mut app], Duration::from_millis(50));
    s.step(100);
    let changed = s.screenshot().changed(&plain);
    assert!((100..6000).contains(&changed), "{changed}");
    bead.destroy();
    app.redraw(panel);
    idle(&mut [&mut app], Duration::from_millis(50));
    s.step(100);
    assert_eq!(s.screenshot().changed(&plain), 0, "gone with its region");
}

/// The same from a shell without the glass protocol: a knob of kind 6.
#[test]
fn a_live_lens_lies_on_a_panel_while_its_control_moves() {
    let Some(mut s) = Session::start_with("look = 'liquid'", &["--manual-time"], &[]) else {
        return;
    };
    let mut app = App::connect(&s);
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    app.set_color(panel, [30, 200, 30]);
    app.set_layer_size(panel, (500, 160));
    idle(&mut [&mut app], Duration::from_millis(50));
    s.step(2000);
    let plain = s.screenshot();
    assert_eq!(s.ask(&Request::Knobs(vec![[20.0, 20.0, 40.0, 26.0, 6.0]])), Reply::Ok);
    s.step(100);
    let changed = s.screenshot().changed(&plain);
    assert!((100..6000).contains(&changed), "{changed}");
    assert_eq!(s.ask(&Request::Knobs(vec![])), Reply::Ok);
    s.step(100);
    assert_eq!(s.screenshot().changed(&plain), 0, "cleared: gone at once");
}

#[test]
fn a_click_outside_closes_the_panel() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    let mut app = App::open(&mut s, "below");
    s.press("super+ctrl+w");
    assert_eq!(opened(&mut shell), Panel::Wifi);
    let panel = app.exclusive_panel_named(jelly_core::ipc::PANEL);
    idle(&mut [&mut app], Duration::from_millis(50));
    let click = |s: &mut Session, x, y| {
        s.pointer(x, y);
        s.button(LEFT, true);
        s.button(LEFT, false);
    };
    click(&mut s, 800, 30);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(!app.data.windows[panel].close_asked, "a click inside stays");
    click(&mut s, 800, 600);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[panel].close_asked, "a click outside closes it");
}

#[test]
fn an_empty_workspace_has_the_master_in_the_middle() {
    let mut off = session!("look = 'liquid'");
    off.rest(&mut []);
    let without = off.screenshot();
    drop(off);
    let mut on = session!("centre = true\nlook = 'liquid'");
    idle(&mut [], Duration::from_millis(1500));
    let with = on.screenshot();
    assert!(with.changed(&without) > 20_000, "{}", with.changed(&without));
}

#[test]
fn the_sound_icon_opens_the_sound_panel() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    event(&mut shell);
    s.act("sound");
    assert_eq!(opened(&mut shell), Panel::Sound);
}

#[test]
fn the_shell_hears_caps_lock() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    event(&mut shell);
    let caps = |shell: &mut BufReader<UnixStream>| loop {
        if let Event::CapsLock(on) = event(shell) {
            return on;
        }
    };
    s.press("caps");
    assert!(caps(&mut shell));
    s.press("caps");
    assert!(!caps(&mut shell));
}

#[test]
fn typing_on_an_empty_workspace_searches() {
    let mut s = session!("centre = true");
    let mut shell = subscribe(&s);
    event(&mut shell);
    s.press("a");
    assert_eq!(opened(&mut shell), Panel::Launcher);
}

#[test]
fn typing_into_a_clicked_panel_stays_there() {
    let mut s = session!("centre = true");
    let mut shell = subscribe(&s);
    event(&mut shell);
    let mut app = App::connect(&s);
    let panel = app.on_demand_panel();
    idle(&mut [&mut app], Duration::from_millis(50));
    s.pointer(800, 30);
    s.button(LEFT, true);
    s.button(LEFT, false);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.has_keyboard(panel));
    s.press("a");
    idle(&mut [&mut app], Duration::from_millis(50));
    shell.get_ref().set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut line = String::new();
    while shell.read_line(&mut line).is_ok_and(|n| n > 0) {
        assert!(!line.contains("Open"), "{line}");
        line.clear();
    }
}

#[test]
fn the_minimal_look_keeps_the_master_still() {
    let mut s = session!("centre = true");
    s.rest(&mut []);
    s.pointer(300, 300);
    s.rest(&mut []);
}

#[test]
fn a_drag_into_the_corner_stays_a_drag() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.press("super+o");
    idle(&mut [&mut app], Duration::from_millis(50));
    s.pointer(400, 450);
    s.button(LEFT, true);
    s.pointer(200, 200);
    s.pointer(0, 0);
    assert!(s.perf().overview, "the corner waits while a window is held");
    s.button(LEFT, false);
}

#[test]
fn typing_into_a_window_stays_there() {
    let mut s = session!("centre = true");
    let mut shell = subscribe(&s);
    let mut app = App::open(&mut s, "here");
    s.press("a");
    idle(&mut [&mut app], Duration::from_millis(50));
    shell.get_ref().set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let mut line = String::new();
    while shell.read_line(&mut line).is_ok_and(|n| n > 0) {
        assert!(!line.contains("Open"), "{line}");
        line.clear();
    }
}

#[test]
fn the_shell_says_where_the_workspace_is() {
    let mut s = session!("");
    let at = |monitor: &str, at| Request::Selector { monitor: monitor.into(), at };
    assert_eq!(s.ask(&at("test-1", Some((10.0, 30.0)))), Reply::Ok);
    assert_eq!(s.ask(&at("nowhere", None)), Reply::Ok, "a monitor that went away is no error");
    assert_eq!(s.ask(&at("test-1", None)), Reply::Ok);
}

#[test]
fn drops_split_out_of_the_island_and_back() {
    let mut s = session!("look = 'liquid'");
    s.rest(&mut []);
    let before = s.screenshot();
    assert_eq!(s.ask(&Request::Goo(3)), Reply::Ok);
    s.rest(&mut []);
    let out = s.screenshot();
    assert!(out.changed(&before) > 2000, "no drops came out");
    assert_eq!(s.ask(&Request::Goo(0)), Reply::Ok);
    s.rest(&mut []);
    assert_eq!(s.screenshot().changed(&before), 0, "they went back in");
}

#[test]
fn keys_typed_before_the_launcher_opens_are_kept() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    let mut shell = subscribe(&s);
    event(&mut shell);
    s.press("super+d");
    s.press("f");
    s.press("shift+i");
    idle(&mut [&mut app], Duration::from_millis(30));
    let pressed = |app: &App| -> Vec<u32> {
        app.data.keys.iter().filter(|(_, down)| *down).map(|(key, _)| *key).collect()
    };
    let letters = [code("f"), code("i")];
    assert!(!letters.iter().any(|l| pressed(&app).contains(l)), "the window must not get them");
    let mut launcher = App::connect(&s);
    launcher.exclusive_panel();
    idle(&mut [&mut launcher], Duration::from_millis(100));
    assert_eq!(pressed(&launcher), letters);
    assert!(launcher.data.modifiers.contains(&1), "with Shift: {:?}", launcher.data.modifiers);
    assert_eq!(launcher.data.modifiers.last(), Some(&0));
    s.press("r");
    idle(&mut [&mut launcher], Duration::from_millis(50));
    assert_eq!(pressed(&launcher).last(), Some(&code("r")));
}

#[test]
fn a_key_still_down_reaches_the_launcher() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    event(&mut shell);
    s.press("super+d");
    s.press("f");
    s.key(code("i"), true);
    let mut launcher = App::connect(&s);
    launcher.exclusive_panel();
    idle(&mut [&mut launcher], Duration::from_millis(100));
    s.key(code("i"), false);
    s.press("i");
    idle(&mut [&mut launcher], Duration::from_millis(50));
    let (f, i) = (code("f"), code("i"));
    let all = [(f, true), (f, false), (i, true), (i, false), (i, true), (i, false)];
    assert_eq!(launcher.data.keys, all);
}

#[test]
fn a_shell_that_hangs_is_replaced() {
    let mut s = session!("launcher = 'touch $HOME/launcher'");
    let mut shell = subscribe(&s);
    event(&mut shell);
    let launched = s.dir.join("launcher");
    s.press("super+d");
    std::thread::sleep(Duration::from_millis(1000));
    assert!(!launched.exists(), "it has some time");
    wait(&mut [], || launched.exists());
    std::fs::remove_file(&launched).unwrap();
    // It is not asked again.
    s.press("super+d");
    std::thread::sleep(Duration::from_millis(300));
    assert!(launched.exists());
}

#[test]
fn a_crashing_shell_is_given_up() {
    let dir = std::env::temp_dir().join(format!("jelly-fake-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (script, starts) = (dir.join("shell"), dir.join("starts"));
    let text = format!("#!/bin/sh\necho \"$WAYLAND_SOCKET\" >> {}\nexit 1\n", starts.display());
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_SHELL", script.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    std::thread::sleep(Duration::from_millis(600));
    let seen = std::fs::read_to_string(&starts).unwrap();
    assert_eq!(seen.lines().count(), 3, "{seen}");
    assert!(seen.lines().all(|line| line.parse::<u32>().is_ok()), "{seen}");
    assert_eq!(s.windows(), [], "and the session goes on");
    std::fs::remove_dir_all(dir).unwrap();
}

/// After an update the shell starts anew: the new one first, the old one
/// once it has drawn (or, as this one never draws, after a while), and the
/// session and its apps go on.
#[test]
fn reloading_the_shell_replaces_it_and_the_session_goes_on() {
    let dir = std::env::temp_dir().join(format!("jelly-reload-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (script, pids) = (dir.join("shell"), dir.join("pids"));
    let text = format!("#!/bin/sh\necho $$ >> {}\nexec sleep 600\n", pids.display());
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_SHELL", script.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    let started = || {
        let text = std::fs::read_to_string(&pids).unwrap_or_default();
        text.lines().map(|line| line.parse::<u32>().unwrap()).collect::<Vec<_>>()
    };
    let alive = |pid: u32| std::path::Path::new(&format!("/proc/{pid}")).exists();
    wait(&mut [], || started().len() == 1);
    let mut app = App::open(&mut s, "an app");
    s.act("reload-shell");
    wait(&mut [&mut app], || started().len() == 2);
    let (old, new) = (started()[0], started()[1]);
    assert!(alive(old), "the old shell stays until the new one has drawn");
    s.act("reload-shell");
    idle(&mut [&mut app], Duration::from_millis(300));
    assert_eq!(started().len(), 2, "one takes over at a time");
    wait(&mut [&mut app], || !alive(old));
    assert!(alive(new), "{}", s.log());
    assert!(s.running());
    assert_eq!(s.focused(), "an app", "apps are not the shell's");
    let _ = Command::new("kill").arg(new.to_string()).status();
    std::fs::remove_dir_all(dir).unwrap();
}

/// The real shell opens Files as a window of its own, and lives on. Needs a
/// built `jelly-shell`, named by `JELLY_TEST_SHELL`; skipped without one.
#[test]
fn the_real_shell_opens_files_as_a_window() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    // Thumbnails, recent files and the like go here, never to a real home.
    let xdg = std::env::temp_dir().join(format!("jelly-files-xdg-{}", std::process::id()));
    std::fs::create_dir_all(&xdg).unwrap();
    let xdg = xdg.to_str().unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        // Never the live session's bus: its notices and portal stay its own.
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", xdg),
        ("XDG_DATA_HOME", xdg),
        ("XDG_STATE_HOME", xdg),
    ];
    // Before the shell listens, the key falls back to a terminal: a harmless one.
    let Some(mut s) = Session::start_with("terminal = 'true'", &[], &env) else { return };
    // Files opens in the session's home: one folder, with a note in it.
    std::fs::create_dir_all(s.dir.join("00-inner")).unwrap();
    std::fs::write(s.dir.join("00-inner/note.txt"), "hello from a test\n").unwrap();
    let files = |s: &mut Session| {
        s.windows().into_iter().filter(|w| w.app_id == "jelly-files").collect::<Vec<_>>()
    };
    let started = Instant::now();
    while files(&mut s).is_empty() {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files window\n{}", s.log());
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        s.act("files");
        std::thread::sleep(Duration::from_millis(500));
    }
    let window = &files(&mut s)[0];
    assert_eq!((window.role.as_str(), window.focused), ("float", true), "{window:?}");
    // Under test it never asks the real system for a password.
    assert!(s.log().contains("a test: not the password dialog"), "{}", s.log());
    assert!(!s.log().contains("Jelly is not the password dialog"), "{}", s.log());
    // Every view, then into the folder (the title says so, so the keys
    // arrived), Quick Look on the note and out again; it lives through all.
    let alive = |s: &mut Session| assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
    for view in ["ctrl+2", "ctrl+3", "ctrl+1"] {
        s.press(view);
        std::thread::sleep(Duration::from_millis(300));
        alive(&mut s);
    }
    s.press("return");
    wait(&mut [], || files(&mut s).first().is_some_and(|w| w.title == "00-inner"));
    // Read before Quick Look has a file to show.
    std::thread::sleep(Duration::from_millis(300));
    s.press("space");
    std::thread::sleep(Duration::from_millis(500));
    s.press("escape");
    std::thread::sleep(Duration::from_millis(300));
    alive(&mut s);
    assert_eq!(files(&mut s).len(), 1);
    // Asked again, the same one comes forward.
    let mut app = App::open(&mut s, "other");
    wait(&mut [&mut app], || s.focused() == "other");
    s.act("files");
    wait(&mut [&mut app], || files(&mut s).first().is_some_and(|w| w.focused));
    assert_eq!(files(&mut s).len(), 1);
    // It closes like any window, and the shell goes on.
    s.act("close");
    wait(&mut [&mut app], || files(&mut s).is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
    s.act("files");
    wait(&mut [&mut app], || !files(&mut s).is_empty());
    // Settings is a window the same way: one, in front, closed like any.
    let settings = |s: &mut Session| {
        s.windows().into_iter().filter(|w| w.app_id == "jelly-settings").collect::<Vec<_>>()
    };
    s.act("settings");
    let started = Instant::now();
    while !settings(&mut s).first().is_some_and(|w| w.focused) {
        let windows = s.windows();
        assert!(started.elapsed() < Duration::from_secs(30), "{windows:?}\n{}", s.log());
        idle(&mut [&mut app], Duration::from_millis(100));
    }
    assert_eq!(settings(&mut s)[0].role, "float");
    s.act("files");
    wait(&mut [&mut app], || files(&mut s).first().is_some_and(|w| w.focused));
    s.act("settings");
    wait(&mut [&mut app], || settings(&mut s).first().is_some_and(|w| w.focused));
    assert_eq!(settings(&mut s).len(), 1);
    s.act("close");
    wait(&mut [&mut app], || settings(&mut s).is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
    let _ = std::fs::remove_dir_all(xdg);
}

/// A click on a menu's button opens it, and a second one closes it and
/// leaves it closed, however long the press; so does a press elsewhere.
/// Needs a built `jelly-shell` in `JELLY_TEST_SHELL`; skipped without one.
#[test]
fn a_second_click_on_a_menus_button_closes_it() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    for look in ["minimal", "liquid"] {
        let xdg = std::env::temp_dir().join(format!("jelly-menu-xdg-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
            ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
            ("XDG_STATE_HOME", xdg.to_str().unwrap()),
        ];
        let config = format!("look = '{look}'\nterminal = 'true'");
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        let files = |s: &mut Session| s.windows().into_iter().find(|w| w.app_id == "jelly-files");
        let started = Instant::now();
        while files(&mut s).is_none() {
            assert!(started.elapsed() < Duration::from_secs(30), "no Files window\n{}", s.log());
            s.act("files");
            std::thread::sleep(Duration::from_millis(500));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let [left, top, w, h] = files(&mut s).unwrap().rect.unwrap();
        // The title, whose menu hangs under it, and More at the right end,
        // whose menu pours out of it where the look is Liquid.
        let empty = (left + w / 2, top + h - 60);
        for (name, at) in [("title", (left + 405, top + 45)), ("more", (left + w - 52, top + 45))] {
            let click = |s: &mut Session, (x, y): (i32, i32), held: u64| {
                s.pointer(x - 1, y);
                s.pointer(x, y);
                std::thread::sleep(Duration::from_millis(60));
                s.button(0x110, true);
                std::thread::sleep(Duration::from_millis(held));
                s.button(0x110, false);
                // Long enough for a menu to close and wrongly come back.
                std::thread::sleep(Duration::from_millis(900));
            };
            // Whether a menu shows: much of what lies under the button changed.
            let bare = {
                s.pointer(at.0, at.1);
                std::thread::sleep(Duration::from_millis(900));
                s.screenshot()
            };
            let open = |s: &mut Session, what: &str| {
                let now = s.screenshot();
                if let Some(out) = std::env::var_os("JELLY_UI_OUT") {
                    let to = std::path::Path::new(&out).join(format!("{look}-{name}-{what}.png"));
                    std::fs::copy(s.dir.join("shot.png"), to).unwrap();
                }
                // Inside the menu wherever it hangs, and clear of the tooltip.
                let (dx, dy) = if name == "more" { (-16, 100) } else { (20, 30) };
                let spots =
                    (0..60).flat_map(|y| (0..36).map(move |x| (at.0 + dx + x, at.1 + dy + y)));
                spots.filter(|&(x, y)| now.at(x, y) != bare.at(x, y)).count() > 600
            };
            let said = |what: &str| format!("{look}, {name}: {what}");
            click(&mut s, at, 40);
            assert!(open(&mut s, "1-open"), "{}", said("a click opens it"));
            click(&mut s, at, 40);
            assert!(!open(&mut s, "2-shut"), "{}", said("a second click closes it"));
            click(&mut s, at, 40);
            assert!(open(&mut s, "3-open"), "{}", said("a third opens it"));
            click(&mut s, at, 600);
            assert!(!open(&mut s, "4-shut"), "{}", said("a slow press closes it too"));
            click(&mut s, at, 40);
            assert!(open(&mut s, "5-open"), "{}", said("and it opens after that"));
            click(&mut s, empty, 40);
            assert!(!open(&mut s, "6-shut"), "{}", said("a press elsewhere closes it"));
        }
        drop(s);
        let _ = std::fs::remove_dir_all(xdg);
    }
}

const BUS: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// Pictures of the shell for a person to look at, not a check: Settings,
/// panels, Files, the launcher, the portal's dialogs and a notice, over a light, a dark and a busy
/// wallpaper, saved to `/tmp/jelly-ui/`. Needs a built `jelly-shell` in
/// `JELLY_TEST_SHELL`, and `dbus-daemon` and `busctl` for the notice:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_the_shell -- --ignored`
#[test]
#[ignore]
fn pictures_of_the_shell() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out =
        std::env::var_os("JELLY_UI_OUT").map_or("/tmp/jelly-ui".into(), std::path::PathBuf::from);
    std::fs::create_dir_all(&out).unwrap();
    type Paint = fn(u32, u32) -> [u8; 3];
    let walls: [(&str, Paint); 3] = [
        ("light", |x, y| {
            let t = (x + y) as f32 / 2500.0;
            [(235.0 + 20.0 * t) as u8, (228.0 + 20.0 * t) as u8, (215.0 + 30.0 * t) as u8]
        }),
        ("dark", |x, y| [(12 + x / 80) as u8, (16 + y / 60) as u8, (30 + (x + y) / 90) as u8]),
        // Hard edges and every brightness: the worst behind words.
        ("busy", |x, y| match ((x / 40) + (y / 40)) % 4 {
            0 => [250, 250, 250],
            1 => [255, 190, 60],
            2 => [30, 30, 40],
            _ => [80, 170, 255],
        }),
    ];
    for (name, paint) in walls {
        let wall = std::env::temp_dir().join(format!("jelly-ui-{name}-{}.png", std::process::id()));
        image::RgbImage::from_fn(1600, 900, |x, y| image::Rgb(paint(x, y))).save(&wall).unwrap();
        // A bus of its own, so a notice can be sent and the live session
        // never hears of it; with no services to start, so nothing of the
        // user's (the portal, say) is woken on it.
        let conf = std::env::temp_dir().join(format!("jelly-ui-bus-{}.conf", std::process::id()));
        std::fs::write(&conf, BUS).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        let address = bus.as_mut().and_then(|bus| {
            let mut line = String::new();
            BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
            Some(line.trim().to_string())
        });
        let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
        let xdg = std::env::temp_dir().join(format!("jelly-ui-xdg-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let xdg = xdg.to_str().unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
            ("XDG_CACHE_HOME", xdg),
            ("XDG_DATA_HOME", xdg),
            ("XDG_STATE_HOME", xdg),
            // Made-up radios, sound and battery, so the pages have something.
            ("JELLY_TEST_WORLD", "1"),
        ];
        // The light tone over the light wallpaper.
        let tone = if name == "light" { "light" } else { "dark" };
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        std::fs::create_dir_all(s.dir.join("Pictures")).unwrap();
        std::fs::create_dir_all(s.dir.join("Documents")).unwrap();
        std::fs::write(s.dir.join("notes.txt"), "a note\n").unwrap();
        let shoot = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(700));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{name}-{what}.png"))).unwrap();
        };
        let has = |s: &mut Session, app: &str| s.windows().iter().any(|w| w.app_id == app);
        let started = Instant::now();
        while !has(&mut s, "jelly-settings") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Settings\n{}", s.log());
            s.act("settings");
            std::thread::sleep(Duration::from_millis(500));
        }
        shoot(&mut s, "settings-0");
        // Every page of Settings.
        for page in 1..14 {
            s.press("down");
            shoot(&mut s, &format!("settings-{page}"));
            if page == 6 {
                // Displays with the resolutions open, the scaled ones too.
                for key in ["tab", "down", "return"] {
                    s.press(key);
                }
                shoot(&mut s, "settings-6-sizes");
                s.press("escape");
            }
        }
        s.act("close");
        for panel in ["wifi", "bluetooth", "power", "sound", "notices", "launcher"] {
            s.act(panel);
            shoot(&mut s, panel);
            s.press("escape");
            std::thread::sleep(Duration::from_millis(400));
        }
        s.act("files");
        let started = Instant::now();
        while !has(&mut s, "jelly-files") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
            std::thread::sleep(Duration::from_millis(200));
        }
        shoot(&mut s, "files");
        s.act("close");
        // The portal's dialogs, asked for as an app would; each call waits
        // on its dialog until a key answers it.
        let portal = |iface: &str, args: &[&str]| {
            Command::new("busctl")
                .arg(format!("--address={address}"))
                .args(["--timeout=20", "call", "org.freedesktop.impl.portal.desktop.jelly"])
                .args(["/org/freedesktop/portal/desktop", iface])
                .args(args)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()
        };
        // A picture of the user, for the account question.
        let face = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([200, (x * 3) as u8, (y * 3) as u8])
        });
        face.save_with_format(s.dir.join(".face"), image::ImageFormat::Png).unwrap();
        let mut ask = |what: &str, iface: &str, args: &[&str], key: &str| {
            let asking = portal(&format!("org.freedesktop.impl.portal.{iface}"), args);
            shoot(&mut s, what);
            s.press(key);
            let said = asking.and_then(|c| c.wait_with_output().ok());
            std::thread::sleep(Duration::from_millis(400));
            said.map(|said| String::from_utf8_lossy(&said.stdout).into_owned()).unwrap_or_default()
        };
        let opened = ask(
            "open-with",
            "AppChooser",
            &["ChooseApplication", "ossasa{sv}", "/r/1", "org.example.Mail", ""]
                .into_iter()
                .chain(["3", "jelly-files", "Alacritty", "org.example.NotInstalled"])
                .chain([
                    "2",
                    "last_choice",
                    "s",
                    "Alacritty",
                    "filename",
                    "s",
                    "Quarterly report.txt",
                ])
                .collect::<Vec<_>>(),
            "return",
        );
        assert!(opened.contains("\"choice\" s \"Alacritty\""), "{opened}");
        let args = ["ChooseApplication", "ossasa{sv}", "/r/1", "org.example.Mail", "", "0", "0"];
        let none = ask("open-with-none", "AppChooser", &args, "escape");
        assert!(none.starts_with("ua{sv} 1"), "{none}");
        let camera = [
            "AccessDialog",
            "osssssa{sv}",
            "/r/1",
            "org.example.Cheese",
            "",
            "Allow Cheese to Use the Camera?",
            "Cheese wants to access the camera",
            "Camera access can be changed at any time from the privacy settings.",
            "2",
            "grant_label",
            "s",
            "_Allow",
            "deny_label",
            "s",
            "_Don't Allow",
        ];
        let granted = ask("access", "Access", &camera, "return");
        assert!(granted.starts_with("ua{sv} 0"), "{granted}");
        let reason = "Allows your name to be included with recipes you share with your friends.";
        let args = ["GetUserInformation", "ossa{sv}", "/r/1", "org.example.Recipes", ""];
        let args: Vec<_> = args.into_iter().chain(["1", "reason", "s", reason]).collect();
        let account = ask("account", "Account", &args, "return");
        assert!(account.contains("\"name\" s") && account.contains("/.face"), "{account}");
        let sent = Command::new("busctl")
            .arg(format!("--address={address}"))
            .args(["call", "org.freedesktop.Notifications", "/org/freedesktop/Notifications"])
            .args(["org.freedesktop.Notifications", "Notify", "susssasa{sv}i", "Mail", "0", ""])
            .args(["Lunch at noon?", "The usual place. Bring the slides from Tuesday, please."])
            .args(["4", "default", "Open", "reply", "Reply", "0", "-1"])
            .status();
        if sent.is_ok_and(|status| status.success()) {
            shoot(&mut s, "notice");
        }
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(s);
        if let Some(mut bus) = bus {
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

/// A D-Bus of a test's own, with no services to start on it, and its address.
fn own_bus(dir: &std::path::Path) -> (std::process::Child, String) {
    let conf = dir.join("bus.conf");
    std::fs::write(&conf, BUS).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", conf.display()))
        .args(["--nofork", "--print-address=1"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    (bus, address.trim().into())
}

/// The shell with the real `jelly-dropd`, and a second one as the phone: a
/// file comes, the island asks, a click accepts it, and `send` in the
/// launcher sends one back. Needs both programs built:
/// `JELLY_TEST_SHELL=… JELLY_TEST_DROPD=… cargo test --test session drop_comes_and_goes -- --ignored`
#[test]
#[ignore]
fn drop_comes_and_goes_through_the_shell() {
    let (Some(shell), Some(dropd)) =
        (std::env::var_os("JELLY_TEST_SHELL"), std::env::var_os("JELLY_TEST_DROPD"))
    else {
        return eprintln!("skipped: JELLY_TEST_SHELL or JELLY_TEST_DROPD is not set");
    };
    let mine = std::env::temp_dir().join(format!("jelly-dropped-{}", std::process::id()));
    std::fs::create_dir_all(&mine).unwrap();
    let (mut bus, address) = own_bus(&mine);
    let (mut other_bus, far) = own_bus(&mine);
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
        ("XDG_CACHE_HOME", mine.to_str().unwrap()),
        ("XDG_STATE_HOME", mine.to_str().unwrap()),
        ("JELLY_TEST_WORLD", "1"),
        ("JELLY_TEST_DROP", "live"),
    ];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    let (here, phone) = (s.dir.clone(), mine.join("phone"));
    let start = |home: &std::path::Path, name: &str, address: &str, port: &str| {
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        std::fs::create_dir_all(home.join(".config/jelly")).unwrap();
        let settings = format!("{{\"name\":\"{name}\"}}");
        std::fs::write(home.join(".config/jelly/drop.json"), settings).unwrap();
        Command::new(&dropd)
            .env("HOME", home)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("JELLY_DROP_PORT", port)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME")
            .spawn()
            .unwrap()
    };
    let mut drops =
        [start(&here, "Laptop", &address, "53431"), start(&phone, "Phone", &far, "53432")];
    let call = |address: &str, args: &[&str]| {
        let said = Command::new("busctl")
            .arg(format!("--address={address}"))
            .args(["--json=short", "call", "org.jelly.Drop", "/org/jelly/Drop", "org.jelly.Drop"])
            .args(args)
            .output()
            .unwrap();
        let said: serde_json::Value = serde_json::from_slice(&said.stdout).unwrap_or_default();
        let told = said["data"][0].as_str().unwrap_or_default().to_string();
        serde_json::from_str::<serde_json::Value>(&told).unwrap_or(told.into())
    };
    let until = |what: &str, test: &mut dyn FnMut() -> bool| {
        let started = Instant::now();
        while !test() {
            assert!(started.elapsed() < Duration::from_secs(15), "never: {what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let mut to = String::new();
    until("the phone finds the laptop", &mut || {
        call(&far, &["Look"]);
        let devices = call(&far, &["State"])["devices"].clone();
        let laptop = devices.as_array().into_iter().flatten().find(|d| d["name"] == "Laptop");
        to = laptop.map(|d| d["fingerprint"].as_str().unwrap().to_string()).unwrap_or_default();
        !to.is_empty()
    });
    let photo = phone.join("photo.txt");
    std::fs::write(&photo, "from the phone").unwrap();
    call(&far, &["Send", "sass", &to, "1", photo.to_str().unwrap(), ""]);
    until("a question", &mut || call(&address, &["State"])["question"].is_object());
    std::thread::sleep(Duration::from_millis(1500));
    let out = std::path::PathBuf::from("/tmp/jelly-drop");
    std::fs::create_dir_all(&out).unwrap();
    let shoot = |s: &mut Session, name: &str| {
        s.screenshot();
        std::fs::copy(s.dir.join("shot.png"), out.join(format!("live-{name}.png"))).unwrap();
    };
    shoot(&mut s, "asks");
    // Accept, where the notice has it.
    s.pointer(690, 80);
    std::thread::sleep(Duration::from_millis(300));
    s.pointer(692, 88);
    std::thread::sleep(Duration::from_millis(600));
    s.button(0x110, true);
    s.button(0x110, false);
    let came = here.join("Downloads/photo.txt");
    until("the file came", &mut || came.exists());
    assert_eq!(std::fs::read_to_string(&came).unwrap(), "from the phone");
    std::thread::sleep(Duration::from_millis(1200));
    shoot(&mut s, "came");
    s.pointer(300, 700);

    // And back: the launcher finds it, the panel offers the phone.
    std::fs::write(here.join("Downloads/report.txt"), "from the laptop").unwrap();
    s.act("launcher");
    std::thread::sleep(Duration::from_millis(800));
    for key in ["s", "e", "n", "d", "space", "r", "e", "p", "o"] {
        s.press(key);
    }
    std::thread::sleep(Duration::from_millis(800));
    s.press("return");
    std::thread::sleep(Duration::from_millis(1500));
    shoot(&mut s, "to-whom");
    // Past the switch, to the first device.
    s.press("down");
    s.press("return");
    until("the phone is asked", &mut || call(&far, &["State"])["question"].is_object());
    let id = call(&far, &["State"])["question"]["id"].as_str().unwrap().to_string();
    call(&far, &["Accept", "ssb", &id, "", "false"]);
    until("the phone has it", &mut || phone.join("Downloads/report.txt").exists());
    std::thread::sleep(Duration::from_millis(1000));
    shoot(&mut s, "went");
    assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
    drop(s);
    for child in drops.iter_mut().chain([&mut bus, &mut other_bus]) {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Pictures of Drop for a person to look at, not a check: the question in the
/// island, a transfer, the Nearby panel with and without something to send,
/// Settings, Files and an Open dialog, on made-up devices. Saved to `/tmp/jelly-drop/`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_drop -- --ignored`
#[test]
#[ignore]
fn pictures_of_drop() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-drop");
    std::fs::create_dir_all(&out).unwrap();
    let mine = std::env::temp_dir().join(format!("jelly-drop-{}", std::process::id()));
    std::fs::create_dir_all(&mine).unwrap();
    let settings = r#""receiving":true,"settings":{"receive":"everyone","name":"Jelly","folder":"",
        "trusted":[{"fingerprint":"A","name":"iPhone","folder":""},{"fingerprint":"T","name":"Tablet"}]},
        "devices":[{"fingerprint":"A","name":"iPhone","model":"iPhone","kind":"mobile","trusted":true},
        {"fingerprint":"B","name":"Hot Banana","model":"MacBook","kind":"desktop"}]"#;
    let question = r#""question":{"id":"q1","from":"Hot Banana","can_trust":true,"count":3,
        "bytes":12400000,"names":["beach.jpg","harbour.jpg","notes.pdf"],"room":true}"#;
    let moving = r#""transfers":[{"id":"t1","with":"iPhone","what":"holiday.mov","sending":false,
        "bytes":310000000,"total":490000000}],"waiting":[{"id":"w1","to":"T","with":"Tablet",
        "what":"report.pdf"}],"recent":[{"id":"r1","with":"iPhone","what":"beach.jpg",
        "paths":["/tmp/beach.jpg"]},{"id":"r2","with":"Hot Banana","what":"Text",
        "text":"https://example.org/a/long/link"}]"#;
    for (tone, shade) in [("dark", 40u32), ("light", 200)] {
        let wall = mine.join(format!("{tone}.png"));
        let paint = |x: u32, y: u32| {
            image::Rgb([(shade + x / 40) as u8, (shade + y / 30) as u8, (shade + 50) as u8])
        };
        image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
        for (what, said) in [("asks", question), ("moves", moving)] {
            let told = mine.join("told.json");
            std::fs::write(&told, format!("{{{settings},{said}}}")).unwrap();
            let (mut bus, address) = own_bus(&mine);
            let mine = mine.to_str().unwrap();
            let env = [
                ("JELLY_SHELL", shell.to_str().unwrap()),
                ("DBUS_SESSION_BUS_ADDRESS", address.trim()),
                ("XDG_CACHE_HOME", mine),
                ("XDG_DATA_HOME", mine),
                ("XDG_STATE_HOME", mine),
                ("JELLY_TEST_WORLD", "1"),
                ("JELLY_TEST_DROP", told.to_str().unwrap()),
            ];
            let wall = wall.display();
            let config = format!("look = 'liquid'\ntone = '{tone}'\nwallpaper = '{wall}'");
            let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
            let shoot = |s: &mut Session, name: &str| {
                std::thread::sleep(Duration::from_millis(900));
                s.screenshot();
                let to = out.join(format!("{tone}-{what}-{name}.png"));
                std::fs::copy(s.dir.join("shot.png"), to).unwrap();
            };
            std::fs::create_dir_all(s.dir.join("Downloads")).unwrap();
            std::fs::write(s.dir.join("Downloads/report.pdf"), "a report").unwrap();
            std::thread::sleep(Duration::from_millis(2500));
            shoot(&mut s, "island");
            if what == "moves" {
                s.pointer(800, 30);
                std::thread::sleep(Duration::from_millis(100));
                s.pointer(801, 18);
                shoot(&mut s, "island-open");
                s.pointer(300, 700);
                std::thread::sleep(Duration::from_millis(500));
            }
            // The launcher's way in, then its `send`.
            for (typed, name) in [("nearby", "panel"), ("send report", "send")] {
                s.act("launcher");
                std::thread::sleep(Duration::from_millis(700));
                for letter in typed.chars() {
                    let key = if letter == ' ' { "space".into() } else { letter.to_string() };
                    s.press(&key);
                }
                shoot(&mut s, &format!("{name}-found"));
                s.press("return");
                shoot(&mut s, name);
                s.press("escape");
                std::thread::sleep(Duration::from_millis(400));
            }
            if what == "moves" {
                s.act("settings");
                std::thread::sleep(Duration::from_millis(1200));
                for _ in 0..4 {
                    s.press("down");
                }
                shoot(&mut s, "settings");
                s.act("close");
                s.act("files");
                std::thread::sleep(Duration::from_millis(1500));
                shoot(&mut s, "files");
                s.act("close");
                let mut asking = Command::new("busctl")
                    .arg(format!("--address={}", address.trim()))
                    .args(["--timeout=20", "call", "org.freedesktop.impl.portal.desktop.jelly"])
                    .args(["/org/freedesktop/portal/desktop"])
                    .args(["org.freedesktop.impl.portal.FileChooser", "OpenFile", "osssa{sv}"])
                    .args(["/r/1", "org.example.Mail", "", "Attach a file", "0"])
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                std::thread::sleep(Duration::from_millis(1500));
                shoot(&mut s, "open");
                let _ = asking.kill();
                let _ = asking.wait();
            }
            assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
            drop(s);
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

/// Pictures of the island for a person to look at, not a check: at rest,
/// with music, a shared screen, remote keys and a flash, at the top and in
/// the centre, and opened under the pointer, cropped and saved to
/// `/tmp/jelly-island/`. The shell fakes each through `JELLY_TEST_ISLAND`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_the_island -- --ignored`
#[test]
#[ignore]
fn pictures_of_the_island() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-island");
    std::fs::create_dir_all(&out).unwrap();
    let wall = std::env::temp_dir().join(format!("jelly-island-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| image::Rgb([(40 + x / 20) as u8, (60 + y / 12) as u8, 110]);
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    // Cover art the fake track may name.
    let art = std::env::temp_dir().join(format!("jelly-island-art-{}.png", std::process::id()));
    let cover = |x: u32, y: u32| image::Rgb([(200 + x / 4) as u8, (60 + y) as u8, (180 - x) as u8]);
    image::RgbImage::from_fn(64, 64, cover).save(&art).unwrap();
    std::fs::write(art.with_extension("notes.pdf"), "notes").unwrap();
    let states = [
        "rest",
        "mic",
        "media",
        "media,art",
        "media,art,mic",
        "sharing",
        "inputs",
        "flash",
        "notice",
        "stack",
        "timer",
        "copy,media,art",
        "shot",
        "timer,copy,mic,media,art",
        "media,art,sharing,inputs,mic",
        "held",
        "held,media,art",
        "camera,low",
    ];
    // Only these, `mic media,art`: so that several runs can share the work.
    let only = std::env::var("JELLY_ISLAND_ONLY").ok();
    let wanted = |state: &&str| match &only {
        Some(only) => only.split(' ').any(|one| one == *state),
        None => true,
    };
    for centre in [false, true] {
        for state in states.into_iter().filter(wanted) {
            // A bus of its own, so nothing of the user's hears the shell.
            let conf =
                std::env::temp_dir().join(format!("jelly-island-bus-{}", std::process::id()));
            std::fs::write(&conf, BUS).unwrap();
            let mut bus = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", conf.display()))
                .args(["--nofork", "--print-address=1"])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .ok();
            let address = bus.as_mut().and_then(|bus| {
                let mut line = String::new();
                BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
                Some(line.trim().to_string())
            });
            let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
            let xdg = std::env::temp_dir().join(format!("jelly-island-xdg-{}", std::process::id()));
            std::fs::create_dir_all(&xdg).unwrap();
            let env = [
                ("JELLY_SHELL", shell.to_str().unwrap()),
                ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
                ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
                ("XDG_DATA_HOME", xdg.to_str().unwrap()),
                ("XDG_STATE_HOME", xdg.to_str().unwrap()),
                ("JELLY_TEST_ISLAND", state),
                ("JELLY_TEST_ART", art.to_str().unwrap()),
            ];
            let config =
                format!("look = 'liquid'\ncentre = {centre}\nwallpaper = '{}'", wall.display());
            let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
            let name =
                format!("{}-{}", if centre { "centre" } else { "top" }, state.replace(',', "+"));
            let shoot = |s: &mut Session, what: &str| {
                s.screenshot();
                let picture = image::open(s.dir.join("shot.png")).unwrap();
                picture
                    .crop_imm(500, 0, 600, 260)
                    .save(out.join(format!("{name}{what}.png")))
                    .unwrap();
                // The centre's master, and the top where its drops fly.
                if centre {
                    let part = picture.crop_imm(550, 250, 500, 400);
                    part.save(out.join(format!("{name}{what}-middle.png"))).unwrap();
                }
            };
            std::thread::sleep(Duration::from_millis(3000));
            shoot(&mut s, "");
            if !centre && !["rest", "mic", "notice"].contains(&state) {
                // Two moves: the shell counts only a real one.
                s.pointer(800, 30);
                std::thread::sleep(Duration::from_millis(100));
                s.pointer(801, 18);
                std::thread::sleep(Duration::from_millis(1500));
                shoot(&mut s, "-open");
                // Two fingers up: the next card, and so on to the shelf.
                for page in 1..=state.split(',').count() {
                    for _ in 0..5 {
                        s.device(0, true, jelly_core::ipc::DeviceInput::Scroll(10.0));
                    }
                    std::thread::sleep(Duration::from_millis(900));
                    shoot(&mut s, &format!("-page{page}"));
                }
            }
            drop(s);
            if let Some(mut bus) = bus {
                let _ = bus.kill();
                let _ = bus.wait();
            }
        }
    }
}

/// A film of the island as things change, a picture each 25 ms of its time,
/// for a person to look at: the clock's minute, the microphone, music, the
/// pointer over it, a notice, and that over a fullscreen window. Saved to `/tmp/jelly-film/`:
/// `JELLY_TEST_SHELL=… cargo test --test session film_of_the_island -- --ignored`
#[test]
#[ignore]
fn film_of_the_island() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-film");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let mine = std::env::temp_dir().join(format!("jelly-film-{}", std::process::id()));
    std::fs::create_dir_all(&mine).unwrap();
    let (art, film, wall) = (mine.join("art.png"), mine.join("film"), mine.join("wall.png"));
    let cover = |x: u32, y: u32| image::Rgb([(200 + x / 4) as u8, (60 + y) as u8, (180 - x) as u8]);
    image::RgbImage::from_fn(64, 64, cover).save(&art).unwrap();
    let paint = |x: u32, y: u32| image::Rgb([(40 + x / 20) as u8, (60 + y / 12) as u8, 110]);
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    std::fs::write(&film, "clock 14:46").unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", mine.to_str().unwrap()),
        ("XDG_DATA_HOME", mine.to_str().unwrap()),
        ("XDG_STATE_HOME", mine.to_str().unwrap()),
        ("JELLY_TEST_ISLAND", "film"),
        ("JELLY_TEST_FILM", film.to_str().unwrap()),
        ("JELLY_TEST_ART", art.to_str().unwrap()),
    ];
    let config = format!("look = 'liquid'\nwallpaper = '{}'", wall.display());
    let Some(mut s) = Session::start_with(&config, &["--manual-time"], &env) else { return };
    std::thread::sleep(Duration::from_millis(2500));
    s.step(3000);
    let mut app = App::connect(&s);
    let scenes = [
        "clock 14:47",
        "mic on",
        "music Midnight City",
        "clock 14:59",
        // Again: the machine's own microphone may have spoken since.
        "mic on",
        "over",
        "next",
        "back",
        "away",
        "notice Ana",
        "full",
    ];
    for (nth, scene) in scenes.into_iter().enumerate() {
        match scene {
            "over" => {
                s.pointer(800, 30);
                std::thread::sleep(Duration::from_millis(60));
                s.pointer(801, 20);
            }
            "next" | "back" => {
                let by = if scene == "next" { 10.0 } else { -10.0 };
                for _ in 0..5 {
                    s.device(0, true, jelly_core::ipc::DeviceInput::Scroll(by));
                }
            }
            "away" => s.pointer(300, 600),
            "full" => {
                let film = app.prepare("film");
                app.show(&mut s, film, "film");
                s.act("fullscreen");
                idle(&mut [&mut app], Duration::from_millis(300));
            }
            said => std::fs::write(&film, said).unwrap(),
        }
        for frame in 0..16 {
            // The shell draws in its own time, the glass only in ours.
            std::thread::sleep(Duration::from_millis(if frame == 0 { 200 } else { 40 }));
            s.screenshot();
            let picture = image::open(s.dir.join("shot.png")).unwrap().crop_imm(580, 0, 440, 150);
            picture.save(out.join(format!("{nth}-{frame:02}.png"))).unwrap();
            s.step(25);
        }
        s.step(3000);
        // Before music plays, which moves its bars.
        if nth == 1 {
            std::thread::sleep(Duration::from_millis(300));
            let drawn = s.perf().frames;
            std::thread::sleep(Duration::from_millis(700));
            assert_eq!(s.perf().frames, drawn, "nothing changes, and yet it draws");
        }
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&mine);
}

/// A file goes from Files to the island and from there into a folder, by the
/// pointer alone. Needs a built `jelly-shell`; skipped without one.
#[test]
fn a_file_dropped_on_the_island_is_held_and_goes_on_from_there() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let mine = std::env::temp_dir().join(format!("jelly-shelf-{}", std::process::id()));
    let (home, state) = (mine.join("home"), mine.join("state"));
    std::fs::create_dir_all(home.join("into")).unwrap();
    std::fs::write(home.join("held.txt"), "kept").unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("HOME", home.to_str().unwrap()),
        ("XDG_CACHE_HOME", state.to_str().unwrap()),
        ("XDG_DATA_HOME", state.to_str().unwrap()),
        ("XDG_STATE_HOME", state.to_str().unwrap()),
    ];
    let Some(mut s) = Session::start_with("look = 'liquid'\nterminal = 'true'", &[], &env) else {
        return;
    };
    let files = |s: &mut Session| s.windows().into_iter().find(|w| w.app_id == "jelly-files");
    let started = Instant::now();
    while files(&mut s).is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files window\n{}", s.log());
        s.act("files");
        std::thread::sleep(Duration::from_millis(500));
    }
    std::thread::sleep(Duration::from_millis(1500));
    let [left, top, ..] = files(&mut s).unwrap().rect.unwrap();
    let picture = |s: &mut Session, name: &str| {
        s.screenshot();
        if let Some(out) = std::env::var_os("JELLY_UI_OUT") {
            let to = std::path::Path::new(&out).join(format!("shelf-{name}.png"));
            std::fs::copy(s.dir.join("shot.png"), to).unwrap();
        }
    };
    // As a hand does it: down, a few steps, a moment over the place, up.
    let drag = |s: &mut Session, from: (i32, i32), to: (i32, i32), name: &str| {
        s.pointer(from.0, from.1);
        std::thread::sleep(Duration::from_millis(300));
        s.button(0x110, true);
        for step in 1..=20 {
            let at = |a: i32, b: i32| a + (b - a) * step / 20;
            s.pointer(at(from.0, to.0), at(from.1, to.1));
            std::thread::sleep(Duration::from_millis(40));
        }
        std::thread::sleep(Duration::from_millis(700));
        s.pointer(to.0 + 1, to.1);
        std::thread::sleep(Duration::from_millis(200));
        picture(s, name);
        s.button(0x110, false);
        std::thread::sleep(Duration::from_millis(1200));
        picture(s, &format!("{name}-after"));
    };
    let (into, file) = ((left + 345, top + 140), (left + 505, top + 140));
    drag(&mut s, file, (800, 30), "in");
    let shelf = std::fs::read_to_string(state.join("jelly/shelf")).unwrap_or_default();
    assert!(shelf.contains("held.txt"), "not held: {shelf:?}\n{}", s.log());
    assert!(home.join("held.txt").exists(), "holding it moved it");
    // Out of the opened island, into the folder.
    s.pointer(800, 30);
    std::thread::sleep(Duration::from_millis(100));
    s.pointer(801, 22);
    std::thread::sleep(Duration::from_millis(1200));
    drag(&mut s, (664, 120), into, "out");
    let there = std::fs::read_to_string(home.join("into/held.txt"));
    assert_eq!(there.ok().as_deref(), Some("kept"), "not dropped\n{}", s.log());
    let shelf = std::fs::read_to_string(state.join("jelly/shelf")).unwrap_or_default();
    assert!(shelf.contains("held.txt"), "it stays on the shelf");
    drop(s);
    let _ = std::fs::remove_dir_all(&mine);
}

/// A text dragged out of an app goes onto the shelf as a file, and resting
/// on a workspace's number on the way opens that workspace. A window let go
/// on a number goes there. Needs a built `jelly-shell`; skipped without one.
#[test]
fn what_is_dragged_over_the_bar_is_held_or_goes_to_another_workspace() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let mine = std::env::temp_dir().join(format!("jelly-carry-{}", std::process::id()));
    std::fs::create_dir_all(&mine).unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", mine.to_str().unwrap()),
        ("XDG_DATA_HOME", mine.to_str().unwrap()),
        ("XDG_STATE_HOME", mine.to_str().unwrap()),
    ];
    let Some(mut s) = Session::start_with("look = 'liquid'", &[], &env) else { return };
    let mut app = App::open(&mut s, "one");
    app.watch_pointer();
    idle(&mut [&mut app], Duration::from_millis(2500));
    let picture = |s: &mut Session, name: &str| {
        s.screenshot();
        if let Some(out) = std::env::var_os("JELLY_UI_OUT") {
            let to = std::path::Path::new(&out).join(format!("carry-{name}.png"));
            std::fs::copy(s.dir.join("shot.png"), to).unwrap();
        }
    };
    let go = |s: &mut Session, app: &mut App, to: (i32, i32), wait: u64| {
        s.pointer(to.0 - 1, to.1);
        s.pointer(to.0, to.1);
        idle(&mut [app], Duration::from_millis(wait));
    };
    const TWO: (i32, i32) = (74, 32);
    // A text, over the empty workspace's number, then to the island.
    go(&mut s, &mut app, (800, 500), 200);
    s.button(LEFT, true);
    app.drag(&["text/plain"], "Dear Ana, the cake was good");
    go(&mut s, &mut app, (700, 400), 700);
    go(&mut s, &mut app, TWO, 200);
    assert_eq!(s.workspace(), 1, "it only passes");
    // A busy machine may draw the number only after the pointer came.
    for nth in 0..40 {
        if s.workspace() == 2 {
            break;
        }
        go(&mut s, &mut app, (TWO.0 + nth % 2, TWO.1), 150);
    }
    picture(&mut s, "rests");
    assert_eq!(s.workspace(), 2, "the number opens under it");
    go(&mut s, &mut app, (800, 30), 800);
    picture(&mut s, "island");
    s.button(LEFT, false);
    idle(&mut [&mut app], Duration::from_millis(1200));
    picture(&mut s, "held");
    let held = mine.join("jelly/held/Dear Ana, the cake was.txt");
    let text = std::fs::read_to_string(&held).unwrap_or_default();
    assert_eq!(text, "Dear Ana, the cake was good", "{}", s.log());
    let shelf = std::fs::read_to_string(mine.join("jelly/shelf")).unwrap_or_default();
    assert!(shelf.contains("Dear%20Ana"), "not on the shelf: {shelf:?}");
    // On Copy it is held and on the clipboard as well.
    s.act("workspace 1");
    go(&mut s, &mut app, (800, 500), 600);
    s.button(LEFT, true);
    idle(&mut [&mut app], Duration::from_millis(200));
    app.drag(&["text/plain"], "For the clipboard");
    go(&mut s, &mut app, (800, 30), 800);
    go(&mut s, &mut app, (900, 34), 400);
    picture(&mut s, "copy");
    s.button(LEFT, false);
    idle(&mut [&mut app], Duration::from_millis(1500));
    assert!(mine.join("jelly/held/For the clipboard.txt").exists(), "not held\n{}", s.log());
    let mut pipe = app.paste().expect("nothing on the clipboard");
    idle(&mut [&mut app], Duration::from_millis(500));
    let mut copied = String::new();
    pipe.read_to_string(&mut copied).unwrap();
    assert_eq!(copied, "For the clipboard");
    // Let go beside the island, nothing is kept.
    go(&mut s, &mut app, (800, 500), 600);
    s.button(LEFT, true);
    idle(&mut [&mut app], Duration::from_millis(200));
    app.drag(&["text/plain"], "Not this");
    go(&mut s, &mut app, (800, 30), 800);
    go(&mut s, &mut app, (700, 500), 300);
    s.button(LEFT, false);
    idle(&mut [&mut app], Duration::from_millis(500));
    assert!(!mine.join("jelly/held/Not this.txt").exists(), "kept, though let go elsewhere");
    // The window itself, with Super.
    s.key(SUPER, true);
    s.button(LEFT, true);
    go(&mut s, &mut app, (400, 300), 600);
    go(&mut s, &mut app, TWO, 200);
    picture(&mut s, "window");
    s.button(LEFT, false);
    s.key(SUPER, false);
    idle(&mut [&mut app], Duration::from_millis(400));
    assert_eq!((s.workspace(), s.window("one").role.as_str()), (1, "hidden"));
    s.act("workspace 2");
    assert_eq!(s.window("one").role, "tile", "the window went to that number");
    // Resting on a number takes it along, still held. The bar has 2 now, and 3 to
    // take things to; 1 is empty and gone.
    go(&mut s, &mut app, (800, 500), 600);
    s.key(SUPER, true);
    s.button(LEFT, true);
    go(&mut s, &mut app, (400, 300), 600);
    for nth in 0..40 {
        if s.workspace() == 3 {
            break;
        }
        go(&mut s, &mut app, (TWO.0 + nth % 2, TWO.1), 150);
    }
    picture(&mut s, "along");
    assert_eq!((s.workspace(), s.window("one").role.as_str()), (3, "tile"));
    go(&mut s, &mut app, (800, 500), 300);
    s.button(LEFT, false);
    s.key(SUPER, false);
    assert_eq!((s.workspace(), s.window("one").role.as_str()), (3, "tile"));
    drop(s);
    let _ = std::fs::remove_dir_all(&mine);
}

/// A picture dragged out of a web page is held as a picture. By hand:
/// `JELLY_TEST_BROWSER` is the command, with a profile of its own, and gets
/// the page's address last.
#[test]
#[ignore = "needs a browser"]
fn a_picture_from_a_web_page_is_held() {
    let shell = std::env::var("JELLY_TEST_SHELL").unwrap();
    let browser = std::env::var("JELLY_TEST_BROWSER").unwrap();
    let mine = std::env::temp_dir().join(format!("jelly-web-{}", std::process::id()));
    std::fs::create_dir_all(&mine).unwrap();
    let env = [
        ("JELLY_SHELL", shell.as_str()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_STATE_HOME", mine.to_str().unwrap()),
    ];
    let mut s = Session::start_with("look = 'liquid'", &[], &env).unwrap();
    image::RgbImage::from_pixel(1500, 700, image::Rgb([30, 160, 90]))
        .save(mine.join("green.png"))
        .unwrap();
    let page = mine.join("page.html");
    std::fs::write(&page, "<title>web</title><body><img src=green.png>").unwrap();
    let mut words = browser.split_whitespace();
    let mut browser = std::process::Command::new(words.next().unwrap())
        .args(words)
        .arg(format!("file://{}", page.display()))
        .env("WAYLAND_DISPLAY", &s.display)
        .env("XDG_RUNTIME_DIR", &s.dir)
        .env("HOME", &mine)
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env_remove("DISPLAY")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let picture = |s: &mut Session, name: &str| {
        s.screenshot();
        if let Some(out) = std::env::var_os("JELLY_UI_OUT") {
            let to = std::path::Path::new(&out).join(format!("web-{name}.png"));
            std::fs::copy(s.dir.join("shot.png"), to).unwrap();
        }
    };
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    pause(9000);
    picture(&mut s, "a");
    // Right of the middle: a new browser may greet with a window on the left.
    s.pointer(1200, 600);
    pause(200);
    s.button(LEFT, true);
    for step in 1..30 {
        s.pointer(1200 - step * 13, 600 - step * 19);
        pause(30);
    }
    pause(1000);
    picture(&mut s, "b");
    s.button(LEFT, false);
    pause(1500);
    picture(&mut s, "c");
    let shelf = std::fs::read_to_string(mine.join("jelly/shelf")).unwrap_or_default();
    let log = s.log();
    let _ = browser.kill();
    let _ = browser.wait();
    drop(s);
    let held = image::open(mine.join("jelly/held/Picture.png")).map(|held| held.to_rgb8());
    let _ = std::fs::remove_dir_all(&mine);
    let held = held.unwrap_or_else(|error| panic!("{error}, the shelf: {shelf}\n{log}"));
    assert_eq!(held.get_pixel(700, 300).0, [30, 160, 90]);
    assert_eq!(shelf.matches("file://").count(), 1, "held once: {shelf}");
}

/// How many pixels of `now` differ from `saved` by more than a rounding of
/// the GPU, and where the first of them lies.
fn unlike(now: &image::RgbImage, saved: &image::RgbImage) -> (usize, Option<(u32, u32)>) {
    if now.dimensions() != saved.dimensions() {
        return (usize::MAX, None);
    }
    let off = |a: &image::Rgb<u8>, b: &image::Rgb<u8>| {
        a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 12)
    };
    let mut places = now.enumerate_pixels().zip(saved.pixels()).filter(|((_, _, a), b)| off(a, b));
    let first = places.next().map(|((x, y, _), _)| (x, y));
    (places.count() + usize::from(first.is_some()), first)
}

#[test]
fn a_picture_is_compared_with_a_small_tolerance() {
    let saved = image::RgbImage::from_pixel(8, 8, image::Rgb([100; 3]));
    let mut now = saved.clone();
    now.put_pixel(1, 1, image::Rgb([108; 3]));
    assert_eq!(unlike(&now, &saved), (0, None), "a rounding");
    now.put_pixel(3, 2, image::Rgb([140, 100, 100]));
    now.put_pixel(4, 5, image::Rgb([0; 3]));
    assert_eq!(unlike(&now, &saved), (2, Some((3, 2))));
    assert_eq!(unlike(&image::RgbImage::new(4, 4), &saved).0, usize::MAX, "another size");
}

/// Every closed part of jelly-ui in every state, tone and look, compared
/// with the pictures saved in `tests/pictures/`. They belong to one laptop:
/// another GPU draws a little differently. After a change that is meant,
/// save them again with `JELLY_PICTURES=save` and show them in the pull
/// request. What it drew is in `/tmp/jelly-closed/`:
/// `JELLY_TEST_SHELL=… cargo test --test session closed_parts_look -- --ignored`
#[test]
#[ignore]
fn closed_parts_look_as_they_did() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-closed");
    std::fs::create_dir_all(&out).unwrap();
    let saved = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pictures");
    let save = std::env::var("JELLY_PICTURES").is_ok_and(|how| how == "save");
    std::fs::create_dir_all(&saved).unwrap();
    // Bright, dark and an edge between them, in flat colour: a small file.
    let wall = std::env::temp_dir().join(format!("jelly-closed-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| match ((x + y) / 300) % 3 {
        0 => image::Rgb([40u8, 60, 110]),
        1 => image::Rgb([230, 170, 90]),
        _ => image::Rgb([90, 170, 160]),
    };
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    let mut wrong = Vec::new();
    for look in ["liquid", "solid", "minimal"] {
        for tone in ["dark", "light"] {
            let xdg = std::env::temp_dir().join(format!("jelly-closed-xdg-{}", std::process::id()));
            std::fs::create_dir_all(&xdg).unwrap();
            let env = [
                ("JELLY_SHELL", shell.to_str().unwrap()),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
                ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
                ("XDG_DATA_HOME", xdg.to_str().unwrap()),
                ("XDG_STATE_HOME", xdg.to_str().unwrap()),
                ("JELLY_TEST_GALLERY", "parts"),
            ];
            let config = format!(
                "look = '{look}'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
                wall.display()
            );
            let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
            let started = Instant::now();
            let parts = |s: &mut Session| {
                s.windows().iter().find(|w| w.app_id == "jelly-parts").and_then(|w| w.rect)
            };
            while parts(&mut s).is_none() {
                assert!(started.elapsed() < Duration::from_secs(30), "no parts\n{}", s.log());
                std::thread::sleep(Duration::from_millis(200));
            }
            // `area` of the window, so what a picture is not about takes no room.
            let mut shoot = |s: &mut Session, what: &str, area: Option<[u32; 2]>| {
                let name = format!("{look}-{tone}-{what}.png");
                std::thread::sleep(Duration::from_millis(900));
                // The best glass is back once nothing has moved for a while.
                let waited = Instant::now();
                while look == "liquid" && !s.outputs()[0].full_glass {
                    assert!(waited.elapsed() < Duration::from_secs(20), "the glass stays coarse");
                    std::thread::sleep(Duration::from_millis(100));
                }
                std::thread::sleep(Duration::from_millis(100));
                s.screenshot();
                let whole = image::open(s.dir.join("shot.png")).unwrap().to_rgb8();
                // Only the window: the bar has a clock.
                let [x, y, w, h] = parts(s).unwrap().map(|v| v.max(0) as u32);
                let [w, h] = area.unwrap_or([w, h]);
                let now = image::imageops::crop_imm(&whole, x, y, w, h).to_image();
                now.save(out.join(&name)).unwrap();
                if save {
                    return now.save(saved.join(&name)).unwrap();
                }
                match image::open(saved.join(&name)) {
                    Ok(before) => {
                        let (pixels, first) = unlike(&now, &before.to_rgb8());
                        if pixels > 40 {
                            wrong.push(format!("{name}: {pixels} pixels, the first at {first:?}"));
                        }
                    }
                    Err(e) => wrong.push(format!("{name}: {e}")),
                }
            };
            s.pointer(1599, 899);
            shoot(&mut s, "rest", None);
            if look != "liquid" {
                continue;
            }
            // Under the pointer, then a menu and the level below it.
            let area = Some([440, 660]);
            let [x, y, ..] = parts(&mut s).unwrap();
            s.pointer(x + 220, y + 46);
            shoot(&mut s, "lit", area);
            s.pointer(x + 120, y + 396);
            std::thread::sleep(Duration::from_millis(100));
            s.button(LEFT, true);
            std::thread::sleep(Duration::from_millis(60));
            s.button(LEFT, false);
            shoot(&mut s, "menu", area);
            s.press("down");
            s.press("down");
            s.press("right");
            shoot(&mut s, "submenu", area);
            // Back, past the line that is off, and Delete is chosen.
            s.press("left");
            s.press("down");
            s.press("return");
            shoot(&mut s, "menu-chosen", area);
        }
    }
    let _ = std::fs::remove_file(&wall);
    assert!(wrong.is_empty(), "not as saved (see {}):\n{}", out.display(), wrong.join("\n"));
}

/// A button is the same whether the compositor's lens lies on it or, where
/// none can (a dialog, the island), the shell draws its glass: the same
/// gallery both ways, compared button by button. The lens is the model.
/// Needs a built `jelly-shell` in `JELLY_TEST_SHELL`; `dev/check glass`.
#[test]
fn drawn_glass_looks_like_the_real_one() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    // The round button and the plain one, with what is round them.
    const BUTTONS: [(&str, [i32; 4]); 2] =
        [("round", [114, 506, 52, 52]), ("words", [178, 506, 95, 52])];
    for tone in ["dark", "light"] {
        let shots = ["", "1"].map(|drawn| {
            let mut env = vec![
                ("JELLY_SHELL", shell.to_str().unwrap()),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
                ("JELLY_TEST_GALLERY", "1"),
            ];
            env.extend((!drawn.is_empty()).then_some(("JELLY_TEST_DRAWN", drawn)));
            let config = format!("look = 'liquid'\ntone = '{tone}'");
            let mut s = Session::start_with(&config, &[], &env)?;
            wait(&mut [], || s.windows().iter().any(|w| w.app_id == "jelly-gallery"));
            std::thread::sleep(Duration::from_millis(1500));
            Some(s.screenshot())
        });
        let [Some(real), Some(drawn)] = shots else { return };
        for (name, [x, y, w, h]) in BUTTONS {
            let off: Vec<u32> = (y..y + h)
                .flat_map(|y| (x..x + w).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let (a, b) = (real.at(x, y), drawn.at(x, y));
                    a.iter().zip(b).map(|(a, b)| u32::from(a.abs_diff(b))).max().unwrap()
                })
                .collect();
            let mean = off.iter().sum::<u32>() as f32 / off.len() as f32;
            let far = off.iter().filter(|off| **off > 30).count();
            eprintln!("{tone} {name}: {mean:.2} off, {far} of {} far", off.len());
            assert!(mean < 7.0 && far * 50 < off.len(), "{tone} {name}: {mean:.2} off, {far} far");
        }
    }
}

/// Pictures of every part in the shell's `ui`, and of the screens that use
/// them, in both tones over a busy wallpaper, for a person to look at:
/// saved to `/tmp/jelly-parts/`. The shell shows its parts through
/// `JELLY_TEST_GALLERY`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_the_parts -- --ignored`
#[test]
#[ignore]
fn pictures_of_the_parts() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-parts");
    std::fs::create_dir_all(&out).unwrap();
    // Soft colour with hard stripes across it: bright, dark and both at once.
    let wall = std::env::temp_dir().join(format!("jelly-parts-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| {
        let (fx, fy) = (x as f32 / 1600.0, y as f32 / 900.0);
        let base = [60.0 + 160.0 * fx, 90.0 + 120.0 * fy, 200.0 - 120.0 * fx * fy];
        let stripe = ((x + 2 * y) / 70) % 5;
        let lift = [0.55, 1.0, 1.35, 0.8, 1.6][stripe as usize];
        image::Rgb(base.map(|v| (v * lift).clamp(0.0, 255.0) as u8))
    };
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    for tone in ["dark", "light"] {
        let conf = std::env::temp_dir().join(format!("jelly-parts-bus-{}", std::process::id()));
        std::fs::write(&conf, BUS).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        let address = bus.as_mut().and_then(|bus| {
            let mut line = String::new();
            BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
            Some(line.trim().to_string())
        });
        let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
        let xdg = std::env::temp_dir().join(format!("jelly-parts-xdg-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
            ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
            ("XDG_STATE_HOME", xdg.to_str().unwrap()),
            ("JELLY_TEST_GALLERY", "1"),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        let shoot = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(700));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        let has = |s: &mut Session, app: &str| s.windows().iter().any(|w| w.app_id == app);
        let started = Instant::now();
        while !has(&mut s, "jelly-gallery") {
            assert!(started.elapsed() < Duration::from_secs(30), "no gallery\n{}", s.log());
            std::thread::sleep(Duration::from_millis(200));
        }
        shoot(&mut s, "gallery");
        // Used by the pointer: the switch turned off, Minimal chosen, the
        // slider dragged low and the dial pressed at its left (17 %).
        let click = |s: &mut Session, x: i32, y: i32| {
            s.pointer(x, y);
            std::thread::sleep(Duration::from_millis(100));
            s.button(LEFT, true);
            std::thread::sleep(Duration::from_millis(100));
            s.button(LEFT, false);
            std::thread::sleep(Duration::from_millis(150));
        };
        click(&mut s, 284, 144);
        click(&mut s, 329, 290);
        s.pointer(238, 214);
        std::thread::sleep(Duration::from_millis(100));
        s.button(LEFT, true);
        for x in (160..238).rev().step_by(13) {
            std::thread::sleep(Duration::from_millis(50));
            s.pointer(x, 217);
        }
        std::thread::sleep(Duration::from_millis(100));
        shoot(&mut s, "gallery-dragging");
        // Yanked: the pointer far past where the bead can follow, and a
        // picture the moment after, while the bead is still being drawn out.
        s.pointer(130, 250);
        std::thread::sleep(Duration::from_millis(40));
        shoot(&mut s, "gallery-yanked");
        s.button(LEFT, false);
        click(&mut s, 976, 622);
        s.pointer(1500, 860);
        shoot(&mut s, "gallery-used");
        const MENU_Y: i32 = 440;
        // A menu poured out of its pop-up button, chosen from, and the button
        // after: lit by the pointer, not pressed, and white once it moves on.
        click(&mut s, 166, MENU_Y);
        shoot(&mut s, "gallery-menu-open");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(500));
        shoot(&mut s, "gallery-menu-closed");
        s.pointer(450, 600);
        shoot(&mut s, "gallery-menu-away");
        click(&mut s, 268, MENU_Y);
        shoot(&mut s, "gallery-more-open");
        s.press("down");
        s.press("return");
        std::thread::sleep(Duration::from_millis(500));
        shoot(&mut s, "gallery-more-chosen");
        // Held and pulled: a button's body, a tab bar's pill drawn out.
        for (name, from, to) in
            [("button-pulled", (225, 531), (300, 548)), ("tabs-pulled", (310, 622), (390, 640))]
        {
            // A move first: a button a popover took the release of lets go.
            s.pointer(700, 700);
            std::thread::sleep(Duration::from_millis(200));
            s.pointer(from.0, from.1);
            std::thread::sleep(Duration::from_millis(100));
            s.button(LEFT, true);
            for i in 1..=6 {
                std::thread::sleep(Duration::from_millis(30));
                s.pointer(from.0 + (to.0 - from.0) * i / 6, from.1 + (to.1 - from.1) * i / 6);
            }
            std::thread::sleep(Duration::from_millis(120));
            shoot(&mut s, &format!("gallery-{name}"));
            s.button(LEFT, false);
            std::thread::sleep(Duration::from_millis(300));
        }
        // Closed by a click on its own button: not left lit as pressed.
        click(&mut s, 166, MENU_Y);
        std::thread::sleep(Duration::from_millis(500));
        click(&mut s, 166, MENU_Y);
        std::thread::sleep(Duration::from_millis(300));
        shoot(&mut s, "gallery-menu-clicked-shut");
        s.pointer(168, MENU_Y + 2);
        shoot(&mut s, "gallery-menu-clicked-shut-moved");
        // The pop-up chosen from to a wider word: its glass goes back in at
        // the width it came out with, then the button glides wider.
        std::thread::sleep(Duration::from_millis(600));
        click(&mut s, 166, MENU_Y);
        std::thread::sleep(Duration::from_millis(500));
        shoot(&mut s, "gallery-pour-open");
        for _ in 0..3 {
            s.press("down");
        }
        s.press("return");
        for (ms, name) in [(150, "a"), (250, "b"), (300, "c"), (400, "d")] {
            std::thread::sleep(Duration::from_millis(ms));
            shoot(&mut s, &format!("gallery-pour-{name}"));
        }
        // Changed while it runs: the glass and the words flip together.
        let other = if tone == "dark" { "light" } else { "dark" };
        std::fs::write(s.dir.join("config.toml"), config.replace(tone, other)).unwrap();
        shoot(&mut s, "gallery-flipped");
        let solid = config.replace("liquid", "solid");
        std::fs::write(s.dir.join("config.toml"), &solid).unwrap();
        shoot(&mut s, "gallery-solid");
        std::fs::write(s.dir.join("config.toml"), &config).unwrap();
        s.act("close");
        let started = Instant::now();
        while !has(&mut s, "jelly-settings") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Settings\n{}", s.log());
            s.act("settings");
            std::thread::sleep(Duration::from_millis(500));
        }
        shoot(&mut s, "settings-0");
        for page in 1..4 {
            s.press("down");
            shoot(&mut s, &format!("settings-{page}"));
            // The marker has come to rest on its page.
            std::thread::sleep(Duration::from_millis(900));
            shoot(&mut s, &format!("settings-{page}-rest"));
        }
        // Held on a page of the sidebar: the marker is drawn out toward it.
        s.pointer(400, 359);
        std::thread::sleep(Duration::from_millis(100));
        s.button(LEFT, true);
        for i in 1..=6 {
            std::thread::sleep(Duration::from_millis(30));
            s.pointer(400 + 12 * i, 359 + 10 * i);
        }
        std::thread::sleep(Duration::from_millis(150));
        shoot(&mut s, "settings-pulled");
        s.button(LEFT, false);
        s.act("close");
        for panel in ["wifi", "power", "sound", "launcher"] {
            s.act(panel);
            shoot(&mut s, panel);
            s.press("escape");
            std::thread::sleep(Duration::from_millis(400));
        }
        s.act("files");
        let started = Instant::now();
        while !has(&mut s, "jelly-files") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
            std::thread::sleep(Duration::from_millis(200));
        }
        shoot(&mut s, "files");
        s.act("close");
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(s);
        if let Some(mut bus) = bus {
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

// Lock and idle

#[test]
fn started_locked_it_is_the_login_screen() {
    let dir = std::env::temp_dir().join(format!("jelly-login-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let checker = dir.join("check");
    let text = "#!/bin/sh\n[ \"$(cat)\" = 'Ab1' ]\n";
    std::fs::write(&checker, text).unwrap();
    std::fs::set_permissions(&checker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_TEST_CHECKER", checker.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &["--locked"], &env) else { return };
    assert!(s.perf().locked, "locked before anything shows");
    let reply = s.ask(&Request::Action("terminal".parse().unwrap()));
    assert!(matches!(reply, Reply::Error(_)), "{reply:?}");
    for key in ["shift+a", "b", "1", "return"] {
        s.press(key);
    }
    let mut none: [&mut App; 0] = [];
    wait(&mut none, || !s.perf().locked);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn locked_means_locked() {
    let dir = std::env::temp_dir().join(format!("jelly-checker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let checker = dir.join("check");
    let text =
        "#!/bin/sh\nword=$(cat)\n[ \"$word\" = 'Ab1' ] && exit 0\necho \"not $word\"\nexit 1\n";
    std::fs::write(&checker, text).unwrap();
    std::fs::set_permissions(&checker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_TEST_CHECKER", checker.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    let mut app = App::open(&mut s, "secret");
    wait(&mut [&mut app], || s.focused() == "secret");
    s.pointer(400, 400);
    idle(&mut [&mut app], Duration::from_millis(50));
    s.press("super+shift+o");
    wait(&mut [&mut app], || s.perf().locked);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.keyboard_on, None, "the app lost the keys");
    let frames = s.window("secret").frames;
    let heard = app.data.keys.len();

    // Nothing gets through or away.
    s.press("a");
    s.press("super+d");
    s.press("super+shift+q");
    s.button(0x110, true);
    s.button(0x110, false);
    s.press("ctrl+alt+backspace");
    for action in ["quit", "close", "terminal", "workspace 2", "overview"] {
        let reply = s.ask(&Request::Action(action.parse().unwrap()));
        assert!(matches!(reply, Reply::Error(_)), "{action}: {reply:?}");
    }
    let id = s.window("secret").id;
    assert!(matches!(s.ask(&Request::FocusWindow(id)), Reply::Error(_)));
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.keys.len(), heard);
    assert_eq!(s.window("secret").frames, frames, "it is not drawn");
    assert_eq!(app.data.keyboard_on, None);

    // A wrong one stays locked, and what was typed is gone after it.
    s.press("return");
    idle(&mut [&mut app], Duration::from_millis(300));
    assert!(s.perf().locked);
    s.press("x");
    s.press("escape");
    for key in ["shift+a", "b", "c", "backspace", "1"] {
        s.press(key);
    }
    s.press("return");
    wait(&mut [&mut app], || !s.perf().locked);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.keyboard_on.is_some(), "the app has the keys again");
    assert_eq!(s.workspace(), 1);
    s.press("a");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.keys.last(), Some(&(code("a"), false)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn suspended_while_locked_or_dark() {
    let dir = std::env::temp_dir().join(format!("jelly-suspend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let checker = dir.join("check");
    std::fs::write(&checker, "#!/bin/sh\n[ \"$(cat)\" = a ]\n").unwrap();
    std::fs::set_permissions(&checker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_TEST_CHECKER", checker.to_str().unwrap())];
    // In minutes: 0.9 and 1.8 seconds.
    let config = "[idle]\nscreen_off_after = 0.015\nlock_after = 0.03";
    let Some(mut s) = Session::start_with(config, &[], &env) else { return };
    let mut app = App::open(&mut s, "seen");
    app.data.windows[0].animate = true;
    app.redraw(0);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(!app.data.windows[0].suspended);
    let before = app.data.windows[0].configures;

    // Dark first: told once.
    wait(&mut [&mut app], || !s.outputs()[0].on);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(app.data.windows[0].suspended);
    assert_eq!(app.data.windows[0].configures, before + 1);

    // The lock changes the keys (`activated`), never `suspended`; nor do the
    // screens coming back on while it is locked.
    wait(&mut [&mut app], || s.perf().locked);
    idle(&mut [&mut app], Duration::from_millis(50));
    let locked = app.data.windows[0].configures;
    s.press("escape");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(s.outputs()[0].on && s.perf().locked);
    assert!(app.data.windows[0].suspended);
    assert_eq!(app.data.windows[0].configures, locked, "nothing changed");

    let frames = app.data.windows[0].frames;
    s.press("a");
    s.press("return");
    wait(&mut [&mut app], || !s.perf().locked);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(!app.data.windows[0].suspended);
    assert_eq!(app.data.windows[0].configures, locked + 1, "one configure to resume");
    assert!(app.data.windows[0].frames > frames, "and it draws again");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_window_opened_while_locked_is_suspended() {
    let dir = std::env::temp_dir().join(format!("jelly-late-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let checker = dir.join("check");
    std::fs::write(&checker, "#!/bin/sh\n[ \"$(cat)\" = a ]\n").unwrap();
    std::fs::set_permissions(&checker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_TEST_CHECKER", checker.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &["--locked"], &env) else { return };
    let mut app = App::open(&mut s, "late");
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(app.data.windows[0].suspended);
    s.press("a");
    s.press("return");
    wait(&mut [&mut app], || !s.perf().locked);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(!app.data.windows[0].suspended);
    assert!(s.window("late").frames > 0, "it is drawn");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nobody_there() {
    // In minutes: 0.9 and 1.8 seconds.
    let mut s = session!("[idle]\nscreen_off_after = 0.015\nlock_after = 0.03");
    let mut app = App::open(&mut s, "film");
    let film = app.keep_awake(0);
    idle(&mut [&mut app], Duration::from_millis(2200));
    assert!(s.outputs()[0].on && !s.perf().locked, "a film keeps it on");
    film.destroy();
    wait(&mut [&mut app], || !s.outputs()[0].on);
    assert!(!s.perf().locked);
    let heard = app.data.keys.len();
    s.press("a");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(s.outputs()[0].on, "a key turns it on");
    assert_eq!(app.data.keys.len(), heard, "and does nothing else");
    // The key is not stuck after that.
    s.press("a");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.keys[heard..], [(code("a"), true), (code("a"), false)]);
    wait(&mut [&mut app], || s.perf().locked && !s.outputs()[0].on);
}

#[test]
fn a_hidden_film_does_not_keep_it_on() {
    let mut s = session!("[idle]\nscreen_off_after = 0.015\nlock_after = 0.03");
    let mut app = App::open(&mut s, "film");
    let _film = app.keep_awake(0);
    // Put away, the window is not seen, so its wish does not count.
    s.act("deck-move");
    s.act("dismiss");
    wait(&mut [&mut app], || !s.outputs()[0].on);
}

#[test]
fn the_shell_can_keep_it_on() {
    let mut s = session!("[idle]\nscreen_off_after = 0.015\nlock_after = 0.03");
    let mut app = App::open(&mut s, "plain");
    let hold = |s: &mut Session, who: &[&str]| {
        let who = who.iter().map(|who| who.to_string()).collect();
        assert_eq!(s.ask(&Request::KeepAwake(who)), Reply::Ok);
    };
    hold(&mut s, &["Firefox"]);
    idle(&mut [&mut app], Duration::from_millis(2200));
    assert!(s.outputs()[0].on && !s.perf().locked, "held by Firefox");
    hold(&mut s, &[]);
    wait(&mut [&mut app], || !s.outputs()[0].on);
}

#[test]
fn the_lock_takes_letters_while_it_checks() {
    let dir = std::env::temp_dir().join(format!("jelly-slow-checker-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let checker = dir.join("check");
    // The hung checker sleeps for a time no other process asks for.
    let hang = format!("59.{}", std::process::id());
    let text = format!(
        "#!/bin/sh\nword=$(cat)\n[ \"$word\" = hang ] && exec sleep {hang}\n\
        sleep 0.3\n[ \"$word\" = abc ]\n"
    );
    std::fs::write(&checker, text).unwrap();
    std::fs::set_permissions(&checker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let env = [("JELLY_TEST_CHECKER", checker.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    let mut typist = App::connect(&s);
    let keyboard = typist.virtual_keyboard(None);
    // A program holds a key when it locks.
    keyboard.key(0, code("a"), 1);
    idle(&mut [&mut typist], Duration::from_millis(50));
    s.press("super+shift+o");
    ["h", "a", "n", "g", "return"].iter().for_each(|key| s.press(key));
    std::thread::sleep(Duration::from_millis(1500));
    // The answer never came, and the checker given up on is gone.
    let running = std::fs::read_dir("/proc").unwrap().flatten().any(|entry| {
        let line = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        String::from_utf8_lossy(&line).contains(&hang)
    });
    assert!(!running, "the hung checker was left running");
    // Now a wrong one, and the next try during it.
    ["x", "return", "a", "b", "c"].iter().for_each(|key| s.press(key));
    std::thread::sleep(Duration::from_millis(600));
    assert!(s.perf().locked);
    s.press("return");
    wait(&mut [], || !s.perf().locked);
    std::fs::remove_dir_all(dir).unwrap();
}

// Overview, pointer and fingers

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;

#[test]
fn the_overview_shows_all_workspaces_and_takes_the_keys() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.act("workspace 2");
    app.prepare("two");
    app.set_color(1, [30, 200, 30]);
    app.show(&mut s, 1, "two");
    s.act("workspace 1");
    idle(&mut [&mut app], Duration::from_millis(50));
    let frames = s.window("two").frames;

    s.press("super+o");
    assert!(s.perf().overview);
    // Cells: 1 and 2 in use, 3 is free. 1600x900 leaves two above one.
    let shot = s.screenshot();
    let colors: Vec<_> = (0..1600)
        .step_by(20)
        .flat_map(|x| (0..900).step_by(20).map(move |y| (x, y)))
        .map(|(x, y)| shot.at(x, y))
        .collect();
    let count = |color| colors.iter().filter(|c| **c == color).count();
    assert!(count(RED) > 50, "{}", count(RED));
    assert!(count([30, 200, 30]) > 50);
    app.redraw(1);
    wait(&mut [&mut app], || s.window("two").frames > frames);

    let typed = app.data.keys.len();
    s.press("a");
    s.press("right");
    assert_eq!(s.workspace(), 2, "arrows go from cell to cell");
    s.press("return");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(!s.perf().overview);
    assert_eq!(app.data.keys.len(), typed, "apps saw none of these keys");
    assert_eq!(s.focused(), "two");

    s.press("super+o");
    s.press("1");
    assert!(!s.perf().overview, "a number goes there at once");
    assert_eq!(s.focused(), "one");

    s.press("super+o");
    s.press("shift+right");
    s.press("escape");
    assert_eq!((s.workspace(), s.focused().as_str()), (2, "one"), "took the window along");
    assert!(s.window("two").rect.is_some());
}

#[test]
fn windows_are_dragged_between_workspaces() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    s.press("super+o");
    // Two cells side by side: the windows are on 1, 2 is free.
    s.drag(LEFT, (200, 450), (1200, 450));
    idle(&mut [&mut app], Duration::from_millis(50));
    assert!(s.perf().overview, "there may be more to move");
    // A drag chooses no workspace on its way: 1 stays until the pointer moves.
    assert_eq!(s.workspace(), 1);
    assert_eq!(s.window("one").role, "hidden");
    assert_eq!(s.window("two").role, "tile");
    s.press("2");
    assert_eq!(s.focused(), "one");

    // A click goes to the window.
    s.press("super+o");
    s.pointer(230, 300);
    s.button(LEFT, true);
    s.button(LEFT, false);
    assert!(!s.perf().overview);
    assert_eq!((s.workspace(), s.focused().as_str()), (1, "two"));
}

#[test]
fn super_and_the_mouse_move_and_resize() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    let rect = |s: &mut Session, title: &str| s.window(title).rect.unwrap();
    let (one, two) = (rect(&mut s, "one"), rect(&mut s, "two"));
    s.key(SUPER, true);
    s.drag(LEFT, (300, 400), (1300, 400));
    assert_eq!((rect(&mut s, "one"), rect(&mut s, "two")), (two, one), "tiles trade places");

    // "two" is on the left now. Its right edge moves.
    s.drag(RIGHT, (600, 400), (700, 400));
    assert_eq!(rect(&mut s, "two")[2], one[2] + 100);
    s.key(SUPER, false);
    s.act("float");
    idle(&mut [&mut app], Duration::from_millis(100));
    let [x, y, w, h] = rect(&mut s, "two");
    s.key(SUPER, true);
    s.drag(LEFT, (x + 20, y + 20), (x + 60, y + 50));
    assert_eq!(rect(&mut s, "two"), [x + 40, y + 30, w, h]);
    s.drag(RIGHT, (x + 45, y + 35), (x + 35, y + 25));
    assert_eq!(rect(&mut s, "two"), [x + 30, y + 20, w + 10, h + 10]);
    s.key(SUPER, false);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.window("two").size, [w + 10, h + 10]);
}

#[test]
fn a_lone_window_floats_and_moves() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.act("float");
    idle(&mut [&mut app], Duration::from_millis(100));
    let [x, y, w, h] = s.window("one").rect.unwrap();
    assert!((w * 9 / 16 - h).abs() <= 1, "16:9: {w}x{h}");
    assert!(w < 1600 * 6 / 10, "smaller than the screen: {w}");
    s.key(SUPER, true);
    s.drag(LEFT, (x + 50, y + 50), (x - 150, y - 50));
    assert_eq!(s.window("one").rect.unwrap(), [x - 200, y - 100, w, h]);
    // The right button resizes from the nearest corner, as in i3.
    let (x, y) = (x - 200, y - 100);
    s.drag(RIGHT, (x + w - 10, y + h - 10), (x + w + 90, y + h + 40));
    assert_eq!(s.window("one").rect.unwrap(), [x, y, w + 100, h + 50]);
    s.key(SUPER, false);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.window("one").size, [w + 100, h + 50]);
}

#[test]
fn the_settings_app_floats_at_its_own_size() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    let at = app.prepare("Settings");
    app.toplevel(at).set_app_id("jelly-settings".into());
    app.toplevel(at).set_min_size(520, 740);
    app.set_own_size(at, (520, 740));
    app.show(&mut s, at, "Settings");
    s.rest(&mut [&mut app]);
    let window = s.window("Settings");
    assert_eq!(window.role, "float");
    assert_eq!(window.size, [520, 740]);
}

#[test]
fn games_open_floating() {
    let mut s = session!("float = ['tes*']");
    let mut app = App::open(&mut s, "game");
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.window("game").role, "float");
}

#[test]
fn closing_a_dragged_window_moves_nothing_else() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    app.window(&mut s, "two");
    s.act("float");
    s.act("focus-layer");
    s.act("float");
    idle(&mut [&mut app], Duration::from_millis(100));
    let two = s.window("two").rect;
    let [x, y, ..] = s.window("one").rect.unwrap();
    s.key(SUPER, true);
    s.pointer(x + 10, y + 10);
    s.button(LEFT, true);
    s.pointer(x + 40, y + 40);
    app.close(0);
    wait(&mut [&mut app], || s.windows().len() == 1);
    s.pointer(x + 200, y + 200);
    s.button(LEFT, false);
    s.key(SUPER, false);
    assert_eq!(s.window("two").rect, two);
}

#[test]
fn a_pinch_opens_and_closes_the_overview() {
    let mut s = session!("");
    assert_eq!(s.ask(&Request::Pinch(0.95)), Reply::Ok);
    assert!(!s.perf().overview, "too small a pinch");
    assert_eq!(s.ask(&Request::Pinch(0.6)), Reply::Ok);
    assert!(s.perf().overview);
    assert_eq!(s.ask(&Request::Pinch(0.6)), Reply::Ok);
    assert!(s.perf().overview, "pinching in again keeps it");
    assert_eq!(s.ask(&Request::Pinch(1.5)), Reply::Ok);
    assert!(!s.perf().overview);
}

#[test]
fn the_top_left_corner_opens_the_overview() {
    let mut s = session!("");
    s.pointer(400, 400);
    s.pointer(0, 0);
    assert!(s.perf().overview);
    s.pointer(3, 2);
    assert!(s.perf().overview, "staying in the corner does nothing more");
    s.pointer(400, 400);
    s.pointer(0, 0);
    assert!(!s.perf().overview, "again closes it");
    // The corner where two monitors meet is no corner.
    s.monitor("test-2", Some((1600, 900)));
    s.pointer(1700, 400);
    s.pointer(1600, 0);
    assert!(!s.perf().overview);
    let mut off = session!("hot_corner = false");
    off.pointer(400, 400);
    off.pointer(0, 0);
    assert!(!off.perf().overview);
}

#[test]
fn three_fingers_switch_workspaces_and_open_the_overview() {
    let mut s = session!("look = 'solid'");
    let mut app = App::open(&mut s, "one");
    s.act("workspace 4");
    app.window(&mut s, "four");
    // Fingers take workspaces from where they are, so each swipe starts
    // from rest.
    let go = |s: &mut Session, dx: f64, dy: f64| {
        s.rest(&mut []);
        s.swipe(dx, dy);
        s.lift(false, 0);
        s.workspace()
    };
    assert_eq!(go(&mut s, 60.0, 0.0), 4, "too short");
    assert_eq!(go(&mut s, 300.0, 0.0), 1);
    assert_eq!(go(&mut s, 300.0, 0.0), 1, "nothing further left");
    assert_eq!(go(&mut s, -300.0, 0.0), 4);
    assert_eq!(go(&mut s, -300.0, 0.0), 5, "a fresh one");
    assert_eq!(go(&mut s, -300.0, 0.0), 5, "one empty workspace is enough");
    go(&mut s, 0.0, -200.0);
    assert!(s.perf().overview);
    go(&mut s, 0.0, 200.0);
    assert!(!s.perf().overview);
    s.rest(&mut [&mut app]);
}

#[test]
fn the_pointer_chooses_the_workspace_in_the_overview_and_swiping_down_goes_there() {
    let mut s = session!("look = 'solid'");
    let mut app = App::open(&mut s, "one");
    s.act("workspace 2");
    app.window(&mut s, "two");
    s.act("workspace 1");
    idle(&mut [&mut app], Duration::from_millis(50));
    s.press("super+o");
    assert!(s.perf().overview);
    // 1 and 2 side by side at the top, a fresh one below.
    s.pointer(1200, 250);
    assert_eq!(s.workspace(), 2, "chosen as soon as the pointer is over it");
    s.swipe(0.0, 300.0);
    s.lift(false, 0);
    assert!(!s.perf().overview);
    assert_eq!((s.workspace(), s.focused().as_str()), (2, "two"), "where the pointer was");
    s.press("super+o");
    s.pointer(1, 450);
    s.swipe(0.0, 300.0);
    s.lift(false, 0);
    assert_eq!(s.workspace(), 2, "on nothing, it goes back where it was");
}

const GREEN: [u8; 3] = [30, 200, 30];

/// A red window on workspace 1 and a green one on 2, at rest on 1, with time
/// that only moves when told to.
fn two_workspaces() -> Option<(Session, App)> {
    let mut s = Session::start_with("look = 'solid'", &["--manual-time"], &[])?;
    let mut app = App::open(&mut s, "one");
    s.act("workspace 2");
    let two = app.prepare("two");
    app.set_color(two, GREEN);
    app.show(&mut s, two, "two");
    s.act("workspace 1");
    idle(&mut [&mut app], Duration::from_millis(50));
    s.step(2000);
    Some((s, app))
}

/// Touchpad reports come about every 10 ms.
fn slow(dx: f64, steps: usize) -> Vec<(f64, f64, u64)> {
    vec![(dx, 0.0, 10); steps]
}

#[test]
fn a_short_quick_flick_switches_workspaces() {
    let Some((mut s, _app)) = two_workspaces() else { return };
    // A fifth of a workspace, slowing down at the end as fingers do.
    s.fingers(&[
        (-30.0, 0.0, 8),
        (-30.0, 0.0, 8),
        (-25.0, 0.0, 8),
        (-10.0, 0.0, 8),
        (-5.0, 0.0, 8),
    ]);
    s.lift(false, 8);
    assert_eq!(s.workspace(), 2);
}

#[test]
fn a_slow_drag_goes_by_how_far_it_got() {
    for (dx, to) in [(-4.32, 1), (-5.76, 2)] {
        let Some((mut s, _app)) = two_workspaces() else { return };
        // 45 % or 60 %, then held still before lifting.
        s.fingers(&slow(dx, 50));
        s.lift(false, 200);
        assert_eq!(s.workspace(), to, "{dx}");
    }
}

#[test]
fn a_drag_flicked_back_stays() {
    let Some((mut s, _app)) = two_workspaces() else { return };
    // Three quarters, then quickly back to just past half.
    s.fingers(&slow(-5.0, 72));
    s.fingers(&[(20.0, 0.0, 8); 5]);
    s.lift(false, 8);
    assert_eq!(s.workspace(), 1);
}

#[test]
fn a_twitch_at_the_end_of_a_drag_does_not_undo_it() {
    let Some((mut s, _app)) = two_workspaces() else { return };
    s.fingers(&slow(-5.0, 60));
    s.fingers(&[(1.0, 0.0, 10)]);
    s.lift(false, 10);
    assert_eq!(s.workspace(), 2);
}

#[test]
fn fingers_catch_workspaces_on_their_way() {
    let Some((mut s, _app)) = two_workspaces() else { return };
    s.fingers(&slow(-5.0, 60));
    s.lift(false, 10);
    assert_eq!(s.workspace(), 2);
    s.step(80);
    let edge = |s: &mut Session| {
        // Somewhat dimmed while it moves.
        let green = |[r, g, _]: [u8; 3]| g > 150 && r < 100;
        let shot = s.screenshot();
        (0..1600).find(|x| green(shot.at(*x, 450))).expect("the green window is in view")
    };
    let before = edge(&mut s);
    assert!(before > 100, "still on its way: {before}");
    // Just past the slop: what the fingers moved, and no more.
    s.fingers(&[(-8.0, 0.0, 10)]);
    let after = edge(&mut s);
    let moved = f64::from(before - after);
    let fingers = 8.0 / 480.0 * (1600.0 + 48.0);
    assert!((moved - fingers).abs() < 6.0, "moved {moved} px for {fingers} px of fingers");
    s.lift(false, 10);
}

#[test]
fn a_cancelled_swipe_changes_nothing() {
    let Some((mut s, _app)) = two_workspaces() else { return };
    s.fingers(&slow(-5.0, 72));
    s.lift(true, 0);
    assert_eq!(s.workspace(), 1);
    s.fingers(&[(0.0, -10.0, 10); 25]);
    s.lift(true, 0);
    assert!(!s.perf().overview);
}

// Apps among each other

#[test]
fn a_vanished_monitor_kills_no_app() {
    let mut s = session!("");
    s.monitor("desk", Some((800, 600)));
    let mut app = App::open(&mut s, "one");
    s.monitor("desk", None);
    // It has not heard yet that the monitor is gone.
    app.bind_last_output();
    assert!(app.connected());
}

#[test]
fn windows_know_their_monitor() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    app.bind_last_output();
    app.window(&mut s, "one");
    let soon = Duration::from_millis(50);
    for (action, role, entered) in
        [("focus left", "tile", 1), ("deck-move", "hidden", 0), ("deck", "card", 1)]
    {
        s.act(action);
        idle(&mut [&mut app], soon);
        assert_eq!((s.window("one").role.as_str(), app.data.entered), (role, entered));
    }
}

#[test]
fn a_launcher_shows_over_a_fullscreen_window() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "film");
    s.act("fullscreen");
    let panel = app.exclusive_panel();
    app.set_color(panel, [30, 200, 30]);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(app.has_keyboard(panel));
    assert_eq!(s.screenshot().at(800, 30), [30, 200, 30]);
    app.close(panel);
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(s.screenshot().at(800, 30), RED);
}

#[test]
fn going_fullscreen_does_not_steal_focus() {
    let mut s = session!("");
    let mut thief = App::open(&mut s, "thief");
    let mut work = App::open(&mut s, "work");
    thief.toplevel(0).set_fullscreen(None);
    wait(&mut [&mut thief, &mut work], || s.window("thief").urgent);
    assert_eq!((s.focused().as_str(), s.window("thief").role.as_str()), ("work", "tile"));
    work.toplevel(0).set_fullscreen(None);
    wait(&mut [&mut thief, &mut work], || s.window("work").role == "fullscreen");
}

#[test]
fn clipboard_survives_between_apps() {
    let mut s = session!("");
    let mut one = App::open(&mut s, "one");
    s.press("h");
    idle(&mut [&mut one], Duration::from_millis(50));
    one.copy("hällo");
    let mut two = App::open(&mut s, "two");
    let mut pipe = None;
    let started = Instant::now();
    while pipe.is_none() {
        assert!(started.elapsed() < Duration::from_secs(5), "nothing on the clipboard");
        idle(&mut [&mut one, &mut two], Duration::from_millis(5));
        pipe = two.paste();
    }
    assert_eq!(read_all(&mut [&mut one, &mut two], pipe.unwrap()), "hällo");
}

/// A browser empties the clipboard just before each copy. The shell, which
/// keeps the copies of closed apps, must not put the old one over the new.
/// Needs a built `jelly-shell` in `JELLY_TEST_SHELL`; skipped without one.
#[test]
fn the_real_shell_keeps_copies_but_never_over_a_new_one() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
    ];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    std::thread::sleep(Duration::from_secs(3));
    let mut browser = App::open(&mut s, "browser");
    s.press("h");
    idle(&mut [&mut browser], Duration::from_millis(50));
    for text in ["first", "second", "third"] {
        browser.uncopy();
        browser.copy(text);
        idle(&mut [&mut browser], Duration::from_millis(800));
        let pipe = browser.paste().expect("nothing on the clipboard");
        assert_eq!(read_all(&mut [&mut browser], pipe), text, "{}", s.log());
    }
    // The app goes, and what it copied stays.
    drop(browser);
    let mut other = App::open(&mut s, "other");
    idle(&mut [&mut other], Duration::from_millis(800));
    let pipe = other.paste().expect("the copy went with its app");
    assert_eq!(read_all(&mut [&mut other], pipe), "third");
}

#[test]
fn no_focus_stealing() {
    let mut s = session!("");
    let mut thief = App::open(&mut s, "thief");
    let mut work = App::open(&mut s, "work");
    s.press("h");
    idle(&mut [&mut thief, &mut work], Duration::from_millis(50));
    for with_input in [false, true] {
        let token = thief.token(with_input);
        thief.activate(0, token);
        wait(&mut [&mut thief, &mut work], || s.window("thief").urgent);
        assert_eq!(s.focused(), "work");
    }
    // The app in use may hand over, like a launcher does.
    let token = work.token(true);
    thief.activate(0, token);
    wait(&mut [&mut thief, &mut work], || s.focused() == "thief");
    assert!(!s.window("thief").urgent, "looked at");
}

// Messages

#[test]
fn msg_socket_is_private() {
    let mut s = session!("");
    let path = s.dir.join(format!("jelly-{}.sock", s.display));
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let msg = |words: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jelly"));
        command.arg("msg").args(words);
        command.env("XDG_RUNTIME_DIR", &s.dir).env("WAYLAND_DISPLAY", &s.display);
        command.output().unwrap()
    };
    assert!(msg(&["workspace", "6"]).status.success());
    let wrong = msg(&["fly"]);
    assert!(!wrong.status.success() && !wrong.stderr.is_empty());
    let outputs = String::from_utf8(msg(&["outputs"]).stdout).unwrap();
    assert!(outputs.contains("\"workspace\": 6"), "{outputs}");
    assert_eq!(s.ask(&Request::Version), Reply::Version("0.1.0".into()));
}

#[test]
fn slow_reader_does_not_block() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    let mut slow = UnixStream::connect(s.dir.join(format!("jelly-{}.sock", s.display))).unwrap();
    slow.set_nonblocking(true).unwrap();
    // Asks a lot, reads nothing.
    let started = Instant::now();
    let mut dropped = false;
    while !dropped && started.elapsed() < Duration::from_secs(5) {
        match slow.write(b"\"Windows\"\n\"Windows\"\n\"Windows\"\n") {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            result => dropped = result.is_err(),
        }
        let asked = Instant::now();
        s.windows();
        assert!(asked.elapsed() < Duration::from_millis(200));
    }
    assert!(dropped, "it was cut off");
    app.window(&mut s, "two");
    // Endless lines are cut off as well.
    let mut endless = UnixStream::connect(s.dir.join(format!("jelly-{}.sock", s.display))).unwrap();
    let result = (0..1000).try_for_each(|_| endless.write_all(&[b'x'; 4096]));
    assert!(result.is_err());
    assert_eq!(s.windows().len(), 2);
}

/// As the Android emulator: its tools open before the phone they belong to,
/// and nothing says whose they are.
#[test]
fn an_emulators_tools_stand_beside_its_phone() {
    let mut s = session!("");
    let mut app = App::connect(&s);
    for (title, size) in [("tools", (54, 506)), ("phone", (400, 800))] {
        let window = app.prepare(title);
        app.toplevel(window).set_app_id("Emulator".into());
        app.set_own_size(window, size);
        if title == "tools" {
            app.toplevel(window).set_min_size(size.0, size.1);
            app.toplevel(window).set_max_size(size.0, size.1);
        }
        app.show(&mut s, window, title);
    }
    s.rest(&mut [&mut app]);
    let (tools, phone) = (s.window("tools"), s.window("phone"));
    assert_eq!((phone.role.as_str(), phone.size), ("float", [400, 800]));
    let ([x, y, ..], [left, top, w, _]) = (tools.rect.unwrap(), phone.rect.unwrap());
    assert!(x >= left + w && x < left + w + 40 && y == top, "{x} {y}, phone {left} {top} {w}");
}

// X11

fn fake_satellite(script: &str) -> (tempdir::Dir, String) {
    let dir = tempdir::Dir::new();
    let program = dir.0.join("xwayland-satellite");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", dir.0.display(), std::env::var("PATH").unwrap());
    (dir, path)
}

mod tempdir {
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        pub fn new() -> Dir {
            let name =
                format!("jelly-bin-{}-{:?}", std::process::id(), std::thread::current().id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir(&path).unwrap();
            Dir(path)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn a_crashing_x11_helper_is_given_up() {
    let (_dir, path) = fake_satellite("echo \"$1\" >> \"$HOME/starts\"; exit 1");
    let Some(mut s) = Session::start_with("", &["--x11"], &[("PATH", &path)]) else { return };
    let log = s.dir.join("log");
    wait(&mut [], || std::fs::read_to_string(&log).unwrap().contains("keeps crashing"));
    let starts = std::fs::read_to_string(s.dir.join("starts")).unwrap();
    assert_eq!(starts.lines().count(), 3);
    assert!(starts.starts_with(':'));
    App::open(&mut s, "the session goes on");
}

/// An X server can hold a display without a file to show for it.
#[test]
fn x11_takes_a_display_nobody_uses() {
    use std::os::linux::net::SocketAddrExt;
    let free = |n: &u32| {
        let path = |p: String| !std::path::Path::new(&p).exists();
        path(format!("/tmp/.X11-unix/X{n}")) && path(format!("/tmp/.X{n}-lock"))
    };
    let number = (0..100).find(free).unwrap();
    let name = format!("/tmp/.X11-unix/X{number}");
    let name = std::os::unix::net::SocketAddr::from_abstract_name(name).unwrap();
    // Fails if it really is in use, which does as well.
    let _held = std::os::unix::net::UnixListener::bind_addr(&name);
    let (_dir, path) =
        fake_satellite("echo \"$1\" > \"$HOME/part\"; mv \"$HOME/part\" \"$HOME/x\"; sleep 9");
    let Some(s) = Session::start_with("", &["--x11"], &[("PATH", &path)]) else { return };
    let chosen = s.dir.join("x");
    wait(&mut [], || chosen.exists());
    assert_ne!(std::fs::read_to_string(chosen).unwrap().trim(), format!(":{number}"));
}

#[test]
fn x11_app_opens() {
    let found = |name: &str| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
    };
    if !found("xwayland-satellite") || !found("alacritty") {
        return eprintln!("skipped: needs xwayland-satellite and alacritty");
    }
    // One that starts with the session does not come too early.
    let config = "startup = ['env -u WAYLAND_DISPLAY alacritty -T old-school']";
    let Some(mut s) = Session::start_with(config, &["--x11"], &[]) else { return };
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.title == "old-school") {
        assert!(started.elapsed() < Duration::from_secs(20), "{}", s.log());
        std::thread::sleep(Duration::from_millis(50));
    }
}

// Pictures and typing by programs

#[test]
fn the_share_chooser_sees_monitors_and_hidden_windows() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "one");
    s.act("workspace 2");
    app.prepare("two");
    app.set_color(1, [30, 200, 30]);
    app.show(&mut s, 1, "two");
    s.act("workspace 1");
    idle(&mut [&mut app], Duration::from_millis(50));
    let two = s.window("two").id;
    assert_eq!(s.ask(&Request::Thumbnails(256)), Reply::Ok);
    let dir = s.dir.join("jelly-thumbnails");
    let (monitor, window) = (dir.join("m-test-1.png"), dir.join(format!("w-{two}.png")));
    wait(&mut [&mut app], || monitor.exists() && window.exists());
    // 1600x900, as wide as asked.
    let shot = common::Picture::read(&monitor);
    assert_eq!((shot.w, shot.pixels.len()), (256, 256 * 144 * 4));
    // The window on the other workspace is drawn whole, in its own colour.
    let hidden = common::Picture::read(&window);
    assert_eq!(hidden.w, 256);
    let rows = (hidden.pixels.len() / 4 / 256) as i32;
    assert_eq!(hidden.at(128, rows / 2), [30, 200, 30]);
}

#[test]
fn sharing_without_pipewire_is_refused_at_once() {
    let mut s = session!("");
    let target = CastTarget::Monitor("test-1".into());
    match s.ask(&Request::Cast { target, cursor: true }) {
        Reply::Error(why) => assert!(why.contains("PipeWire"), "{why}"),
        reply => panic!("{reply:?}"),
    }
    assert!(s.running());
}

/// Uses the PipeWire of this machine; shares only the test's own monitor:
/// `cargo test --test session through_pipewire -- --ignored`.
#[test]
#[ignore = "needs a running PipeWire"]
fn a_monitor_is_shared_through_pipewire() {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap();
    let Some(s) = Session::start_with("", &[], &[("PIPEWIRE_RUNTIME_DIR", &runtime)]) else {
        return;
    };
    let mut link = UnixStream::connect(s.dir.join(format!("jelly-{}.sock", s.display))).unwrap();
    link.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let target = CastTarget::Monitor("test-1".into());
    let request = serde_json::to_string(&Request::Cast { target, cursor: false }).unwrap();
    link.write_all(format!("{request}\n").as_bytes()).unwrap();
    let mut line = String::new();
    BufReader::new(&link).read_line(&mut line).unwrap();
    let Ok(Reply::Cast(info)) = serde_json::from_str(&line) else { panic!("{line}") };
    assert_eq!((info.size, info.position), ([1600, 900], Some([0, 0])));
    assert_eq!(first_frame(info.node), (1600, 900));
}

/// Reads a stream like a video call would, from shared memory, until a
/// frame with something in it comes: its size.
fn first_frame(node: u32) -> (u32, u32) {
    use std::{cell::Cell, rc::Rc};

    use pipewire::{
        self as pw,
        properties::properties,
        spa::{
            param::{
                ParamType,
                format::{FormatProperties, MediaSubtype, MediaType},
                video::{VideoFormat, VideoInfoRaw},
            },
            pod::{Object, Pod, Property, Value, serialize::PodSerializer},
            utils::{
                Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes,
            },
        },
        stream::{StreamBox, StreamFlags},
    };

    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None).unwrap();
    let context = pw::context::ContextRc::new(&main, None).unwrap();
    let core = context.connect_rc(None).unwrap();
    let stream = StreamBox::new(
        &core,
        "jelly-test-viewer",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .unwrap();
    let seen = Rc::new(Cell::new((0, 0)));
    let done = Rc::new(Cell::new(false));
    let _listener = stream
        .add_local_listener_with_user_data((seen.clone(), done.clone()))
        .param_changed(|_, (seen, _), id, pod| {
            let mut info = VideoInfoRaw::new();
            if let Some(pod) = pod.filter(|_| id == ParamType::Format.as_raw())
                && info.parse(pod).is_ok()
            {
                seen.set((info.size().width, info.size().height));
            }
        })
        .process(|stream, (_, done)| {
            if let Some(mut buffer) = stream.dequeue_buffer()
                && let Some(data) = buffer.datas_mut().first_mut()
                && data.chunk().size() > 0
                && data.data().is_some_and(|bytes| bytes.iter().any(|b| *b != 0))
            {
                done.set(true);
            }
        })
        .register()
        .unwrap();
    let id = |key: FormatProperties, value: u32| Property::new(key.as_raw(), Value::Id(Id(value)));
    let formats = [VideoFormat::BGRx, VideoFormat::BGRA, VideoFormat::RGBx, VideoFormat::RGBA];
    let object = Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: vec![
            id(FormatProperties::MediaType, MediaType::Video.as_raw()),
            id(FormatProperties::MediaSubtype, MediaSubtype::Raw.as_raw()),
            Property::new(
                FormatProperties::VideoFormat.as_raw(),
                Value::Choice(pw::spa::pod::ChoiceValue::Id(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default: Id(formats[0].as_raw()),
                        alternatives: formats.iter().map(|f| Id(f.as_raw())).collect(),
                    },
                ))),
            ),
            Property::new(
                FormatProperties::VideoSize.as_raw(),
                Value::Choice(pw::spa::pod::ChoiceValue::Rectangle(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Rectangle { width: 1, height: 1 },
                        min: Rectangle { width: 1, height: 1 },
                        max: Rectangle { width: 8192, height: 8192 },
                    },
                ))),
            ),
            Property::new(
                FormatProperties::VideoFramerate.as_raw(),
                Value::Choice(pw::spa::pod::ChoiceValue::Fraction(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: Fraction { num: 0, denom: 1 },
                        min: Fraction { num: 0, denom: 1 },
                        max: Fraction { num: 1000, denom: 1 },
                    },
                ))),
            ),
        ],
    };
    let bytes = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .unwrap()
        .0
        .into_inner();
    let flags = StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS;
    let mut params = [Pod::from_bytes(&bytes).unwrap()];
    stream.connect(Direction::Input, Some(node), flags, &mut params).unwrap();
    let started = Instant::now();
    while !done.get() {
        assert!(started.elapsed() < Duration::from_secs(5), "no frame came");
        main.loop_().iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
    }
    seen.get()
}

#[test]
fn screen_is_shared() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "app");
    idle(&mut [&mut app], Duration::from_millis(400));
    let [x, y, w, h] = s.window("app").rect.unwrap();
    // Not the middle, where the lock screen has text.
    let (x, y) = (x + w / 5, y + h / 2);
    let mut call = App::connect(&s);
    let watcher = call.watch_screen();
    call.want_picture(&watcher);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(true), "the first one comes at once");
    assert_eq!(call.picture(&watcher).at(x, y), RED);

    // The next one waits until something changes.
    call.want_picture(&watcher);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, None);
    app.set_color(0, [30, 30, 200]);
    app.redraw(0);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(true));
    assert_eq!(call.picture(&watcher).at(x, y), [30, 30, 200]);

    let made = call.want_gpu_picture(&watcher);
    app.set_color(0, RED);
    app.redraw(0);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(true));
    let pixel = made.map(x as u32, y as u32, 1, 1, |map| map.buffer()[..3].to_vec()).unwrap();
    assert_eq!(pixel, [RED[2], RED[1], RED[0]]);

    // A locked screen is also locked for them.
    s.act("lock");
    idle(&mut [&mut app, &mut call], Duration::from_millis(600));
    call.want_picture(&watcher);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(true));
    assert_ne!(call.picture(&watcher).at(x, y), RED);

    // Without the monitor there is nothing more to see.
    s.monitor("test-1", None);
    call.want_picture(&watcher);
    idle(&mut [&mut app, &mut call], Duration::from_millis(200));
    assert_eq!(call.data.shot, Some(false));
    assert!(s.running());
}

#[test]
fn part_of_the_screen() {
    let home = std::env::temp_dir().join(format!("jelly-home-{}", std::process::id()));
    std::fs::create_dir_all(home.join("Pictures")).unwrap();
    let env = [("HOME", home.to_str().unwrap())];
    let Some(mut s) = Session::start_with("", &[], &env) else { return };
    let mut app = App::open(&mut s, "app");
    let heard = app.data.keys.len();
    let files = || {
        let list = std::fs::read_dir(home.join("Pictures")).unwrap();
        let png = |path: &std::path::PathBuf| path.extension().is_some_and(|e| e == "png");
        list.map(|file| file.unwrap().path()).filter(png).collect::<Vec<_>>()
    };

    // Escape gives up, and the app hears nothing of it.
    s.press("super+shift+s");
    s.press("a");
    s.press("escape");
    s.pointer(300, 300);
    idle(&mut [&mut app], Duration::from_millis(100));
    assert!(files().is_empty());
    let letters = [code("a"), code("escape")];
    assert!(!app.data.keys[heard..].iter().any(|(key, _)| letters.contains(key)));

    s.press("super+shift+s");
    s.pointer(300, 300);
    s.button(0x110, true);
    s.pointer(420, 390);
    let start = s.screenshot();
    s.pointer(500, 400);
    assert!(s.screenshot().changed(&start) > 500, "the chosen part can be seen");
    s.pointer(420, 390);
    s.button(0x110, false);
    wait(&mut [&mut app], || files().len() == 1);
    let file = std::fs::read(&files()[0]).unwrap();
    let size = |at: usize| u32::from_be_bytes(file[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (120, 90), "width and height");

    // The same picture is in the clipboard.
    idle(&mut [&mut app], Duration::from_millis(100));
    let mut pipe = app.paste_as("image/png").expect("nothing on the clipboard");
    let mut copied = vec![0; file.len()];
    std::io::Read::read_exact(&mut pipe, &mut copied).unwrap();
    assert!(copied == file);

    // Some apps read it without waiting, in small steps.
    s.press("super+shift+s");
    s.press("space");
    wait(&mut [&mut app], || files().len() == 2);
    let big = files().iter().map(|file| file.metadata().unwrap().len()).max().unwrap();
    idle(&mut [&mut app], Duration::from_millis(100));
    let pipe = app.paste_slowly("image/png").expect("nothing on the clipboard");
    idle(&mut [&mut app], Duration::from_millis(200));
    let length = std::io::copy(&mut std::io::BufReader::new(pipe), &mut std::io::sink()).unwrap();
    assert_eq!(length, big);
    assert!(big > 8192, "else this proves nothing: {big}");

    // Enter takes the window.
    s.press("super+shift+s");
    s.press("return");
    wait(&mut [&mut app], || files().len() == 3);
    std::fs::remove_dir_all(&home).unwrap();
}

/// The screenshots in the session's home, which has no pictures folder.
fn pictures(s: &Session) -> Vec<std::path::PathBuf> {
    let list = std::fs::read_dir(&s.dir).unwrap().map(|file| file.unwrap().path());
    let name = |path: &std::path::PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
    list.filter(|path| name(path).starts_with("jelly-") && name(path).ends_with(".png")).collect()
}

#[test]
fn a_part_comes_from_the_monitor_it_names() {
    let mut s = session!("");
    s.monitor("desk", Some((1600, 900)));
    let mut app = App::open(&mut s, "here");
    s.act("focus right");
    let there = app.window(&mut s, "there");
    app.set_color(there, [30, 30, 200]);
    app.redraw(there);
    idle(&mut [&mut app], Duration::from_millis(200));
    assert!(s.window("there").rect.unwrap()[0] >= 1600, "on the desk");
    let focused = s.outputs().into_iter().find(|o| o.focused).unwrap();
    assert_eq!(focused.name, "desk");

    // The tool was opened on the first monitor, then the focus moved.
    let mut shell = subscribe(&s);
    let take = |s: &mut Session, monitor: &str, part| {
        assert_eq!(s.ask(&Request::ScreenshotPart { monitor: monitor.into(), part }), Reply::Ok);
    };
    take(&mut s, "test-1", [400, 300, 100, 100]);
    wait(&mut [&mut app], || pictures(&s).len() == 1);
    // Red, dimmed as it has no focus; the focused desk's window is blue.
    let [red, green, blue] = common::Picture::read(&pictures(&s)[0]).at(50, 50);
    assert!(red > 150 && red > 2 * green.max(blue), "{:?}", [red, green, blue]);

    // A monitor that is gone, or no part at all: the shell hears, no file.
    take(&mut s, "gone", [400, 300, 100, 100]);
    assert_eq!(failed(&mut shell), "not taken: gone is gone");
    take(&mut s, "desk", [400, 300, 0, 100]);
    assert_eq!(failed(&mut shell), "not taken: the part is empty");
    idle(&mut [&mut app], Duration::from_millis(100));
    assert_eq!(pictures(&s).len(), 1);
}

/// The next screenshot that did not work out, and why.
fn failed(from: &mut BufReader<UnixStream>) -> String {
    loop {
        if let Event::PictureFailed(why) = event(from) {
            return why;
        }
    }
}

#[test]
fn a_picture_that_cannot_be_saved_is_still_copied() {
    let home = format!("/nonexistent/jelly-{}", std::process::id());
    let Some(mut s) = Session::start_with("", &[], &[("HOME", &home)]) else { return };
    let mut app = App::open(&mut s, "app");
    let mut shell = subscribe(&s);
    let part = Request::ScreenshotPart { monitor: "test-1".into(), part: [400, 300, 100, 100] };
    assert_eq!(s.ask(&part), Reply::Ok);
    let why = failed(&mut shell);
    assert!(why.starts_with("copied, but not saved: "), "{why}");
    idle(&mut [&mut app], Duration::from_millis(100));
    let mut pipe = app.paste_as("image/png").expect("nothing on the clipboard");
    let mut start = [0; 8];
    std::io::Read::read_exact(&mut pipe, &mut start).unwrap();
    assert_eq!(&start[1..4], b"PNG");
}

/// Like the one that `wtype` makes: key 1 is "ä".
const OWN_KEYMAP: &str = r#"xkb_keymap {
    xkb_keycodes "(unnamed)" { minimum = 8; maximum = 255; <K1> = 9; };
    xkb_types "(unnamed)" { include "complete" };
    xkb_compatibility "(unnamed)" { include "complete" };
    xkb_symbols "(unnamed)" { key <K1> { [ adiaeresis ] }; };
};"#;

#[test]
fn programs_can_type() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "app");
    idle(&mut [&mut app], Duration::from_millis(50));
    let mut typist = App::connect(&s);
    let (heard, keymaps) = (app.data.keys.len(), app.data.keymaps);
    let keyboard = typist.virtual_keyboard(Some(OWN_KEYMAP));
    keyboard.key(0, 1, 1);
    keyboard.key(1, 1, 0);
    idle(&mut [&mut typist, &mut app], Duration::from_millis(50));
    assert_eq!(app.data.keys[heard..], [(1, true), (1, false)]);
    assert_eq!(app.data.keymaps, keymaps + 1);
    s.press("h");
    idle(&mut [&mut typist, &mut app], Duration::from_millis(50));
    assert_eq!(app.data.keymaps, keymaps + 2, "the user has their own keys back");

    // Programs do not use our shortcuts.
    let keyboard = typist.virtual_keyboard(None);
    let close = [SUPER, 42, code("q")];
    close.iter().for_each(|key| keyboard.key(0, *key, 1));
    close.iter().rev().for_each(|key| keyboard.key(1, *key, 0));
    idle(&mut [&mut typist, &mut app], Duration::from_millis(50));
    assert!(!app.data.windows[0].close_asked);
    assert!(s.running());
}

#[test]
fn input_method_gives_keys_back() {
    let mut s = session!("");
    let mut app = App::open(&mut s, "app");
    idle(&mut [&mut app], Duration::from_millis(50));
    let mut method = App::connect(&s);
    method.read_keys();
    let keyboard = method.virtual_keyboard(None);
    let (heard, h) = (app.data.keys.len(), code("h"));
    s.press("h");
    idle(&mut [&mut method, &mut app], Duration::from_millis(50));
    assert_eq!(method.data.helped, [(h, true), (h, false)]);
    assert_eq!(app.data.keys.len(), heard);
    keyboard.key(0, h, 1);
    keyboard.key(1, h, 0);
    idle(&mut [&mut method, &mut app], Duration::from_millis(50));
    assert_eq!(method.data.helped.len(), 2, "it does not get its own keys");
    assert_eq!(app.data.keys[heard..], [(h, true), (h, false)]);
    // Shortcuts still come first.
    s.press("super+2");
    assert_eq!(s.workspace(), 2);
}

#[test]
fn the_shell_knows_where_the_master_is_down() {
    let mut s = session!("centre = true");
    let mut shell = subscribe(&s);
    let Event::State(state) = event(&mut shell) else { panic!() };
    assert!(state.monitors[0].bare, "empty: the master is in the middle");
    let _app = App::open(&mut s, "one");
    let mut last = state;
    while last.windows.is_empty() {
        let Event::State(state) = event(&mut shell) else { panic!() };
        last = state;
    }
    assert!(!last.monitors[0].bare, "a window: the master is home in the bar");
}

// The master and the launcher

/// Where the launcher shows, but neither the master nor its drops ever do.
const CONTENT: (i32, i32) = (490, 260);
/// How many more pixels a frame may change than twice the frame before:
/// more is something that pops instead of moving. Measured: the master
/// popping back changed about 40 000 at once; the ambient motion starting
/// from rest, about 2 600.
const POP: usize = 5000;

/// A bare workspace with the master in the middle, and time stepped by hand.
fn bare_with_master() -> Option<(Session, App)> {
    let mut s = Session::start_with("centre = true\nlook = 'solid'", &["--manual-time"], &[])?;
    let app = App::connect(&s);
    s.step(3000);
    Some((s, app))
}

/// The shell's launcher, opened over the master.
fn open_launcher(app: &mut App) -> usize {
    let panel = app.centred_panel(jelly_core::ipc::PANEL, (640, 400));
    idle(&mut [app], Duration::from_millis(60));
    panel
}

fn close_launcher(app: &mut App, panel: usize) {
    app.close(panel);
    idle(&mut [app], Duration::from_millis(60));
}

/// Steps `count` frames of 16 ms; how many pixels each one changed.
fn frames(s: &mut Session, count: usize) -> Vec<usize> {
    let mut last = s.screenshot();
    let mut changes = Vec::new();
    for _ in 0..count {
        s.step(16);
        let now = s.screenshot();
        changes.push(now.changed(&last));
        last = now;
    }
    eprintln!("changed per frame: {changes:?}");
    changes
}

/// No frame changes much more than the one before it.
#[track_caller]
fn without_a_pop(changes: &[usize]) {
    for (at, pair) in changes.windows(2).enumerate() {
        assert!(pair[1] <= 2 * pair[0] + POP, "frame {} pops: {changes:?}", at + 1);
    }
}

/// Long enough for the master to fall asleep.
#[track_caller]
fn comes_to_rest(s: &mut Session) {
    for _ in 0..16 {
        s.step(1000);
    }
    s.step(16);
    assert!(!s.perf().moving, "it rests");
}

#[test]
fn the_master_flows_into_the_launcher_and_back_without_a_pop() {
    let Some((mut s, mut app)) = bare_with_master() else { return };
    let panel = open_launcher(&mut app);
    frames(&mut s, 60);
    close_launcher(&mut app, panel);
    // Once the launcher's own picture has faded, only glass moves.
    without_a_pop(&frames(&mut s, 90)[8..]);
    comes_to_rest(&mut s);
}

/// Settings or Files on an empty workspace: it grows out of the master,
/// which goes up to the bar as the same glass, and closed, it goes back
/// into the island wherever it is by then. No frame jumps on the way.
#[test]
fn a_shell_window_on_an_empty_workspace_comes_out_of_the_master_and_back() {
    let Some((mut s, mut app)) = bare_with_master() else { return };
    // The shell's pill, where the island goes while the window is open.
    app.pill(&format!("{}test", jelly_core::ipc::PILL), (300, 36));
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(3000);
    let window = app.prepare("settings");
    app.toplevel(window).set_app_id("jelly-settings".into());
    app.show(&mut s, window, "settings");
    idle(&mut [&mut app], Duration::from_millis(60));
    s.step(3000);
    app.close(window);
    wait(&mut [&mut app], || s.windows().is_empty());
    idle(&mut [&mut app], Duration::from_millis(30));
    // Once its picture has faded, only glass moves back into the master.
    without_a_pop(&frames(&mut s, 120)[8..]);
    comes_to_rest(&mut s);
}

#[test]
fn a_launcher_closed_while_it_opens_flows_back_without_a_pop() {
    let Some((mut s, mut app)) = bare_with_master() else { return };
    // Not closed yet, early, and nearly open; every screenshot costs a GPU readback.
    for ms in [0, 120, 400] {
        let panel = open_launcher(&mut app);
        s.step(ms);
        close_launcher(&mut app, panel);
        eprintln!("closed after {ms} ms");
        without_a_pop(&frames(&mut s, 20)[8..]);
        comes_to_rest(&mut s);
    }
}

#[test]
fn the_launcher_opened_again_on_its_way_back_goes_on_from_there() {
    let Some((mut s, mut app)) = bare_with_master() else { return };
    let panel = open_launcher(&mut app);
    s.step(500);
    close_launcher(&mut app, panel);
    s.step(100);
    let panel = open_launcher(&mut app);
    without_a_pop(&frames(&mut s, 60)[8..]);
    close_launcher(&mut app, panel);
    without_a_pop(&frames(&mut s, 90)[8..]);
    comes_to_rest(&mut s);
}

#[test]
fn a_closed_launcher_fades_with_its_glass() {
    let Some((mut s, mut app)) = bare_with_master() else { return };
    let wall = s.screenshot().at(CONTENT.0, CONTENT.1);
    let panel = open_launcher(&mut app);
    s.step(2000);
    assert_eq!(s.screenshot().at(CONTENT.0, CONTENT.1), RED, "the launcher shows");
    close_launcher(&mut app, panel);
    s.step(30);
    let fading = s.screenshot().at(CONTENT.0, CONTENT.1);
    assert!(fading != wall, "it does not vanish before its glass: {fading:?}");
    s.step(2000);
    assert_eq!(s.screenshot().at(CONTENT.0, CONTENT.1), wall, "and then it is gone");
}

#[test]
fn a_window_opening_while_the_glass_flows_back_takes_it_to_the_bar() {
    let Some(mut off) =
        Session::start_with("centre = false\nlook = 'solid'", &["--manual-time"], &[])
    else {
        return;
    };
    off.step(3000);
    let wall = off.screenshot().at(800, 450);
    drop(off);
    let Some((mut s, mut app)) = bare_with_master() else { return };
    let panel = open_launcher(&mut app);
    s.step(500);
    close_launcher(&mut app, panel);
    s.step(80);
    let window = app.window(&mut s, "clear");
    // See-through, so whatever glass is behind it shows.
    app.frost(window, false);
    idle(&mut [&mut app], Duration::from_millis(60));
    for _ in 0..10 {
        s.step(300);
    }
    assert_eq!(s.screenshot().at(800, 450), wall, "no glass in the middle");
}

// The master hearing music

/// What the shell sends at `at` seconds of a song: a kick at 120 bpm that
/// jumps up and falls slowly, a sweep through the mids, hats on the eighths.
fn song(at: f32) -> [f32; 4] {
    let kick = (-(at % 0.5) / 0.12).exp();
    let hat = 0.6 * (-(at % 0.25) / 0.05).exp();
    let sweep = 0.5 + 0.5 * (at * std::f32::consts::TAU / 4.0).sin();
    [0.25 + 0.75 * kick, 0.2 + 0.6 * sweep, 0.2 + 0.6 * (1.0 - sweep), hat]
}

/// Plays the song from `at` for `frames` frames of 16 ms, a beat every
/// other frame, as the shell does about 30 times a second.
fn play(s: &mut Session, from: usize, frames: usize) {
    for frame in from..from + frames {
        if frame % 2 == 0 {
            assert_eq!(s.ask(&Request::Beat(song(frame as f32 * 0.016))), Reply::Ok);
        }
        s.step(16);
    }
}

#[test]
fn the_master_dances_to_music_and_rests_after() {
    let Some((mut s, _app)) = bare_with_master() else { return };
    // How much the breathing alone changes in a while.
    s.pointer(10, 800);
    let before = s.screenshot();
    s.step(400);
    let calm = s.screenshot().changed(&before);
    let before = s.screenshot();
    play(&mut s, 0, 25);
    let loud = s.screenshot().changed(&before);
    // Kicks push half as hard since blob-alive 26cfb66: twice, not three times.
    assert!(loud > 2 * calm + 2000, "the music shows: {loud} pixels against {calm}");
    comes_to_rest(&mut s);
}

/// The frame time on the GPU with the master idle and with it dancing:
/// `cargo test --test session blob_costs -- --ignored --nocapture`.
#[test]
#[ignore = "measures, prints"]
fn blob_costs() {
    for loud in [false, true] {
        let config = "centre = true\nlook = 'liquid'";
        let Some(mut s) = Session::start_with(config, &["--manual-time"], &[]) else { return };
        let mut app = App::connect(&s);
        s.step(3000);
        for frame in 0..300 {
            if loud {
                play(&mut s, frame, 1);
            } else {
                s.pointer(10 + frame as i32 % 2, 800);
                s.step(16);
            }
            let drawn = s.perf().frames;
            wait(&mut [&mut app], || s.perf().frames > drawn);
        }
        let perf = s.perf();
        eprintln!(
            "blob {}: gpu p50 {:.3} ms p95 {:.3} ms, cpu p50 {:.3} ms ({} frames)",
            if loud { "dancing" } else { "idle" },
            perf.gpu_ms_p50,
            perf.gpu_ms_p95,
            perf.cpu_ms_p50,
            perf.frames
        );
    }
}

/// A contact sheet of the master over four seconds of the song and a
/// second of silence after, to look at by eye:
/// `cargo test --test session blob_sheet -- --ignored`, then open
/// `blob-sheet.png` in the temporary folder (`/tmp/jelly-blob` on Linux).
#[test]
#[ignore = "draws a picture to look at"]
fn blob_sheet() {
    let config = "centre = true\nlook = 'liquid'";
    let Some(mut s) = Session::start_with(config, &["--manual-time"], &[]) else { return };
    s.step(3000);
    let (cols, rows, cell, crop) = (8usize, 7usize, 320usize, 640usize);
    let mut sheet = vec![0u8; cols * cell * rows * cell * 4];
    for i in 0..cols * rows {
        // A picture every 96 ms: 42 of the song, then silence.
        if i < 42 {
            play(&mut s, i * 6, 6);
        } else {
            s.step(96);
        }
        let shot = s.screenshot();
        let h = shot.pixels.len() / 4 / shot.w as usize;
        let (x0, y0) = ((shot.w as usize - crop) / 2, (h - crop) / 2);
        let (cx, cy) = (i % cols * cell, i / cols * cell);
        for y in 0..cell {
            for x in 0..cell {
                let from = ((y0 + y * 2) * shot.w as usize + x0 + x * 2) * 4;
                let to = ((cy + y) * cols * cell + cx + x) * 4;
                sheet[to..to + 4].copy_from_slice(&shot.pixels[from..from + 4]);
            }
        }
    }
    let dir = std::env::temp_dir().join("jelly-blob");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("blob-sheet.png");
    let file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let mut encoder = png::Encoder::new(file, (cols * cell) as u32, (rows * cell) as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&sheet).unwrap();
    eprintln!("contact sheet: {}", path.display());
}

// Deskflow, by libei

/// Talks libei like Deskflow: binds the keyboard and pointer and passes on
/// what it hears, from a thread of its own.
fn libei(s: &Session, capture: bool) -> (ei::Context, std::sync::mpsc::Receiver<EiEvent>) {
    let kind = if capture { "capture" } else { "control" };
    let path = s.dir.join(format!("jelly-{}.{kind}.eis", s.display));
    let context = ei::Context::new(UnixStream::connect(path).unwrap()).unwrap();
    let (tell, heard) = std::sync::mpsc::channel();
    let ours = context.clone();
    std::thread::spawn(move || {
        let role = if capture {
            ei::handshake::ContextType::Receiver
        } else {
            ei::handshake::ContextType::Sender
        };
        let (_connection, events) = context.handshake_blocking("deskflow", role).unwrap();
        for event in events {
            let Ok(event) = event else { return };
            if let EiEvent::SeatAdded(added) = &event {
                added
                    .seat
                    .bind_capabilities(DeviceCapability::Pointer | DeviceCapability::Keyboard);
                let _ = context.flush();
            }
            if tell.send(event).is_err() {
                return;
            }
        }
    });
    (ours, heard)
}

fn heard(from: &std::sync::mpsc::Receiver<EiEvent>, what: impl Fn(&EiEvent) -> bool) -> EiEvent {
    loop {
        let event = from.recv_timeout(Duration::from_secs(5)).expect("libei went quiet");
        if what(&event) {
            return event;
        }
    }
}

fn capture_told(from: &mut BufReader<UnixStream>) -> Option<Captured> {
    loop {
        if let Event::Capture(captured) = event(from) {
            return captured;
        }
    }
}

#[test]
fn deskflow_takes_the_input_past_a_barrier_and_gives_it_back() {
    let mut s = session!("");
    let mut shell = subscribe(&s);
    let (_context, taker) = libei(&s, true);
    heard(&taker, |e| matches!(e, EiEvent::DeviceResumed(_)));
    // The right edge of the 1600 by 900 monitor.
    let barrier = Barrier { id: 7, line: [1600, 0, 1600, 899] };
    assert_eq!(s.ask(&Request::Capture(vec![barrier])), Reply::Ok);
    s.pointer(1590, 450);
    s.pointer(1620, 450);
    let captured = capture_told(&mut shell).expect("captured");
    assert_eq!((captured.barrier, captured.at), (7, [1600.0, 450.0]));
    let EiEvent::DeviceStartEmulating(start) =
        heard(&taker, |e| matches!(e, EiEvent::DeviceStartEmulating(_)))
    else {
        unreachable!()
    };
    assert_eq!(start.sequence, captured.activation);
    assert_eq!(s.ask(&Request::CaptureRelease(Some([800.0, 450.0]))), Reply::Ok);
    assert_eq!(capture_told(&mut shell), None);
    heard(&taker, |e| matches!(e, EiEvent::DeviceStopEmulating(_)));
    // No barriers, no capture.
    assert_eq!(s.ask(&Request::Capture(Vec::new())), Reply::Ok);
    s.pointer(1590, 450);
    s.pointer(1620, 450);
    s.step(50);
    assert_eq!(s.log().matches("input is captured").count(), 1);
}

#[test]
fn a_key_held_for_deskflow_repeats() {
    let mut s = session!("[keyboard]\nrepeat_delay = 100\nrepeat_rate = 50");
    let mut shell = subscribe(&s);
    let (_context, taker) = libei(&s, true);
    heard(&taker, |e| matches!(e, EiEvent::DeviceResumed(_)));
    let barrier = Barrier { id: 1, line: [1600, 0, 1600, 899] };
    assert_eq!(s.ask(&Request::Capture(vec![barrier])), Reply::Ok);
    s.pointer(1590, 450);
    s.pointer(1620, 450);
    capture_told(&mut shell).expect("captured");
    s.key(code("a"), true);
    std::thread::sleep(Duration::from_millis(400));
    s.key(code("a"), false);
    let press = ei::keyboard::KeyState::Press;
    let mut presses = 0;
    loop {
        let EiEvent::KeyboardKey(key) = heard(&taker, |e| matches!(e, EiEvent::KeyboardKey(_)))
        else {
            unreachable!()
        };
        assert_eq!(key.key, code("a"));
        if key.state != press {
            break;
        }
        presses += 1;
    }
    assert!(presses >= 5, "a held key repeats: {presses} presses");
}

#[test]
fn deskflow_controls_the_desktop() {
    let mut s = session!("");
    let (context, sender) = libei(&s, false);
    let EiEvent::DeviceResumed(resumed) = heard(
        &sender,
        |e| matches!(e, EiEvent::DeviceResumed(r) if r.device.interface::<ei::Keyboard>().is_some()),
    ) else {
        unreachable!()
    };
    let (device, serial) = (resumed.device.device().clone(), resumed.serial);
    let keys = resumed.device.interface::<ei::Keyboard>().unwrap();
    device.start_emulating(serial, 1);
    for (key, state) in [
        (SUPER, ei::keyboard::KeyState::Press),
        (code("2"), ei::keyboard::KeyState::Press),
        (code("2"), ei::keyboard::KeyState::Released),
        (SUPER, ei::keyboard::KeyState::Released),
    ] {
        keys.key(key, state);
        device.frame(serial, 1);
    }
    device.stop_emulating(serial);
    context.flush().unwrap();
    let started = Instant::now();
    while s.workspace() != 2 {
        assert!(started.elapsed() < Duration::from_secs(5), "Super+2 through libei did nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Pictures of the launcher, its sister panels and the dialogs in both
/// tones, for a person to look at, not a check: with Files open, so each
/// hangs under the pill it grows out of. Written to `JELLY_PANELS_OUT`, or
/// `/tmp/jelly-panels`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_the_panels -- --ignored`
#[test]
#[ignore]
fn pictures_of_the_panels() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var_os("JELLY_PANELS_OUT").unwrap_or("/tmp/jelly-panels".into());
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let wall = std::env::temp_dir().join(format!("jelly-panels-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| {
        let (fx, fy) = (x as f32 / 1600.0, y as f32 / 900.0);
        let base = [60.0 + 160.0 * fx, 90.0 + 120.0 * fy, 200.0 - 120.0 * fx * fy];
        let stripe = ((x + 2 * y) / 70) % 5;
        let lift = [0.55, 1.0, 1.35, 0.8, 1.6][stripe as usize];
        image::Rgb(base.map(|v| (v * lift).clamp(0.0, 255.0) as u8))
    };
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    for tone in ["dark", "light"] {
        let conf = std::env::temp_dir().join(format!("jelly-panels-bus-{}", std::process::id()));
        std::fs::write(&conf, BUS).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        let address = bus.as_mut().and_then(|bus| {
            let mut line = String::new();
            BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
            Some(line.trim().to_string())
        });
        let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
        let xdg =
            std::env::temp_dir().join(format!("jelly-panels-xdg-{tone}-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
            ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
            ("XDG_STATE_HOME", xdg.to_str().unwrap()),
            // The password dialog comes this many seconds in.
            ("JELLY_TEST_ASK", "7"),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let started = Instant::now();
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        let shoot = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(900));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        let has = |s: &mut Session, app: &str| s.windows().iter().any(|w| w.app_id == app);
        // Before any window, once the shell is up.
        std::thread::sleep(Duration::from_secs(3));
        s.act("launcher");
        shoot(&mut s, "launcher-first");
        s.press("escape");
        s.act("files");
        while !has(&mut s, "jelly-files") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_secs(10).saturating_sub(started.elapsed()));
        shoot(&mut s, "password");
        s.press("escape");
        // The screen chooser, then a question: six seconds apart.
        std::thread::sleep(Duration::from_secs(15).saturating_sub(started.elapsed()));
        shoot(&mut s, "share");
        s.press("right");
        shoot(&mut s, "share-chosen");
        s.press("escape");
        std::thread::sleep(Duration::from_secs(21).saturating_sub(started.elapsed()));
        shoot(&mut s, "capture");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(400));
        // Something copied, for the clipboard to show.
        let mut notes = App::open(&mut s, "notes");
        s.press("h");
        idle(&mut [&mut notes], Duration::from_millis(50));
        notes.copy("Lunch at noon? The usual place.\nBring the slides from Tuesday.");
        idle(&mut [&mut notes], Duration::from_secs(1));
        notes.copy("https://example.org/jelly");
        idle(&mut [&mut notes], Duration::from_secs(1));
        s.act("clipboard");
        idle(&mut [&mut notes], Duration::from_millis(300));
        shoot(&mut s, "clipboard-copies");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(400));
        s.act("launcher");
        shoot(&mut s, "launcher");
        s.press("t");
        s.press("e");
        shoot(&mut s, "launcher-typed");
        // Nothing like it: it offers to run it as a command.
        for key in ["backspace", "backspace", "x", "q", "z", "j"] {
            s.press(key);
        }
        shoot(&mut s, "launcher-run");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(400));
        for panel in ["clipboard", "emoji"] {
            s.act(panel);
            shoot(&mut s, panel);
            s.press("escape");
            std::thread::sleep(Duration::from_millis(400));
        }
        s.act("emoji");
        for key in ["h", "e", "a", "r", "t", "right", "right", "down"] {
            s.press(key);
        }
        shoot(&mut s, "emoji-heart");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(400));
        let portal = |iface: &str, args: &[&str]| {
            Command::new("busctl")
                .arg(format!("--address={address}"))
                .args(["--timeout=20", "call", "org.freedesktop.impl.portal.desktop.jelly"])
                .args(["/org/freedesktop/portal/desktop", iface])
                .args(args)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()
        };
        let mut ask = |what: &str, iface: &str, args: &[&str], key: &str| {
            let asking = portal(&format!("org.freedesktop.impl.portal.{iface}"), args);
            shoot(&mut s, what);
            s.press(key);
            let _ = asking.and_then(|c| c.wait_with_output().ok());
            std::thread::sleep(Duration::from_millis(400));
        };
        let open_with: Vec<&str> =
            ["ChooseApplication", "ossasa{sv}", "/r/1", "org.example.Mail", ""]
                .into_iter()
                .chain(["3", "jelly-files", "Alacritty", "org.example.NotInstalled"])
                .chain(["1", "filename", "s", "Quarterly report.txt"])
                .collect();
        ask("open-with", "AppChooser", &open_with, "escape");
        let none = ["ChooseApplication", "ossasa{sv}", "/r/1", "org.example.Mail", "", "0", "0"];
        ask("open-with-none", "AppChooser", &none, "escape");
        let camera = [
            "AccessDialog",
            "osssssa{sv}",
            "/r/1",
            "org.example.Cheese",
            "",
            "Allow Cheese to use the camera?",
            "Cheese wants to access the camera",
            "Camera access can be changed at any time from the privacy settings.",
            "0",
        ];
        ask("access", "Access", &camera, "escape");
        let reason = "Allows your name to be included with recipes you share with your friends.";
        let args = ["GetUserInformation", "ossa{sv}", "/r/1", "org.example.Recipes", ""];
        let args: Vec<_> = args.into_iter().chain(["1", "reason", "s", reason]).collect();
        ask("account", "Account", &args, "escape");
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(notes);
        drop(s);
        if let Some(mut bus) = bus {
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

/// Files' preview of a folder of phone screenshots, taller than their
/// squares: each keeps to its own. Its ⋯, the toolbar's and Open are one
/// glass, and a menu leaves its button as it was. Needs `JELLY_TEST_SHELL`;
/// `dev/check glass`.
#[test]
fn files_tall_pictures_keep_to_their_squares_and_its_buttons_are_one_glass() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let own = std::env::temp_dir().join(format!("jelly-files-tall-{}", std::process::id()));
    std::fs::create_dir_all(&own).unwrap();
    let xdg = own.to_str().unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("XDG_CACHE_HOME", xdg),
        ("XDG_DATA_HOME", xdg),
        ("XDG_STATE_HOME", xdg),
    ];
    let Some(mut s) = Session::start_with("look = 'liquid'", &[], &env) else { return };
    // The one folder there is, chosen by the first arrow.
    let shots = s.dir.join("Shots");
    std::fs::create_dir_all(&shots).unwrap();
    for at in 0..12 {
        let tall = image::RgbImage::from_pixel(90, 200, image::Rgb([255, 0, 255]));
        tall.save(shots.join(format!("IMG_{at}.png"))).unwrap();
    }
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.app_id == "jelly-files") {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
        s.act("files");
        std::thread::sleep(Duration::from_millis(600));
    }
    std::thread::sleep(Duration::from_millis(600));
    s.press("right");
    s.press("ctrl+i");
    s.pointer(5, 890);
    std::thread::sleep(Duration::from_millis(2500));
    let rest = s.screenshot();
    let _ = std::fs::remove_dir_all(&own);
    let window = s.windows().into_iter().find(|w| w.app_id == "jelly-files").unwrap();
    assert_eq!(window.rect, Some([250, 130, 1100, 680]), "where the places below are");
    // Down the left of the first square: the picture, then nothing of it on
    // its name and up to the square under it.
    let pink = |y: i32| rest.at(1070, y)[0] > 200 && rest.at(1070, y)[1] < 60;
    assert!((230..275).all(pink), "it fills its square");
    assert!(!(282..309).any(pink), "and ends with it");
    // The toolbar's ⋯, the preview's, and Open: the lens's light on the edge
    // at the foot, brighter than the face over it.
    let more = (1253, 685);
    for (name, (x, y)) in [("toolbar", (1298, 174)), ("preview", more), ("open", (1109, 685))] {
        let light = |y: i32| rest.at(x, y).iter().map(|v| i32::from(*v)).sum::<i32>() / 3;
        let edge = (y + 16..y + 22).map(light).max().unwrap();
        assert!(edge > light(y + 12) + 15, "{name}: {edge} over {}", light(y + 12));
    }
    // Its menu comes and goes, and the button is as it was.
    s.pointer(more.0, more.1);
    std::thread::sleep(Duration::from_millis(300));
    s.button(LEFT, true);
    s.button(LEFT, false);
    std::thread::sleep(Duration::from_millis(900));
    let off = |a: &common::Picture| {
        let spots = (-26..26).flat_map(|dy| (-26..26).map(move |dx| (more.0 + dx, more.1 + dy)));
        let worst = |(x, y)| a.at(x, y).iter().zip(rest.at(x, y)).map(|(a, b)| a.abs_diff(b)).max();
        spots.filter_map(worst).max().unwrap()
    };
    assert!(off(&s.screenshot()) > 20, "its menu came out of it");
    s.press("escape");
    std::thread::sleep(Duration::from_millis(300));
    s.pointer(5, 890);
    std::thread::sleep(Duration::from_millis(1200));
    let left = off(&s.screenshot());
    assert!(left <= 12, "the button is not as it was: {left}");
}

/// What Files shows only for a while: a few tabs, and a job under way. An
/// archiver that never gets on holds the job half done.
#[test]
#[ignore]
fn pictures_of_files_at_work() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else { return };
    let out = std::env::var("JELLY_FILES_OUT").unwrap_or("/tmp/jelly-files-pics".into());
    std::fs::create_dir_all(&out).unwrap();
    let tone = std::env::var("JELLY_PICS_TONE").unwrap_or("dark".into());
    let own = std::env::temp_dir().join(format!("jelly-files-work-{tone}-{}", std::process::id()));
    std::fs::create_dir_all(&own).unwrap();
    let wall = own.join("wall.png");
    let paint = |x: u32, y: u32| image::Rgb([(x / 9) as u8, (y / 6) as u8, 150]);
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    let tar = own.join("bsdtar");
    std::fs::write(&tar, "#!/bin/sh\necho 'a notes-1.txt' >&2\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&tar, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", own.display(), std::env::var("PATH").unwrap_or_default());
    let xdg = own.to_str().unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
        ("PATH", path.as_str()),
        ("XDG_CACHE_HOME", xdg),
        ("XDG_DATA_HOME", xdg),
        ("XDG_STATE_HOME", xdg),
    ];
    let config = format!("look = 'liquid'\ntone = '{tone}'\nwallpaper = '{}'", wall.display());
    let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
    for name in ["Documents", "Downloads", "Pictures"] {
        std::fs::create_dir_all(s.dir.join(name)).unwrap();
        for at in 0..30 {
            std::fs::write(s.dir.join(name).join(format!("notes-{at}.txt")), "a\nb").unwrap();
        }
    }
    let shoot = |s: &mut Session, what: &str| {
        std::thread::sleep(Duration::from_millis(900));
        s.screenshot();
        let to = std::path::Path::new(&out).join(format!("{tone}-work-{what}.png"));
        std::fs::copy(s.dir.join("shot.png"), to).unwrap();
    };
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.app_id == "jelly-files") {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
        s.act("files");
        std::thread::sleep(Duration::from_millis(600));
    }
    std::thread::sleep(Duration::from_millis(600));
    for key in ["shift+d", "o", "w", "return"] {
        s.press(key);
    }
    s.press("ctrl+t");
    shoot(&mut s, "tabs");
    // Over the tab that is not chosen: how it lights, and its close button.
    s.pointer(650, 215);
    s.pointer(652, 215);
    shoot(&mut s, "tabs-over");
    s.press("ctrl+t");
    s.press("ctrl+t");
    shoot(&mut s, "tabs-many");
    for _ in 0..3 {
        s.press("ctrl+w");
    }
    // The folder is read again as its tab comes back, and a key is the
    // menu's only once it is up.
    std::thread::sleep(Duration::from_millis(600));
    s.press("ctrl+a");
    s.press("shift+f10");
    std::thread::sleep(Duration::from_millis(1200));
    for key in ["up", "up", "up"] {
        s.press(key);
    }
    shoot(&mut s, "menu");
    s.press("return");
    shoot(&mut s, "job");
    drop(s);
    let _ = std::fs::remove_dir_all(own);
}

/// Pictures of Files in both tones, for a person to look at: a folder of
/// downloads in date groups, by name, as a list, an empty folder and a
/// search that found nothing, saved to `/tmp/jelly-files-pics/`. Needs a
/// built `jelly-shell` in `JELLY_TEST_SHELL`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_files -- --ignored`
#[test]
#[ignore]
fn pictures_of_files() {
    use std::time::SystemTime;
    /// Where the sidebar's Trash is, with the places a new home has.
    const TRASH: (i32, i32) = (340, 355);
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var_os("JELLY_FILES_OUT").unwrap_or("/tmp/jelly-files-pics".into());
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let days = |n: u64| SystemTime::now() - Duration::from_secs(n * 86_400 + 60);
    let touch = |path: &std::path::Path, n: u64| {
        let file = std::fs::File::open(path).unwrap();
        file.set_modified(days(n)).unwrap();
    };
    // One tone alone, to take both at once.
    let only = std::env::var("JELLY_PICS_TONE").ok();
    let wanted = |tone: &&str| only.as_deref().is_none_or(|only| only == *tone);
    for tone in ["light", "dark"].into_iter().filter(wanted) {
        // A soft wallpaper, as the mockups have: light sky or a deep blue.
        let wall =
            std::env::temp_dir().join(format!("jelly-files-{tone}-{}.png", std::process::id()));
        let paint = |x: u32, y: u32| {
            let (fx, fy) = (x as f32 / 1600.0, y as f32 / 900.0);
            let rgb = match tone {
                "light" => [170.0 + 60.0 * fx, 195.0 + 30.0 * fy, 225.0 - 40.0 * fx * fy],
                _ => [20.0 + 40.0 * fx, 30.0 + 30.0 * fy, 60.0 + 50.0 * (1.0 - fx)],
            };
            image::Rgb(rgb.map(|v| v as u8))
        };
        image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
        // A bus of its own, for the file chooser's portal; nothing of the
        // live session hears it.
        let conf =
            std::env::temp_dir().join(format!("jelly-files-bus-{}.conf", std::process::id()));
        std::fs::write(&conf, BUS).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        let address = bus.as_mut().and_then(|bus| {
            let mut line = String::new();
            BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
            Some(line.trim().to_string())
        });
        let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
        let xdg =
            std::env::temp_dir().join(format!("jelly-files-xdg-{tone}-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let xdg = xdg.to_str().unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
            ("XDG_CACHE_HOME", xdg),
            ("XDG_DATA_HOME", xdg),
            ("XDG_STATE_HOME", xdg),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        // A week of downloads.
        let down = s.dir.join("Downloads");
        let folders = [("geist-font", 6, 0), ("PulseBoard", 12, 0), ("Wallpapers", 24, 1)];
        let folders = folders.into_iter().chain([("Receipts", 48, 3), ("Empty", 0, 9)]);
        let mut made = Vec::new();
        for (name, holds, age) in folders {
            let dir = down.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for at in 0..holds {
                std::fs::write(dir.join(format!("{at}.txt")), "x").unwrap();
            }
            made.push((dir, age));
        }
        let files = [
            ("Invoice-0412.pdf", 218_000, 0),
            ("budget.xlsx", 44_000, 1),
            ("jelly-0.9.zip", 12_000_000, 1),
            ("notes.txt", 2_000, 3),
            ("A very long name for a report that never seems to end, final (2).docx", 90_000, 9),
            ("song.flac", 31_000_000, 9),
        ];
        for (name, size, age) in files {
            let path = down.join(name);
            std::fs::File::create(&path).unwrap().set_len(size).unwrap();
            made.push((path, age));
        }
        let lake = |x: u32, y: u32| {
            let (fx, fy) = (x as f32 / 600.0, y as f32 / 400.0);
            let water = fy > 0.55;
            let rgb = if water {
                [60.0, 110.0 + 40.0 * fx, 140.0]
            } else {
                [150.0 + 80.0 * fy, 190.0, 230.0]
            };
            image::Rgb(rgb.map(|v: f32| v as u8))
        };
        image::RgbImage::from_fn(600, 400, lake).save(down.join("lake.png")).unwrap();
        made.push((down.join("lake.png"), 1));
        // Pictures in a folder, newer than what else it holds, and code.
        let walls = down.join("Wallpapers");
        for (at, [r, g, b]) in [[240, 150, 90], [90, 160, 110], [120, 100, 200]].iter().enumerate()
        {
            let hills = |x: u32, y: u32| {
                let ridge = 200.0 + 60.0 * (x as f32 / 90.0 + at as f32).sin();
                let near = y as f32 > ridge;
                image::Rgb(if near { [*r, *g, *b] } else { [200, 215, 235] })
            };
            let path = walls.join(format!("hills-{at}.png"));
            image::RgbImage::from_fn(480, 320, hills).save(&path).unwrap();
        }
        let code = "//! Says hello.\n\nuse std::env;\n\n/// The name given, else the world.\nfn name() -> String {\n    env::args().nth(1).unwrap_or_else(|| \"world\".to_string())\n}\n\nfn main() {\n    println!(\"hello, {}\", name());\n}\n";
        std::fs::write(down.join("main.rs"), code).unwrap();
        made.push((down.join("main.rs"), 3));
        // The places everyone has, to be seen at home.
        for name in ["Desktop", "Documents", "Music", "Pictures", "Videos", "Projects"] {
            std::fs::create_dir_all(s.dir.join(name)).unwrap();
        }
        std::fs::copy(down.join("lake.png"), s.dir.join("Pictures/lake.png")).unwrap();
        std::fs::write(s.dir.join("Documents/a.txt"), "a").unwrap();
        for (path, age) in &made {
            touch(path, *age);
        }
        touch(&down, 0);
        let config_dir = s.dir.join(".config/jelly");
        let prefs = |view: &str, sort: &str| {
            let dir = &config_dir;
            std::fs::create_dir_all(dir).unwrap();
            let painted = [("PulseBoard", "Rose"), ("geist-font", "Mint")]
                .map(|(name, colour)| format!("'{}' = '{colour}'\n", down.join(name).display()))
                .concat();
            let words = format!("view = '{view}'\nsort = '{sort}'\n[colours]\n{painted}");
            std::fs::write(dir.join("files.toml"), words).unwrap();
        };
        let has = |s: &mut Session, app: &str| s.windows().iter().any(|w| w.app_id == app);
        let shoot = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(900));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        // At once: a drag held on a folder opens it.
        let snap = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(150));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        // Opens Files afresh in Downloads, typed ahead to and opened.
        let open = |s: &mut Session| {
            let started = Instant::now();
            while !has(s, "jelly-files") {
                assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
                s.act("files");
                std::thread::sleep(Duration::from_millis(600));
            }
            std::thread::sleep(Duration::from_millis(600));
            for key in ["shift+d", "o", "w"] {
                s.press(key);
            }
            s.press("return");
        };
        let close = |s: &mut Session| {
            s.act("close");
            let started = Instant::now();
            while has(s, "jelly-files") {
                assert!(started.elapsed() < Duration::from_secs(10), "Files stays\n{}", s.log());
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        for (view, sort, what) in
            [("grid", "date", "date"), ("grid", "name", "name"), ("list", "date", "list")]
        {
            prefs(view, sort);
            open(&mut s);
            shoot(&mut s, &format!("files-{what}"));
            if what == "date" {
                // Down past the window's foot: the grid follows the keys.
                for _ in 0..3 {
                    s.press("down");
                }
                shoot(&mut s, "files-date-down");
            }
            if what == "name" {
                // Dragged over a folder, then over the sidebar's Trash, and let
                // go where it was.
                s.pointer(598, 625);
                s.button(LEFT, true);
                for (at, what) in [((1078, 275), "drag"), (TRASH, "drag-trash")] {
                    for by in [8, 4, 0] {
                        s.pointer(at.0 - by, at.1);
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    let name = format!("files-{what}");
                    match what {
                        "drag" => snap(&mut s, &name),
                        _ => shoot(&mut s, &name),
                    }
                }
                s.pointer(1000, 700);
                s.pointer(1002, 700);
                s.button(LEFT, false);
                // An item chosen with the pointer, and the toolbar's "…".
                for (x, y) in [(758, 290), (1298, 174)] {
                    s.pointer(x, y);
                    std::thread::sleep(Duration::from_millis(100));
                    s.button(LEFT, true);
                    s.button(LEFT, false);
                    std::thread::sleep(Duration::from_millis(200));
                }
                shoot(&mut s, "files-more");
                s.press("escape");
                // The menu goes first: a key sent with it is still its own.
                std::thread::sleep(Duration::from_millis(150));
                s.press("ctrl+i");
                shoot(&mut s, "files-preview");
                s.press("ctrl+i");
                // Every overlay and view the keys reach.
                for (keys, what) in
                    [("space", "look"), ("alt+return", "props"), ("shift+/", "keys")]
                {
                    s.press(keys);
                    shoot(&mut s, &format!("files-{what}"));
                    s.press("escape");
                }
                // What the keys do to a file: its menu, a new name, several
                // chosen one by one, the ring on a control, and gone.
                let pause = || std::thread::sleep(Duration::from_millis(200));
                s.press("shift+f10");
                shoot(&mut s, "files-menu");
                s.press("escape");
                pause();
                s.press("f2");
                shoot(&mut s, "files-rename");
                s.press("escape");
                for key in ["ctrl+left", "ctrl+left", "ctrl+space"] {
                    s.press(key);
                }
                shoot(&mut s, "files-chosen");
                s.press("shift+tab");
                shoot(&mut s, "files-ring");
                s.press("escape");
                s.press("delete");
                shoot(&mut s, "files-deleted");
                // The first move after a menu only ends its grab.
                s.pointer(TRASH.0 + 1, TRASH.1);
                s.pointer(TRASH.0, TRASH.1);
                pause();
                s.button(LEFT, true);
                s.button(LEFT, false);
                shoot(&mut s, "files-trash");
                s.press("alt+left");
                s.press("ctrl+z");
                pause();
                s.press("ctrl+l");
                shoot(&mut s, "files-path");
                s.press("escape");
                s.press("ctrl+t");
                s.press("ctrl+3");
                shoot(&mut s, "files-columns");
                s.press("ctrl+w");
                s.press("ctrl+1");
            }
            if what == "list" {
                // Nothing found, then an empty folder.
                s.press("ctrl+f");
                for key in ["z", "q", "x"] {
                    s.press(key);
                }
                shoot(&mut s, "files-nothing");
                s.press("escape");
                std::thread::sleep(Duration::from_millis(400));
                for key in ["shift+e", "m", "p"] {
                    s.press(key);
                }
                std::thread::sleep(Duration::from_millis(200));
                s.press("return");
                shoot(&mut s, "files-empty");
            }
            close(&mut s);
        }
        // A search narrowed by its chips, to nothing, and rename of many.
        prefs("grid", "name");
        open(&mut s);
        std::thread::sleep(Duration::from_millis(600));
        for key in ["ctrl+f", "a", "return"] {
            s.press(key);
        }
        shoot(&mut s, "find-chips");
        // Tab goes to the chips: two on is Pictures, six more is Today.
        for key in ["tab", "right", "right", "return"] {
            s.press(key);
        }
        shoot(&mut s, "find-pictures");
        for key in ["right", "right", "right", "right", "right", "right", "return"] {
            s.press(key);
        }
        shoot(&mut s, "find-hidden");
        for key in ["escape", "escape"] {
            s.press(key);
        }
        std::thread::sleep(Duration::from_millis(600));
        for key in ["ctrl+a", "f2"] {
            s.press(key);
        }
        shoot(&mut s, "rename-many");
        let typed = |s: &mut Session, keys: &[&str]| keys.iter().for_each(|key| s.press(key));
        typed(&mut s, &["shift+e", "m", "p", "t", "y", "tab"]);
        typed(&mut s, &["shift+r", "e", "c", "e", "i", "p", "t", "s"]);
        shoot(&mut s, "rename-clash");
        // Round to how, two on to numbers, then the name.
        typed(&mut s, &["shift+tab", "shift+tab", "right", "right", "tab"]);
        typed(&mut s, &["shift+t", "r", "i", "p"]);
        shoot(&mut s, "rename-number");
        s.press("return");
        shoot(&mut s, "rename-done");
        s.press("ctrl+z");
        shoot(&mut s, "rename-undone");
        s.press("escape");
        close(&mut s);
        // A file held over a folder: it says it is about to open, and does.
        prefs("grid", "name");
        open(&mut s);
        std::thread::sleep(Duration::from_millis(900));
        s.pointer(598, 625);
        s.button(LEFT, true);
        for by in [8, 4, 0] {
            s.pointer(1078 - by, 275);
            std::thread::sleep(Duration::from_millis(60));
        }
        snap(&mut s, "spring-arming");
        std::thread::sleep(Duration::from_millis(900));
        shoot(&mut s, "spring-open");
        s.button(LEFT, false);
        std::thread::sleep(Duration::from_millis(300));
        s.press("ctrl+z");
        close(&mut s);
        // What the preview and Quick Look make of each sort of thing.
        prefs("grid", "name");
        open(&mut s);
        let find = |s: &mut Session, keys: &[&str]| {
            std::thread::sleep(Duration::from_millis(1500));
            for key in keys {
                s.press(key);
            }
        };
        shoot(&mut s, "look-opened");
        find(&mut s, &["shift+w", "a"]);
        shoot(&mut s, "look-keys");
        s.press("ctrl+i");
        shoot(&mut s, "look-preview-folder");
        for (keys, what) in [
            (&["shift+r", "e"][..], "many"),
            (&["shift+l", "a"][..], "picture"),
            (&["m", "a"][..], "code"),
            (&["s", "o"][..], "song"),
        ] {
            find(&mut s, keys);
            shoot(&mut s, &format!("look-preview-{what}"));
            if what != "song" {
                // Sooner, a space is a letter of the name being typed.
                std::thread::sleep(Duration::from_millis(1500));
                s.press("space");
                shoot(&mut s, &format!("look-quick-{what}"));
                s.press("escape");
            }
        }
        // Several chosen, then the menu of a folder's colour.
        find(&mut s, &["shift+w", "a"]);
        s.press("shift+down");
        shoot(&mut s, "look-several");
        s.press("escape");
        s.press("ctrl+i");
        s.press("ctrl+a");
        shoot(&mut s, "look-all");
        s.press("escape");
        find(&mut s, &["shift+w", "a"]);
        // Off where the menu opens: a line under it would take the keys' start.
        s.pointer(1500, 500);
        s.press("shift+f10");
        shoot(&mut s, "look-menu");
        for key in ["up", "up", "up", "right"] {
            std::thread::sleep(Duration::from_millis(200));
            s.press(key);
        }
        shoot(&mut s, "look-menu-colour");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(200));
        s.press("escape");
        std::thread::sleep(Duration::from_millis(200));
        s.press("backspace");
        shoot(&mut s, "look-home");
        close(&mut s);
        // The file chooser, asked as an app would: saving, then opening.
        let choosers = [
            ("save", vec!["SaveFile", "osssa{sv}", "/r/1", "org.example.Mail", "", "Save report"]),
            ("open", vec!["OpenFile", "osssa{sv}", "/r/2", "org.example.Mail", "", "Attach"]),
        ];
        for (what, mut args) in choosers {
            args.extend(match what {
                "save" => vec!["1", "current_name", "s", "Quarterly report.txt"],
                _ => vec!["0"],
            });
            let asking = Command::new("busctl")
                .arg(format!("--address={address}"))
                .args(["--timeout=20", "call", "org.freedesktop.impl.portal.desktop.jelly"])
                .args([
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.impl.portal.FileChooser",
                ])
                .args(&args)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok();
            std::thread::sleep(Duration::from_millis(1500));
            shoot(&mut s, &format!("files-{what}"));
            s.press("escape");
            if let Some(mut asking) = asking {
                let _ = asking.wait();
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(s);
        if let Some(mut bus) = bus {
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

// Off while typing

/// Typing on any keyboard, a virtual one like keyd's included, quiets the
/// touchpad: no moves, clicks or scrolls reach the app until a moment after
/// the last key, while a mouse goes on working. Keys come with no device
/// to pair with, as from keyd: nothing here asks which keyboard it was.
#[test]
fn typing_quiets_the_touchpad_but_not_the_mouse() {
    use jelly_core::ipc::DeviceInput::{Button, Key, Motion, Scroll};
    const LEFT: u32 = 0x110;
    let mut s = session!("");
    let mut app = App::open(&mut s, "typed");
    app.watch_pointer();
    s.pointer(800, 450);
    idle(&mut [&mut app], Duration::from_millis(50));
    let seen = |app: &App| {
        let d = &app.data;
        (d.pointer_moves, d.pointer_buttons.len(), d.pointer_scrolls)
    };
    let before = seen(&app);
    // The palm moves, taps and scrolls while a key is typed.
    s.device(10_000, false, Key { code: code("a"), pressed: true });
    s.device(10_050, false, Key { code: code("a"), pressed: false });
    s.device(10_100, true, Motion { dx: 5.0, dy: 0.0 });
    s.device(10_110, true, Button { code: LEFT, pressed: true });
    s.device(10_120, true, Button { code: LEFT, pressed: false });
    s.device(10_130, true, Scroll(10.0));
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(seen(&app), before, "the touchpad was quiet while typing");
    assert!(app.data.keys.contains(&(code("a"), true)), "the key went through");
    // A mouse is not a touchpad.
    s.device(10_140, false, Button { code: LEFT, pressed: true });
    s.device(10_150, false, Button { code: LEFT, pressed: false });
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.pointer_buttons, [(LEFT, true), (LEFT, false)]);
    // After the quiet, the touchpad works again.
    s.device(10_700, true, Motion { dx: 5.0, dy: 0.0 });
    s.device(10_710, true, Button { code: LEFT, pressed: true });
    s.device(10_720, true, Button { code: LEFT, pressed: false });
    s.device(10_730, true, Scroll(10.0));
    idle(&mut [&mut app], Duration::from_millis(50));
    let (moves, buttons, scrolls) = seen(&app);
    assert!(moves > before.0 && scrolls > before.2, "it moves and scrolls again");
    assert_eq!(buttons, 4, "and clicks: {:?}", app.data.pointer_buttons);
}

/// A click held from before typing still lets go, and turned off in
/// Settings, typing quiets nothing.
#[test]
fn typing_never_leaves_a_button_down_and_can_be_turned_off() {
    use jelly_core::ipc::DeviceInput::{Button, Key};
    const LEFT: u32 = 0x110;
    let mut s = session!("");
    let mut app = App::open(&mut s, "typed");
    app.watch_pointer();
    s.pointer(800, 450);
    s.device(1_000, true, Button { code: LEFT, pressed: true });
    s.device(1_010, false, Key { code: code("a"), pressed: true });
    s.device(1_020, true, Button { code: LEFT, pressed: false });
    s.device(1_030, false, Key { code: code("a"), pressed: false });
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.pointer_buttons, [(LEFT, true), (LEFT, false)]);

    let mut s = session!("[touchpad]\ndisable_while_typing = false");
    let mut app = App::open(&mut s, "typed");
    app.watch_pointer();
    s.pointer(800, 450);
    s.device(1_000, false, Key { code: code("a"), pressed: true });
    s.device(1_010, true, Button { code: LEFT, pressed: true });
    s.device(1_020, true, Button { code: LEFT, pressed: false });
    idle(&mut [&mut app], Duration::from_millis(50));
    assert_eq!(app.data.pointer_buttons, [(LEFT, true), (LEFT, false)]);
}

/// Frames of the shell's own things growing out of their blob and going
/// back, for a person to look at: Settings out of the island, a quick panel
/// out of the status icons, at 0, 10, 30, 60 and 100% of opening and closing,
/// and each quick panel at rest, in both tones. Saved to `JELLY_GROW_OUT`
/// (else `/tmp/jelly-grow`):
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_growing -- --ignored`
#[test]
#[ignore]
fn pictures_of_growing() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var_os("JELLY_GROW_OUT").unwrap_or("/tmp/jelly-grow".into());
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let wall = std::env::temp_dir().join(format!("jelly-grow-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| image::Rgb([(40 + x / 14) as u8, (70 + y / 9) as u8, 150]);
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    for tone in ["dark", "light"] {
        let conf = std::env::temp_dir().join(format!("jelly-grow-bus-{}", std::process::id()));
        std::fs::write(&conf, BUS).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .ok();
        let address = bus.as_mut().and_then(|bus| {
            let mut line = String::new();
            BufReader::new(bus.stdout.take()?).read_line(&mut line).ok()?;
            Some(line.trim().to_string())
        });
        let address = address.unwrap_or_else(|| "unix:path=/nonexistent".into());
        let xdg =
            std::env::temp_dir().join(format!("jelly-grow-xdg-{tone}-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", address.as_str()),
            ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
            ("XDG_STATE_HOME", xdg.to_str().unwrap()),
            ("JELLY_TEST_WORLD", "1"),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let Some(mut s) = Session::start_with(&config, &["--manual-time"], &env) else { return };
        let save = |s: &mut Session, what: &str| {
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        // Steps to each share of `whole` ms and takes a picture there.
        let film = |s: &mut Session, what: &str, whole: u64| {
            let mut was = 0;
            for share in [0, 10, 30, 60, 100] {
                let at = whole * share / 100;
                s.step(at - was);
                was = at;
                save(s, &format!("{what}-{share}"));
            }
            s.step(2000);
        };
        let has = |s: &mut Session, app: &str| s.windows().iter().any(|w| w.app_id == app);
        // The shell is up and the island at rest.
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            s.step(100);
        }
        let started = Instant::now();
        s.act("settings");
        while !has(&mut s, "jelly-settings") {
            assert!(started.elapsed() < Duration::from_secs(30), "no Settings\n{}", s.log());
            std::thread::sleep(Duration::from_millis(100));
        }
        // Its first picture is in.
        std::thread::sleep(Duration::from_millis(400));
        film(&mut s, "settings-open", 450);
        s.act("close");
        while has(&mut s, "jelly-settings") {
            std::thread::sleep(Duration::from_millis(50));
        }
        film(&mut s, "settings-close", 300);
        for panel in ["wifi", "bluetooth", "sound", "power", "notices"] {
            s.act(panel);
            std::thread::sleep(Duration::from_millis(700));
            if panel == "wifi" {
                film(&mut s, "wifi-open", 450);
            } else {
                s.step(2000);
                std::thread::sleep(Duration::from_millis(500));
            }
            s.step(16);
            save(&mut s, panel);
            s.press("escape");
            std::thread::sleep(Duration::from_millis(300));
            if panel == "wifi" {
                film(&mut s, "wifi-close", 300);
            }
            s.step(2000);
        }
        // The tray's own blob, the second piece of glass from the right on
        // the bar: its drop pours out of it and goes back in.
        let bar = s.screenshot();
        let glass = |x: u32| {
            let wall = paint(x, 22).0;
            let seen = bar.at(x as i32, 22);
            (0..3).any(|c| (i32::from(seen[c]) - i32::from(wall[c])).abs() > 20)
        };
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for x in (900..1596).rev().filter(|x| glass(*x)) {
            match runs.last_mut() {
                Some((from, _)) if *from == x + 1 => *from = x,
                _ => runs.push((x, x)),
            }
        }
        runs.retain(|(from, to)| to - from > 16);
        let (from, to) = *runs.get(1).expect("a tray beside the status icons");
        s.pointer(((from + to) / 2) as i32, 22);
        s.button(LEFT, true);
        s.button(LEFT, false);
        std::thread::sleep(Duration::from_millis(700));
        film(&mut s, "tray-open", 450);
        s.step(16);
        save(&mut s, "tray");
        s.press("escape");
        std::thread::sleep(Duration::from_millis(300));
        film(&mut s, "tray-close", 300);
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(s);
        if let Some(mut bus) = bus {
            let _ = bus.kill();
            let _ = bus.wait();
        }
    }
}

/// Frames of a tap on the gallery's tabs, a switch flipped and a slider
/// held, every few milliseconds of their motion (the shell in slow motion,
/// fifteen times), in both tones: the control turns to glass once and back,
/// never white for a frame in between. Each strip, and the brightness of
/// the control frame by frame, go to `JELLY_LENS_OUT` (else
/// `/tmp/jelly-lens-frames`):
/// `JELLY_TEST_SHELL=… cargo test --test session frames_of_lenses -- --ignored`
#[test]
#[ignore]
fn frames_of_lenses() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::env::var_os("JELLY_LENS_OUT").unwrap_or("/tmp/jelly-lens-frames".into());
    let out = std::path::PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    let wall = std::env::temp_dir().join(format!("jelly-lens-{}.png", std::process::id()));
    let paint = |x: u32, y: u32| {
        let stripe = ((x + 2 * y) / 70) % 5;
        let lift = [0.55, 1.0, 1.35, 0.8, 1.6][stripe as usize];
        image::Rgb([90.0 * lift, 120.0 * lift, 170.0 * lift].map(|v: f32| v.min(255.0) as u8))
    };
    image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
    for tone in ["dark", "light"] {
        let xdg = std::env::temp_dir().join(format!("jelly-lens-xdg-{}", std::process::id()));
        std::fs::create_dir_all(&xdg).unwrap();
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("XDG_CACHE_HOME", xdg.to_str().unwrap()),
            ("XDG_DATA_HOME", xdg.to_str().unwrap()),
            ("XDG_STATE_HOME", xdg.to_str().unwrap()),
            ("JELLY_TEST_GALLERY", "1"),
            ("JELLY_TEST_SLOW", "15"),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        let started = Instant::now();
        while !s.windows().iter().any(|w| w.app_id == "jelly-gallery") {
            assert!(started.elapsed() < Duration::from_secs(30), "no gallery\n{}", s.log());
            std::thread::sleep(Duration::from_millis(200));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let shot = s.screenshot();
        drop(shot);
        std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-gallery.png"))).unwrap();
        // What to touch, where it is, and how long the finger stays.
        let parts = [
            ("tabs", (198, 512), (118, 482, 160, 60), 60),
            ("switch", (285, 153), (255, 136, 60, 36), 60),
            ("slider", (238, 233), (205, 215, 70, 36), 1200),
        ];
        let light = |frame: &image::RgbImage| {
            let sum: f64 =
                frame.pixels().map(|p| p.0.iter().map(|&v| f64::from(v)).sum::<f64>()).sum();
            sum / (3.0 * f64::from(frame.width() * frame.height()))
        };
        for (name, (x, y), (cx, cy, cw, ch), hold) in parts {
            // At rest, before the pointer's light is on it.
            s.screenshot();
            let picture = image::open(s.dir.join("shot.png")).unwrap().to_rgb8();
            let rest = light(&image::imageops::crop_imm(&picture, cx, cy, cw, ch).to_image());
            s.pointer(x, y);
            std::thread::sleep(Duration::from_millis(300));
            s.button(LEFT, true);
            std::thread::sleep(Duration::from_millis(hold));
            s.button(LEFT, false);
            // Away, so the pointer's light is not in the pictures.
            s.pointer(1500, 860);
            let mut frames = Vec::new();
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(9) {
                let at = started.elapsed().as_millis() / 15;
                s.screenshot();
                let picture = image::open(s.dir.join("shot.png")).unwrap().to_rgb8();
                frames.push((at, image::imageops::crop_imm(&picture, cx, cy, cw, ch).to_image()));
            }
            let lights: Vec<f64> = frames.iter().map(|(_, f)| light(f)).collect();
            // Ten frames a row, read like a page.
            let rows = frames.len().div_ceil(10) as u32;
            let mut strip = image::RgbImage::new(cw * 10, ch * rows);
            for (i, (_, frame)) in frames.iter().enumerate() {
                let (x, y) = (i64::from(cw) * (i % 10) as i64, i64::from(ch) * (i / 10) as i64);
                image::imageops::replace(&mut strip, frame, x, y);
            }
            strip.save(out.join(format!("{tone}-{name}-strip.png"))).unwrap();
            let log: Vec<String> =
                frames.iter().zip(&lights).map(|((at, _), l)| format!("{at}ms {l:.1}")).collect();
            std::fs::write(out.join(format!("{tone}-{name}.txt")), log.join("\n")).unwrap();
            // Brighter than both its resting and its glassiest look, in
            // the middle of the motion: a white flash.
            let end = *lights.last().unwrap();
            let low = lights.iter().copied().fold(f64::MAX, f64::min);
            let dip = lights.iter().position(|&l| l == low).unwrap();
            let back = lights[..dip].iter().any(|&l| l > rest.max(end) + 3.0)
                || lights
                    .windows(3)
                    .skip(dip)
                    .any(|w| w[1] > w[0] + 3.0 && w[1] > w[2] + 3.0 && w[1] > end + 3.0);
            eprintln!(
                "{tone} {name}: rest {rest:.1} low {low:.1} end {end:.1} frames {}",
                lights.len()
            );
            assert!(!back, "{tone} {name} flashed: {lights:?}");
        }
        drop(s);
    }
}

/// A second of red turning toward cyan, in its own folder: it ends far
/// from where it began. `None` without ffmpeg.
fn red_to_cyan(name: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("jelly-live-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let video = dir.join("wall.mp4");
    let made = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=c=red:s=320x180:d=1:r=30,hue=h=t*180")
        .args(["-pix_fmt", "yuv420p"])
        .arg(&video)
        .status();
    if made.is_ok_and(|status| status.success()) {
        Some(video)
    } else {
        eprintln!("no ffmpeg: nothing to play");
        None
    }
}

/// Whether an ffmpeg plays `video`.
fn playing(video: &std::path::Path) -> bool {
    std::fs::read_dir("/proc").unwrap().flatten().any(|entry| {
        let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
        String::from_utf8_lossy(&cmdline).contains(&*video.to_string_lossy())
    })
}

/// The colours the middle of the screen goes through for a while.
fn colours(s: &mut Session, apps: &mut [&mut App], for_: Duration) -> Vec<[u8; 3]> {
    colours_at(s, apps, for_, (800, 450))
}

fn colours_at(
    s: &mut Session,
    apps: &mut [&mut App],
    for_: Duration,
    (x, y): (i32, i32),
) -> Vec<[u8; 3]> {
    let mut seen = Vec::new();
    let started = Instant::now();
    while started.elapsed() < for_ {
        apps.iter_mut().for_each(|app| app.run());
        let at = s.screenshot().at(x, y);
        if seen.last() != Some(&at) {
            seen.push(at);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    seen
}

/// A video wallpaper plays through once as it comes into sight and rests
/// on its last picture, with nothing left running.
#[test]
fn a_video_wallpaper_plays_once_and_rests_on_its_last_picture() {
    let Some(video) = red_to_cyan("once") else { return };
    let dir = video.parent().unwrap().to_path_buf();
    let config = format!("wallpaper = '{}'", video.display());
    let Some(mut s) = Session::start_with(&config, &[], &[]) else { return };
    let seen = colours(&mut s, &mut [], Duration::from_secs(4));
    assert!(seen.len() >= 5, "it plays: {seen:?}");
    let rest = *seen.last().unwrap();
    assert!(rest[0] < 150 && rest[2] > 100, "it rests on cyan, its end: {seen:?}");
    assert!(!playing(&video), "no ffmpeg runs once it rests");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Played once, it plays again when the workspace is bare again; looped,
/// it goes on playing while it is seen.
#[test]
fn a_video_wallpaper_plays_again_on_a_bare_workspace_and_loops_when_asked() {
    let Some(video) = red_to_cyan("again") else { return };
    let config = format!("wallpaper = '{}'", video.display());
    let Some(mut s) = Session::start_with(&config, &[], &[]) else { return };
    let _ = colours(&mut s, &mut [], Duration::from_secs(4));
    let mut app = App::open(&mut s, "plain");
    // Covered, it goes back to its first picture: seen beside the window.
    let back = colours_at(&mut s, &mut [&mut app], Duration::from_millis(1500), (3, 450));
    assert!(back.last().unwrap()[0] > 240, "back at red, its first: {back:?}");
    assert!(back.iter().any(|c| (40..220).contains(&c[0])), "it dissolves back: {back:?}");
    app.close(0);
    wait(&mut [&mut app], || s.windows().is_empty());
    let again = colours(&mut s, &mut [&mut app], Duration::from_secs(3));
    assert!(again.len() >= 5, "it plays again: {again:?}");
    // From the red that is there: the cyan it had rested on is not seen first.
    assert!(again[0][0] > 150, "it plays on from its first picture: {again:?}");
    drop(s);
    let config = format!("wallpaper = '{}'\nwallpaper_plays = 'loop'", video.display());
    let Some(mut s) = Session::start_with(&config, &[], &[]) else { return };
    let _ = colours(&mut s, &mut [], Duration::from_secs(2));
    let still = colours(&mut s, &mut [], Duration::from_secs(1));
    assert!(still.len() >= 5, "a loop goes on: {still:?}");
    // Behind a window it would play for nobody.
    let mut app = App::open(&mut s, "cover");
    wait(&mut [&mut app], || !s.windows().is_empty());
    idle(&mut [&mut app], Duration::from_millis(500));
    assert!(!playing(&video), "a window over it pauses it");
    app.close(0);
    wait(&mut [&mut app], || s.windows().is_empty());
    let bare = colours(&mut s, &mut [&mut app], Duration::from_secs(1));
    assert!(bare.len() >= 5, "bare again, it plays on: {bare:?}");
    std::fs::remove_dir_all(video.parent().unwrap()).unwrap();
}

/// The performance gate of `docs/glass-system.md`: what a window draws while
/// still, and while `keys` move something in it, from `jelly msg perf`.
/// `JELLY_TEST_SHELL=… cargo test --test session perf_of -- --ignored --nocapture`
fn perf_of(action: &str, app: &str, keys: &[&str]) {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let xdg = std::env::temp_dir().join(format!("jelly-perf-xdg-{app}-{}", std::process::id()));
    std::fs::create_dir_all(&xdg).unwrap();
    let xdg = xdg.to_str().unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("XDG_CACHE_HOME", xdg),
        ("XDG_DATA_HOME", xdg),
        ("XDG_STATE_HOME", xdg),
        // Nothing of the live session hears it.
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
    ];
    let config = "look = 'liquid'\nterminal = 'true'";
    let Some(mut s) = Session::start_with(config, &[], &env) else { return };
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.app_id == app) {
        assert!(started.elapsed() < Duration::from_secs(30), "no {app}\n{}", s.log());
        s.act(action);
        std::thread::sleep(Duration::from_millis(600));
    }
    std::thread::sleep(Duration::from_secs(4));
    let perf = |s: &mut Session| match s.ask(&Request::Perf) {
        Reply::Perf(perf) => perf,
        other => panic!("{other:?}"),
    };
    let before = perf(&mut s);
    std::thread::sleep(Duration::from_secs(5));
    let rest = perf(&mut s);
    for _ in 0..5 {
        for key in keys {
            s.press(key);
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let moved = perf(&mut s);
    println!("{app}: {} frames in 5 s still", rest.frames - before.frames);
    println!(
        "{app}: moving {} frames, {} missed, gpu {:.1}/{:.1} ms",
        moved.frames - rest.frames,
        moved.missed - rest.missed,
        moved.gpu_ms_p50,
        moved.gpu_ms_p95
    );
}

#[test]
#[ignore]
fn perf_of_files() {
    perf_of("files", "jelly-files", &["ctrl+2", "ctrl+3", "ctrl+1"]);
}

#[test]
#[ignore]
fn perf_of_settings() {
    perf_of("settings", "jelly-settings", &["j", "j", "k"]);
}

/// A dialog of Files is poured into a popup of its own: its buttons answer
/// there, the keys stay with the window, and a click beside it closes it.
/// `JELLY_TEST_SHELL=… cargo test --test session poured_dialogs -- --ignored`
#[test]
#[ignore]
fn poured_dialogs_answer() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let xdg = std::env::temp_dir().join(format!("jelly-pour-xdg-{}", std::process::id()));
    std::fs::create_dir_all(&xdg).unwrap();
    let xdg = xdg.to_str().unwrap();
    let env = [
        ("JELLY_SHELL", shell.to_str().unwrap()),
        ("XDG_CACHE_HOME", xdg),
        ("XDG_DATA_HOME", xdg),
        ("XDG_STATE_HOME", xdg),
        // Nothing of the live session hears it.
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
    ];
    let config = "look = 'liquid'\nterminal = 'true'";
    let Some(mut s) = Session::start_with(config, &[], &env) else { return };
    let doomed = ["zza.txt", "zzb.txt"].map(|name| s.dir.join(name));
    for file in &doomed {
        std::fs::write(file, "x").unwrap();
    }
    let started = Instant::now();
    while !s.windows().iter().any(|w| w.app_id == "jelly-files") {
        assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
        s.act("files");
        std::thread::sleep(Duration::from_millis(600));
    }
    let pause = || std::thread::sleep(Duration::from_millis(900));
    let ask = |s: &mut Session, name: &str| {
        std::thread::sleep(Duration::from_millis(1500));
        for key in name.chars() {
            s.press(&key.to_string());
        }
        s.press("shift+delete");
        pause();
    };
    let click = |s: &mut Session, x, y| {
        s.pointer(x, y);
        std::thread::sleep(Duration::from_millis(100));
        s.button(LEFT, true);
        s.button(LEFT, false);
    };
    // A click on "Delete" in the popup.
    ask(&mut s, "zza");
    s.screenshot();
    std::fs::copy(s.dir.join("shot.png"), "/tmp/jelly-poured.png").unwrap();
    click(&mut s, 948, 345);
    pause();
    assert!(!doomed[0].exists(), "Delete in the popup deleted");
    // A click beside it closes it, and deletes nothing.
    ask(&mut s, "zzb");
    click(&mut s, 800, 700);
    pause();
    s.press("return");
    pause();
    assert!(doomed[1].exists(), "closed by a click beside it");
    // The keys stay with the window: Enter answers.
    ask(&mut s, "zzb");
    s.press("return");
    pause();
    assert!(!doomed[1].exists(), "Enter deleted");
}

/// Jelly's apps tiled at a whole, a half, a third and a small screen's width,
/// to `JELLY_WIDTHS_OUT` or /tmp/jelly-widths. Needs `JELLY_TEST_SHELL`; Reel
/// is taken from beside it.
#[test]
#[ignore]
fn pictures_of_apps_at_widths() {
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from(
        std::env::var_os("JELLY_WIDTHS_OUT").unwrap_or("/tmp/jelly-widths".into()),
    );
    std::fs::create_dir_all(&out).unwrap();
    let reel = std::path::Path::new(&shell).with_file_name("jelly-reel");
    for wide in [1600, 800, 533, 420] {
        for app in ["files", "settings", "reel"] {
            let mine = std::env::temp_dir().join(format!("jelly-widths-{}", std::process::id()));
            let home = mine.join("home");
            for dir in ["Documents", "Downloads", "Music", "Pictures", "Videos", "Projects"] {
                std::fs::create_dir_all(home.join(dir)).unwrap();
            }
            std::fs::write(home.join("a rather long name for a plan of the year.md"), "#").unwrap();
            let env = [
                ("JELLY_SHELL", shell.to_str().unwrap()),
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
                ("HOME", home.to_str().unwrap()),
                ("XDG_CACHE_HOME", mine.to_str().unwrap()),
                ("XDG_DATA_HOME", mine.to_str().unwrap()),
                ("XDG_STATE_HOME", mine.to_str().unwrap()),
                ("JELLY_TEST_WORLD", "1"),
            ];
            let spawn = match app {
                "reel" => format!("\nstartup = ['{}']", reel.display()),
                _ => String::new(),
            };
            let config = format!("look = 'liquid'\nterminal = 'true'{spawn}");
            let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
            let id = format!("jelly-{app}");
            let started = Instant::now();
            while !s.windows().iter().any(|w| w.app_id == id) {
                assert!(started.elapsed() < Duration::from_secs(30), "no {app}\n{}", s.log());
                if app != "reel" {
                    s.act(app);
                }
                std::thread::sleep(Duration::from_millis(600));
            }
            std::thread::sleep(Duration::from_millis(600));
            // One that floats, tiled.
            if s.windows().iter().find(|w| w.app_id == id).unwrap().rect.unwrap()[2] < 1560 {
                s.act("float");
            }
            let mut beside = None;
            if wide != 1600 {
                // Another window beside it, and the split moved until it is that narrow.
                let other = beside.insert(App::open(&mut s, "other"));
                let width = |s: &mut Session| {
                    s.windows().iter().find(|w| w.app_id == id).unwrap().rect.unwrap()[2]
                };
                s.act("focus left");
                for _ in 0..40 {
                    idle(&mut [&mut *other], Duration::from_millis(150));
                    if width(&mut s) <= wide {
                        break;
                    }
                    s.act("resize left");
                }
                idle(&mut [&mut *other], Duration::from_millis(500));
                eprintln!("{app} {wide}: {}", width(&mut s));
            }
            match &mut beside {
                Some(other) => idle(&mut [other], Duration::from_millis(1500)),
                None => std::thread::sleep(Duration::from_millis(1500)),
            }
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{app}-{wide}.png"))).unwrap();
            drop(s);
            let _ = std::fs::remove_dir_all(&mine);
        }
    }
}

/// Pictures of the storage page in both tones, for a person to look at, saved
/// to `/tmp/jelly-storage-pics/`: the page, the rows that free room, a folder
/// gone into, a review, a first count under way, and narrow. Home is a
/// scratch folder under `/var/tmp`, so nothing of the real one is read or
/// touched. Needs a built `jelly-shell` in `JELLY_TEST_SHELL`:
/// `JELLY_TEST_SHELL=… cargo test --test session pictures_of_storage -- --ignored`
#[test]
#[ignore]
fn pictures_of_storage() {
    use std::{os::fd::AsRawFd, path::Path};
    /// The sidebar's Storage card, in the window as it opens.
    const CARD: (i32, i32) = (368, 722);
    let Some(shell) = std::env::var_os("JELLY_TEST_SHELL") else {
        return eprintln!("skipped: JELLY_TEST_SHELL names no jelly-shell");
    };
    let out = std::path::PathBuf::from("/tmp/jelly-storage-pics");
    std::fs::create_dir_all(&out).unwrap();
    // Takes its room on the disk without writing it.
    let large = |path: &Path, mb: i64| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        // SAFETY: an open file of this test, grown to a length.
        let done = unsafe { libc::fallocate(file.as_raw_fd(), 0, 0, mb << 20) };
        assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
    };
    let small = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let only = std::env::var("JELLY_PICS_TONE").ok();
    let wanted = |tone: &&str| only.as_deref().is_none_or(|only| only == *tone);
    for tone in ["dark", "light"].into_iter().filter(wanted) {
        let wall =
            std::env::temp_dir().join(format!("jelly-storage-{tone}-{}.png", std::process::id()));
        let paint = |x: u32, y: u32| {
            let (fx, fy) = (x as f32 / 1600.0, y as f32 / 900.0);
            let rgb = match tone {
                "light" => [170.0 + 60.0 * fx, 195.0 + 30.0 * fy, 225.0 - 40.0 * fx * fy],
                _ => [20.0 + 40.0 * fx, 30.0 + 30.0 * fy, 60.0 + 50.0 * (1.0 - fx)],
            };
            image::Rgb(rgb.map(|v| v as u8))
        };
        image::RgbImage::from_fn(1600, 900, paint).save(&wall).unwrap();
        let home = std::path::PathBuf::from(format!(
            "/var/tmp/jelly-storage-home-{tone}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        let at = |path: &str| home.join(path);
        large(&at("Videos/Trip to the lakes/day one.mkv"), 720);
        large(&at("Videos/Trip to the lakes/day two.mkv"), 640);
        large(&at("Videos/recording.mp4"), 260);
        large(&at("Pictures/2025/raw.nef"), 300);
        large(&at("Pictures/2026/raw.nef"), 420);
        large(&at("Pictures/scans.tif"), 90);
        large(&at("Music/Albums/live.flac"), 380);
        large(&at("Documents/archive.pdf"), 120);
        large(&at("Downloads/distro.iso"), 560);
        large(&at("Games/world/assets.pak"), 340);
        large(&at("code/website/node_modules/dep/blob.js"), 210);
        small(&at("code/website/package.json"), "{}");
        large(&at("code/engine/target/debug/engine.o"), 430);
        small(
            &at("code/engine/target/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55",
        );
        small(&at("code/engine/Cargo.toml"), "[package]");
        large(&at(".cache/mozilla/firefox/entries"), 310);
        large(&at(".cache/thumbnails/large/all"), 60);
        large(&at(".cache/pip/wheels"), 140);
        for n in 0..30 {
            small(&at(&format!("Documents/notes/{n}.txt")), "a note");
        }
        // A copy of one song in two places, with something in it to hash.
        let song = vec![7u8; 3 << 20];
        for path in ["Music/song.mp3", "Downloads/song.mp3"] {
            std::fs::write(at(path), &song).unwrap();
        }
        let trash = at(".local/share/Trash");
        for (name, mb) in [("old project.zip", 180), ("video draft.mov", 240)] {
            large(&trash.join("files").join(name), mb);
            let info = format!(
                "[Trash Info]\nPath={}\nDeletionDate=2026-12-01T10:00:00\n",
                at("Documents").join(name).display().to_string().replace(' ', "%20")
            );
            small(&trash.join("info").join(format!("{name}.trashinfo")), &info);
        }
        let cache = at(".cache");
        let data = at(".local/share");
        let env = [
            ("JELLY_SHELL", shell.to_str().unwrap()),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent"),
            ("HOME", home.to_str().unwrap()),
            ("XDG_CACHE_HOME", cache.to_str().unwrap()),
            ("XDG_DATA_HOME", data.to_str().unwrap()),
            ("XDG_STATE_HOME", data.to_str().unwrap()),
        ];
        let config = format!(
            "look = 'liquid'\ntone = '{tone}'\nterminal = 'true'\nwallpaper = '{}'",
            wall.display()
        );
        let shoot = |s: &mut Session, what: &str| {
            std::thread::sleep(Duration::from_millis(900));
            s.screenshot();
            std::fs::copy(s.dir.join("shot.png"), out.join(format!("{tone}-{what}.png"))).unwrap();
        };
        let click = |s: &mut Session, (x, y): (i32, i32)| {
            s.pointer(x, y);
            std::thread::sleep(Duration::from_millis(150));
            s.button(LEFT, true);
            s.button(LEFT, false);
        };
        let files = |s: &mut Session| {
            let started = Instant::now();
            while !s.windows().iter().any(|w| w.app_id == "jelly-files") {
                assert!(started.elapsed() < Duration::from_secs(30), "no Files\n{}", s.log());
                s.act("files");
                std::thread::sleep(Duration::from_millis(600));
            }
            std::thread::sleep(Duration::from_millis(900));
        };
        // A first count, held part way.
        {
            let mut held = env.to_vec();
            held.push(("JELLY_TEST_STORAGE_HOLD", "9"));
            let Some(mut s) = Session::start_with(&config, &[], &held) else { return };
            files(&mut s);
            click(&mut s, CARD);
            std::thread::sleep(Duration::from_millis(1200));
            shoot(&mut s, "first-count");
        }
        let _ = std::fs::remove_file(at(".cache/jelly/storage.json"));
        let Some(mut s) = Session::start_with(&config, &[], &env) else { return };
        files(&mut s);
        click(&mut s, CARD);
        std::thread::sleep(Duration::from_millis(2000));
        assert!(at(".cache/jelly/storage.json").is_file(), "not saved\n{}", s.log());
        shoot(&mut s, "page");
        s.pointer(900, 326);
        shoot(&mut s, "hover");
        click(&mut s, (600, 570));
        shoot(&mut s, "clicked");
        s.press("backspace");
        s.pointer(20, 880);
        // Down off the map to the rows: the page follows.
        for _ in 0..12 {
            s.press("down");
        }
        shoot(&mut s, "rows");
        // Up to the map again, and into its first block.
        for _ in 0..12 {
            s.press("up");
        }
        s.press("return");
        shoot(&mut s, "inside");
        s.press("backspace");
        // The rows again, the last of them; three up are the app caches.
        for _ in 0..12 {
            s.press("down");
        }
        for _ in 0..3 {
            s.press("up");
        }
        s.press("return");
        shoot(&mut s, "review");
        s.press("space");
        s.press("down");
        s.press("space");
        shoot(&mut s, "review-chosen");
        // The one button, up to the question; not agreed to.
        s.press("return");
        shoot(&mut s, "confirm");
        // Agreed to: the two chosen are gone for good, and the saved count
        // says so without another walk.
        let counted_at = |home: &Path| {
            let saved = std::fs::read_to_string(home.join(".cache/jelly/storage.json")).unwrap();
            let json: serde_json::Value = serde_json::from_str(&saved).unwrap();
            (json["at"].as_i64().unwrap(), json["caches"].as_array().unwrap().len())
        };
        let (at_before, caches_before) = counted_at(&home);
        s.press("return");
        shoot(&mut s, "deleted");
        assert!(!at(".cache/mozilla").exists(), "not deleted\n{}", s.log());
        assert!(!at(".cache/pip").exists() && at(".cache/thumbnails").exists());
        assert_eq!(counted_at(&home), (at_before, caches_before - 2));
        s.press("backspace");
        // A file of the user's own goes to the trash, and Ctrl+Z puts it back.
        for _ in 0..12 {
            s.press("down");
        }
        s.press("up");
        s.press("return");
        s.press("space");
        s.press("return");
        std::thread::sleep(Duration::from_millis(900));
        let film = at("Videos/Trip to the lakes/day one.mkv");
        assert!(!film.exists() && at(".local/share/Trash/files/day one.mkv").exists());
        s.press("ctrl+z");
        std::thread::sleep(Duration::from_millis(900));
        assert!(film.exists(), "not put back\n{}", s.log());
        s.press("backspace");
        // Copies, only looked for when asked: the last row.
        for _ in 0..12 {
            s.press("down");
        }
        s.press("return");
        std::thread::sleep(Duration::from_millis(600));
        s.press("return");
        s.press("ctrl+a");
        shoot(&mut s, "copies");
        s.press("backspace");
        for _ in 0..12 {
            s.press("up");
        }
        // Narrow: tiled beside another window, and the split moved until it is.
        let width = |s: &mut Session| {
            s.windows().iter().find(|w| w.app_id == "jelly-files").unwrap().rect.unwrap()[2]
        };
        if width(&mut s) < 1560 {
            s.act("float");
        }
        let mut other = App::open(&mut s, "other");
        s.act("focus left");
        for _ in 0..40 {
            idle(&mut [&mut other], Duration::from_millis(150));
            if width(&mut s) <= 620 {
                break;
            }
            s.act("resize left");
        }
        idle(&mut [&mut other], Duration::from_millis(1500));
        shoot(&mut s, "narrow");
        for _ in 0..12 {
            s.press("down");
        }
        idle(&mut [&mut other], Duration::from_millis(300));
        shoot(&mut s, "narrow-rows");
        s.press("return");
        idle(&mut [&mut other], Duration::from_millis(300));
        shoot(&mut s, "narrow-review");
        assert!(!s.log().contains("jelly-shell ended"), "{}", s.log());
        drop(s);
        let _ = std::fs::remove_dir_all(&home);
    }
}
