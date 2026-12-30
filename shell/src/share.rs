//! The screen sharing chooser: which monitor or window an app may see. It
//! opens on the panel's glass when an app asks through the portal, with a
//! live picture of each; Enter shares, Esc or a click away cancels.

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use futures::channel::oneshot;
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, ObjectFit, RenderImage, SharedString, Subscription,
    Task, Window, div, prelude::*, px,
};
use jelly_core::ipc::{CastTarget, Request, thumbnail_dir};

use crate::{
    Model, apps,
    theme::{
        BODY, CARD_RADIUS, HEADLINE, ICON_LARGE, ICON_SMALL, LABEL, S1, S2, S3, S4, S6, icon,
        icons, ink, quiet, sp, tx, well,
    },
    ui,
};

/// It opens this size, then fits its pictures.
pub const SIZE: (f32, f32) = (720.0, 340.0);
/// The pictures scroll past three rows.
const GRID_TALLEST: f32 = 480.0;
/// Three in a row, sixteen by nine.
const CARD: (f32, f32) = (208.0, 117.0);
const COLUMNS: usize = 3;
/// Corners of a picture.
const OUTER: f32 = CARD_RADIUS;
/// The pictures the compositor draws, this wide: sharp on the card.
const PICTURE: u32 = 416;
/// How often the pictures are drawn again: alive, but cheap.
const REFRESH: Duration = Duration::from_millis(500);

/// An app's request, waiting for the user.
pub struct Choosing {
    pub app: String,
    pub monitors: bool,
    pub windows: bool,
    /// `None`: cancelled. Dropping it cancels too.
    pub answer: oneshot::Sender<Option<CastTarget>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Screens,
    Windows,
}

struct Choice {
    /// Of its picture.
    key: String,
    name: SharedString,
    icon: Option<PathBuf>,
    /// Jelly's own app, which has no desktop entry to find its picture by.
    own: Option<Arc<gpui::Image>>,
    target: CastTarget,
}

pub struct ShareView {
    model: Entity<Model>,
    app: SharedString,
    kinds: Vec<Kind>,
    kind: usize,
    chosen: usize,
    answer: Option<oneshot::Sender<Option<CastTarget>>>,
    pictures: HashMap<String, Arc<RenderImage>>,
    focus: FocusHandle,
    _seen: Subscription,
    _refresh: Task<()>,
}

