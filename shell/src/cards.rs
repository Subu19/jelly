//! The island opened: one card for each thing that goes on, all as tall. A
//! swipe or a dot goes from one to the next, the most pressing first and the
//! shelf last. See docs/island.md.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use gpui::{
    AnyElement, Div, Entity, ExternalDragPayload, FileDragPaths, FontWeight, Hsla, ScrollHandle,
    SharedString, Stateful, div, prelude::*, px,
};
use jelly_core::{desktop::Adjust, timer::Timer};

use crate::{
    Model,
    audio::Levels,
    device::Battery,
    doing,
    fileops::{Engine, JobId, JobInfo, State},
    files::{DragView, eta_text, size_text},
    held::{self, Thing},
    nearby,
    pill::{app_icon, app_sound, art, cover_of, dot, elapsed, number, part, remaining},
    theme::{
        CAPTION, CARD_RADIUS, ICON_LARGE, LARGE, S1, S2, S3, alarm, faint, icon, icons, ink,
        microphone, quiet, recording, remote, smoke, well,
    },
    ui::{self, Beat, Meter},
};

/// Every card is as tall, so that turning to another moves no glass.
pub const TALL: f32 = 140.0;
/// The picture that leads a card.
const LEAD: f32 = 52.0;
/// A place on the shelf, three and a half to the island, and from one to the
/// next.
const SLOT: [f32; 2] = [88.0, 100.0];
pub const STEP: f32 = SLOT[0] + S2;
/// How many places the shelf shows at least.
const SLOTS: usize = 4;

/// Something that goes on, as a card of the opened island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    /// The screen is seen by someone.
    Share,
    /// Another computer has the keys.
    Keys,
    Timer,
    Work,
    /// Files on their way to or from a device near.
    Near,
    Music,
    /// An app plays sound, and no music does.
    Sound,
    /// Something listens, or sees through the camera.
    Watched,
    Battery,
    Held,
}

/// The battery, when it is low.
pub fn low(model: &Model) -> Option<Battery> {
    model.battery.filter(|b| b.level <= 0.15 && !b.charging)
}

/// The colour of the dot for who hears or sees the user now.
pub fn watched(model: &Model) -> Option<Hsla> {
    match (model.filming.is_empty(), model.listening.is_empty()) {
        (false, _) => Some(recording()),
        (true, false) => Some(microphone()),
        (true, true) => None,
    }
}

/// What the shelf shows here: nothing while others see the screen.
pub fn shelf(model: &Model) -> &[Thing] {
    if model.shared.is_empty() { &model.held.0 } else { &[] }
}

/// The cards there are now, the most pressing first. None: there is nothing
/// to open. `now` is the one that shows: an app that is quiet for a moment
/// does not take its card from under the pointer.
pub fn pages(model: &Model, levels: &Levels, now: Option<Page>) -> Vec<Page> {
    let music = model.track.as_ref().is_some_and(|track| track.playing);
    let stays = now == Some(Page::Sound) && model.sounding.is_some() && !music;
    let all = [
        (Page::Share, !model.shared.is_empty()),
        (Page::Keys, model.inputs_on),
        (Page::Timer, model.timer.is_some()),
        (Page::Work, model.works.shown().is_some()),
        (Page::Near, model.near.moving().is_some()),
        (Page::Sound, stays || app_sound(model, levels).is_some()),
        (Page::Music, model.track.is_some()),
        (Page::Watched, watched(model).is_some()),
        (Page::Battery, low(model).is_some()),
    ];
    let mut pages: Vec<Page> = all.into_iter().filter(|(_, on)| *on).map(|(p, _)| p).collect();
    // Empty places are worth a swipe, but nothing to open the island for.
    if model.shared.is_empty() && !(pages.is_empty() && model.held.0.is_empty()) {
        pages.push(Page::Held);
    }
    pages
}

