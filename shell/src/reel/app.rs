//! Reel as an app of its own: its own process (`jelly-reel`), so a film
//! that breaks the decoder never takes the bar with it. Like any app it
//! asks for files through the portal's file chooser (Jelly's Files answers)
//! and keeps the screens on through `org.freedesktop.ScreenSaver`; from the
//! compositor it only listens to the state, for its colours and to know
//! when its window can be seen.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::{OnceLock, mpsc},
};

use futures::{
    StreamExt,
    channel::mpsc::{UnboundedSender, unbounded},
};
use gpui::{
    App, AppContext, Bounds, Size, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, point, px,
};
use jelly_core::ipc::{Event, Request, State};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedValue, Value},
};

use super::{APP_ID, ReelView, SIZE, bus, engine, mpris::Asked};
use crate::{fileops::clip::from_uri, link, theme, ui};

enum Heard {
    Play(Vec<PathBuf>),
    Asked(Asked),
    State(Box<State>),
}

pub fn run(args: &[String]) -> i32 {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("error,jelly_shell=warn"),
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
    let (heard, states) = unbounded();
    listen(heard);
    // A small file, read before the window is there.
    let left = super::Left::load();
    let lenses = place_lenses();
    gpui_platform::application().run(move |cx: &mut App| {
        theme::choose_font(cx);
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
                cx.new(|cx| ReelView::new(left, lenses, window, cx))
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
            let mut heard = futures::stream::select(
                futures::stream::select(plays.map(Heard::Play), asked.map(Heard::Asked)),
                states.map(|state| Heard::State(Box::new(state))),
            );
            while let Some(news) = heard.next().await {
                let gone = window.update(cx, |view, window, cx| match news {
                    Heard::Play(paths) => {
                        window.activate_window();
                        view.open(paths, false, window, cx);
                    }
                    Heard::Asked(Asked::Raise) => window.activate_window(),
                    Heard::Asked(asked) => view.asked(asked, window, cx),
                    Heard::State(state) => {
                        if look(&state) {
                            window.refresh();
                        }
                        view.set_shown(shown(&state), window, cx);
                    }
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

/// Where Reel's window lenses go to the compositor, which lays glass where
/// they say, for Jelly's own programs only (it knows them by their program,
/// not by the app id). Nothing is sent but changes, and nothing while the
/// window is hidden: it draws no frames then.
fn place_lenses() -> mpsc::Sender<Request> {
    let (sender, asked) = mpsc::channel::<Request>();
    // cost: none: it sleeps on the channel until a lens moves, and ends
    // with Reel.
    std::thread::spawn(move || {
        let Ok(stream) = link::connect() else { return };
        let Ok(mut reader) = stream.try_clone().map(BufReader::new) else { return };
        let mut stream = stream;
        for request in asked {
            let Ok(line) = serde_json::to_string(&request) else { continue };
            let mut reply = String::new();
            if writeln!(stream, "{line}").is_err() || reader.read_line(&mut reply).is_err() {
                return;
            }
        }
    });
    sender
}

/// Jelly's tone, accent and look, as the shell takes them. Reel runs the
/// shell's program, so the compositor trusts it with glass: its parts are
/// lenses where the look is Liquid.
fn look(state: &State) -> bool {
    ui::set_room(&state.windows);
    theme::set_tone(state.tone, state.accent)
        | ui::set_lenses(state.lenses)
        | ui::set_floats(state.floats)
        | ui::set_popover_glass(state.popovers)
        | ui::set_popover_pours(state.pours)
        | theme::set_ui(&state.ui)
        | theme::set_unseen(state.unseen)
}

/// Whether this process's window can be seen. Not listed yet: it is
/// being shown.
fn shown(state: &State) -> bool {
    let me = std::process::id();
    let mine = state.windows.iter().find(|w| w.app_id == APP_ID && w.pid == Some(me));
    !state.unseen && mine.is_none_or(|w| w.seen())
}

/// The compositor's state, as it changes. Without a compositor (another
/// desktop), Reel keeps its own colours and counts itself seen.
fn listen(heard: UnboundedSender<State>) {
    std::thread::spawn(move || {
        let mut events = match link::connect() {
            Ok(events) => events,
            Err(error) => return log::warn!("reel: no compositor to follow: {error}"),
        };
        if events.write_all(b"\"Subscribe\"\n").is_err() {
            return;
        }
        // cost: none while nothing changes: it waits in `read` for the
        // compositor's next state, and ends when Reel or Jelly does.
        for line in BufReader::new(events).lines().map_while(Result::ok) {
            if let Ok(Event::State(state)) = serde_json::from_str(&line)
                && heard.unbounded_send(state).is_err()
            {
                break;
            }
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use jelly_core::ipc::WindowName;

    #[test]
    fn its_own_window_decides_whether_it_is_seen() {
        let me = std::process::id();
        let window = |pid, shown| WindowName {
            app_id: APP_ID.into(),
            pid: Some(pid),
            shown: Some(shown),
            room: None,
            id: 1,
            title: "Reel".into(),
        };
        let mut state = State::default();
        assert!(shown(&state), "not listed yet: being shown");
        // Another Reel's hidden window is not this one's.
        state.windows = vec![window(me + 1, false), window(me, true)];
        assert!(shown(&state));
        state.windows = vec![window(me, false)];
        assert!(!shown(&state));
        state.windows = vec![window(me, true)];
        state.unseen = true;
        assert!(!shown(&state), "locked or the screens are off");
    }
}