/// A PNG the compositor wrote, ready for the GPU.
fn load(path: &std::path::Path) -> Option<Arc<RenderImage>> {
    let file = std::fs::read(path).ok()?;
    let mut reader = png::Decoder::new(std::io::Cursor::new(file)).read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    pixels.truncate(info.buffer_size());
    // The GPU wants blue first.
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
    let buffer = image::RgbaImage::from_raw(info.width, info.height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn load_all() -> HashMap<String, Arc<RenderImage>> {
    let Some(entries) = thumbnail_dir().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return HashMap::new();
    };
    let pngs = entries.flatten().map(|entry| entry.path());
    let pngs = pngs.filter(|path| path.extension().is_some_and(|e| e == "png"));
    pngs.filter_map(|path| Some((path.file_stem()?.to_str()?.to_string(), load(&path)?))).collect()
}

/// What the user calls the app of this id.
fn app_name<V>(model: &Entity<Model>, id: &str, cx: &Context<V>) -> String {
    let apps = &model.read(cx).apps;
    let owner = apps.iter().filter_map(|a| Some((apps::owns(a, id)?, a)));
    let owner = owner.min_by_key(|(how, _)| *how).map(|(_, app)| app.name.clone());
    owner.unwrap_or_else(|| match id {
        "" => "An app".into(),
        id => id.rsplit('.').next().unwrap_or(id).to_string(),
    })
}

/// The arrow keys over a grid of `count`: where the choice goes.
fn step(chosen: usize, count: usize, key: &str) -> usize {
    let last = count.saturating_sub(1);
    match key {
        "left" => chosen.saturating_sub(1),
        "right" => (chosen + 1).min(last),
        "up" => chosen.checked_sub(COLUMNS).unwrap_or(chosen),
        "down" if chosen + COLUMNS <= last => chosen + COLUMNS,
        "home" => 0,
        "end" => last,
        _ => chosen.min(last),
    }
}

impl ShareView {
    pub fn new(
        model: Entity<Model>,
        choosing: Choosing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let seen = cx.observe(&model, |_, _, cx| cx.notify());
        let mut kinds = Vec::new();
        if choosing.monitors {
            kinds.push(Kind::Screens);
        }
        if choosing.windows {
            kinds.push(Kind::Windows);
        }
        if kinds.is_empty() {
            kinds.push(Kind::Screens);
        }
        let app = app_name(&model, &choosing.app, cx);
        let requests = model.read(cx).requests.clone();
        let refresh = cx.spawn_in(window, async move |view, cx| {
            loop {
                // Locked or dark: nobody sees the chooser, nothing is drawn.
                if crate::theme::unseen() {
                    // cost: no event says the screens came back here; one
                    // wake each 650 ms while the chooser is open and unseen.
                    cx.background_executor().timer(REFRESH).await;
                    continue;
                }
                requests.send(Request::Thumbnails(PICTURE));
                // Drawn and written a moment later.
                // cost: the compositor writes the pictures without saying so;
                // once per refresh while the chooser is open.
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let read = cx.background_executor().spawn(async { load_all() }).await;
                let shown = view.update_in(cx, |view, window, cx| {
                    for (key, picture) in read {
                        // The old one leaves the GPU, or they would pile up.
                        if let Some(old) = view.pictures.insert(key, picture) {
                            cx.drop_image(old, Some(&mut *window));
                        }
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                // cost: live pictures of what may be shared, each 650 ms while
                // the chooser is open; it ends with the chooser.
                cx.background_executor().timer(REFRESH).await;
            }
        });
        ShareView {
            model,
            app: app.into(),
            kinds,
            kind: 0,
            chosen: 0,
            answer: Some(choosing.answer),
            pictures: HashMap::new(),
            focus,
            _seen: seen,
            _refresh: refresh,
        }
    }

    fn choices(&self, cx: &Context<Self>) -> Vec<Choice> {
        let model = self.model.read(cx);
        match self.kinds[self.kind] {
            Kind::Screens => model
                .state
                .monitors
                .iter()
                .map(|m| {
                    let made = format!("{} {}", m.details.make, m.details.model);
                    let name = match () {
                        _ if m.details.builtin => "Built-in display".to_string(),
                        _ if made.trim().is_empty() => m.name.clone(),
                        _ => made.trim().to_string(),
                    };
                    Choice {
                        key: format!("m-{}", m.name),
                        name: name.into(),
                        icon: None,
                        own: None,
                        target: CastTarget::Monitor(m.name.clone()),
                    }
                })
                .collect(),
            Kind::Windows => model
                .state
                .windows
                .iter()
                .map(|w| {
                    let owner =
                        model.apps.iter().filter_map(|a| Some((apps::owns(a, &w.app_id)?, a)));
                    let owner = owner.min_by_key(|(how, _)| *how).map(|(_, app)| app);
                    let name = match (w.title.is_empty(), owner) {
                        (false, _) => w.title.clone(),
                        (true, Some(app)) => app.name.clone(),
                        (true, None) => w.app_id.clone(),
                    };
                    Choice {
                        key: format!("w-{}", w.id),
                        name: name.into(),
                        icon: owner.and_then(|app| app.icon.clone()),
                        own: crate::own::of_window(&w.app_id),
                        target: CastTarget::Window(w.id),
                    }
                })
                .collect(),
        }
    }

    /// Shares what is chosen, or cancels with `None`, and closes.
    fn finish(&mut self, share: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = share
            .then(|| self.choices(cx).into_iter().nth(self.chosen))
            .flatten()
            .map(|c| c.target);
        if share && target.is_none() {
            return;
        }
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(target);
        }
        window.remove_window();
    }

    fn turn(&mut self, kind: usize, cx: &mut Context<Self>) {
        if kind < self.kinds.len() && kind != self.kind {
            (self.kind, self.chosen) = (kind, 0);
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => return self.finish(false, window, cx),
            "enter" | "return" => return self.finish(true, window, cx),
            "tab" => {
                let next = (self.kind + 1) % self.kinds.len();
                return self.turn(next, cx);
            }
            key => {
                let count = self.choices(cx).len();
                self.chosen = step(self.chosen, count, key);
            }
        }
        cx.notify();
    }

    fn card(&self, at: usize, choice: &Choice, cx: &mut Context<Self>) -> ui::Pressable {
        let here = at == self.chosen;
        let picture = self.pictures.get(&choice.key).cloned();
        let shot = div()
            .relative()
            .h(px(CARD.1))
            .rounded(px(OUTER))
            .flex()
            .items_center()
            .justify_center()
            .bg(well())
            .child(
                div()
                    .size_full()
                    .rounded(px(OUTER))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .map(|shot| match picture {
                        Some(picture) => shot
                            .child(ui::picture(picture).size_full().object_fit(ObjectFit::Contain)),
                        None => shot.child(icon(icons::PICTURE, 2.0 * ICON_SMALL, quiet())),
                    }),
            );
        // The chosen one is ringed in the accent, like the keys' place.
        let shot = ui::Group::new(ui::Corner::Card).focused(here).child(shot);
        let badge = match &choice.icon {
            Some(path) => {
                ui::picture(path.clone()).size(px(ICON_SMALL)).flex_none().into_any_element()
            }
            None => match &choice.own {
                Some(own) => {
                    ui::picture(own.clone()).size(px(ICON_SMALL)).flex_none().into_any_element()
                }
                None => {
                    let glyph = if matches!(choice.target, CastTarget::Monitor(_)) {
                        icons::PICTURE
                    } else {
                        icons::WINDOW
                    };
                    icon(glyph, ICON_SMALL, if here { ink() } else { quiet() }).into_any_element()
                }
            },
        };
        let face = div().w(px(CARD.0)).flex().flex_col().gap(sp(S2)).child(shot).child(
            div().px(sp(S1)).flex().items_center().gap(sp(S2)).child(badge).child(
                div()
                    .truncate()
                    .text_size(tx(LABEL))
                    .text_color(if here { ink() } else { quiet() })
                    .child(choice.name.clone()),
            ),
        );
        // one-off: a screen or window to share, its picture and its name.
        ui::Pressable::flush(("share", at), choice.name.clone())
            .corner(ui::Corner::Card)
            .option()
            .chosen(here)
            .unraised()
            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                view.chosen = at;
                // A second click on it shares, like Enter.
                if event.click_count() > 1 {
                    return view.finish(true, window, cx);
                }
                cx.notify();
            }))
            .child(face)
    }
}