/// Its picture, what it is and more about it, with what it says at the end.
fn about(lead: AnyElement, words: AnyElement, end: Option<AnyElement>) -> Div {
    let row = div().flex().flex_none().items_center().gap(px(S3));
    row.child(lead).child(div().flex_1().min_w_0().child(words)).children(end)
}

fn words(title: impl Into<SharedString>, more: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(title.into()))
        .child(div().text_color(quiet()).truncate().child(more.into()))
}

/// What leads a card that has no picture of its own.
fn in_well(what: impl IntoElement) -> Div {
    let well = div().size(px(LEAD)).flex_none().rounded(px(CARD_RADIUS)).bg(well());
    well.flex().items_center().justify_center().child(what)
}

/// The card's rows, its first at the top and its last at the bottom; one
/// alone is in the middle.
fn rows(rows: Vec<AnyElement>) -> AnyElement {
    let card = div().size_full().flex().flex_col();
    let card = if rows.len() > 1 { card.justify_between() } else { card.justify_center() };
    card.children(rows).into_any_element()
}

fn foot(name: &'static str, buttons: impl IntoIterator<Item = ui::Button>) -> AnyElement {
    let row = div().flex().items_center().gap(px(S3)).children(buttons);
    div().flex().flex_none().justify_center().child(part(name, "", row)).into_any_element()
}

