//! What else goes on in the island: the timer, file jobs and the last
//! screenshot. What they look like there is in `pill.rs`.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use gpui::Context;
use jelly_core::timer::{Timer, said};

use crate::{
    Model,
    device::Flash,
    fileops::{JobId, JobInfo, State, Task},
    link::News,
    notices::{Icon, Notice, Urgency},
    theme::icons,
    update,
};

/// The numbers of the shell's own notices, beside the update's.
pub const TIMER: u32 = update::NOTICE - 1;
pub const SHOT: u32 = update::NOTICE - 2;
/// What the screenshot's buttons are called for us.
const OPEN: &str = "open";
const SHOW: &str = "show";
const SEND: &str = "send";
/// A file job shorter than this is over before anyone could read it.
const SOON: Duration = Duration::from_secs(1);
/// How often the ring of one moves on at most.
const STEP: Duration = Duration::from_millis(250);

/// File jobs under way, the oldest first, with when each was first heard of.
#[derive(Default)]
pub struct Works {
    all: Vec<(Instant, JobInfo)>,
    drawn: Option<Instant>,
}

impl Works {
    /// The one that shows, and how many more there are.
    pub fn shown(&self) -> Option<(&JobInfo, usize)> {
        let (_, job) = self.all.iter().find(|(since, _)| since.elapsed() >= SOON)?;
        Some((job, self.all.len() - 1))
    }

    fn showed(&self, id: JobId) -> bool {
        self.all.iter().any(|(since, job)| job.id == id && since.elapsed() >= SOON)
    }

    /// Whether the island is to be drawn again for this.
    fn heard(&mut self, info: JobInfo) -> bool {
        // Measuring for a list of files is not the user's own work.
        if matches!(info.task, Task::Size(_)) {
            return false;
        }
        let known = self.all.iter().position(|(_, job)| job.id == info.id);
        let turned = known.is_none_or(|at| self.all[at].1.state != info.state);
        match (known, info.finished()) {
            (Some(at), true) => drop(self.all.remove(at)),
            (Some(at), false) => self.all[at].1 = info,
            (None, true) => return false,
            (None, false) => self.all.push((Instant::now(), info)),
        }
        let due = turned || self.drawn.is_none_or(|at| at.elapsed() >= STEP);
        if due {
            self.drawn = Some(Instant::now());
        }
        due
    }
}

/// 0 to 1; `None` while the files are still counted.
pub fn part(job: &JobInfo) -> Option<f32> {
    let (done, total) = match job.total_bytes {
        0 => (job.done_items, job.total_items),
        bytes => (job.done_bytes, bytes),
    };
    (job.counted && total > 0).then(|| (done as f32 / total as f32).clamp(0.0, 1.0))
}

impl Model {
    /// Someone could see the island of some monitor now.
    pub(crate) fn island_seen(&self) -> bool {
        !self.state.unseen && self.state.monitors.iter().any(|monitor| !monitor.covered)
    }

    /// The island's glass wobbles once: something ended, or went into it.
    pub(crate) fn nudge(&self) {
        if self.island_seen() {
            self.requests.send(jelly_core::ipc::Request::Nudge);
        }
    }

    pub(crate) fn hear_work(&mut self, info: JobInfo, cx: &mut Context<Self>) {
        // A tick where its ring was, for one long enough to have had one.
        let well = info.state == State::Done && info.failures.is_empty();
        if well && self.works.showed(info.id) {
            let text = match info.task {
                Task::Copy { .. } | Task::CopyTo(_) => "Copied",
                Task::Move { .. } | Task::Relocate(_) => "Moved",
                _ => "Done",
            };
            self.nudge();
            let flash = Flash { icon: icons::CHECK, level: None, text: text.into() };
            self.hear(News::Flash(flash), cx);
        }
        if self.works.heard(info) && self.island_seen() {
            self.share_clock.update(cx, |_, cx| cx.notify());
        }
    }

    pub(crate) fn start_timer(&mut self, whole: Duration, cx: &mut Context<Self>) {
        let told = self.shelf.close(TIMER, crate::notices::Closed::Asked);
        self.tell_apps(told, cx);
        self.set_timer(Some(Timer::new(whole, SystemTime::now())), cx);
    }

    /// Pauses it or lets it go on, adds to it, or, with `None`, ends it.
    pub fn change_timer(&mut self, change: Option<fn(&mut Timer)>, cx: &mut Context<Self>) {
        let timer = self.timer.take().zip(change).map(|(mut timer, change)| {
            change(&mut timer);
            timer
        });
        self.set_timer(timer, cx);
    }

