//! Bar, launcher and notifications of Jelly. Draws only content: the glass
//! below is the compositor's work, which also decides what is where.

mod appearance;
mod appimage;
mod apps;
mod asking;
mod audio;
mod awake;
mod bar;
mod bluez;
mod cards;
mod chooser;
mod controls;
mod copies;
mod device;
mod displays;
mod doing;
#[cfg(test)]
mod fakebus;
mod fileops;
mod files;
mod find;
mod held;
mod install;
mod keyring;
mod known;
mod link;
mod media;
mod mic;
mod nearby;
mod netman;
mod notices;
mod own;
mod pages;
mod panel;
mod pill;
mod polkit;
mod portal;
mod radio;
mod remote;
mod settings;
mod share;
mod shot;
mod sum;
mod system;
mod tray;
mod under;
mod update;
mod walls;

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::{
    App, AppContext, Bounds, Context, Entity, Render, SharedString, Size, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions},
    point, px,
};
use jelly_core::{
    desktop::{Action, Adjust},
    ipc::{
        BUBBLE, CENTRE, DROP, MonitorState, PILL, Panel, Request, SHOT, STATUS, State, TOOLS,
        WORKSPACES,
    },
};

use jelly_ui::{gallery, parts, theme, ui};

use crate::{
    apps::AppEntry,
    bar::{CentreView, StatusView, TrayView, WorkspacesView},
    controls::ControlView,
    device::{Battery, Flash},
    link::{News, Requests},
    media::Track,
    notices::{Closed, Notice, Told, Urgency},
    panel::PanelView,
    pill::PillView,
    theme::{CENTRE_SIZE, PILL_HEIGHT, TOP},
};

/// How long the pill shows a new notice.
const PEEK: Duration = Duration::from_secs(6);
/// How long the stack stays once the pointer has left it.
const LINGER: Duration = Duration::from_millis(1500);
/// How long sound and light stay in the pill.
const FLASH: Duration = Duration::from_millis(1400);

/// Everything the shell knows.
pub struct Model {
    pub state: State,
    pub clock: SharedString,
    pub battery: Option<Battery>,
    pub flash: Option<Flash>,
    /// The notices the pill has grown to show, newest first: those that
    /// came close together stack, for a few seconds after the last.
    pub peek: Vec<u32>,
    peeks: u32,
    /// The pointer is on the stack: it stays until the pointer leaves.
    pub peek_held: bool,
    /// Counts them, so an old timer does not end a new one.
    flashes: u64,
    pub track: Option<Track>,
    /// The apps in the tray.
    pub tray: Vec<tray::Item>,
    /// Notices on screen and in the list.
    pub shelf: notices::Shelf,
    pub copies: Vec<(copies::Copy, std::time::SystemTime)>,
    /// Puts a copy back on the clipboard.
    pub keeper: copies::Keeper,
    pub apps: Vec<AppEntry>,
    /// The radios as shown: what the system says, with a job's intent.
    pub radios: radio::Radios,
    radio_watch: radio::Watch,
    /// NetworkManager and BlueZ; `None` without a system bus.
    radio: Option<radio::Radio>,
    pub system: system::System,
    /// Do not disturb: new notices wait in the list unless critical.
    /// Kept across restarts: see `set_quiet`.
    pub quiet: bool,
    /// The apps that record from a microphone, by name.
    pub listening: Vec<String>,
    /// The apps that look through a camera.
    pub filming: Vec<String>,
    /// The island's timer, and the file jobs under way.
    pub timer: Option<jelly_core::timer::Timer>,
    pub works: doing::Works,
    /// Drop: the devices near, and what goes to and fro.
    pub near: nearby::Near,
    /// The shelf, and which list of it is the newest.
    pub held: held::Held,
    held_turn: u64,
    /// The place in the island a picture or text is dragged over.
    pub over: Option<String>,
    /// The place the next one caught was let go on.
    caught_on: Option<String>,
    /// What is dragged now; `taking`: it comes from the shelf.
    pub dragging: Option<jelly_core::ipc::Carried>,
    /// The same, still known when its drop comes after its end.
    pub dragged: Option<jelly_core::ipc::Carried>,
    pub taking: bool,
    /// The last screenshot.
    pictured: Option<std::path::PathBuf>,
    /// The app that plays sound now, by name: shown when no music plays.
    pub sounding: Option<(String, Option<String>)>,
    /// What apps see of the screen now, and the handle that stops it.
    pub shared: Vec<jelly_core::ipc::CastTarget>,
    /// When the screen began to be seen, for the pill's timer.
    pub shared_since: Option<Instant>,
    pub sharing: portal::Sharing,
    /// The settings portal; `None` without a session bus.
    appearance: Option<appearance::Appearance>,
    /// Some app takes or sends keys and pointer, and the handle that stops it.
    pub inputs_on: bool,
    pub inputs: remote::Inputs,
    /// The screen sharing chooser or an input consent, and whether it is on
    /// its way.
    share: Option<gpui::AnyWindowHandle>,
    share_opens: bool,
    /// A panel that opened by itself while a dialog was up: it waits for
    /// the dialog to be answered, rather than refuse what an app asked.
    waiting: Option<Panel>,
    used: HashMap<String, u32>,
    pub requests: Requests,
    bus: Option<zbus::blocking::Connection>,
    tell: link::Teller,
    /// `None` while they open.
    pills: HashMap<String, Option<WindowHandle<PillView>>>,
    workspaces: HashMap<String, Option<WindowHandle<WorkspacesView>>>,
    statuses: HashMap<String, Option<WindowHandle<StatusView>>>,
    /// The tray's drop on each monitor, and how far from the edge it was put.
    trays: HashMap<String, (Option<WindowHandle<bar::TrayChip>>, f32)>,
    /// How wide the pill may be on each monitor: what is beside it on the bar
    /// is never covered.
    pub rooms: HashMap<String, f32>,
    centres: HashMap<String, Option<WindowHandle<CentreView>>>,
    panel: Option<Open>,
    /// What the open panel shows.
    showing: Option<Panel>,
    /// Where the open panel hangs.
    panel_anchor: Anchor,
    /// The island over a fullscreen window, and the monitor it is on.
    drop: Option<(String, WindowHandle<PillView>)>,
    panel_opens: bool,
    /// What plays, in bands: only the pill and the middle watch it.
    pub audio: Entity<audio::Heard>,
    /// Ticks each second of a share or a timer, and as files are copied, for
    /// the views that show it.
    pub share_clock: Entity<ShareClock>,
    ticking: bool,
    listener: audio::Listener,
    drop_opens: bool,
    /// A second activity beside the grown pill: what plays.
    bubble: Option<WindowHandle<pill::BubbleView>>,
    bubble_opens: bool,
    /// The screenshot tool, while it is up.
    shot: Option<Entity<shot::Shot>>,
    /// The Files window, and whether it is on its way.
    files: Option<WindowHandle<files::FilesView>>,
    files_opens: bool,
    /// How the update of Jelly goes, as `jelly-update` writes it.
    pub update: update::Update,
    /// The password dialog, and whether it is on its way.
    ask: Option<WindowHandle<polkit::AskView>>,
    ask_opens: bool,
    /// A request polkit took back before its dialog was up.
    refused: Option<String>,
    /// The Settings window, and whether it is on its way.
    settings: Option<WindowHandle<ControlView>>,
    settings_opens: bool,
    /// The monitors for the Displays page, and changes being tried. Kept
    /// here, not in the window: a trial may end after Settings is closed,
    /// and what was kept must still be written.
    pub displays: displays::Displays,
    /// Small copies of the wallpapers, made once while the shell runs.
    pub thumbs: HashMap<PathBuf, std::sync::Arc<gpui::Image>>,
    /// Asked to be shown in Files while its window was on its way.
    files_shows: Vec<(Vec<std::path::PathBuf>, bool)>,
    /// Copies, moves and the trash: one for the whole shell, so jobs and
    /// undo outlive the Files window.
    pub engine: fileops::Engine,
}

/// The open panel: a list to search, switches and sliders, or the tray.
#[derive(Clone, Copy)]
enum Open {
    List(WindowHandle<PanelView>),
    Controls(WindowHandle<ControlView>),
    Tray(WindowHandle<TrayView>),
}

impl Open {
    fn alive(self, cx: &mut App) -> bool {
        match self {
            Open::List(open) => open.update(cx, |_, _, _| ()).is_ok(),
            Open::Controls(open) => open.update(cx, |_, _, _| ()).is_ok(),
            Open::Tray(open) => open.update(cx, |_, _, _| ()).is_ok(),
        }
    }

    fn close(self, cx: &mut App) {
        let _ = match self {
            Open::List(open) => open.update(cx, |_, window, _| window.remove_window()),
            Open::Controls(open) => open.update(cx, |_, window, _| window.remove_window()),
            Open::Tray(open) => open.update(cx, |_, window, _| window.remove_window()),
        };
    }
}

/// How wide a window of the shell is, 0 before it is open.
fn across<V: 'static>(window: Option<WindowHandle<V>>, cx: &mut gpui::App) -> f32 {
    let width = |window: WindowHandle<V>| {
        window.update(cx, |_, window, _| f32::from(window.viewport_size().width)).ok()
    };
    window.and_then(width).unwrap_or(0.0)
}

/// Panels that are switches and sliders rather than a list to search.
fn controls(panel: Panel) -> bool {
    matches!(
        panel,
        Panel::Wifi
            | Panel::Bluetooth
            | Panel::Sound
            | Panel::Power
            | Panel::Notices
            | Panel::Nearby
    )
}