/// Its picture and its number beside the clock go by `lead` and the name in
/// `end`: the same ones grow into the card.
struct Card {
    id: &'static str,
    lead: (&'static str, AnyElement),
    title: SharedString,
    more: SharedString,
    end: Option<(&'static str, String)>,
}

impl Card {
    fn with(self, buttons: Vec<ui::Button>) -> AnyElement {
        let Card { id, lead: (name, lead), title, more, end } = self;
        let lead = part(name, "", in_well(lead));
        let end = end.map(|(name, said)| part(name, "", number(said).text_size(px(LARGE))));
        let about = about(lead, part(format!("{id}.words"), "", words(title, more)), end);
        let foot = (!buttons.is_empty()).then(|| foot("buttons", buttons));
        rows([Some(about.into_any_element()), foot].into_iter().flatten().collect())
    }
}

/// A button that changes the model.
fn does(
    button: ui::Button,
    entity: &Entity<Model>,
    act: impl Fn(&mut Model, &mut gpui::Context<Model>) + 'static,
) -> ui::Button {
    let model = entity.clone();
    button.on_click(move |_, _, cx| {
        cx.stop_propagation();
        model.update(cx, |model, cx| act(model, cx));
    })
}

impl Page {
    /// What its dot is called.
    pub fn name(self) -> &'static str {
        match self {
            Page::Share => "Screen sharing",
            Page::Keys => "Remote keys",
            Page::Timer => "Timer",
            Page::Work => "Files",
            Page::Near => "Nearby",
            Page::Music => "Music",
            Page::Sound => "Sound",
            Page::Watched => "Microphone and camera",
            Page::Battery => "Battery",
            Page::Held => "Shelf",
        }
    }

    /// The colour of its dot, where someone else sees or hears the user.
    pub fn tone(self, model: &Model) -> Option<Hsla> {
        match self {
            Page::Share => Some(recording()),
            Page::Keys => Some(remote()),
            Page::Watched => watched(model),
            Page::Battery => Some(alarm()),
            _ => None,
        }
    }

    pub fn card(
        self,
        model: &Model,
        entity: &Entity<Model>,
        levels: Levels,
        accent: Hsla,
        scrub: Option<Div>,
        scroll: &ScrollHandle,
    ) -> AnyElement {
        // What a page shows can end between two frames.
        let card = match self {
            Page::Share => Some(share(model, entity)),
            Page::Keys => Some(keys(entity)),
            Page::Timer => model.timer.map(|timer| timer_card(timer, entity)),
            Page::Work => model.works.shown().map(|(job, more)| work(job, more, &model.engine)),
            Page::Near => model.near.moving().map(|(moving, more)| near(moving, more, entity)),
            Page::Music => {
                model.track.as_ref().map(|track| music(track, entity, levels, accent, scrub))
            }
            Page::Sound => Some(sound(model, levels, accent)),
            Page::Watched => Some(watched_card(model, entity)),
            Page::Battery => low(model).map(|battery| battery_card(battery, model, entity)),
            Page::Held => Some(held_card(model, entity, scroll)),
        };
        card.unwrap_or_else(|| div().into_any_element())
    }
}

fn share(model: &Model, entity: &Entity<Model>) -> AnyElement {
    let since = model.shared_since.map(|since| elapsed(since.elapsed()));
    let stop = ui::Button::stop("share-end", "Stop sharing").size(ui::Size::Regular);
    Card {
        id: "share",
        lead: ("rest.Recording", dot(S3, recording()).into_any_element()),
        title: "Sharing your screen".into(),
        more: "Others see what you see".into(),
        end: since.map(|since| ("rest.Elapsed", since)),
    }
    .with(vec![does(stop, entity, |model, _| model.sharing.stop_all())])
}

fn keys(entity: &Entity<Model>) -> AnyElement {
    let stop = ui::Button::stop("inputs-end", "Stop").size(ui::Size::Regular);
    Card {
        id: "keys",
        lead: ("rest.Keyboard", icon(icons::KEYBOARD, ICON_LARGE, remote()).into_any_element()),
        title: "Another computer".into(),
        more: "has your keys and pointer".into(),
        end: None,
    }
    .with(vec![does(stop, entity, |model, _| model.inputs.stop_all())])
}

/// What is left of it: a pause, a minute more, and its end.
fn timer_card(timer: Timer, entity: &Entity<Model>) -> AnyElement {
    let change = |button: ui::Button, change: Option<fn(&mut Timer)>| {
        does(button, entity, move |model, cx| model.change_timer(change, cx))
    };
    let (glyph, name) = match timer.paused() {
        true => (icons::PLAY, "Go on"),
        false => (icons::PAUSE, "Pause"),
    };
    let turn: fn(&mut Timer) = |timer| timer.pause(!timer.paused(), SystemTime::now());
    let add: fn(&mut Timer) = |timer| timer.add(Duration::from_secs(60), SystemTime::now());
    let ring = ui::Progress::ring(Some(timer.done(SystemTime::now())));
    Card {
        id: "timer",
        lead: ("rest.Timer", ring.into_any_element()),
        title: if timer.paused() { "Paused" } else { "Timer" }.into(),
        more: jelly_core::timer::said(timer.whole).into(),
        end: Some(("rest.Left", remaining(&timer))),
    }
    .with(vec![
        change(ui::Button::icon("timer-end", icons::CLOSE, "End the timer"), None),
        change(ui::Button::icon("timer-pause", glyph, name).size(ui::Size::Large), Some(turn)),
        change(ui::Button::new("timer-more", "+1 minute").on_glass(), Some(add)),
    ])
}

fn percent(part: Option<f32>) -> Option<(&'static str, String)> {
    part.map(|part| ("work.part", format!("{:.0}%", part * 100.0)))
}

/// Files being copied, moved or deleted: which, how fast, a pause and a stop.
fn work(job: &JobInfo, more: usize, engine: &Engine) -> AnyElement {
    let (id, paused) = (job.id, job.state == State::Paused);
    let (glyph, name) = if paused { (icons::PLAY, "Go on") } else { (icons::PAUSE, "Pause") };
    let does = |button: ui::Button, act: fn(&Engine, JobId, bool)| {
        let engine = engine.clone();
        button.on_click(move |_, _, cx| {
            cx.stop_propagation();
            act(&engine, id, !paused);
        })
    };
    let speed = (job.speed > 0 && !paused).then(|| format!("{}/s", size_text(job.speed)));
    let left = job.eta.filter(|eta| eta.as_secs() >= 5 && !paused);
    let left = left.map(|eta| format!("{} left", eta_text(eta.as_secs())));
    let others = (more > 0).then(|| format!("{more} more after it"));
    let said: Vec<String> = [speed, left, others].into_iter().flatten().collect();
    let title = match &job.state {
        State::Asking(_) => "Files has a question".to_string(),
        _ => job.task.title(),
    };
    Card {
        id: "work",
        lead: ("rest.Work", ui::Progress::ring(doing::part(job)).into_any_element()),
        title: title.into(),
        more: if paused { "Paused".into() } else { said.join(" · ").into() },
        end: percent(doing::part(job)),
    }
    .with(vec![
        does(ui::Button::icon("work-end", icons::CLOSE, "Cancel"), |e, id, _| e.cancel(id)),
        does(ui::Button::icon("work-pause", glyph, name), |e, id, on| e.pause(id, on)),
    ])
}

/// What goes to or comes from a device near, and the way to stop it.
fn near(moving: &nearby::Transfer, more: usize, entity: &Entity<Model>) -> AnyElement {
    let others = (more > 0).then(|| format!("{more} more"));
    let said: Vec<String> = [Some(moving.way()), others].into_iter().flatten().collect();
    let id = moving.id.clone();
    let cancel = ui::Button::new("near-end", "Cancel").on_glass();
    Card {
        id: "near",
        lead: ("rest.Work", ui::Progress::ring(moving.part()).into_any_element()),
        title: moving.what.clone().into(),
        more: said.join(" · ").into(),
        end: percent(moving.part()),
    }
    .with(vec![does(cancel, entity, move |model, cx| {
        model.near_does(nearby::Go::Cancel(id.clone()), cx);
    })])
}

/// Who listens or looks, and the way to stop them hearing anything.
fn watched_card(model: &Model, entity: &Entity<Model>) -> AnyElement {
    let mut who: Vec<&String> = Vec::new();
    for app in model.listening.iter().chain(&model.filming) {
        if !who.iter().any(|known| known.eq_ignore_ascii_case(app)) {
            who.push(app);
        }
    }
    let title = match who.as_slice() {
        [] => String::new(),
        [one] => (*one).clone(),
        [one, rest @ ..] => format!("{one} and {} more", rest.len()),
    };
    let off = model.system.mic.is_some_and(|(_, muted)| muted);
    let (hears, sees) = (!model.listening.is_empty(), !model.filming.is_empty());
    let more = match (hears, sees) {
        (true, true) => "Microphone and camera in use",
        (false, _) => "Camera in use",
        (true, false) if off => "Microphone in use, muted",
        (true, false) => "Microphone in use",
    };
    let glyph = match () {
        _ if sees => icons::CAMERA,
        _ if off => icons::MIC_OFF,
        _ => icons::MIC,
    };
    let tone = watched(model).unwrap_or_else(quiet);
    let words = if off { "Unmute" } else { "Mute" };
    let mute = hears.then(|| {
        let button = ui::Button::new("mic-mute", words).on_glass();
        does(button, entity, |model, _| model.adjust(Adjust::MicMute))
    });
    Card {
        id: "watched",
        // Not "mic", the dot beside the clock: that would be stretched into this.
        lead: ("watched.lead", icon(glyph, ICON_LARGE, tone).into_any_element()),
        title: title.into(),
        more: more.into(),
        end: None,
    }
    .with(mute.into_iter().collect())
}

fn battery_card(battery: Battery, model: &Model, entity: &Entity<Model>) -> AnyElement {
    const SAVER: &str = "power-saver";
    let saves = model.system.profiles.iter().find(|(name, _)| name == SAVER);
    let saver = saves.filter(|(_, on)| !on).map(|_| {
        let button = ui::Button::new("battery-saver", "Power saver").on_glass();
        does(button, entity, |model, _| model.change(format!("powerprofilesctl set {SAVER}")))
    });
    let left = model.system.battery_left.clone();
    Card {
        id: "battery",
        lead: ("battery.lead", icon(icons::POWER, ICON_LARGE, alarm()).into_any_element()),
        title: "Battery is low".into(),
        more: left.unwrap_or_else(|| "Connect the charger".into()).into(),
        end: Some(("battery.level", crate::bar::level(battery).to_string())),
    }
    .with(saver.into_iter().collect())
}

/// Where there is no cover, the music's own bars in its place.
fn still(levels: Levels, accent: Hsla) -> impl Fn() -> AnyElement + 'static {
    move || in_well(Meter::music(levels, accent).beat(Beat::Art)).into_any_element()
}