/// Cancel, and the main action on the right when there is something to do
/// it to: Esc and Return do the same.
fn buttons(cancel: ui::Button, main: Option<ui::Button>) -> impl IntoElement {
    div().flex().justify_end().gap(sp(S3)).child(cancel).children(main)
}

impl Render for ShareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choices = self.choices(cx);
        self.chosen = self.chosen.min(choices.len().saturating_sub(1));
        let names = self.kinds.iter().map(|kind| match kind {
            Kind::Screens => "Screens",
            Kind::Windows => "Windows",
        });
        let kinds = ui::choice("kinds", names, self.kind)
            .on_change(cx.listener(|view, at: &usize, _, cx| view.turn(*at, cx)));
        let mut grid = div().flex().flex_wrap().gap(sp(S4)).p(sp(S1));
        for (at, choice) in choices.iter().enumerate() {
            grid = grid.child(self.card(at, choice, cx));
        }
        let ready = !choices.is_empty();
        let empty = (!ready).then(|| {
            let words = match self.kinds[self.kind] {
                Kind::Screens => "No screen to share. Is a monitor plugged in?",
                Kind::Windows => "No window to share. Open the window you want to show first",
            };
            div()
                .h(px(CARD.1 + 40.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(sp(S3))
                .text_color(quiet())
                .child(icon(icons::WINDOW, 28.0, quiet()))
                .child(words)
        });
        let said = format!("{} will see what you choose", self.app);
        let share = ui::Button::primary("go", "Share")
            .on_click(cx.listener(|view, _, window, cx| view.finish(true, window, cx)));
        let cancel = ui::Button::new("cancel", "Cancel")
            .on_click(cx.listener(|view, _, window, cx| view.finish(false, window, cx)));
        let content = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .p(sp(S6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(S4))
                    .child(ui::dialog_head("Share your screen", said))
                    .when(self.kinds.len() > 1, |row| row.child(kinds)),
            )
            .child(
                div()
                    .id("choices")
                    .max_h(px(GRID_TALLEST))
                    .overflow_y_scroll()
                    .children(empty)
                    .when(ready, |b| b.child(grid)),
            )
            .child(buttons(cancel, ready.then_some(share)));
        // As tall as its pictures: one screen is one row, not an empty sheet.
        ui::fit_height(content)
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .text_size(tx(BODY))
            .text_color(ink())
    }
}