/// A transparent surface at the top of the screen.
pub struct Surface<'a> {
    pub name: &'a str,
    pub size: (f32, f32),
    pub below: f32,
    pub layer: Layer,
    /// Takes the keyboard.
    pub keys: bool,
    /// Room that tiles leave for it.
    pub room: Option<f32>,
    /// Which edges it holds on to, and how far from the side ones.
    pub anchor: Anchor,
    pub side: f32,
}

pub fn open<V: Render + 'static>(
    surface: Surface,
    cx: &mut App,
    view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    then: impl FnOnce(WindowHandle<V>, &mut App) + 'static,
) {
    let (w, h) = surface.size;
    let keyboard =
        if surface.keys { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
    let opened = cx.open_window(
        WindowOptions {
            titlebar: None,
            focus: surface.keys,
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.0), px(0.0)),
                size: Size::new(px(w), px(h)),
            })),
            window_background: WindowBackgroundAppearance::Transparent,
            inactive_frame_interval: None,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: surface.name.into(),
                layer: surface.layer,
                anchor: surface.anchor,
                exclusive_zone: Some(px(surface.room.unwrap_or(-1.0))),
                margin: Some((px(surface.below), px(surface.side), px(0.0), px(surface.side))),
                keyboard_interactivity: keyboard,
                ..LayerShellOptions::default()
            }),
            ..WindowOptions::default()
        },
        |window, cx| cx.new(|cx| view(window, cx)),
    );
    cx.spawn(async move |cx| match opened.await {
        Ok(handle) => cx.update(|cx| then(handle, cx)),
        // Jelly starts us again, or goes on without us.
        Err(error) => {
            log::error!("could not open a surface: {error}");
            std::process::exit(1);
        }
    })
    .detach();
}

impl Model {
    /// A film in full screen keeps the screens on, even when the app does not
    /// say so; music in the background does not.
    /// Listens only while something plays and its bars can be seen: the
    /// recorder ends when they cannot.
    fn listen(&mut self) {
        let music = self.track.as_ref().is_some_and(|track| track.playing);
        let on = audio::wanted(music, self.sounding.is_some(), &self.state);
        self.listener.set(on, &self.tell);
    }

    fn keep_video(&self) {
        let playing = self.track.as_ref().is_some_and(|track| track.playing);
        awake::video(playing && self.state.monitors.iter().any(|monitor| monitor.covered));
    }