/// An app's sound has no buttons: what it is, and that it plays.
fn sound(model: &Model, levels: Levels, accent: Hsla) -> AnyElement {
    let quiet_now = || model.sounding.as_ref().map(|(name, _)| (name.clone(), None));
    let (name, picture) = app_sound(model, &levels).or_else(quiet_now).unwrap_or_default();
    let from = picture.as_ref().map(|path| path.display().to_string()).unwrap_or_default();
    let cover = part("cover", from, app_icon(picture, LEAD, still(levels, accent)));
    let words = part("title", name.clone(), words(name, "Playing"));
    let meter = part("meter", "", Meter::music(levels, accent).beat(Beat::Art));
    rows(vec![about(cover, words, Some(meter)).into_any_element()])
}

/// What plays: its cover, where in it, and its buttons, the one used most
/// the largest.
fn music(
    track: &crate::media::Track,
    entity: &Entity<Model>,
    levels: Levels,
    accent: Hsla,
    scrub: Option<Div>,
) -> AnyElement {
    let button =
        |button: ui::Button, what: Adjust| does(button, entity, move |model, _| model.adjust(what));
    let toggle = if track.playing { icons::PAUSE } else { icons::PLAY };
    let model = entity.clone();
    // one-off: the music's bars are a button too.
    let meter = ui::Pressable::bare("meter", "Play or pause")
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            model.update(cx, |model, _| model.adjust(Adjust::PlayPause));
        })
        .child(Meter::music(levels, accent).beat(Beat::Art));
    let cover = part("cover", cover_of(track), art(track, LEAD, still(levels, accent)));
    let words = part("title", track.title.clone(), words(&track.title, &track.artist));
    let about = about(cover, words, Some(part("meter", "", meter))).into_any_element();
    let small = ui::Size::Regular;
    let buttons = foot(
        "music.buttons",
        [
            button(
                ui::Button::icon("previous", icons::PREVIOUS, "Previous"),
                Adjust::PreviousTrack,
            )
            .size(small),
            button(ui::Button::icon("play", toggle, "Play or pause"), Adjust::PlayPause)
                .size(ui::Size::Large),
            button(ui::Button::icon("next", icons::NEXT, "Next"), Adjust::NextTrack).size(small),
        ],
    );
    let scrub = scrub.map(|scrub| part("scrub", "", scrub));
    rows([Some(about), scrub, Some(buttons)].into_iter().flatten().collect())
}

