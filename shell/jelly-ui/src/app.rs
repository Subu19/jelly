//! An app and its window, in one line: what every app needs before it draws
//! anything. On another desktop the same, with flat parts.

use std::{collections::HashMap, path::PathBuf};

use futures::{
    StreamExt,
    channel::mpsc::{UnboundedSender, unbounded},
};
use gpui::{
    AnyView, AppContext, Bounds, Context, Entity, FocusHandle, IntoElement, Render, SharedString,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions, div, point,
    prelude::*, px, size,
};
use zbus::{
    blocking::{Connection, connection::Builder},
    fdo::RequestNameFlags,
    interface,
    zvariant::{OwnedValue, Value},
};

use crate::{appearance, files, theme, ui};

/// Use for: the start of `main`. One copy runs at a time: a second start
/// hands its files to the first, and ends.
///
/// ```no_run
/// # use jelly_ui::{app::App, gpui::{self, *}};
/// # struct Notes;
/// # impl Render for Notes {
/// #     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() }
/// # }
/// App::new("org.example.Notes").window("Notes", |_, _| Notes).run();
/// ```
pub struct App {
    id: &'static str,
    size: (f32, f32),
}

impl App {
    /// `id` as the desktop knows it: the name of its `.desktop` file, with
    /// two dots or more, as `org.example.Notes`.
    pub fn new(id: &'static str) -> App {
        App { id, size: (960.0, 640.0) }
    }

    /// How large its window opens.
    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    /// What its window shows. The app ends as the window closes.
    pub fn window<V: Render>(
        self,
        title: impl Into<SharedString>,
        view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) -> Ready<V> {
        let App { id, size } = self;
        Ready { id, size, title: title.into(), view: Box::new(view), open: None }
    }
}

type Make<V> = Box<dyn FnOnce(&mut Window, &mut Context<V>) -> V>;
type Open<V> = Box<dyn Fn(&mut V, Vec<PathBuf>, &mut Window, &mut Context<V>)>;

/// An app with its window, to be [`run`](Ready::run).
pub struct Ready<V> {
    id: &'static str,
    size: (f32, f32),
    title: SharedString,
    view: Make<V>,
    open: Option<Open<V>>,
}

impl<V: Render> Ready<V> {
    /// Takes the files it is started with, and those a later start hands over.
    pub fn on_open(
        mut self,
        open: impl Fn(&mut V, Vec<PathBuf>, &mut Window, &mut Context<V>) + 'static,
    ) -> Self {
        self.open = Some(Box::new(open));
        self
    }

    /// Runs it until its window closes.
    pub fn run(self) {
        let args: Vec<PathBuf> = std::env::args().skip(1).filter_map(|arg| path(&arg)).collect();
        let (ask, mut asked) = unbounded();
        // Held for as long as the app runs.
        let _bus = match serve(Builder::session(), self.id, ask, &args) {
            Ok(Some(bus)) => Some(bus),
            Ok(None) => return,
            Err(error) => {
                log::warn!("{}: runs without the session bus: {error}", self.id);
                None
            }
        };
        let Ready { id, size: (width, height), title, view, open } = self;
        gpui_platform::application().run(move |cx: &mut gpui::App| {
            theme::choose_font(cx);
            appearance::follow(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions { title: Some(title), ..Default::default() }),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: size(px(width), px(height)),
                })),
                app_id: Some(id.into()),
                // See-through, with Jelly's glass behind.
                window_background: WindowBackgroundAppearance::Blurred,
                ..WindowOptions::default()
            };
            let opened = cx.open_window(options, move |window, cx| {
                ui::set_app(window, id);
                let view = cx.new(|cx| view(window, cx));
                let home = cx.focus_handle();
                // Unless the view took them as it was made.
                if window.focused(cx).is_none() {
                    window.focus(&home, cx);
                }
                cx.new(|_| Root { shown: view.clone().into(), view, home })
            });
            cx.spawn(async move |cx| {
                let window = match opened.await {
                    Ok(window) => window,
                    Err(error) => {
                        eprintln!("{id}: no window: {error}");
                        return cx.update(|cx| cx.quit());
                    }
                };
                let mut files = args;
                loop {
                    let open = open.as_ref().filter(|_| !files.is_empty());
                    let gone = window.update(cx, |root, window, cx| {
                        if let Some(open) = open {
                            root.view.update(cx, |view, cx| open(view, files, window, cx));
                        }
                    });
                    let Some(next) = asked.next().await else { break };
                    files = next;
                    let front = window.update(cx, |_, window, _| window.activate_window());
                    if gone.is_err() || front.is_err() {
                        break;
                    }
                }
            })
            .detach();
        });
    }
}