/// An app asks for something: the user allows or not.
pub struct Consenting {
    pub app: String,
    pub asked: Asked,
    /// Dropping it says no.
    pub answer: oneshot::Sender<bool>,
}

pub enum Asked {
    /// To take this computer's keys and pointer to another.
    Capture,
    /// To control this computer.
    Control,
    /// The portal's own words, for the camera, the location and the like.
    Access {
        title: String,
        subtitle: String,
        body: String,
        deny: Option<String>,
        grant: Option<String>,
    },
    /// The user's name and picture, and the app's reason.
    Account { reason: Option<String>, name: String, picture: Option<PathBuf> },
}

/// The size it opens at; then it fits what it says.
pub fn consent_size(_: &Asked) -> (f32, f32) {
    (460.0, 200.0)
}

/// Allow or Deny, Enter or Esc. Closing it any other way denies.
pub struct ConsentView {
    title: SharedString,
    said: SharedString,
    body: Option<SharedString>,
    /// Whose name and picture would go.
    who: Option<(SharedString, Option<PathBuf>)>,
    deny: SharedString,
    grant: SharedString,
    answer: Option<oneshot::Sender<bool>>,
    focus: FocusHandle,
}

impl ConsentView {
    pub fn new(
        model: Entity<Model>,
        consenting: Consenting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let app = app_name(&model, &consenting.app, cx);
        let (mut deny, mut grant, mut body, mut who) = (None, None, None, None);
        let (title, said) = match consenting.asked {
            Asked::Capture => (
                "Share your keyboard and mouse".to_string(),
                format!("{app} wants to use them on another computer"),
            ),
            Asked::Control => (
                "Allow control of this computer".to_string(),
                format!("{app} wants to control your keyboard and mouse"),
            ),
            Asked::Access { title, subtitle, body: text, deny: no, grant: yes } => {
                (deny, grant) = (no, yes);
                body = Some(text).filter(|text| !text.is_empty());
                (title, subtitle)
            }
            Asked::Account { reason, name, picture } => {
                (deny, grant, body) = (None, Some("Share".into()), reason);
                who = Some((name.into(), picture));
                ("Share your name and picture".to_string(), format!("{app} asks who you are"))
            }
        };
        ConsentView {
            title: title.into(),
            said: said.into(),
            body: body.map(Into::into),
            who,
            deny: deny.unwrap_or_else(|| "Deny".into()).into(),
            grant: grant.unwrap_or_else(|| "Allow".into()).into(),
            answer: Some(consenting.answer),
            focus,
        }
    }

    fn finish(&mut self, allow: bool, window: &mut Window) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(allow);
        }
        window.remove_window();
    }
}

/// The user's picture, or the first letter of their name on a disc.
fn face(name: &SharedString, picture: Option<PathBuf>) -> gpui::AnyElement {
    const FACE: f32 = 40.0;
    match picture {
        Some(path) => {
            ui::picture(path).size(px(FACE)).rounded_full().flex_none().into_any_element()
        }
        None => div()
            .size(px(FACE))
            .flex_none()
            .rounded_full()
            .bg(well())
            .flex()
            .items_center()
            .justify_center()
            .text_size(tx(HEADLINE))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
            .into_any_element(),
    }
}