    pub fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        // What says nothing new redraws nothing: every view watches the model.
        match &news {
            News::State(state) if *state == self.state => return,
            News::Clock(clock) if *clock == *self.clock => return,
            News::Battery(battery) if Some(*battery) == self.battery => return,
            News::Tray(items) if *items == self.tray => return,
            News::System(system) if *system == self.system => return,
            News::Listening(apps) if *apps == self.listening => return,
            News::Over(place) if *place == self.over => return,
            News::Inputs(on) if *on == self.inputs_on => return,
            _ => {}
        }
        match news {
            News::State(state) => {
                if theme::set_tone(state.tone, state.accent)
                    | crate::ui::set_lenses(state.lenses)
                    | crate::ui::set_floats(state.floats)
                    | crate::ui::set_popover_glass(state.popovers)
                    | crate::ui::set_popover_pours(state.pours)
                    | {
                        crate::ui::set_room(&state.windows);
                        false
                    }
                    | theme::set_ui(&state.ui)
                    | theme::set_unseen(state.unseen)
                {
                    cx.refresh_windows();
                }
                crate::system::set_windows(&state.windows);
                if let Some(appearance) = &mut self.appearance {
                    appearance.show(&state);
                }
                self.state = state;
                files::set_shown(self.seen(files::APP_ID) || self.seen(files::pick::APP_ID));
                self.listen();
                self.keep_video();
                self.keep_pills(cx);
            }
            // Settings is a window, like Files.
            News::Open(Panel::Settings) => return self.open_settings(None, cx),
            News::Open(panel) => return self.open_panel(panel, cx),
            News::Files => return self.open_files(cx),
            News::ShowFiles { paths, items } => {
                self.files_shows.push((paths, items));
                return self.open_files(cx);
            }
            News::Offer(path, offer) => return self.offer(path, offer, cx),
            News::Pick(ask, answer) => return self.pick(*ask, answer, cx),
            News::Adjust(what) => return self.adjust(what),
            News::Clock(clock) => self.clock = clock.into(),
            News::Battery(battery) => {
                let low = |b: &Battery| b.level <= 0.1 && !b.charging;
                if low(&battery) && !self.battery.as_ref().is_some_and(low) {
                    self.add_notice(
                        Notice {
                            id: 0,
                            app: "Battery".into(),
                            title: "Battery is almost empty".into(),
                            body: format!("{:.0} percent left", battery.level * 100.0),
                            urgency: Urgency::Critical,
                            ..Notice::default()
                        },
                        cx,
                    );
                }
                let gulp = device::plugged(self.battery.replace(battery), battery);
                if let Some(flash) = gulp {
                    self.nudge();
                    return self.hear(News::Flash(flash), cx);
                }
            }
            News::Picture(failed) => {
                // The screenshot tool flashes only once it is sure.
                if let Some(shot) = &self.shot {
                    shot.update(cx, |shot, cx| shot.taken(failed.is_none(), cx));
                }
                let saved = self.pictured.as_deref().filter(|_| failed.is_none() && !self.quiet);
                if let Some(notice) = saved.map(Model::picture_notice) {
                    return self.hear(News::Notice(notice), cx);
                }
                let text = failed.unwrap_or_else(|| "saved and copied".into());
                let flash = Flash { icon: crate::theme::icons::PICTURE, level: None, text };
                return self.hear(News::Flash(flash), cx);
            }
            News::Flash(flash) => {
                self.flash = Some(flash);
                self.flashes += 1;
                let count = self.flashes;
                cx.spawn(async move |model, cx| {
                    cx.background_executor().timer(FLASH).await;
                    let _ = model.update(cx, |model, cx| {
                        if model.flashes == count {
                            model.flash = None;
                            model.keep_drop(cx);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            News::Track(track) => {
                // GPUI keeps every picture it decoded, at full size: a cover
                // that is no longer shown is let go, or each song adds one.
                // shortcut: the cover shown is kept at full size (up to some
                // 36 MB for 3000 px); decode it small if that ever shows.
                let art = |t: &Option<media::Track>| t.as_ref().and_then(|t| t.art.clone());
                if let Some(old) = art(&self.track).filter(|old| art(&track).as_ref() != Some(old))
                {
                    gpui::ImageSource::from(old).remove_asset(cx);
                }
                self.track = track;
                self.listen();
                self.keep_video();
            }
            // Thirty times a second: it skips the rest of the shell.
            News::Audio(levels) => {
                // The master in the middle moves only on a bare monitor.
                let middle = !self.state.still
                    && self.state.monitors.iter().any(|monitor| monitor.bare && !monitor.covered);
                if middle {
                    let pair = |i: usize| (levels[i * 2] + levels[i * 2 + 1]) / 2.0;
                    self.requests.send(jelly_core::ipc::Request::Beat(std::array::from_fn(pair)));
                }
                return self.audio.update(cx, |heard, cx| {
                    heard.0 = levels;
                    cx.notify();
                });
            }
            News::Frozen(path) => return self.start_shot(path, cx),
            News::Notice(notice) => self.add_notice(notice, cx),
            News::CloseNotice(id) => {
                let told = self.shelf.close(id, Closed::Asked);
                self.tell_apps(told, cx);
            }
            News::Copied(copy) => {
                self.inputs.copied(&copy);
                copies::remember(&mut self.copies, copy, SystemTime::now());
            }
            News::Apps(apps) => self.apps = apps,
            News::Listening(apps) => self.listening = apps,
            News::Filming(programs) => {
                let called = |program: String| {
                    let ranked = self.apps.iter();
                    let ranked = ranked.filter_map(|app| Some((apps::owns(app, &program)?, app)));
                    let app = ranked.min_by_key(|(rank, _)| *rank);
                    app.map_or(program, |(_, app)| app.name.clone())
                };
                let filming: Vec<String> = programs.into_iter().map(called).collect();
                if filming == self.filming {
                    return;
                }
                self.filming = filming;
            }
            News::Work(info) => return self.hear_work(*info, cx),
            News::Near(state) => return self.hear_near(state, cx),
            News::Timer(time) => return self.start_timer(time, cx),
            News::Over(place) => self.over = place,
            News::Dragging(what) => {
                self.dragging = what;
                self.over = None;
                self.dragged = what.or(self.dragged);
                self.taking &= what.is_some();
                if what == Some(jelly_core::ipc::Carried::Files) && !self.taking {
                    self.near_look(false);
                }
            }
            News::CaughtOn(place) => {
                self.caught_on = Some(place);
                return;
            }
            News::Caught(Some(path)) => {
                let on = self.caught_on.take();
                return self.caught(path, on.as_deref(), cx);
            }
            News::Copy(copy) => {
                self.copy(copy);
                let (icon, text) = (theme::icons::COPY, "copied".into());
                return self.hear(News::Flash(Flash { icon, level: None, text }), cx);
            }
            News::Caught(None) => {
                let (icon, text) = (theme::icons::TRAY, "could not hold it".into());
                return self.hear(News::Flash(device::Flash { icon, level: None, text }), cx);
            }
            News::PictureAt(path) => {
                self.pictured = Some(path);
                return;
            }
            News::Sounding(app) => {
                self.sounding = app;
                self.listen();
            }
            News::Choose(choosing) => return self.choose_share(choosing, cx),
            News::Sharing(shown) => {
                match (self.shared.is_empty(), shown.is_empty()) {
                    (true, false) => self.shared_since = Some(Instant::now()),
                    (_, true) => self.shared_since = None,
                    _ => {}
                }
                self.shared = shown;
            }
            News::Consent(consenting) => {
                let (model, size) = (cx.entity(), share::consent_size(&consenting.asked));
                let view = move |window: &mut Window, cx: &mut Context<share::ConsentView>| {
                    share::ConsentView::new(model, consenting, window, cx)
                };
                return self.open_dialog(size, view, cx);
            }
            News::OpenWith(opening) => {
                let model = cx.entity();
                let view = move |window: &mut Window, cx: &mut Context<share::OpenWithView>| {
                    share::OpenWithView::new(model, opening, window, cx)
                };
                return self.open_dialog(share::OPEN_WITH_SIZE, view, cx);
            }
            News::Inputs(on) => self.inputs_on = on,
            News::Captured(captured) => return self.inputs.captured(captured),
            News::Tray(items) => {
                self.tray = items;
                self.bar_resized(cx);
            }
            News::Radio(heard) => {
                let asks = matches!(heard, radio::Heard::Ask(_));
                if let Some(job) = self.radio_watch.heard(heard) {
                    self.start_radio(job);
                }
                let radios = self.radio_watch.shown();
                if radios == self.radios && !asks {
                    return;
                }
                let news = device::joined(&self.radios, &radios);
                let before = std::mem::replace(&mut self.radios, radios);
                self.near_networks(&before, cx);
                // A device asks while nothing shows: the Bluetooth panel
                // opens, or the question would wait unseen and time out.
                if asks && !self.panel.is_some_and(|open| open.alive(cx)) {
                    if !self.dialog_up(cx) {
                        return self.open_panel(Panel::Bluetooth, cx);
                    }
                    self.waiting = Some(Panel::Bluetooth);
                }
                if let Some(flash) = news {
                    return self.hear(News::Flash(flash), cx);
                }
            }
            News::Ask(cookie, asking) => return self.ask_password(cookie, asking, cx),
            News::Update(update) => {
                if update == self.update {
                    return;
                }
                self.update = update;
                if self.update == update::Update::Current {
                    let icon = crate::theme::icons::CHECK;
                    let text = "Jelly is up to date".into();
                    self.hear(News::Flash(Flash { icon, level: None, text }), cx);
                }
                match self.update.notice() {
                    Some(notice) => self.add_notice(notice, cx),
                    None => {
                        let told = self.shelf.close(update::NOTICE, Closed::Asked);
                        self.tell_apps(told, cx);
                    }
                }
            }
            News::System(system) => {
                let news = device::switched(&self.system, &system);
                self.system = system;
                if let Some(flash) = news {
                    return self.hear(News::Flash(flash), cx);
                }
            }
            News::Outputs(outputs) => self.displays.heard(outputs),
            News::OutputsKept(kept) => {
                let path = settings::config_path();
                let written = path.map(|path| self.displays.settle(kept, &path));
                if let Some(Err(error)) = written {
                    self.displays.said = Some(error);
                }
                self.requests.send(Request::Outputs);
            }
        }
        self.keep_bubble(cx);
        self.keep_drop(cx);
        self.tick(cx);
        cx.notify();
    }

    /// Jelly froze the screen for the screenshot tool. Asked again while it
    /// is up, it leaves instead.
    fn start_shot(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if let Some(shot) = self.shot.take() {
            if shot.read(cx).phase != shot::Phase::Gone {
                let _ = std::fs::remove_file(&path);
                return shot.update(cx, |shot, cx| shot.close(false, cx));
            }
        }
        let Some(monitor) = self.state.monitors.iter().find(|m| m.focused).cloned() else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        let requests = self.requests.clone();
        cx.spawn(async move |model, cx| {
            let frozen = cx.background_executor().spawn(async move { shot::load(&path) }).await;
            let Some(frozen) = frozen else {
                return log::warn!("the frozen screen could not be read");
            };
            let _ = model.update(cx, |model, cx| {
                let screen = [monitor.width, monitor.height];
                let name = monitor.name.clone();
                let shot = cx.new(|_| shot::Shot::new(frozen, screen, name, requests));
                model.shot = Some(shot.clone());
                model.open_shot(shot, &monitor, cx);
            });
        })
        .detach();
    }

    fn open_shot(
        &mut self,
        shot: Entity<shot::Shot>,
        monitor: &MonitorState,
        cx: &mut Context<Self>,
    ) {
        let name = format!("{SHOT}{}", monitor.name);
        let surface = Surface {
            name: &name,
            size: (monitor.width, monitor.height),
            below: 0.0,
            layer: Layer::Overlay,
            keys: true,
            room: None,
            anchor: Anchor::TOP | Anchor::LEFT,
            side: 0.0,
        };
        let (tools_name, (w, h)) = (format!("{TOOLS}{}", monitor.name), shot::TOOLS_SIZE);
        let (width, height) = (monitor.width, monitor.height);
        let view = {
            let shot = shot.clone();
            move |window: &mut Window, cx: &mut Context<shot::ShotView>| {
                shot::ShotView::new(shot, window, cx)
            }
        };
        open(surface, cx, view, move |_, cx| {
            // The toolbar comes after, so it lies on top.
            let surface = Surface {
                name: &tools_name,
                size: (w, h),
                below: height - h - shot::TOOLS_BELOW,
                layer: Layer::Overlay,
                keys: false,
                room: None,
                anchor: Anchor::TOP | Anchor::LEFT,
                side: (width - w) / 2.0,
            };
            let view = move |window: &mut Window, cx: &mut Context<shot::ToolsView>| {
                shot::ToolsView::new(shot, window, cx)
            };
            open(surface, cx, view, |_, _| {});
        });
    }

    /// Music beside the pill while the pill shows a notice: two activities
    /// at once, the second in a round drop of its own.
    fn keep_bubble(&mut self, cx: &mut Context<Self>) {
        let playing = self.track.as_ref().is_some_and(|t| t.playing);
        let monitor = self.state.monitors.iter().find(|m| m.focused);
        // The master down in the middle dances to the music itself: a
        // second drop for it beside the notice would be one too many.
        let bare = monitor.is_some_and(|m| m.bare);
        let wanted = !self.peek.is_empty() && playing && !self.covered() && !bare;
        let width = monitor.map_or(0.0, |m| m.width);
        if !wanted || width == 0.0 {
            if let Some(window) = self.bubble.take() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            return;
        }
        if self.bubble.is_some() || std::mem::replace(&mut self.bubble_opens, true) {
            return;
        }
        let model = cx.entity();
        let name = format!("{BUBBLE}{}", monitor.map_or("", |m| m.name.as_str()));
        let surface = Surface {
            name: &name,
            size: (pill::BUBBLE, pill::BUBBLE),
            below: TOP + 6.0,
            layer: Layer::Overlay,
            keys: false,
            room: None,
            anchor: Anchor::TOP | Anchor::LEFT,
            // Right of the grown pill, which is centred.
            side: width / 2.0 + pill::DROP_WIDTH / 2.0 + 12.0,
        };
        let view = {
            let model = model.clone();
            move |_: &mut Window, cx: &mut Context<pill::BubbleView>| {
                pill::BubbleView::new(model, cx)
            }
        };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, cx| {
                (model.bubble, model.bubble_opens) = (Some(window), false);
                // It may be over already.
                model.keep_bubble(cx);
            });
        });
    }

    /// The bar of every monitor: workspaces, pill and status icons.
    fn keep_pills(&mut self, cx: &mut Context<Self>) {
        let bar = |anchor, room, width| (anchor, room, (width, PILL_HEIGHT), Layer::Top);
        let pill = bar(Anchor::TOP, Some(PILL_HEIGHT), 180.0);
        self.keep(cx, |m| &mut m.pills, PILL, pill, PillView::new);
        let left = bar(Anchor::TOP | Anchor::LEFT, None, 120.0);
        self.keep(cx, |m| &mut m.workspaces, WORKSPACES, left, WorkspacesView::new);
        let right = bar(Anchor::TOP | Anchor::RIGHT, None, 200.0);
        self.keep(cx, |m| &mut m.statuses, STATUS, right, StatusView::new);
        self.keep_trays(cx);
        // Below the windows, in the middle: seen only when nothing is open.
        let middle = (Anchor::empty(), None, (CENTRE_SIZE, CENTRE_SIZE), Layer::Bottom);
        self.keep(cx, |m| &mut m.centres, CENTRE, middle, CentreView::new);
    }

    /// What is beside the pill changed its width: the tray's chip is placed
    /// after the status icons, and the pill told its room.
    pub fn bar_resized(&mut self, cx: &mut Context<Self>) {
        self.keep_trays(cx);
        let mut rooms = HashMap::new();
        for monitor in &self.state.monitors {
            let name = &monitor.name;
            let left = across(self.workspaces.get(name).copied().flatten(), cx);
            let right = across(self.statuses.get(name).copied().flatten(), cx);
            let tray = self.trays.get(name).map_or(0.0, |(window, _)| 8.0 + across(*window, cx));
            // It hangs from the middle, so the wider side decides. 12 at the
            // screen's edge, and as much beside the pill.
            let beside = left.max(right + tray) + 2.0 * 12.0;
            rooms.insert(name.clone(), monitor.width - 2.0 * beside);
        }
        if rooms != self.rooms {
            self.rooms = rooms;
            cx.notify();
        }
    }

    /// The tray's own drop, just left of the status icons, on monitors whose
    /// status icons are up, and only while apps are in it. Surfaces cannot
    /// move, so one is opened afresh when the icons beside it change width.
    pub fn keep_trays(&mut self, cx: &mut Context<Self>) {
        let mut wanted = HashMap::new();
        for monitor in &self.state.monitors {
            let status = self.statuses.get(&monitor.name).copied().flatten();
            let width = status.and_then(|window| {
                window.update(cx, |_, window, _| f32::from(window.viewport_size().width)).ok()
            });
            if let Some(width) = width.filter(|_| !self.tray.is_empty()) {
                // The status icons' own edge gap, their width, and a gap.
                wanted.insert(monitor.name.clone(), 12.0 + width + 8.0);
            }
        }
        let trays = std::mem::take(&mut self.trays);
        for (name, (window, side)) in trays {
            let keep = wanted.get(&name).is_some_and(|want| (want - side).abs() < 1.0);
            let alive = window.is_none_or(|w| w.update(cx, |_, _, _| ()).is_ok());
            if keep && alive {
                self.trays.insert(name, (window, side));
            } else if let Some(window) = window {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        }
        for (name, side) in wanted {
            if self.trays.contains_key(&name) {
                continue;
            }
            self.trays.insert(name.clone(), (None, side));
            let (model, of) = (cx.entity(), name.clone());
            let keeper = model.clone();
            let surface = Surface {
                name: &format!("{}{name}", jelly_core::ipc::TRAY),
                size: (60.0, PILL_HEIGHT),
                below: TOP,
                layer: Layer::Top,
                keys: false,
                room: None,
                anchor: Anchor::TOP | Anchor::RIGHT,
                side,
            };
            let view = move |_: &mut Window, cx: &mut Context<bar::TrayChip>| {
                bar::TrayChip::new(model, of, cx)
            };
            open(surface, cx, view, move |window, cx| {
                keeper.update(cx, |model, cx| match model.trays.get_mut(&name) {
                    Some(tray) if tray.0.is_none() && tray.1 == side => tray.0 = Some(window),
                    // The icons changed width while it opened: another took its place.
                    _ => cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }),
                });
            });
        }
    }

    /// Keeps one surface of a kind for every monitor, and none for monitors
    /// that went away.
    fn keep<V: Render + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        pick: fn(&mut Model) -> &mut HashMap<String, Option<WindowHandle<V>>>,
        prefix: &'static str,
        (anchor, room, size, layer): (Anchor, Option<f32>, (f32, f32), Layer),
        make: fn(Entity<Model>, String, &mut Context<V>) -> V,
    ) {
        let names: Vec<String> = self.state.monitors.iter().map(|m| m.name.clone()).collect();
        pick(self).retain(|name, window| {
            let stays = names.contains(name);
            if let Some(window) = window.filter(|_| !stays) {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            stays
        });
        for name in names {
            let known = pick(self).get(&name).copied();
            let mut alive = |window: &WindowHandle<V>| window.update(cx, |_, _, _| ()).is_ok();
            if known.is_some_and(|window| window.as_ref().is_none_or(&mut alive)) {
                continue;
            }
            pick(self).insert(name.clone(), None);
            let (model, of) = (cx.entity(), name.clone());
            let keeper = model.clone();
            let side = if anchor.intersects(Anchor::LEFT | Anchor::RIGHT) { 12.0 } else { 0.0 };
            let below = if anchor.contains(Anchor::TOP) { TOP } else { 0.0 };
            let surface = Surface {
                name: &format!("{prefix}{name}"),
                size,
                below,
                layer,
                keys: false,
                room,
                anchor,
                side,
            };
            let view = move |_: &mut Window, cx: &mut Context<V>| make(model, of, cx);
            open(surface, cx, view, move |window, cx| {
                keeper.update(cx, |model, _| pick(model).insert(name, Some(window)));
            });
        }
    }

    /// Changes sound or power; the lists come again when it is done.
    /// Reads again what a page of the settings shows.
    pub fn refresh_for(&mut self, page: usize, _: &mut Context<Self>) {
        match pages::PAGES[page % pages::PAGES.len()].1 {
            "Overview" | "Sound" | "Power" => system::refresh(self.tell.clone()),
            "Displays" => {
                system::refresh(self.tell.clone());
                self.requests.send(Request::Outputs);
            }
            _ => {}
        }
    }

    /// Puts it on the clipboard again, and first in the list.
    pub fn copy(&mut self, copy: copies::Copy) {
        self.keeper.keep(copy.clone());
        self.inputs.copied(&copy);
        copies::remember(&mut self.copies, copy, SystemTime::now());
    }

    /// Forgets one copy, or all of them.
    pub fn forget(&mut self, copy: Option<&copies::Copy>) {
        match copy {
            Some(copy) => self.copies.retain(|(known, _)| known != copy),
            None => self.copies.clear(),
        }
    }

    /// Looks for a newer Jelly; says "up to date" when there is none.
    pub fn check_update(&mut self, loud: bool) {
        if !self.update.running() {
            update::check(self.tell.clone(), loud);
        }
    }

    /// Updates Jelly, unless it is updating already.
    pub fn start_update(&mut self, cx: &mut Context<Self>) {
        if self.update.running() {
            return;
        }
        update::start(self.tell.clone());
        // Seen at once; the updater says the rest.
        self.hear(News::Update(update::Update::Checking), cx);
    }

    pub fn change(&mut self, command: String) {
        system::change(command, self.tell.clone());
    }

    /// As `change`, for a level that follows a drag: see `system::slide`.
    pub fn slide(&mut self, key: String, command: String) {
        system::slide(key, command, self.tell.clone());
    }

    /// Starts a Wi-Fi or Bluetooth job; the list comes again when it is done.
    /// The switch shows the new state at once and keeps it while the job
    /// runs; a click meanwhile waits its turn.
    pub fn radio(&mut self, job: radio::Job) {
        if let Some(job) = self.radio_watch.ask(job) {
            self.start_radio(job);
        }
        self.radios = self.radio_watch.shown();
    }

    fn start_radio(&mut self, job: radio::Job) {
        match &self.radio {
            Some(radio) => radio.start(job),
            None => {
                let trouble = Some("there is no system bus".to_string());
                if let Some(next) = self.radio_watch.heard(radio::Heard::Done { job, trouble }) {
                    self.start_radio(next);
                }
            }
        }
    }

    /// Puts a question in the Wi-Fi or Bluetooth panel.
    pub fn ask(&mut self, question: radio::Question) {
        self.radio_watch.put(Some(question));
        self.radios = self.radio_watch.shown();
    }

    /// The user answered the question in the panel.
    pub fn answer(&mut self, answer: radio::Answer) {
        use radio::{Answer, Job, Question};
        match (self.radio_watch.take(), answer) {
            (Some(Question::Password { ssid, hidden, .. }), Answer::Text(password)) => {
                self.radio(Job::Join { ssid, password: Some(password), hidden })
            }
            // A hidden network asks its password next; none for an open one.
            (Some(Question::Hidden), Answer::Text(ssid)) if !ssid.trim().is_empty() => {
                let ssid = ssid.trim().to_string();
                self.radio_watch.put(Some(Question::Password { ssid, hidden: true, again: false }));
            }
            (Some(Question::Rename { address, .. }), Answer::Text(name))
                if !name.trim().is_empty() =>
            {
                self.radio(Job::Rename(address, name))
            }
            (Some(Question::Pairing { id, .. }), answer) => {
                if let Some(radio) = &self.radio {
                    radio.answer(id, answer);
                }
            }
            _ => {}
        }
        self.radios = self.radio_watch.shown();
    }

    /// Devices and networks are looked for while it is held.
    pub fn scan(&self) -> Option<radio::Scan> {
        self.radio.as_ref().map(radio::Radio::scan)
    }

    /// Wi-Fi looks around once.
    pub fn look(&self) {
        if let Some(radio) = &self.radio {
            radio.look();
        }
    }

    pub fn show_unnamed(&mut self) {
        self.radio_watch.show_unnamed();
        self.radios = self.radio_watch.shown();
    }

    /// The panel on screen now, if any.
    /// Whether this panel is open now.
    fn panel_shows(&self, panel: Panel, cx: &mut App) -> bool {
        self.showing == Some(panel) && self.panel.is_some_and(|open| open.alive(cx))
    }

    fn close_panel(&mut self, cx: &mut App) {
        if let Some(open) = self.panel.take() {
            open.close(cx);
        }
    }

    pub fn shown_panel(model: &Entity<Model>, cx: &mut App) -> Option<Panel> {
        let (open, showing) = {
            let model = model.read(cx);
            (model.panel, model.showing)
        };
        open.filter(|open| open.alive(cx)).and(showing)
    }

    /// polkit or gnome-keyring wants a password: Jelly's dialog, on the panel's glass, in
    /// place of the panel. Esc, Super+W, a click away or another panel
    /// close it, and the request is cancelled.
    fn ask_password(&mut self, cookie: String, asking: polkit::Asking, cx: &mut Context<Self>) {
        let alive = self.ask.filter(|window| window.update(cx, |_, _, _| ()).is_ok());
        let polkit::Asking::Open { message, heading, answers } = asking else {
            let closing = matches!(asking, polkit::Asking::Close);
            let heard = alive.map(|window| {
                window.update(cx, |view, window, cx| {
                    let mine = view.cookie == cookie;
                    if mine {
                        view.hear(asking, window, cx);
                    }
                    mine
                })
            });
            if closing && !matches!(heard, Some(Ok(true))) {
                self.refused = Some(cookie);
            }
            return;
        };
        // shortcut: one request at a time; another while one shows is
        // cancelled. Queue them if two programs ever ask at once.
        if alive.is_some() || self.ask_opens || self.refused.as_ref() == Some(&cookie) {
            return;
        }
        if let Some(open) = self.panel.take() {
            open.close(cx);
        }
        self.ask_opens = true;
        let model = cx.entity();
        let surface = Surface {
            name: jelly_core::ipc::PANEL,
            size: polkit::SIZE,
            below: TOP + PILL_HEIGHT + 14.0,
            layer: Layer::Overlay,
            keys: true,
            room: None,
            anchor: self.dialog_anchor(),
            side: 0.0,
        };
        let asked = (message, heading, answers);
        let mine = cookie.clone();
        let view = move |window: &mut Window, cx: &mut Context<polkit::AskView>| {
            polkit::AskView::new(mine, asked, window, cx)
        };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, cx| {
                model.ask_opens = false;
                if model.refused.as_ref() == Some(&cookie) {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                } else {
                    model.after(window, cx);
                    model.ask = Some(window);
                }
            });
        });
    }

    /// An app wants to share the screen: the chooser, on the panel's glass
    /// under the island, holding the keys.
    fn choose_share(&mut self, choosing: share::Choosing, cx: &mut Context<Self>) {
        let model = cx.entity();
        let view = move |window: &mut Window, cx: &mut Context<share::ShareView>| {
            share::ShareView::new(model, choosing, window, cx)
        };
        self.open_dialog(share::SIZE, view, cx);
    }

    /// Whether a dialog an app or polkit waits on is up, or on its way.
    fn dialog_up(&self, cx: &mut Context<Self>) -> bool {
        let share = self.share.is_some_and(|w| w.update(cx, |_, _, _| ()).is_ok());
        let ask = self.ask.is_some_and(|w| w.update(cx, |_, _, _| ()).is_ok());
        self.share_opens || self.ask_opens || share || ask
    }

    /// Once `dialog` is gone, a panel that waited for it opens.
    fn after<V: Render + 'static>(&mut self, dialog: WindowHandle<V>, cx: &mut Context<Self>) {
        let Ok(view) = dialog.update(cx, |_, _, cx| cx.entity()) else { return };
        cx.observe_release(&view, |_, _, cx| {
            cx.spawn(async move |model, cx| {
                let _ = model.update(cx, |model, cx| {
                    if !model.dialog_up(cx)
                        && let Some(panel) = model.waiting.take()
                    {
                        model.open_panel(panel, cx);
                    }
                });
            })
            .detach();
        })
        .detach();
    }

    /// Where a dialog hangs: just under the pill, which it grows out of, or
    /// over the master in the middle of an empty workspace.
    fn dialog_anchor(&self) -> Anchor {
        let bare = self.state.monitors.iter().any(|m| m.focused && m.bare);
        if bare { Anchor::empty() } else { Anchor::TOP }
    }

    /// The surface of a dialog under the island, which takes the panel's
    /// place. It holds no keys: who asks for those says so.
    pub fn under_island(&mut self, size: (f32, f32), cx: &mut Context<Self>) -> Surface<'static> {
        if let Some(open) = self.panel.take() {
            open.close(cx);
        }
        Surface {
            name: jelly_core::ipc::PANEL,
            size,
            below: TOP + PILL_HEIGHT + 14.0,
            layer: Layer::Overlay,
            keys: false,
            room: None,
            anchor: self.dialog_anchor(),
            side: 0.0,
        }
    }

    /// A portal dialog: on the panel's glass under the island, holding the keys.
    fn open_dialog<V: Render + 'static>(
        &mut self,
        size: (f32, f32),
        view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
        cx: &mut Context<Self>,
    ) {
        // shortcut: one dialog at a time; an app asking while it is up is
        // told no. Queue them if two apps ever ask at once.
        let up = self.share.is_some_and(|window| window.update(cx, |_, _, _| ()).is_ok());
        if up || self.share_opens {
            return;
        }
        self.share_opens = true;
        let model = cx.entity();
        let surface = Surface { keys: true, ..self.under_island(size, cx) };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, cx| {
                model.after(window, cx);
                (model.share, model.share_opens) = (Some(window.into()), false);
            });
        });
    }

    fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        // A panel asked for puts the dialogs away: they hang where it would.
        // Only the user asks here; one that opens by itself waits (`waiting`).
        self.waiting = None;
        if let Some(window) = self.ask.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        if let Some(window) = self.share.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        self.showing = Some(panel);
        if panel == Panel::Launcher {
            // The list on show now is the old one; the fresh one swaps in when read.
            let tell = self.tell.clone();
            std::thread::spawn(move || tell.unbounded_send(News::Apps(apps::load())));
        }
        if matches!(panel, Panel::Wifi | Panel::Bluetooth) {
            // Sorted afresh by strength, then kept in place while open.
            self.radio_watch.fresh();
        }
        if matches!(panel, Panel::Sound | Panel::Power) {
            system::refresh(self.tell.clone());
        }
        // Status panels hang below their icons, the rest below the master.
        let anchor = match panel {
            Panel::Wifi
            | Panel::Bluetooth
            | Panel::Notices
            | Panel::Power
            | Panel::Sound
            | Panel::Nearby => Anchor::TOP | Anchor::RIGHT,
            // On an empty workspace the master is in the middle, and the
            // launcher grows out of it there.
            _ if self.state.monitors.iter().any(|m| m.focused && m.bare) => Anchor::empty(),
            _ => Anchor::TOP,
        };
        // The compositor closes it, so an open one only changes, unless it
        // must hang elsewhere: then the glass flows across to the new one.
        if let Some(open) = self.panel.take() {
            let shown = match open {
                _ if anchor != self.panel_anchor => false,
                Open::List(open) if !controls(panel) => {
                    open.update(cx, |view, window, cx| view.show(panel, window, cx)).is_ok()
                }
                Open::Controls(open) if controls(panel) => {
                    open.update(cx, |view, window, cx| view.show(panel, window, cx)).is_ok()
                }
                _ => false,
            };
            if shown {
                self.panel = Some(open);
                return;
            }
            open.close(cx);
        }
        if std::mem::replace(&mut self.panel_opens, true) {
            return;
        }
        self.panel_anchor = anchor;
        let model = cx.entity();
        let surface = Surface {
            name: jelly_core::ipc::PANEL,
            size: match panel {
                _ if controls(panel) => controls::size(panel, &[]),
                _ => panel::size(panel),
            },
            below: TOP + PILL_HEIGHT + 14.0,
            layer: Layer::Overlay,
            keys: true,
            room: None,
            anchor,
            side: if anchor == Anchor::TOP { 0.0 } else { 12.0 },
        };
        if controls(panel) {
            let view = {
                let model = model.clone();
                move |window: &mut Window, cx: &mut Context<ControlView>| {
                    ControlView::new(model, panel, 0, window, cx)
                }
            };
            return open(surface, cx, view, move |window, cx| {
                model.update(cx, |model, _| {
                    (model.panel, model.panel_opens) = (Some(Open::Controls(window)), false);
                });
            });
        }
        let view = {
            let model = model.clone();
            move |window: &mut Window, cx: &mut Context<PanelView>| {
                PanelView::new(model, panel, window, cx)
            }
        };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, _| {
                (model.panel, model.panel_opens) = (Some(Open::List(window)), false);
            });
        });
    }

    /// The tray's drop, below the status icons, like their panels. The
    /// shell opens it itself: the compositor knows no key for it. Asked
    /// again while open, it closes.
    pub fn open_tray(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.ask.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
        if let Some(open) = self.panel.take() {
            let tray = matches!(open, Open::Tray(_)) && open.alive(cx);
            open.close(cx);
            if tray {
                return;
            }
        }
        if std::mem::replace(&mut self.panel_opens, true) {
            return;
        }
        (self.showing, self.panel_anchor) = (None, Anchor::TOP | Anchor::RIGHT);
        // Under the tray's own drop, so it pours out of it.
        let focused = self.state.monitors.iter().find(|m| m.focused).map(|m| m.name.clone());
        let side = focused.and_then(|name| self.trays.get(&name)).map_or(12.0, |(_, side)| *side);
        let model = cx.entity();
        let surface = Surface {
            name: jelly_core::ipc::PANEL,
            size: bar::TRAY_SIZE,
            below: TOP + PILL_HEIGHT + 14.0,
            layer: Layer::Overlay,
            keys: true,
            room: None,
            anchor: self.panel_anchor,
            side,
        };
        let view = {
            let model = model.clone();
            move |window: &mut Window, cx: &mut Context<TrayView>| TrayView::new(model, window, cx)
        };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, _| {
                (model.panel, model.panel_opens) = (Some(Open::Tray(window)), false);
            });
        });
    }

    /// Files is a window like any other: it floats, tiles and closes like
    /// one. There is one: asked again, it comes to the front.
    fn open_files(&mut self, cx: &mut Context<Self>) {
        if self.files_opens {
            return;
        }
        if let Some(window) = self.files
            && window.update(cx, |_, _, _| ()).is_ok()
        {
            self.show_in_files(cx);
            let shown = self.state.windows.iter().find(|w| w.app_id == files::APP_ID);
            if let Some(shown) = shown {
                self.requests.send(Request::FocusWindow(shown.id));
            }
            return;
        }
        self.files_opens = true;
        let (requests, keeper, (w, h)) = (self.requests.clone(), self.keeper.clone(), files::SIZE);
        let engine = self.engine.clone();
        let accent = self.state.accent;
        let opened = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Files".into()),
                    ..TitlebarOptions::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: Size::new(px(w), px(h)),
                })),
                kind: WindowKind::Normal,
                app_id: Some(files::APP_ID.into()),
                // See-through, with Jelly's glass behind.
                window_background: WindowBackgroundAppearance::Blurred,
                ..WindowOptions::default()
            },
            move |window, cx| {
                ui::set_app(window, files::APP_ID);
                cx.new(|cx| files::FilesView::new(requests, keeper, engine, accent, window, cx))
            },
        );
        cx.spawn(async move |model, cx| {
            let opened = opened.await;
            let _ = model.update(cx, |model, cx| {
                model.files_opens = false;
                match opened {
                    Ok(window) => {
                        model.files = Some(window);
                        model.show_in_files(cx);
                    }
                    // Unlike a bar, not worth losing the shell over.
                    Err(error) => {
                        log::error!("could not open Files: {error}");
                        let icon = crate::theme::icons::FOLDER;
                        let flash = Flash { icon, level: None, text: "Files did not open".into() };
                        model.hear(News::Flash(flash), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// A file chooser, for an app or for Settings: Files in a window of its
    /// own, one for each asking, which answers once and goes. Closed any
    /// way but its buttons, the answer is dropped, which is a cancel.
    pub fn pick(
        &mut self,
        ask: files::pick::Ask,
        answer: files::pick::Answer,
        cx: &mut Context<Self>,
    ) {
        let (requests, keeper, engine) =
            (self.requests.clone(), self.keeper.clone(), self.engine.clone());
        let (accent, (w, h)) = (self.state.accent, files::pick::SIZE);
        let opened = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(ask.title.clone().into()),
                    ..TitlebarOptions::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: Size::new(px(w), px(h)),
                })),
                kind: WindowKind::Normal,
                app_id: Some(files::pick::APP_ID.into()),
                window_background: WindowBackgroundAppearance::Blurred,
                ..WindowOptions::default()
            },
            move |window, cx| {
                ui::set_app(window, files::pick::APP_ID);
                cx.new(|cx| {
                    let mut view =
                        files::FilesView::new(requests, keeper, engine, accent, window, cx);
                    view.start_pick(ask, answer, window, cx);
                    view
                })
            },
        );
        cx.spawn(async move |_, _| {
            if let Err(error) = opened.await {
                log::error!("could not open the file chooser: {error}");
            }
        })
        .detach();
    }

    /// Settings is a window too, at a page if one is asked for. There is
    /// one: asked again, it comes to the front.
    pub fn open_settings(&mut self, page: Option<usize>, cx: &mut Context<Self>) {
        if self.settings_opens {
            return;
        }
        // Sorted afresh by strength, then kept in place while open.
        self.radio_watch.fresh();
        self.check_update(false);
        system::refresh(self.tell.clone());
        self.requests.send(Request::Outputs);
        if let Some(window) = self.settings
            && window.update(cx, |view, _, cx| page.inspect(|page| view.turn_to(*page, cx))).is_ok()
        {
            let shown = self.state.windows.iter().find(|w| w.app_id == controls::APP_ID);
            if let Some(shown) = shown {
                self.requests.send(Request::FocusWindow(shown.id));
            }
            return;
        }
        self.settings_opens = true;
        let (model, (w, h)) = (cx.entity(), controls::SETTINGS_SIZE);
        let opened = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("Settings".into()),
                    ..TitlebarOptions::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: Size::new(px(w), px(h)),
                })),
                kind: WindowKind::Normal,
                app_id: Some(controls::APP_ID.into()),
                window_background: WindowBackgroundAppearance::Blurred,
                ..WindowOptions::default()
            },
            move |window, cx| {
                ui::set_app(window, controls::APP_ID);
                cx.new(|cx| ControlView::new(model, Panel::Settings, page.unwrap_or(0), window, cx))
            },
        );
        cx.spawn(async move |model, cx| {
            let opened = opened.await;
            let _ = model.update(cx, |model, cx| {
                model.settings_opens = false;
                match opened {
                    Ok(window) => model.settings = Some(window),
                    Err(error) => {
                        log::error!("could not open Settings: {error}");
                        let icon = crate::theme::icons::SETTINGS;
                        let text = "Settings did not open".into();
                        model.hear(News::Flash(Flash { icon, level: None, text }), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// What was asked to be shown, into the Files window that is open.
    fn show_in_files(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.files else { return };
        for (paths, items) in std::mem::take(&mut self.files_shows) {
            let _ = window.update(cx, |view, window, cx| view.show(paths, items, window, cx));
        }
    }

    /// The island's dialog about an AppImage.
    pub fn offer(&mut self, file: PathBuf, offer: appimage::Offer, cx: &mut Context<Self>) {
        let model = cx.entity();
        let view = move |window: &mut Window, cx: &mut Context<install::InstallView>| {
            install::InstallView::new(model, file, offer, window, cx)
        };
        self.open_dialog(install::SIZE, view, cx);
    }

    /// A word on the island, gone by itself.
    pub fn flash(&mut self, text: &'static str, cx: &mut Context<Self>) {
        let flash = device::Flash { icon: theme::icons::CHECK, level: None, text: text.into() };
        self.hear(News::Flash(flash), cx);
    }

    pub fn adjust(&mut self, what: Adjust) {
        let (tell, track) = (self.tell.clone(), self.track.clone());
        std::thread::spawn(move || match what {
            Adjust::PlayPause | Adjust::NextTrack | Adjust::PreviousTrack => {
                track.inspect(|track| media::control(what, track));
            }
            _ => {
                let flash = device::adjust(what);
                flash.map(|flash| tell.unbounded_send(News::Flash(flash)));
                if what == Adjust::MicMute {
                    // The island's button says which way it goes.
                    system::refresh(tell);
                }
            }
        });
    }

    fn add_notice(&mut self, mut notice: Notice, cx: &mut Context<Self>) {
        let id = notice.id;
        notices::find_icon(&mut notice, &self.apps);
        let added = self.shelf.add(notice, self.quiet);
        if let Some((stays, turn)) = added.timer {
            cx.spawn(async move |model, cx| {
                cx.background_executor().timer(stays).await;
                let _ = model.update(cx, |model, cx| {
                    let told = model.shelf.expire(id, turn);
                    model.tell_apps(told, cx);
                });
            })
            .detach();
        }
        if added.peek {
            // The pill grows to show it, on top of those that came just
            // before. A notice replaced by a newer one keeps its number:
            // only the newest peek's timer may end the stack.
            stack(&mut self.peek, id, &self.shelf.shown);
            self.peeks += 1;
            self.end_peek(PEEK, self.peeks, cx);
        }
        self.tell_apps(added.told, cx);
    }

    /// The stack goes `after` this, if no newer notice came meanwhile, and
    /// never from under the pointer: then a moment after it leaves.
    pub fn end_peek(&mut self, after: Duration, count: u32, cx: &mut Context<Self>) {
        cx.spawn(async move |model, cx| {
            cx.background_executor().timer(after).await;
            let _ = model.update(cx, |model, cx| {
                if model.peeks != count {
                    return;
                }
                if model.peek_held {
                    return model.end_peek(LINGER, count, cx);
                }
                // A question of Drop's stays until it is answered or over.
                let asks = model.near.asks();
                model.peek.retain(|id| asks && *id == nearby::ASK);
                model.keep_bubble(cx);
                model.keep_drop(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The user chose one of its actions, or put it away.
    pub fn close_notice(
        &mut self,
        id: u32,
        action: Option<String>,
        closed: Closed,
        cx: &mut Context<Self>,
    ) {
        if id == update::NOTICE && action.as_deref() == Some(update::RESTART) {
            self.requests.act(Action::Restart);
        }
        if let Some(action) = action.as_deref().filter(|_| id == doing::SHOT) {
            self.picture_does(action, cx);
        }
        if let Some(action) = &action {
            self.near_notice(id, action, cx);
        }
        let told = match action {
            Some(key) => self.shelf.act(id, &key),
            None => self.shelf.close(id, closed),
        };
        self.tell_apps(told, cx);
    }

    /// Answers the apps, and fits the pill and the drop to what is left.
    pub fn tell_apps(&mut self, told: impl IntoIterator<Item = Told>, cx: &mut Context<Self>) {
        for told in told {
            // 0 and these are the shell's own.
            let own = [0, update::NOTICE, doing::TIMER, doing::SHOT].contains(&told.id)
                || nearby::own(told.id);
            if let Some(bus) = self.bus.clone().filter(|_| !own) {
                std::thread::spawn(move || notices::report(&bus, &told));
            }
        }
        let before = self.peek.len();
        self.peek.retain(|id| self.shelf.shown.iter().any(|n| n.id == *id));
        if self.peek.len() != before {
            self.keep_bubble(cx);
        }
        self.keep_drop(cx);
        cx.notify();
    }

    /// Do not disturb, remembered for the next start.
    pub fn set_quiet(&mut self, on: bool) {
        self.quiet = on;
        let Some(path) = state_path("quiet") else { return };
        let written = if on {
            path.parent()
                .map(std::fs::create_dir_all)
                .unwrap_or(Ok(()))
                .and_then(|()| std::fs::write(&path, ""))
        } else {
            std::fs::remove_file(&path).or_else(|error| match error.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(error),
            })
        };
        if let Err(error) = written {
            log::warn!("could not remember do not disturb: {error}");
        }
    }

    /// The pill is covered by a fullscreen window.
    /// Whether a window of `app_id` can be seen now: on screen, not under
    /// a fullscreen window, and the screens on and unlocked.
    pub fn seen(&self, app_id: &str) -> bool {
        !self.state.unseen && self.state.windows.iter().any(|w| w.app_id == app_id && w.seen())
    }

    pub fn covered(&self) -> bool {
        self.state.monitors.iter().any(|monitor| monitor.focused && monitor.covered)
    }

    /// Over a fullscreen window the island comes down while it has something
    /// to say, on a surface of its own: the bar's lies under the window.
    /// Done after what goes on now: a click on it is still inside its window,
    /// which cannot be closed from there.
    fn keep_drop(&mut self, cx: &mut Context<Self>) {
        let model = cx.entity();
        cx.defer(move |cx| model.update(cx, |model, cx| model.fit_drop(cx)));
    }

    fn fit_drop(&mut self, cx: &mut Context<Self>) {
        let says = !self.peek.is_empty() || self.flash.is_some();
        let on = self.state.monitors.iter().find(|m| m.focused && m.covered && says);
        let Some(monitor) = on.map(|monitor| monitor.name.clone()) else {
            if let Some((_, window)) = self.drop.take() {
                // Gone from under the pointer, which will not say it left.
                self.peek_held = false;
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            return;
        };
        if let Some((on, window)) = &self.drop {
            let here = *on == monitor;
            // An error: its monitor is gone.
            let alive = window.update(cx, |_, window, _| {
                if !here {
                    window.remove_window();
                }
            });
            if here && alive.is_ok() {
                return;
            }
            (self.drop, self.peek_held) = (None, false);
        }
        if std::mem::replace(&mut self.drop_opens, true) {
            return;
        }
        let model = cx.entity();
        let surface = Surface {
            name: DROP,
            // It fits what it shows once drawn.
            size: (pill::DROP_WIDTH, PILL_HEIGHT),
            below: TOP,
            layer: Layer::Overlay,
            keys: false,
            room: None,
            anchor: Anchor::TOP,
            side: 0.0,
        };
        let view = {
            let (model, monitor) = (model.clone(), monitor.clone());
            move |_: &mut Window, cx: &mut Context<PillView>| PillView::over(model, monitor, cx)
        };
        open(surface, cx, view, move |window, cx| {
            model.update(cx, |model, cx| {
                (model.drop, model.drop_opens) = (Some((monitor, window)), false);
                // It may be over already, or need more room.
                model.keep_drop(cx);
            });
        });
    }

    pub fn used(&self, app: &str) -> u32 {
        self.used.get(app).copied().unwrap_or(0)
    }

    pub fn count_use(&mut self, app: &str) {
        *self.used.entry(app.into()).or_default() += 1;
        if let Some(path) = state_path("apps.json")
            && let Ok(text) = serde_json::to_string(&self.used)
        {
            // shortcut: two launches in the same instant may write in either
            // order; the counts are only for ranking.
            std::thread::spawn(move || {
                if let Err(error) = write_whole(&path, text.as_bytes()) {
                    log::warn!("could not remember which apps are used: {error}");
                }
            });
        }
    }
}

/// Writes a small state file whole: to a name beside it, then renamed over
/// it, so a crash or a full disk never leaves half of one. Slow: never on
/// the UI thread.
pub fn write_whole(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, path)
}

/// What views showing a share's time watch.
pub struct ShareClock;

pub fn state_path(name: &str) -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state"));
    Some(state.or_else(home)?.join("jelly").join(name))
}

/// For the pictures of the island: what plays, a shared screen, remote keys,
/// the microphone and a flash, which a test cannot make happen for real.
/// `what` names them, split by commas.
fn fake_island(what: &str, tell: link::Teller) {
    let says = |part: &str| what.split(',').any(|it| it == part);
    if says("media") {
        let track = media::Track {
            player: "test".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            playing: true,
            art: says("art")
                .then(|| std::env::var_os("JELLY_TEST_ART").map(PathBuf::from))
                .flatten(),
        };
        let _ = tell.unbounded_send(News::Track(Some(track)));
    }
    if says("sharing") {
        let shown = vec![jelly_core::ipc::CastTarget::Monitor("test".into())];
        let _ = tell.unbounded_send(News::Sharing(shown));
    }
    if says("timer") {
        let _ = tell.unbounded_send(News::Timer(Duration::from_secs(600)));
    }
    if says("shot") {
        let shot = std::env::var_os("JELLY_TEST_ART").map(PathBuf::from).unwrap_or_default();
        let _ = tell.unbounded_send(News::PictureAt(shot));
        let _ = tell.unbounded_send(News::Picture(None));
    }
    if says("camera") {
        let _ = tell.unbounded_send(News::Filming(vec!["zoom".into()]));
    }
    // Every file beside the cover, so that the shelf can hold several.
    if says("held") {
        let art = std::env::var_os("JELLY_TEST_ART").map(PathBuf::from).unwrap_or_default();
        let _ = tell.unbounded_send(News::Caught(Some(art.with_extension("notes.pdf"))));
        let _ = tell.unbounded_send(News::Caught(Some(art)));
    }
    let low = says("low");
    let copies = says("copy");
    let _ = tell.unbounded_send(News::Inputs(says("inputs")));
    let (flash, notice, mut mic) = (says("flash"), says("notice"), says("mic"));
    // A test's film: what happens next is written there, a scene at a time.
    let film = std::env::var_os("JELLY_TEST_FILM");
    let (mut scene, mut loud) = (String::new(), film.is_none());
    let (stacked, game) = (says("stack"), says("game"));
    // Music that moves, a flash that never runs out, and a notice once the
    // island has settled.
    std::thread::spawn(move || {
        for step in 0u32.. {
            let level = |band: usize| ((step as f32 / 3.0 + band as f32).sin() + 1.0) / 2.0;
            // In a film only music is heard: at rest nothing may be drawn.
            if loud && tell.unbounded_send(News::Audio(std::array::from_fn(level))).is_err() {
                return;
            }
            let next = film.as_ref().and_then(|film| std::fs::read_to_string(film).ok());
            if let Some(next) = next.filter(|next| *next != scene) {
                match next.split_once(' ').unwrap_or((&next, "")) {
                    ("clock", time) => {
                        let _ = tell.unbounded_send(News::Clock(time.into()));
                    }
                    ("mic", on) => {
                        mic = on == "on";
                        let apps = mic.then(|| "Firefox".to_string());
                        let _ = tell.unbounded_send(News::Listening(apps.into_iter().collect()));
                    }
                    ("music", title) => {
                        loud = !title.is_empty();
                        let track = (!title.is_empty()).then(|| media::Track {
                            player: "test".into(),
                            title: title.into(),
                            artist: "M83".into(),
                            playing: true,
                            art: std::env::var_os("JELLY_TEST_ART").map(PathBuf::from),
                        });
                        let _ = tell.unbounded_send(News::Track(track));
                    }
                    ("notice", title) => {
                        let _ = tell.unbounded_send(News::Notice(notices::Notice {
                            app: "Messages".into(),
                            title: title.into(),
                            body: "Are we still on for tonight?".into(),
                            ..notices::Notice::default()
                        }));
                    }
                    _ => {}
                }
                scene = next;
            }
            if copies && step < 90 && step % 30 == 0 {
                let (total_bytes, done_bytes) = (4_000_000_000, 1_500_000_000);
                let task =
                    fileops::Task::Copy { sources: vec!["Holiday".into()], into: "Backup".into() };
                let state = fileops::State::Running;
                let job = fileops::JobInfo {
                    id: u64::MAX,
                    task,
                    state,
                    total_items: 200,
                    total_bytes,
                    counted: true,
                    done_items: 75,
                    done_bytes,
                    current: None,
                    speed: 0,
                    eta: None,
                    failures: Vec::new(),
                    made: Vec::new(),
                    moved: Vec::new(),
                };
                let _ = tell.unbounded_send(News::Work(Box::new(job)));
            }
            if flash && step % 30 == 0 {
                let icon = theme::icons::SPEAKER;
                let flash = device::Flash { icon, level: Some(0.6), text: "60%".into() };
                let _ = tell.unbounded_send(News::Flash(flash));
            }
            // Again and again: the real watches say nothing plays.
            if game && step % 30 == 0 {
                let _ = tell.unbounded_send(News::Sounding(Some(("Minecraft".into(), None))));
            }
            if low && step % 30 == 0 {
                let low = device::Battery { level: 0.12, charging: false };
                let _ = tell.unbounded_send(News::Battery(low));
            }
            // Again and again: the real microphone watch says it is off.
            if mic && film.is_none() {
                let _ = tell.unbounded_send(News::Listening(vec!["Firefox".into()]));
            }
            if notice && step == 45 {
                let notice = notices::Notice {
                    app: "Messages".into(),
                    title: "Ana".into(),
                    body: "Are we still on for tonight? I can bring the cake.".into(),
                    actions: vec![
                        ("reply".into(), "Reply".into()),
                        ("later".into(), "Later".into()),
                    ],
                    ..notices::Notice::default()
                };
                let _ = tell.unbounded_send(News::Notice(notice));
            }
            // Three close together, for the stack; the first one twice.
            let said = [(1, "Mail", "Bill", "The report is in"), (2, "Chat", "Ana", "On my way")];
            let said = said.into_iter().chain([(3, "Mail", "Bill", "The report is in")]);
            for (n, (id, app, title, body)) in said.enumerate().filter(|_| stacked) {
                if step == 45 + 4 * n as u32 {
                    let notice = notices::Notice {
                        id: 100 + id,
                        app: app.into(),
                        title: title.into(),
                        body: body.into(),
                        ..notices::Notice::default()
                    };
                    let _ = tell.unbounded_send(News::Notice(notice));
                }
            }
            std::thread::sleep(Duration::from_millis(33));
        }
    });
}

fn main() {
    // `jelly-shell --open PATH...`: asks the running shell to show them.
    let args: Vec<String> = std::env::args().skip(1).collect();
    // For the updater: a new shell that cannot even start is not installed.
    if args.first().is_some_and(|arg| arg == "--version") {
        return println!("jelly-shell {}", env!("JELLY_VERSION"));
    }
    // `jelly-shell --install FILE`: the running shell offers to install it.
    if args.first().is_some_and(|arg| arg == "--install") {
        std::process::exit(files::bus::install(&args[1..]));
    }
    if args.first().is_some_and(|arg| arg == "--open") {
        std::process::exit(files::bus::open(&args[1..]));
    }
    // Jelly hands its connection over without close-on-exec, so the shell
    // can take it; the programs the shell runs must not, or they keep it
    // open after the shell is gone.
    let socket = std::env::var("WAYLAND_SOCKET").ok().and_then(|fd| fd.parse::<i32>().ok());
    if let Some(fd) = socket {
        // SAFETY: only sets a flag on a descriptor; a bad one just fails.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("error,jelly_shell=warn,wgpu_hal=off"),
    )
    .init();
    let (tell, mut news) = unbounded();
    let requests = match link::start(tell.clone()) {
        Ok(requests) => requests,
        Err(error) => {
            eprintln!("jelly-shell is started by Jelly itself: {error}");
            std::process::exit(1);
        }
    };
    device::watch(tell.clone());
    device::watch_microphone(tell.clone());
    device::watch_camera(tell.clone());
    audio::watch_streams(tell.clone());
    media::watch(tell.clone());
    // A test's made-up world has made-up apps in the tray.
    match std::env::var_os("JELLY_TEST").and(std::env::var_os("JELLY_TEST_WORLD")) {
        Some(_) => drop(tell.unbounded_send(News::Tray(tray::sample()))),
        None => tray::watch(tell.clone()),
    }
    let keeper = copies::watch(tell.clone());
    let bus = notices::serve(tell.clone());
    // Held for as long as the shell runs.
    let (_portal, sharing) = portal::serve(requests.clone(), tell.clone());
    let _screen_saver = awake::serve(requests.clone());
    chooser::serve(_portal.as_ref(), tell.clone());
    asking::serve(_portal.as_ref(), tell.clone());
    let appearance = appearance::serve(_portal.as_ref());
    let inputs = remote::serve(
        _portal.as_ref(),
        requests.clone(),
        tell.clone(),
        keeper.clone(),
        sharing.clone(),
    );
    // A shell started by tests stays off the real system: its password asks,
    // unanswered, would count as wrong passwords and lock the owner out.
    let testing = std::env::var_os("JELLY_TEST").is_some();
    if testing {
        log::warn!("a test: not the password dialog, and no Wi-Fi or Bluetooth");
    }
    if testing && let Ok(fake) = std::env::var("JELLY_TEST_ISLAND") {
        fake_island(&fake, tell.clone());
    }
    // The dialogs to look at, from this many seconds on, six apart: the
    // password (told it was wrong), the screen chooser, and a question.
    // Nothing answers them; a test's pictures want them.
    if testing && let Some(wait) = std::env::var("JELLY_TEST_ASK").ok().and_then(|s| s.parse().ok())
    {
        let tell = tell.clone();
        std::thread::spawn(move || {
            let sleep = |s| std::thread::sleep(std::time::Duration::from_secs(s));
            sleep(wait);
            let (answers, _heard) = std::sync::mpsc::channel();
            let (message, heading) = (
                "An application is attempting to perform an action that requires privileges. \
                 Authentication is required to perform this action."
                    .to_string(),
                "Authentication is needed to change the system's settings".to_string(),
            );
            let ask = |asking| tell.unbounded_send(News::Ask("test".into(), asking));
            let _ = ask(polkit::Asking::Open { message, heading, answers });
            sleep(1);
            let _ = ask(polkit::Asking::Note("That password was not right. Try again.".into()));
            sleep(5);
            let (answer, _shared) = futures::channel::oneshot::channel();
            let (app, monitors, windows) = ("org.example.Meet".into(), true, true);
            let choosing = share::Choosing { app, monitors, windows, answer };
            let _ = tell.unbounded_send(News::Choose(choosing));
            sleep(6);
            let (answer, _allowed) = futures::channel::oneshot::channel();
            let (app, asked) = ("org.example.Deskflow".into(), share::Asked::Capture);
            let _ = tell.unbounded_send(News::Consent(share::Consenting { app, asked, answer }));
            // Held, or the dialogs would close as unanswerable.
            sleep(600);
        });
    }
    if !testing {
        polkit::serve(tell.clone(), requests.clone());
        keyring::serve(tell.clone());
    }
    let _file_manager = files::bus::serve(tell.clone());
    // A test's Drop says what is written there, and no more; `live` is a real
    // one, on the test's own bus.
    match std::env::var_os("JELLY_TEST_DROP").filter(|_| testing) {
        Some(said) if said == "live" => nearby::watch(tell.clone()),
        Some(said) => {
            let state = std::fs::read_to_string(said).ok().and_then(nearby::read);
            let _ = tell.unbounded_send(News::Near(state));
        }
        None if testing => {}
        None => nearby::watch(tell.clone()),
    }
    let engine = fileops::Engine::new(fileops::World::real());
    std::thread::spawn({
        let tell = tell.clone();
        move || tell.unbounded_send(News::Apps(apps::load()))
    });
    // Live from the start, so a panel never waits on a cold start.
    let radio = radio::Radio::system(&tell, testing);
    let quiet = state_path("quiet").is_some_and(|path| path.exists());
    let shelf = held::load();
    let used = state_path("apps.json").and_then(|path| std::fs::read_to_string(path).ok());
    let used = used.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    // Known before the first look, so an old end is not news again.
    let update = update::load();
    update::watch(tell.clone(), update.clone());
    gpui_platform::application().run(move |cx: &mut App| {
        theme::choose_font(cx);
        let model: Entity<Model> = cx.new(|cx| Model {
            audio: cx.new(|_| audio::Heard::default()),
            share_clock: cx.new(|_| ShareClock),
            ticking: false,
            listener: audio::Listener::default(),
            state: State::default(),
            clock: SharedString::default(),
            battery: None,
            flash: None,
            peek: Vec::new(),
            peeks: 0,
            peek_held: false,
            flashes: 0,
            track: None,
            tray: Vec::new(),
            shelf: notices::Shelf::default(),
            copies: Vec::new(),
            keeper: keeper.clone(),
            apps: Vec::new(),
            radios: radio::Radios::default(),
            radio_watch: radio::Watch::default(),
            radio,
            system: system::System::default(),
            quiet,
            listening: Vec::new(),
            filming: Vec::new(),
            over: None,
            caught_on: None,
            timer: None,
            works: doing::Works::default(),
            near: nearby::Near::start(),
            held: shelf,
            held_turn: 0,
            dragging: None,
            dragged: None,
            taking: false,
            pictured: None,
            sounding: None,
            shared: Vec::new(),
            shared_since: None,
            sharing,
            appearance,
            inputs_on: false,
            inputs,
            share: None,
            share_opens: false,
            waiting: None,
            used,
            requests,
            bus,
            tell,
            pills: HashMap::new(),
            workspaces: HashMap::new(),
            statuses: HashMap::new(),
            trays: HashMap::new(),
            rooms: HashMap::new(),
            centres: HashMap::new(),
            panel: None,
            panel_anchor: Anchor::TOP,
            drop: None,
            drop_opens: false,
            bubble: None,
            bubble_opens: false,
            shot: None,
            files: None,
            files_opens: false,
            files_shows: Vec::new(),
            engine,
            showing: None,
            panel_opens: false,
            update,
            ask: None,
            ask_opens: false,
            refused: None,
            settings: None,
            settings_opens: false,
            displays: displays::Displays::default(),
            thumbs: HashMap::new(),
        });
        if testing && std::env::var_os("JELLY_TEST_GALLERY").is_some_and(|which| which == "parts") {
            let requests = model.read(cx).requests.clone();
            let send = move |lenses: Vec<_>| {
                requests.send(ui::lens_request(parts::APP_ID, &lenses));
            };
            parts::open(send, cx);
        } else if testing && std::env::var_os("JELLY_TEST_GALLERY").is_some() {
            let requests = model.read(cx).requests.clone();
            let send = move |lenses: Vec<_>| {
                requests.send(ui::lens_request(gallery::APP_ID, &lenses));
            };
            gallery::open(send, cx);
        }
        held::open_way(model.downgrade(), cx);
        nearby::open_way(model.downgrade(), cx);
        let mut jobs = model.read(cx).engine.subscribe();
        let heard = model.clone();
        cx.spawn(async move |cx| {
            while let Some(info) = jobs.next().await {
                heard.update(cx, |model, cx| model.hear_work(info, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(news) = news.next().await {
                model.update(cx, |model, cx| model.hear(news, cx));
            }
        })
        .detach();
    });
}

/// Puts a new notice on top of the stack. One the same as it, from the same
/// app with the same words, it takes the place of: an app that says a thing
/// twice is shown it once.
fn stack(peek: &mut Vec<u32>, id: u32, shown: &[notices::Notice]) {
    let words = |id: u32| shown.iter().find(|n| n.id == id).map(|n| (&n.app, &n.title, &n.body));
    let new = words(id);
    peek.retain(|old| *old != id && (new.is_none() || words(*old) != new));
    peek.insert(0, id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: u32, app: &str, title: &str) -> notices::Notice {
        notices::Notice { id, app: app.into(), title: title.into(), ..Default::default() }
    }

    #[test]
    fn notices_close_together_stack_newest_first_and_doubles_once() {
        let shown = [said(1, "Chat", "Ana"), said(2, "Mail", "Bill"), said(3, "Chat", "Ana")];
        let mut peek = Vec::new();
        stack(&mut peek, 1, &shown);
        stack(&mut peek, 2, &shown);
        assert_eq!(peek, [2, 1]);
        // The same words again: the new one takes the old one's place.
        stack(&mut peek, 3, &shown);
        assert_eq!(peek, [3, 2]);
        // Told again under its own number: on top, once.
        stack(&mut peek, 2, &shown);
        assert_eq!(peek, [2, 3]);
    }
}