/// The app's view, with what the parts need round it.
struct Root<V> {
    view: Entity<V>,
    shown: AnyView,
    home: FocusHandle,
}

impl<V: Render> Render for Root<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Tab and Shift+Tab among the controls, for every app.
        ui::tab_keys(div(), &self.home, window, cx)
            .size_full()
            .font_family(theme::font())
            .text_size(theme::tx(theme::BODY))
            .text_color(theme::ink())
            .child(self.shown.clone())
            // Last: every part has said by then where its glass is.
            .child(ui::lenses(|_| {}))
    }
}

/// `org.freedesktop.Application`, by which the desktop and a second start ask
/// the copy that runs.
struct Asked(UnboundedSender<Vec<PathBuf>>);

#[interface(name = "org.freedesktop.Application")]
impl Asked {
    fn activate(&self, _platform: HashMap<String, OwnedValue>) {
        let _ = self.0.unbounded_send(Vec::new());
    }

    fn open(&self, uris: Vec<String>, _platform: HashMap<String, OwnedValue>) {
        let _ = self.0.unbounded_send(uris.iter().filter_map(|uri| files::from_uri(uri)).collect());
    }

    fn activate_action(
        &self,
        _name: String,
        _parameter: Vec<OwnedValue>,
        _platform: HashMap<String, OwnedValue>,
    ) {
    }
}

/// Where an app of this id answers: `/org/example/Notes`.
fn place(id: &str) -> String {
    format!("/{}", id.replace('.', "/").replace('-', "_"))
}

/// The file or `file://` URI as a path.
fn path(arg: &str) -> Option<PathBuf> {
    match arg.starts_with("file://") {
        true => files::from_uri(arg),
        false => std::path::absolute(arg).ok(),
    }
}

/// Takes the app's name on the session bus. None: another copy has it, and
/// has been given `args`.
fn serve(
    bus: zbus::Result<Builder<'static>>,
    id: &'static str,
    ask: UnboundedSender<Vec<PathBuf>>,
    args: &[PathBuf],
) -> zbus::Result<Option<Connection>> {
    let bus = bus?.serve_at(place(id), Asked(ask))?.build()?;
    match bus.request_name_with_flags(id, RequestNameFlags::DoNotQueue.into()) {
        Ok(_) => return Ok(Some(bus)),
        // Taken by another copy is an error to zbus.
        Err(zbus::Error::NameTaken) => {}
        Err(error) => return Err(error),
    }
    let uris: Vec<String> = args.iter().map(|path| files::to_uri(path)).collect();
    let none = HashMap::<&str, Value>::new();
    let app = Some("org.freedesktop.Application");
    match uris.is_empty() {
        true => bus.call_method(Some(id), place(id), app, "Activate", &(none,))?,
        false => bus.call_method(Some(id), place(id), app, "Open", &(uris, none))?,
    };
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};

    use super::*;

    #[test]
    fn a_second_copy_hands_its_files_to_the_first() {
        // A bus of the test's own, never the user's.
        let mut daemon = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("dbus-daemon, for a bus of the test's own");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let bus = || Builder::address(address.trim());
        let (id, files) = ("org.example.Hello", [PathBuf::from("/a b")]);
        let ((ask, mut asked), (other, _none)) = (unbounded(), unbounded());
        let first = serve(bus(), id, ask, &[]).unwrap();
        assert!(first.is_some(), "the first runs");
        assert!(serve(bus(), id, other, &files).unwrap().is_none(), "the second does not");
        assert_eq!(asked.try_recv().unwrap(), files);
        daemon.kill().unwrap();
        daemon.wait().unwrap();
    }

    #[test]
    fn an_app_answers_where_the_desktop_asks() {
        assert_eq!(place("org.example.Text-Notes"), "/org/example/Text_Notes");
        assert_eq!(path("file:///a%20b"), Some(PathBuf::from("/a b")));
        assert_eq!(path("/a b"), Some(PathBuf::from("/a b")));
        assert_eq!(path("file://elsewhere/a"), None);
    }
}
