//! Monitor settings tried for a while: kept with Enter, else put back. The
//! clock runs here, so a black screen or a dead shell still gets them back.

use std::{collections::BTreeMap, time::Duration};

use jelly_core::{ipc::Event, outputs::OutputConfig};
use smithay::{
    input::keyboard::Keycode,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
};
use tracing::{info, warn};

use crate::state::Jelly;

/// How long settings stay without an answer.
pub const TRY_FOR: Duration = Duration::from_secs(15);
const SECOND: Duration = Duration::from_secs(1);

/// Enter, Enter on the number pad and Escape, as the keyboard numbers them.
const ENTER: [u32; 2] = [36, 104];
const ESCAPE: u32 = 9;

pub struct Trial {
    pub settings: BTreeMap<String, OutputConfig>,
    pub left: Duration,
    /// Counts down in real runs. Test runs with their own time step instead.
    timer: Option<RegistrationToken>,
}

impl Jelly {
    pub fn try_outputs(&mut self, settings: BTreeMap<String, OutputConfig>) {
        if let Some(Trial { timer: Some(timer), .. }) = self.trial.take() {
            self.handle.remove(timer);
        }
        let timer = if self.options.manual_time {
            None
        } else {
            // cost: the countdown shown; once a second while monitor
            // settings are being tried, a few seconds, then gone.
            let ticks = Timer::from_duration(SECOND);
            let added = self.handle.insert_source(ticks, |_, _, jelly| {
                // Held here while it runs, so ending the trial does not
                // remove the timer from inside itself.
                let token = jelly.trial.as_mut().and_then(|trial| trial.timer.take());
                jelly.tick_trial(SECOND);
                match &mut jelly.trial {
                    Some(trial) => {
                        trial.timer = token;
                        // cost: the countdown, said where the source is added.
                        TimeoutAction::ToDuration(SECOND)
                    }
                    None => TimeoutAction::Drop,
                }
            });
            match added {
                Ok(timer) => Some(timer),
                // Without a clock nothing would put them back.
                Err(error) => return warn!("not trying monitor settings: {error}"),
            }
        };
        info!("trying monitor settings for {} s", TRY_FOR.as_secs());
        self.trial = Some(Trial { settings, left: TRY_FOR, timer });
        self.arrange_screens();
        self.queue_redraw();
    }

    /// Time passed while settings are tried. A monitor that fails to show
    /// anything puts them back at once.
    pub fn tick_trial(&mut self, time: Duration) {
        let Some(trial) = &mut self.trial else { return };
        trial.left = trial.left.saturating_sub(time);
        let failing = self.screens.iter().any(|screen| screen.failing_since.is_some());
        if trial.left.is_zero() || failing {
            self.end_trial(false);
        } else {
            self.queue_redraw();
        }
    }

    pub fn end_trial(&mut self, keep: bool) {
        let Some(trial) = self.trial.take() else { return };
        if let Some(timer) = trial.timer {
            self.handle.remove(timer);
        }
        info!("monitor settings {}", if keep { "kept" } else { "put back" });
        if keep {
            // Until the shell writes them to the config, which reloads.
            self.kept_outputs.extend(trial.settings);
        }
        self.arrange_screens();
        self.queue_redraw();
        self.tell(&Event::OutputsKept(keep));
    }

    /// Enter keeps and Escape puts back while settings are tried; nothing
    /// else hears those keys, going down or up. True if the key was taken.
    pub fn trial_key(&mut self, code: Keycode, pressed: bool) -> bool {
        let raw = code.raw();
        if !pressed {
            let had = self.trial_keys.contains(&raw);
            self.trial_keys.retain(|key| *key != raw);
            return had;
        }
        if self.trial.is_none() || !(ENTER.contains(&raw) || raw == ESCAPE) {
            return false;
        }
        self.trial_keys.push(raw);
        self.end_trial(raw != ESCAPE);
        true
    }

    /// What the compositor says on every monitor while settings are tried.
    pub fn trial_prompt(&self) -> Option<String> {
        let left = self.trial.as_ref()?.left.as_secs_f32().ceil();
        Some(format!(
            "Keep these display settings?   Reverting in {left} s      Enter  keeps      Esc  reverts"
        ))
    }
}