impl Render for ConsentView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let who = self.who.clone().map(|(name, picture)| {
            div().flex().items_center().gap(sp(S3)).child(face(&name, picture)).child(
                div().text_size(tx(BODY)).font_weight(gpui::FontWeight::SEMIBOLD).child(name),
            )
        });
        let body = self
            .body
            .clone()
            .map(|body| div().text_size(tx(LABEL)).text_color(quiet()).child(body));
        let deny = ui::Button::new("deny", self.deny.clone())
            .on_click(cx.listener(|view, _, window, _| view.finish(false, window)));
        let allow = ui::Button::primary("allow", self.grant.clone())
            .on_click(cx.listener(|view, _, window, _| view.finish(true, window)));
        let content = div()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .p(sp(S6))
            .child(ui::dialog_head(self.title.clone(), self.said.clone()))
            .children(who)
            .children(body)
            .child(div().pt(sp(S2)).child(buttons(deny, Some(allow))));
        // As tall as what the app says.
        ui::fit_height(content)
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, _| {
                match event.keystroke.key.as_str() {
                    "escape" => view.finish(false, window),
                    "enter" | "return" => view.finish(true, window),
                    _ => {}
                }
            }))
            .text_color(ink())
    }
}

pub const OPEN_WITH_SIZE: (f32, f32) = (440.0, 420.0);

/// An app asks which app should open something: the portal starts the one
/// chosen.
pub struct Opening {
    pub app: String,
    /// Desktop ids without `.desktop`, as the portal sends them.
    pub choices: Vec<String>,
    /// The one chosen the last time.
    pub last: Option<String>,
    /// The file's name, or else its kind.
    pub what: Option<String>,
    /// `None`: cancelled. Dropping it cancels too.
    pub answer: oneshot::Sender<Option<String>>,
}

#[derive(Debug, PartialEq)]
struct Row {
    /// As the portal sent it, and gets it back.
    id: String,
    name: String,
    icon: Option<PathBuf>,
    own: Option<Arc<gpui::Image>>,
}

/// The choices as the user knows them, and the one to start on: the last.
fn rows(choices: &[String], last: Option<&str>, apps: &[apps::AppEntry]) -> (Vec<Row>, usize) {
    let rows: Vec<Row> = choices
        .iter()
        .map(|id| {
            // Exactly this desktop file: two choices are never one app.
            let app = apps.iter().find(|a| a.id.strip_suffix(".desktop").unwrap_or(&a.id) == id);
            // shortcut: apps hidden from the launcher (NoDisplay) are not in
            // `apps`, so they go by their id; read their files if that shows.
            let name = app.map(|a| a.name.clone());
            let name = name.unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string());
            let icon = app.and_then(|a| a.icon.clone());
            Row { id: id.clone(), name, own: crate::own::of_window(id), icon }
        })
        .collect();
    let at = last.and_then(|last| rows.iter().position(|r| r.id == last)).unwrap_or(0);
    (rows, at)
}

pub struct OpenWithView {
    said: SharedString,
    rows: Vec<Row>,
    chosen: usize,
    answer: Option<oneshot::Sender<Option<String>>>,
    focus: FocusHandle,
}

impl OpenWithView {
    pub fn new(
        model: Entity<Model>,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let said = match &opening.what {
            Some(what) => format!("Choose an app to open {what}"),
            None => format!("{} asks which app to use", app_name(&model, &opening.app, cx)),
        };
        let (rows, chosen) = rows(&opening.choices, opening.last.as_deref(), &model.read(cx).apps);
        OpenWithView { said: said.into(), rows, chosen, answer: Some(opening.answer), focus }
    }