/// A drag that starts on the shelf.
#[derive(Clone)]
struct Taken(Vec<(PathBuf, bool)>);

/// Lets these be dragged out of the island: into Files, or any app.
pub fn goes_out(
    el: Stateful<Div>,
    things: Vec<(PathBuf, bool)>,
    entity: &Entity<Model>,
) -> Stateful<Div> {
    let entity = entity.clone();
    el.on_drag(Taken(things), move |taken, _, _, cx| {
        // The island stays as it is, rather than ask for them back.
        entity.update(cx, |model, _| model.taking = true);
        let paths: Vec<PathBuf> = taken.0.iter().map(|(path, _)| path.clone()).collect();
        cx.new(|_| DragView::files(&paths))
    })
    .external_drag_payload::<Taken>(|taken, _, _| {
        Some(ExternalDragPayload::Files(FileDragPaths::new(taken.0.clone())))
    })
}

fn slot() -> Div {
    let [w, h] = SLOT;
    div().w(px(w)).h(px(h)).flex_none().rounded(px(CARD_RADIUS)).overflow_hidden()
}

/// The shelf: a card for each thing held, the newest at the end, and empty
/// places after them. They scroll sideways.
fn held_card(model: &Model, entity: &Entity<Model>, scroll: &ScrollHandle) -> AnyElement {
    let things = shelf(model);
    let there: Vec<_> =
        model.held.there().map(|thing| (thing.path.clone(), thing.look.folder)).collect();
    let all = div().id("held-all").px(px(S2)).text_color(quiet()).child("Drag all");
    let all = (there.len() > 1).then(|| goes_out(all, there, entity).cursor_grab());
    let clear = (!things.is_empty()).then(|| {
        let button = ui::Button::new("held-clear", "Clear").size(ui::Size::Small);
        does(button, entity, |model, cx| model.let_go(None, cx))
    });
    let said = match things.len() {
        0 => "Drop something here".to_string(),
        n => format!("{n} of {}", held::MOST),
    };
    // one-off: as tall with its button as without.
    let head = div().h(px(28.0)).flex().items_center().gap(px(S2));
    let head = head
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Shelf"))
        .child(div().flex_1().text_color(quiet()).child(said))
        .children(all)
        .children(clear);
    let empty = (things.len() + 1).max(SLOTS).min(held::MOST).saturating_sub(things.len());
    let empty = (0..empty).map(|_| {
        let place = slot().border_1().border_dashed().border_color(faint());
        let sign = icon(icons::TRAY, ICON_LARGE, faint());
        place.flex().items_center().justify_center().child(sign).into_any_element()
    });
    let things = things.iter().rev().enumerate().map(|(at, thing)| thing_card(at, thing, entity));
    let cards = div().id("held-cards").flex().gap(px(S2)).overflow_x_scroll();
    let cards = cards.restrict_scroll_to_axis().track_scroll(scroll).children(things.chain(empty));
    rows(vec![part("held.head", "", head), part("held.cards", "", cards)])
}

