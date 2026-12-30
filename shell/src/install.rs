//! The island's dialog for an AppImage: asks, shows how far it is, and says
//! how it ended, with the app one press away.

use std::path::PathBuf;

use futures::{StreamExt, channel::mpsc::unbounded};
use gpui::{
    App, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, Styled, Window, div,
};

use crate::{
    Model,
    appimage::{self, Offer},
    files::model::quote,
    theme::{LABEL, S2, S4, S6, ink, quiet, sp, tx},
    ui,
};

/// The size it opens at; then it fits what it says.
pub const SIZE: (f32, f32) = (440.0, 190.0);

enum Stage {
    Ask,
    /// How far, of 100.
    Working(u8),
    /// Installed (with the file, to open it) or uninstalled.
    Done(Option<PathBuf>),
    Failed(String),
}

pub struct InstallView {
    model: Entity<Model>,
    file: PathBuf,
    offer: Offer,
    /// An app of the same file name is installed: this one takes its place.
    replaces: bool,
    name: String,
    stage: Stage,
    focus: FocusHandle,
}

/// Asks about this AppImage, from anywhere in the shell.
pub fn offer(file: PathBuf, offer: Offer, cx: &mut App) {
    let model = crate::held::model(cx);
    // Not from inside a window's own drawing or the model's own change.
    cx.defer(move |cx| {
        if let Some(model) = model {
            model.update(cx, |model, cx| model.offer(file, offer, cx));
        }
    });
}

impl InstallView {
    pub fn new(
        model: Entity<Model>,
        file: PathBuf,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let replaces = offer == Offer::Install && appimage::Dirs::user().replaces(&file);
        InstallView { model, file, offer, replaces, name, stage: Stage::Ask, focus }
    }

    /// The main button: what was asked, then what follows from it.
    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.stage {
            Stage::Ask => self.start(cx),
            Stage::Working(_) => {}
            Stage::Done(Some(installed)) => {
                self.run(&quote(installed), cx);
                window.remove_window();
            }
            Stage::Done(None) | Stage::Failed(_) => window.remove_window(),
        }
    }

    fn run(&self, command: &str, cx: &mut Context<Self>) {
        let action = jelly_core::desktop::Action::Spawn(command.to_string());
        self.model.update(cx, |model, _| model.requests.act(action));
    }

    fn run_once(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = quote(&self.file);
        self.run(&format!("chmod u+x {path} && {path}"), cx);
        window.remove_window();
    }

    /// Unpacking and moving take a while: a thread of their own, which says
    /// how far it is and ends with the job.
    fn start(&mut self, cx: &mut Context<Self>) {
        let (file, offer) = (self.file.clone(), self.offer);
        let (tell, mut heard) = unbounded();
        std::thread::spawn(move || {
            let dirs = appimage::Dirs::user();
            let at = |done| drop(tell.unbounded_send(Stage::Working(done)));
            let ended = match offer {
                Offer::Install => dirs.install(&file, &at).map(Some),
                Offer::Uninstall => dirs.uninstall(&file).map(|()| None),
            };
            let _ = tell.unbounded_send(ended.map_or_else(Stage::Failed, Stage::Done));
        });
        self.stage = Stage::Working(0);
        cx.notify();
        let model = self.model.downgrade();
        cx.spawn(async move |view, cx| {
            while let Some(stage) = heard.next().await {
                // Closed meanwhile: the job goes on, and the island says how
                // it ended.
                let flash = match &stage {
                    Stage::Done(Some(_)) => Some("Installed"),
                    Stage::Done(None) => Some("Uninstalled"),
                    Stage::Failed(_) => Some("Did not install"),
                    Stage::Ask | Stage::Working(_) => None,
                };
                let shown = view.update(cx, |view, cx| {
                    view.stage = stage;
                    cx.notify();
                });
                if let (Err(_), Some(text)) = (shown, flash) {
                    let _ = model.update(cx, |model, cx| model.flash(text, cx));
                }
            }
        })
        .detach();
    }
}

impl Render for InstallView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = &self.name;
        let install = self.offer == Offer::Install;
        let (title, said) = match &self.stage {
            Stage::Ask if self.replaces => (
                format!("Replace {name}?"),
                "A file of this name is in Applications already. This one takes its place, and \
                 the old one is gone. Installing or running it runs code from this file: only do \
                 so if you trust where it came from."
                    .to_string(),
            ),
            Stage::Ask if install => (
                format!("Install {name}?"),
                "It moves to Applications and shows in the launcher. Installing or running it \
                 runs code from this file: only do so if you trust where it came from."
                    .to_string(),
            ),
            Stage::Ask => (
                format!("Uninstall {name}?"),
                "It goes to the trash and leaves the launcher. Its settings stay.".into(),
            ),
            Stage::Working(_) if install => (format!("Installing {name}"), String::new()),
            Stage::Working(_) => (format!("Uninstalling {name}"), String::new()),
            Stage::Done(Some(_)) => {
                (format!("{name} is installed"), "It is in the launcher.".into())
            }
            Stage::Done(None) => {
                (format!("{name} is uninstalled"), "The file is in the trash.".into())
            }
            Stage::Failed(why) if install => (format!("{name} was not installed"), why.clone()),
            Stage::Failed(why) => (format!("{name} was not uninstalled"), why.clone()),
        };
        let button = |id, words: &'static str| {
            ui::Button::new(id, words)
                .on_click(cx.listener(|_, _, window, _| window.remove_window()))
        };
        let main = |words: &'static str| {
            ui::Button::primary("yes", words)
                .on_click(cx.listener(|view, _, window, cx| view.accept(window, cx)))
        };
        let buttons = div().flex().justify_end().gap(sp(S2)).pt(sp(S2));
        let buttons = match &self.stage {
            Stage::Ask if install => buttons
                .child(button("no", "Cancel"))
                .child(
                    ui::Button::new("once", "Run once")
                        .on_click(cx.listener(|view, _, window, cx| view.run_once(window, cx))),
                )
                .child(main(if self.replaces { "Replace" } else { "Install" })),
            Stage::Ask => buttons.child(button("no", "Cancel")).child(
                ui::Button::danger("yes", "Uninstall")
                    .on_click(cx.listener(|view, _, window, cx| view.accept(window, cx))),
            ),
            Stage::Working(_) => buttons.child(button("hide", "Hide")),
            Stage::Done(Some(_)) => buttons.child(button("done", "Done")).child(main("Open")),
            Stage::Done(None) | Stage::Failed(_) => buttons.child(main("OK")),
        };
        let bar = match self.stage {
            Stage::Working(done) => Some(ui::Progress::bar(f32::from(done) / 100.0).on_glass()),
            _ => None,
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .p(sp(S6))
            .child(ui::dialog_head(title, ""))
            .children(
                (!said.is_empty())
                    .then(|| div().text_size(tx(LABEL)).text_color(quiet()).child(said)),
            )
            .children(bar)
            .child(buttons);
        ui::fit_height(content)
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "enter" | "return" => view.accept(window, cx),
                    _ => {}
                }
            }))
            .text_color(ink())
    }
}