    /// Opens with the one chosen, or cancels, and closes.
    fn finish(&mut self, open: bool, window: &mut Window) {
        let choice = open.then(|| self.rows.get(self.chosen).map(|r| r.id.clone())).flatten();
        if open && choice.is_none() {
            return;
        }
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(choice);
        }
        window.remove_window();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        self.chosen = match event.keystroke.key.as_str() {
            "escape" => return self.finish(false, window),
            "enter" | "return" => return self.finish(true, window),
            "up" => self.chosen.saturating_sub(1),
            "down" => (self.chosen + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        cx.notify();
    }
}

impl Render for OpenWithView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div().flex().flex_col();
        for (at, row) in self.rows.iter().enumerate() {
            let here = at == self.chosen;
            let badge = match &row.icon {
                Some(path) => {
                    ui::picture(path.clone()).size(px(32.0)).flex_none().into_any_element()
                }
                None => match &row.own {
                    Some(own) => {
                        ui::picture(own.clone()).size(px(32.0)).flex_none().into_any_element()
                    }
                    None => icon(icons::WINDOW, ICON_LARGE, quiet()).into_any_element(),
                },
            };
            let row = ui::Row::pick(("app", at), badge, row.name.clone(), here).on_click(
                cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                    view.chosen = at;
                    // A second click opens, like Enter.
                    if event.click_count() > 1 {
                        return view.finish(true, window);
                    }
                    cx.notify();
                }),
            );
            list = list.child(row);
        }
        let ready = !self.rows.is_empty();
        // Nothing to choose: say what to do, and no Open that cannot open.
        let empty = (!ready).then(|| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(sp(S3))
                .text_size(tx(BODY))
                .text_color(quiet())
                .child(icon(icons::WINDOW, 28.0, quiet()))
                .child(
                    div()
                        .text_center()
                        .child("No app here can open this.")
                        .child("Install one that can, then try again."),
                )
        });
        let cancel = ui::Button::new("cancel", "Cancel")
            .on_click(cx.listener(|view, _, window, _| view.finish(false, window)));
        let open = ui::Button::primary("open", "Open")
            .on_click(cx.listener(|view, _, window, _| view.finish(true, window)));
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .gap(sp(S4))
            .p(sp(S6))
            .text_color(ink())
            .child(ui::dialog_head("Open with", self.said.clone()))
            .child(
                div()
                    .id("apps")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(empty)
                    .when(ready, |b| b.child(list)),
            )
            .child(buttons(cancel, ready.then_some(open)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_walk_the_grid_and_stay_inside() {
        // Seven cards: two full rows of three, one on the last.
        assert_eq!(step(0, 7, "right"), 1);
        assert_eq!(step(0, 7, "left"), 0);
        assert_eq!(step(1, 7, "down"), 4);
        assert_eq!(step(4, 7, "down"), 4, "nothing below");
        assert_eq!(step(3, 7, "down"), 6);
        assert_eq!(step(6, 7, "up"), 3);
        assert_eq!(step(2, 7, "up"), 2);
        assert_eq!(step(6, 7, "right"), 6);
        assert_eq!(step(5, 7, "home"), 0);
        assert_eq!(step(0, 7, "end"), 6);
        // A list that shrank under the choice.
        assert_eq!(step(9, 2, "x"), 1);
        assert_eq!(step(0, 0, "right"), 0);
    }

    #[test]
    fn open_with_lists_every_choice_and_starts_on_the_last() {
        let app = |id: &str, name: &str| apps::AppEntry {
            id: format!("{id}.desktop"),
            name: name.into(),
            about: String::new(),
            keywords: String::new(),
            command: String::new(),
            class: String::new(),
            terminal: false,
            icon: None,
            mimes: Vec::new(),
        };
        let apps = [app("org.gnome.TextEditor", "Text Editor"), app("org.gnome.Text", "Text")];
        let choices =
            ["org.gnome.Text".to_string(), "org.gnome.TextEditor".into(), "a.b.vim".into()];
        let (rows, at) = rows(&choices, Some("org.gnome.TextEditor"), &apps);
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Text", "Text Editor", "vim"], "an app not installed goes by its id");
        assert_eq!((rows[2].id.as_str(), at), ("a.b.vim", 1));
        // A last choice that is gone, or none, starts at the top.
        assert_eq!(super::rows(&choices, Some("gone"), &apps).1, 0);
        assert!(super::rows(&[], None, &apps).0.is_empty());
    }
}
