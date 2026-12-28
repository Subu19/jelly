//! Reel as a program: its window, one copy at a time, and what it asks of
//! the desktop, all through doors any app has. The portal's file chooser
//! (Jelly's Files answers) and its settings, for tone, accent and text;
//! `org.freedesktop.ScreenSaver` to keep the screens on; and the window's own
//! `suspended` to know when it cannot be seen.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{OnceLock, mpsc},
};

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::{
    App, AppContext, Bounds, Size, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, point, px,
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedValue, Value},
};

use super::{APP_ID, ReelView, SIZE, bus, engine, mpris::Asked};
use jelly_ui::{appearance, files::from_uri, theme, ui};

enum Heard {
    Play(Vec<PathBuf>),
    Asked(Asked),
}

pub fn run(args: &[String]) -> i32 {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("error,jelly_reel=warn,jelly_ui=warn"),
    )
    .init();
    // The Sound panel names the stream "Reel". SAFETY: no thread runs yet.
    if std::env::var_os("PIPEWIRE_ALSA").is_none() {
        unsafe { std::env::set_var("PIPEWIRE_ALSA", "{ application.name = \"Reel\" }") };
    }
    let (play, plays) = unbounded();
    let (ask, asked) = unbounded();
    // Held for as long as Reel runs.
    let _bus = match bus::serve(play.clone(), ask) {
        bus::Taken::Elsewhere => return bus::open(args),
        bus::Taken::Ours(bus) => Some(bus),
        bus::Taken::Alone => None,
    };
    let _ = play.unbounded_send(args.iter().filter_map(|arg| bus::path(arg)).collect());
    // A small file, read before the window is there.
    let left = super::Left::load();
    gpui_platform::application().run(move |cx: &mut App| {
        theme::choose_font(cx);
        appearance::follow(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let (w, h) = SIZE;
        let opened = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Reel".into()),
                    ..TitlebarOptions::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: Size::new(px(w), px(h)),
                })),
                kind: WindowKind::Normal,
                app_id: Some(APP_ID.into()),
                // See-through, with Jelly's glass behind, as Files is.
                window_background: WindowBackgroundAppearance::Blurred,
                ..WindowOptions::default()
            },
            |window, cx| {
                ui::set_app(window, APP_ID);
                cx.new(|cx| ReelView::new(left, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let window = match opened.await {
                Ok(window) => window,
                Err(error) => {
                    eprintln!("jelly-reel: no window: {error}");
                    return cx.update(|cx| cx.quit());
                }
            };
            let mut heard =
                futures::stream::select(plays.map(Heard::Play), asked.map(Heard::Asked));
            while let Some(news) = heard.next().await {
                let gone = window.update(cx, |view, window, cx| match news {
                    Heard::Play(paths) => {
                        window.activate_window();
                        view.open(paths, false, window, cx);
                    }
                    Heard::Asked(Asked::Raise) => window.activate_window(),
                    Heard::Asked(asked) => view.asked(asked, window, cx),
                });
                if gone.is_err() {
                    break;
                }
            }
        })
        .detach();
    });
    0
}

/// Keeps the screens on while a film plays where it can be seen, as any
/// app asks: Jelly's shell serves `org.freedesktop.ScreenSaver`, and lets
/// go of the hold itself if Reel ends.
pub fn hold(on: bool) {
    static HOLD: OnceLock<mpsc::Sender<bool>> = OnceLock::new();
    if !on && HOLD.get().is_none() {
        return;
    }
    let sender = HOLD.get_or_init(|| {
        let (sender, asked) = mpsc::channel::<bool>();
        // cost: none: it sleeps on the channel until playing starts or stops.
        std::thread::spawn(move || {
            let Ok(bus) = Connection::session() else { return };
            let (name, path) = ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver");
            let mut cookie: Option<u32> = None;
            for on in asked {
                if on && cookie.is_none() {
                    let reply = bus.call_method(
                        Some(name),
                        path,
                        Some(name),
                        "Inhibit",
                        &("Reel", "Playing a video"),
                    );
                    cookie = reply.ok().and_then(|reply| reply.body().deserialize().ok());
                } else if let Some(held) = cookie.filter(|_| !on) {
                    let _ = bus.call_method(Some(name), path, Some(name), "UnInhibit", &(held,));
                    cookie = None;
                }
            }
        });
        sender
    });
    let _ = sender.send(on);
}

/// What to ask the chooser for.
#[derive(Clone, Copy)]
pub enum Kind {
    /// Films and music, several at once.
    Films,
    /// One subtitles file.
    Subtitles,
}

/// Asks the portal's file chooser for films or subtitles, and waits for the
/// answer. Run on a thread of its own: the user may take their time.
pub fn pick(kind: Kind) -> Vec<PathBuf> {
    pick_in(kind).unwrap_or_default()
}

fn pick_in(kind: Kind) -> Option<Vec<PathBuf>> {
    let bus = Connection::session().ok()?;
    let me = bus.unique_name()?.trim_start_matches(':').replace('.', "_");
    let token = format!("reel{}", std::process::id());
    let request = format!("/org/freedesktop/portal/desktop/request/{me}/{token}");
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .ok()?
        .member("Response")
        .ok()?
        .path(request.as_str())
        .ok()?
        .build();
    // Listening before asking: the answer cannot come first.
    let mut answers = MessageIterator::for_match_rule(rule, &bus, Some(1)).ok()?;
    let globs = |kinds: &[&str]| -> Vec<(u32, String)> {
        kinds.iter().map(|kind| (0, format!("*.{kind}"))).collect()
    };
    let (title, accept, multiple, filters) = match kind {
        Kind::Films => {
            let filters = vec![
                (
                    "Videos and music".to_string(),
                    globs(&[&engine::VIDEOS[..], &engine::MUSIC[..]].concat()),
                ),
                ("Videos".to_string(), globs(&engine::VIDEOS)),
                ("Music".to_string(), globs(&engine::MUSIC)),
            ];
            ("Open videos or music", "Play", true, filters)
        }
        Kind::Subtitles => {
            ("Choose subtitles", "Choose", false, vec![("Subtitles".to_string(), globs(&["srt"]))])
        }
    };
    let options: HashMap<&str, Value> = HashMap::from([
        ("handle_token", Value::from(token.as_str())),
        ("accept_label", Value::from(accept)),
        ("multiple", Value::from(multiple)),
        ("filters", Value::from(filters)),
    ]);
    let portal = "org.freedesktop.portal.Desktop";
    let chooser = Some("org.freedesktop.portal.FileChooser");
    bus.call_method(
        Some(portal),
        "/org/freedesktop/portal/desktop",
        chooser,
        "OpenFile",
        &("", title, options),
    )
    .inspect_err(|error| log::warn!("reel: no file chooser: {error}"))
    .ok()?;
    let answer = answers.next()?.ok()?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize().ok()?;
    if code != 0 {
        return None;
    }
    let uris: Vec<String> = results.get("uris")?.try_clone().ok()?.try_into().ok()?;
    Some(uris.iter().filter_map(|uri| from_uri(uri)).collect())
}
