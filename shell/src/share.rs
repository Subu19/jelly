//! The screen sharing chooser: which monitor or window an app may see. It
//! opens on the panel's glass when an app asks through the portal, with a
//! live picture of each; Enter shares, Esc or a click away cancels.

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use futures::channel::oneshot;
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, ObjectFit, RenderImage, SharedString, Subscription,
    Task, Window, div, img, prelude::*, px,
};
use jelly_core::ipc::{CastTarget, Request, thumbnail_dir};

use crate::{
    Model, apps,
    theme::{
        BODY, CAPTION, CARD_RADIUS, HEADLINE, ICON_LARGE, ICON_SMALL, LABEL, PANEL_ROW_RADIUS, S1,
        S2, S3, S4, S6, chosen, color, icon, icons, ink, lit, nested, pressed, quiet, well,
    },
};

pub const SIZE: (f32, f32) = (720.0, 540.0);
/// Three in a row, sixteen by nine.
const CARD: (f32, f32) = (208.0, 117.0);
const COLUMNS: usize = 3;
/// Corners of a card; the picture inside sits within its border and gap,
/// so its corners are that much smaller and both curves run together.
const OUTER: f32 = CARD_RADIUS;
const BORDER: f32 = 2.0;
const GAP: f32 = 2.0;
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
                requests.send(Request::Thumbnails(PICTURE));
                // Drawn and written a moment later.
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

    fn card(
        &self,
        at: usize,
        choice: &Choice,
        accent: gpui::Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let here = at == self.chosen;
        let picture = self.pictures.get(&choice.key).cloned();
        let inner = nested(OUTER, BORDER + GAP);
        let shot = div()
            .size_full()
            .rounded(px(inner))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.25))
            .map(|shot| match picture {
                Some(picture) => {
                    shot.child(img(picture).size_full().object_fit(ObjectFit::Contain))
                }
                None => shot.child(icon(icons::PICTURE, 2.0 * ICON_SMALL, quiet())),
            });
        let badge = match &choice.icon {
            Some(path) => img(path.clone()).size(px(ICON_SMALL)).flex_none().into_any_element(),
            None => {
                let glyph = if matches!(choice.target, CastTarget::Monitor(_)) {
                    icons::PICTURE
                } else {
                    icons::WINDOW
                };
                icon(glyph, ICON_SMALL, if here { ink() } else { quiet() }).into_any_element()
            }
        };
        div()
            .id(("share", at))
            .w(px(CARD.0))
            .flex()
            .flex_col()
            .gap(px(S2))
            .cursor_pointer()
            .child(
                div()
                    .h(px(CARD.1))
                    .p(px(GAP))
                    .rounded(px(OUTER))
                    .border(px(BORDER))
                    .border_color(if here { accent } else { gpui::transparent_black() })
                    .hover(|b| b.border_color(ink().opacity(0.5)))
                    .child(shot),
            )
            .child(
                div().px(px(S1)).flex().items_center().gap(px(S2)).child(badge).child(
                    div()
                        .truncate()
                        .text_size(px(CAPTION))
                        .text_color(if here { ink() } else { quiet() })
                        .child(choice.name.clone()),
                ),
            )
            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                view.chosen = at;
                // A second click on it shares, like Enter.
                if event.click_count() > 1 {
                    return view.finish(true, window, cx);
                }
                cx.notify();
            }))
    }
}

/// A capsule button, filled when it is the one Enter presses.
fn button(
    id: &'static str,
    words: impl Into<SharedString>,
    fill: Option<gpui::Hsla>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(32.0))
        .px(px(S4))
        .flex()
        .items_center()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(LABEL))
        .map(|b| match fill {
            // As the picker's accept button.
            Some(fill) => b
                .bg(fill.opacity(0.75))
                .hover(move |b| b.bg(fill.opacity(0.9)))
                .active(move |b| b.bg(fill))
                .font_weight(gpui::FontWeight::SEMIBOLD),
            None => b.bg(well()).hover(|b| b.bg(lit())).active(|b| b.bg(pressed())),
        })
        .child(words.into())
}

impl Render for ShareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = color(self.model.read(cx).state.accent);
        let choices = self.choices(cx);
        self.chosen = self.chosen.min(choices.len().saturating_sub(1));
        let mut tabs = div().flex().gap(px(S1)).p(px(S1)).rounded_full().bg(well());
        for (at, kind) in self.kinds.iter().enumerate() {
            let on = at == self.kind;
            let words = match kind {
                Kind::Screens => "Screens",
                Kind::Windows => "Windows",
            };
            tabs = tabs.child(
                div()
                    .id(("kind", at))
                    .h(px(28.0))
                    .px(px(S4))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(LABEL))
                    .text_color(if on { ink() } else { quiet() })
                    .when(on, |b| b.bg(chosen(accent)))
                    .when(!on, |b| b.hover(|b| b.bg(lit())))
                    .child(words)
                    .on_click(cx.listener(move |view, _, _, cx| view.turn(at, cx))),
            );
        }
        let mut grid = div().flex().flex_wrap().gap(px(S3));
        for (at, choice) in choices.iter().enumerate() {
            grid = grid.child(self.card(at, choice, accent, cx));
        }
        let empty = choices.is_empty().then(|| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(quiet())
                .child("Nothing to share here")
        });
        let ready = !choices.is_empty();
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(S4))
            .p(px(S6))
            .text_color(ink())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(S1))
                            .child(
                                div()
                                    .text_size(px(HEADLINE))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Share your screen"),
                            )
                            .child(div().text_size(px(LABEL)).text_color(quiet()).child(
                                SharedString::from(format!(
                                    "{} will see what you choose",
                                    self.app
                                )),
                            )),
                    )
                    .when(self.kinds.len() > 1, |row| row.child(tabs)),
            )
            .child(
                div()
                    .id("choices")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(empty)
                    .when(ready, |b| b.child(grid)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(CAPTION))
                            .text_color(quiet())
                            .child("Arrows choose · Tab screens or windows · Enter shares · Esc"),
                    )
                    .child(button("cancel", "Cancel", None).on_click(
                        cx.listener(|view, _, window, cx| view.finish(false, window, cx)),
                    ))
                    .child(button("go", "Share", ready.then_some(accent)).on_click(
                        cx.listener(|view, _, window, cx| view.finish(true, window, cx)),
                    )),
            )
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