    fn set_timer(&mut self, timer: Option<Timer>, cx: &mut Context<Self>) {
        self.timer = timer;
        cx.notify();
        let Some(timer) = timer.filter(|timer| !timer.paused()) else { return };
        self.tick(cx);
        let left = timer.left(SystemTime::now());
        cx.spawn(async move |model, cx| {
            // cost: one wake, at the timer's end.
            cx.background_executor().timer(left).await;
            let _ = model.update(cx, |model, cx| {
                if model.timer == Some(timer) {
                    model.ring(cx);
                }
            });
        })
        .detach();
    }

    /// The timer's end, once it is there.
    fn ring(&mut self, cx: &mut Context<Self>) {
        let over = |timer: &Timer| timer.left(SystemTime::now()) < Duration::from_millis(50);
        let Some(timer) = self.timer.take_if(|timer| over(timer)) else { return };
        let notice = Notice {
            id: TIMER,
            app: "Timer".into(),
            title: "Time is up".into(),
            body: said(timer.whole),
            // It waits to be seen.
            urgency: Urgency::Critical,
            ..Notice::default()
        };
        self.nudge();
        self.hear(News::Notice(notice), cx);
    }

    /// Ticks each second of a share or a timer, for the views that show the
    /// time. It ends with them and while nothing of it is seen: what is seen
    /// again starts it (`hear`).
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let runs = |model: &Model| {
            let timer = model.timer.is_some_and(|timer| !timer.paused());
            (timer || model.shared_since.is_some()) && model.island_seen()
        };
        if self.ticking || !runs(self) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |model, cx| {
            loop {
                // cost: no event for a second passing; one wake a second while
                // a share or a timer runs and the island can be seen.
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let on = model.update(cx, |model, cx| {
                    // After the computer slept, its end may lie behind.
                    model.ring(cx);
                    model.ticking = runs(model);
                    if model.ticking {
                        model.share_clock.update(cx, |_, cx| cx.notify());
                    }
                    model.ticking
                });
                if !on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The screenshot in the island, with what can be done with it.
    pub(crate) fn picture_notice(path: &Path) -> Notice {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let does = |key: &str, words: &str| (key.to_string(), words.to_string());
        Notice {
            id: SHOT,
            app: "Screenshot".into(),
            title: "Saved and copied".into(),
            body: name.into_owned(),
            actions: vec![does(OPEN, "Open"), does(SHOW, "Show in Files"), does(SEND, "Send…")],
            icon: Some(Icon::File(path.into())),
            stays: Some(Duration::from_secs(6)),
            transient: true,
            ..Notice::default()
        }
    }

    /// One of the screenshot's buttons was pressed.
    pub(crate) fn picture_does(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(path) = self.pictured.clone() else { return };
        match action {
            OPEN => drop(std::thread::spawn(move || open(path))),
            SHOW => self.hear(News::ShowFiles { paths: vec![path], items: true }, cx),
            SEND => self.open_nearby(Some(crate::nearby::Parcel::Files(vec![path])), cx),
            _ => {}
        }
    }
}

fn open(path: PathBuf) {
    use crate::fileops::open::{default_app, launch};
    let app = default_app("image/png").ok_or_else(|| "no app opens pictures".to_string());
    if let Err(error) = app.and_then(|app| launch(&app, &[path])) {
        log::warn!("could not open the screenshot: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: u64, state: State) -> JobInfo {
        JobInfo {
            id,
            task: Task::Trash(Vec::new()),
            state,
            total_items: 4,
            total_bytes: 0,
            counted: true,
            done_items: 1,
            done_bytes: 0,
            current: None,
            speed: 0,
            eta: None,
            failures: Vec::new(),
            made: Vec::new(),
        }
    }

    #[test]
    fn a_short_file_job_never_shows_and_a_long_one_does_until_it_ends() {
        let mut works = Works::default();
        assert!(works.heard(job(1, State::Running)));
        assert!(works.shown().is_none(), "it may be over at once");
        assert!(!works.heard(job(1, State::Running)), "again within a step");
        works.all[0].0 -= SOON;
        works.heard(job(2, State::Queued));
        assert!(works.showed(1) && !works.showed(2), "only the long one ends with a tick");
        let (shown, more) = works.shown().unwrap();
        assert_eq!((shown.id, more, part(shown)), (1, 1, Some(0.25)));
        assert!(works.heard(job(1, State::Paused)), "a pause shows at once");
        assert!(works.heard(job(1, State::Done)));
        assert!(works.shown().is_none(), "the second is young");
        assert!(!works.heard(job(1, State::Done)));
    }
}