fn thing_card(at: usize, thing: &Thing, entity: &Entity<Model>) -> AnyElement {
    let name = thing.path.file_name().unwrap_or(thing.path.as_os_str());
    let name = SharedString::from(name.to_string_lossy().into_owned());
    let glyph = match thing.look.folder {
        true => icons::FOLDER,
        false if held::picture(&thing.path) => icons::PICTURE,
        false => icons::FILE,
    };
    let gone = thing.look.gone;
    let said = if gone { "Not there".into() } else { name.clone() };
    // What has no picture says its name.
    let plain = move || {
        let words = div().w_full().text_size(px(CAPTION)).text_center().truncate();
        let face = div().size_full().flex().flex_col().items_center().justify_end();
        face.gap(px(S2))
            .p(px(S2))
            .child(icon(glyph, LEAD / 2.0, ink()))
            .child(words.child(said.clone()))
            .into_any_element()
    };
    let face = match thing.look.thumb.as_deref().filter(|_| !gone) {
        Some(thumb) => gpui::img(Path::to_path_buf(thumb))
            .size_full()
            .rounded(px(CARD_RADIUS))
            .object_fit(gpui::ObjectFit::Cover)
            .with_fallback(plain)
            .into_any_element(),
        None => plain(),
    };
    let card = slot().bg(well()).id(("held", at)).child(face);
    let card = match gone {
        true => card.opacity(0.5),
        false => {
            goes_out(card, vec![(thing.path.clone(), thing.look.folder)], entity).cursor_grab()
        }
    };
    let path = thing.path.clone();
    let cross = ui::Button::icon(("held-off", at), icons::CLOSE, "Take off the shelf");
    let cross = does(cross.size(ui::Size::Small), entity, move |model, cx| {
        model.let_go(Some(&path), cx);
    });
    // Smoke under it: it lies on any picture.
    let cross = div().rounded_full().bg(smoke()).child(cross);
    let cross = div().absolute().top(px(S1)).right(px(S1)).child(cross);
    let card = ui::Tipped::new(("held-name", at), name).child(card);
    div().relative().flex_none().child(card).child(cross).into_any_element()
}