/// Tall enough for what it says.
pub fn consent_size(asked: &Asked) -> (f32, f32) {
    let tall = match asked {
        Asked::Access { body, .. } if !body.is_empty() => 240.0,
        Asked::Account { reason: Some(_), .. } => 300.0,
        Asked::Account { .. } => 260.0,
        _ => 200.0,
    };
    (460.0, tall)
}

/// Allow or Deny, Enter or Esc. Closing it any other way denies.
pub struct ConsentView {
    model: Entity<Model>,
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
            model,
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
        Some(path) => img(path).size(px(FACE)).rounded_full().flex_none().into_any_element(),
        None => div()
            .size(px(FACE))
            .flex_none()
            .rounded_full()
            .bg(well())
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(HEADLINE))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
            .into_any_element(),
    }
}

impl Render for ConsentView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accent = color(self.model.read(cx).state.accent);
        let who = self.who.clone().map(|(name, picture)| {
            div().flex().items_center().gap(px(S3)).child(face(&name, picture)).child(
                div().text_size(px(BODY)).font_weight(gpui::FontWeight::SEMIBOLD).child(name),
            )
        });
        let body = self
            .body
            .clone()
            .map(|body| div().text_size(px(LABEL)).text_color(quiet()).child(body));
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, _| {
                match event.keystroke.key.as_str() {
                    "escape" => view.finish(false, window),
                    "enter" | "return" => view.finish(true, window),
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .justify_between()
            .p(px(S6))
            .text_color(ink())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S4))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(S1))
                            .child(
                                div()
                                    .text_size(px(HEADLINE))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(LABEL))
                                    .text_color(quiet())
                                    .child(self.said.clone()),
                            ),
                    )
                    .children(who)
                    .children(body),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(S3))
                    .child(
                        button("deny", self.deny.clone(), None)
                            .on_click(cx.listener(|view, _, window, _| view.finish(false, window))),
                    )
                    .child(
                        button("allow", self.grant.clone(), Some(accent))
                            .on_click(cx.listener(|view, _, window, _| view.finish(true, window))),
                    ),
            )
    }
}

pub const OPEN_WITH_SIZE: (f32, f32) = (440.0, 420.0);
const ROW: f32 = 40.0;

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
            Row { id: id.clone(), name, icon: app.and_then(|a| a.icon.clone()) }
        })
        .collect();
    let at = last.and_then(|last| rows.iter().position(|r| r.id == last)).unwrap_or(0);
    (rows, at)
}

pub struct OpenWithView {
    model: Entity<Model>,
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
        OpenWithView { model, said: said.into(), rows, chosen, answer: Some(opening.answer), focus }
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
        let accent = color(self.model.read(cx).state.accent);
        let mut list = div().flex().flex_col().gap(px(S1));
        for (at, row) in self.rows.iter().enumerate() {
            let here = at == self.chosen;
            let badge = match &row.icon {
                Some(path) => img(path.clone()).size(px(ICON_LARGE)).flex_none().into_any_element(),
                None => icon(icons::WINDOW, ICON_LARGE, quiet()).into_any_element(),
            };
            list = list.child(
                div()
                    .id(("app", at))
                    .h(px(ROW))
                    .flex_none()
                    .px(px(S3))
                    .flex()
                    .items_center()
                    .gap(px(S3))
                    .rounded(px(PANEL_ROW_RADIUS))
                    .cursor_pointer()
                    .text_size(px(BODY))
                    .when(here, |r| r.bg(chosen(accent)))
                    .when(!here, |r| r.hover(|r| r.bg(lit())))
                    .child(badge)
                    .child(div().truncate().child(row.name.clone()))
                    .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                        view.chosen = at;
                        // A second click opens, like Enter.
                        if event.click_count() > 1 {
                            return view.finish(true, window);
                        }
                        cx.notify();
                    })),
            );
        }
        let ready = !self.rows.is_empty();
        let empty = (!ready).then(|| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(quiet())
                .child("No app can open this")
        });
        div()
            .font_family(crate::theme::font())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(S4))
            .p(px(S6))
            .text_color(ink())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(S1))
                    .child(
                        div()
                            .text_size(px(HEADLINE))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Open with"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(LABEL))
                            .text_color(quiet())
                            .child(self.said.clone()),
                    ),
            )
            .child(
                div()
                    .id("apps")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(empty)
                    .when(ready, |b| b.child(list)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(S3))
                    .child(
                        button("cancel", "Cancel", None)
                            .on_click(cx.listener(|view, _, window, _| view.finish(false, window))),
                    )
                    .child(
                        button("open", "Open", ready.then_some(accent))
                            .on_click(cx.listener(|view, _, window, _| view.finish(true, window))),
                    ),
            )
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
