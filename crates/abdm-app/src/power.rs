//! Post-download power action coordinator and cancelable countdown state machine.
//!
//! Tracks non-persisted one-shot triggers (per-download and global "all downloads
//! finished"), deduplicates overlapping triggers, and manages the 30-second
//! cancelable countdown before invoking `abdm-win::power`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use abdm_core::{DownloadId, PowerAction};
use abdm_win::power::SystemPowerAction;

/// Default grace period before executing an OS power transition.
pub const POWER_COUNTDOWN_DURATION: Duration = Duration::from_secs(30);

/// Converts a core [`PowerAction`] to an [`abdm_win::power::SystemPowerAction`],
/// returning `None` for [`PowerAction::None`].
pub const fn to_win_power_action(action: PowerAction) -> Option<SystemPowerAction> {
    match action {
        PowerAction::None => None,
        PowerAction::Shutdown => Some(SystemPowerAction::Shutdown),
        PowerAction::Sleep => Some(SystemPowerAction::Sleep),
        PowerAction::Hibernate => Some(SystemPowerAction::Hibernate),
    }
}

/// Reason a post-completion power countdown was initiated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerTrigger {
    QueueCompleted {
        queue_id: i64,
        queue_name: String,
    },
    QueueEndTimeReached {
        queue_id: i64,
        queue_name: String,
    },
    DownloadCompleted {
        download_id: DownloadId,
        download_name: String,
    },
    AllDownloadsCompleted,
}

/// Active cancelable countdown waiting to execute `action`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerCountdown {
    pub action: PowerAction,
    pub trigger: PowerTrigger,
    pub started_at: Instant,
    pub duration: Duration,
}

impl PowerCountdown {
    pub fn remaining(&self, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.started_at);
        self.duration.saturating_sub(elapsed)
    }

    pub fn remaining_secs_ceil(&self, now: Instant) -> u64 {
        let rem = self.remaining(now);
        if rem.is_zero() {
            0
        } else {
            let secs = rem.as_secs();
            if rem.subsec_nanos() > 0 {
                secs + 1
            } else {
                secs
            }
        }
    }

    pub fn progress_fraction(&self, now: Instant) -> f32 {
        let total = self.duration.as_secs_f32();
        if total <= 0.0 {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f32();
        (elapsed / total).clamp(0.0, 1.0)
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        self.remaining(now).is_zero()
    }
}

/// Result of submitting a trigger to [`PowerActionCoordinator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerOutcome {
    /// No power action was armed for this event.
    Ignored,
    /// A new countdown started and the alert window / tray notification should be shown.
    Started(PowerAction),
    /// A countdown was already running; the duplicate trigger was deduplicated
    /// (upgrading severity in place if the new action is stronger).
    Deduplicated { upgraded_to: Option<PowerAction> },
}

/// Coordinates one-shot power triggers and the active countdown state.
#[derive(Debug, Clone)]
pub struct PowerActionCoordinator {
    download_actions: HashMap<DownloadId, PowerAction>,
    global_action: PowerAction,
    active_countdown: Option<PowerCountdown>,
    countdown_duration: Duration,
}

impl Default for PowerActionCoordinator {
    fn default() -> Self {
        Self::new(POWER_COUNTDOWN_DURATION)
    }
}

impl PowerActionCoordinator {
    pub fn new(countdown_duration: Duration) -> Self {
        Self {
            download_actions: HashMap::new(),
            global_action: PowerAction::None,
            active_countdown: None,
            countdown_duration,
        }
    }

    pub fn download_action(&self, id: DownloadId) -> PowerAction {
        self.download_actions
            .get(&id)
            .copied()
            .unwrap_or(PowerAction::None)
    }

    pub fn set_download_action(&mut self, id: DownloadId, action: PowerAction) {
        if action.is_active() {
            self.download_actions.insert(id, action);
        } else {
            self.download_actions.remove(&id);
        }
    }

    pub fn on_download_removed(&mut self, id: DownloadId) {
        self.download_actions.remove(&id);
    }

    pub fn global_action(&self) -> PowerAction {
        self.global_action
    }

    pub fn set_global_action(&mut self, action: PowerAction) {
        self.global_action = action;
    }

    pub fn active_countdown(&self) -> Option<&PowerCountdown> {
        self.active_countdown.as_ref()
    }

    pub fn has_active_countdown(&self) -> bool {
        self.active_countdown.is_some()
    }

    /// Submits a trigger directly, applying multi-trigger deduplication when a
    /// countdown is already running.
    pub fn trigger(
        &mut self,
        action: PowerAction,
        trigger: PowerTrigger,
        now: Instant,
    ) -> TriggerOutcome {
        if !action.is_active() {
            return TriggerOutcome::Ignored;
        }
        if let Some(existing) = self.active_countdown.as_mut() {
            if action.severity() > existing.action.severity() {
                existing.action = action;
                existing.trigger = trigger;
                return TriggerOutcome::Deduplicated {
                    upgraded_to: Some(action),
                };
            }
            return TriggerOutcome::Deduplicated { upgraded_to: None };
        }
        self.active_countdown = Some(PowerCountdown {
            action,
            trigger,
            started_at: now,
            duration: self.countdown_duration,
        });
        TriggerOutcome::Started(action)
    }

    /// Handles a queue becoming empty. Checks both the queue's configured power
    /// action and (if no work remains) the one-shot global power action.
    pub fn on_queue_empty(
        &mut self,
        queue_id: i64,
        queue_name: String,
        queue_action: PowerAction,
        has_remaining_work: bool,
        now: Instant,
    ) -> TriggerOutcome {
        let mut outcome = self.trigger(
            queue_action,
            PowerTrigger::QueueCompleted {
                queue_id,
                queue_name,
            },
            now,
        );
        if !has_remaining_work && self.global_action.is_active() {
            let global = std::mem::replace(&mut self.global_action, PowerAction::None);
            let global_outcome = self.trigger(global, PowerTrigger::AllDownloadsCompleted, now);
            outcome = combine_outcomes(outcome, global_outcome);
        }
        outcome
    }

    /// Handles a queue reaching its scheduled end time. Only triggers when the
    /// queue was actively running (`was_active == true`).
    pub fn on_queue_end_time_reached(
        &mut self,
        queue_id: i64,
        queue_name: String,
        was_active: bool,
        queue_action: PowerAction,
        has_remaining_work: bool,
        now: Instant,
    ) -> TriggerOutcome {
        if !was_active {
            return TriggerOutcome::Ignored;
        }
        let mut outcome = self.trigger(
            queue_action,
            PowerTrigger::QueueEndTimeReached {
                queue_id,
                queue_name,
            },
            now,
        );
        if !has_remaining_work && self.global_action.is_active() {
            let global = std::mem::replace(&mut self.global_action, PowerAction::None);
            let global_outcome = self.trigger(global, PowerTrigger::AllDownloadsCompleted, now);
            outcome = combine_outcomes(outcome, global_outcome);
        }
        outcome
    }

    /// Handles a single download completing. Consumes any one-shot action armed
    /// on that download, and if no work remains, also consumes the global
    /// one-shot action (deduplicating if both fire together).
    pub fn on_download_completed(
        &mut self,
        download_id: DownloadId,
        download_name: String,
        has_remaining_work: bool,
        now: Instant,
    ) -> TriggerOutcome {
        let dl_action = self
            .download_actions
            .remove(&download_id)
            .unwrap_or(PowerAction::None);
        let mut outcome = self.trigger(
            dl_action,
            PowerTrigger::DownloadCompleted {
                download_id,
                download_name,
            },
            now,
        );
        if !has_remaining_work && self.global_action.is_active() {
            let global = std::mem::replace(&mut self.global_action, PowerAction::None);
            let global_outcome = self.trigger(global, PowerTrigger::AllDownloadsCompleted, now);
            outcome = combine_outcomes(outcome, global_outcome);
        }
        outcome
    }

    /// Advances the countdown clock; returns `Some(countdown)` once the timer expires.
    pub fn poll_expired(&mut self, now: Instant) -> Option<PowerCountdown> {
        if self
            .active_countdown
            .as_ref()
            .is_some_and(|c| c.is_expired(now))
        {
            self.active_countdown.take()
        } else {
            None
        }
    }

    /// Cancels the active countdown and clears the one-shot global trigger
    /// without interrupting any downloads.
    pub fn cancel(&mut self) -> Option<PowerCountdown> {
        self.global_action = PowerAction::None;
        self.active_countdown.take()
    }

    /// Defers the active countdown until all remaining downloads finish by
    /// arming the one-shot global action with the pending action.
    pub fn defer_until_all_finish(&mut self) -> Option<PowerAction> {
        let countdown = self.active_countdown.take()?;
        if countdown.action.severity() >= self.global_action.severity() {
            self.global_action = countdown.action;
        }
        Some(self.global_action)
    }

    /// Consumes the active countdown for immediate execution.
    pub fn execute_now(&mut self) -> Option<PowerCountdown> {
        self.active_countdown.take()
    }
}

fn combine_outcomes(first: TriggerOutcome, second: TriggerOutcome) -> TriggerOutcome {
    match (first, second) {
        (TriggerOutcome::Ignored, other) | (other, TriggerOutcome::Ignored) => other,
        (TriggerOutcome::Started(a), TriggerOutcome::Deduplicated { upgraded_to }) => {
            TriggerOutcome::Started(upgraded_to.unwrap_or(a))
        }
        (TriggerOutcome::Started(a), TriggerOutcome::Started(b)) => {
            if b.severity() > a.severity() {
                TriggerOutcome::Started(b)
            } else {
                TriggerOutcome::Started(a)
            }
        }
        (
            TriggerOutcome::Deduplicated { upgraded_to: a },
            TriggerOutcome::Deduplicated { upgraded_to: b },
        ) => TriggerOutcome::Deduplicated {
            upgraded_to: match (a, b) {
                (Some(x), Some(y)) => Some(if y.severity() > x.severity() { y } else { x }),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            },
        },
        (TriggerOutcome::Deduplicated { .. }, TriggerOutcome::Started(b)) => {
            TriggerOutcome::Started(b)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_win_power_action_maps_all_variants() {
        assert_eq!(to_win_power_action(PowerAction::None), None);
        assert_eq!(
            to_win_power_action(PowerAction::Shutdown),
            Some(SystemPowerAction::Shutdown)
        );
        assert_eq!(
            to_win_power_action(PowerAction::Sleep),
            Some(SystemPowerAction::Sleep)
        );
        assert_eq!(
            to_win_power_action(PowerAction::Hibernate),
            Some(SystemPowerAction::Hibernate)
        );
    }

    #[test]
    fn queue_empty_and_end_time_triggers_start_30s_countdown() {
        let mut coord = PowerActionCoordinator::default();
        let t0 = Instant::now();

        // Inactive queue end time does not trigger.
        let ignored = coord.on_queue_end_time_reached(
            1,
            "Night".into(),
            false,
            PowerAction::Shutdown,
            false,
            t0,
        );
        assert_eq!(ignored, TriggerOutcome::Ignored);
        assert!(!coord.has_active_countdown());

        // Active queue end time triggers countdown.
        let started =
            coord.on_queue_end_time_reached(1, "Night".into(), true, PowerAction::Sleep, false, t0);
        assert_eq!(started, TriggerOutcome::Started(PowerAction::Sleep));
        let cd = coord.active_countdown().unwrap();
        assert_eq!(cd.remaining_secs_ceil(t0), 30);
        assert_eq!(cd.remaining_secs_ceil(t0 + Duration::from_millis(1)), 30);
        assert_eq!(cd.remaining_secs_ceil(t0 + Duration::from_secs(10)), 20);
        assert!((cd.progress_fraction(t0 + Duration::from_secs(15)) - 0.5).abs() < 0.01);
        assert!(coord.poll_expired(t0 + Duration::from_secs(29)).is_none());

        let expired = coord.poll_expired(t0 + Duration::from_secs(30)).unwrap();
        assert_eq!(expired.action, PowerAction::Sleep);
        assert!(!coord.has_active_countdown());
    }

    #[test]
    fn single_download_and_global_one_shot_triggers_clear_after_firing() {
        let mut coord = PowerActionCoordinator::default();
        let t0 = Instant::now();

        coord.set_download_action(42, PowerAction::Hibernate);
        assert_eq!(coord.download_action(42), PowerAction::Hibernate);

        let out = coord.on_download_completed(42, "ubuntu.iso".into(), true, t0);
        assert_eq!(out, TriggerOutcome::Started(PowerAction::Hibernate));
        // One-shot per-download trigger is cleared.
        assert_eq!(coord.download_action(42), PowerAction::None);
        coord.cancel();

        // Global action does not fire while other work remains.
        coord.set_global_action(PowerAction::Sleep);
        assert_eq!(
            coord.on_download_completed(43, "a.bin".into(), true, t0),
            TriggerOutcome::Ignored
        );
        assert_eq!(coord.global_action(), PowerAction::Sleep);

        // Fires and clears when the last download finishes.
        assert_eq!(
            coord.on_download_completed(44, "b.bin".into(), false, t0),
            TriggerOutcome::Started(PowerAction::Sleep)
        );
        assert_eq!(coord.global_action(), PowerAction::None);
    }

    #[test]
    fn multi_trigger_deduplication_preserves_deadline_and_upgrades_severity() {
        let mut coord = PowerActionCoordinator::default();
        let t0 = Instant::now();

        assert_eq!(
            coord.on_queue_empty(2, "Batch".into(), PowerAction::Sleep, false, t0),
            TriggerOutcome::Started(PowerAction::Sleep)
        );

        // Same or lower severity deduplicates without replacing or resetting timer.
        let t5 = t0 + Duration::from_secs(5);
        assert_eq!(
            coord.on_queue_empty(3, "Other".into(), PowerAction::Sleep, false, t5),
            TriggerOutcome::Deduplicated { upgraded_to: None }
        );
        assert_eq!(coord.active_countdown().unwrap().started_at, t0);
        assert_eq!(coord.active_countdown().unwrap().action, PowerAction::Sleep);

        // Higher severity upgrades in place while preserving original started_at.
        let t10 = t0 + Duration::from_secs(10);
        coord.set_download_action(99, PowerAction::Shutdown);
        assert_eq!(
            coord.on_download_completed(99, "big.zip".into(), true, t10),
            TriggerOutcome::Deduplicated {
                upgraded_to: Some(PowerAction::Shutdown)
            }
        );
        let cd = coord.active_countdown().unwrap();
        assert_eq!(cd.action, PowerAction::Shutdown);
        assert_eq!(cd.started_at, t0);
        assert_eq!(cd.remaining_secs_ceil(t10), 20);
    }

    #[test]
    fn defer_cancel_and_execute_now_transitions() {
        let mut coord = PowerActionCoordinator::default();
        let t0 = Instant::now();

        coord.on_queue_empty(1, "Overnight".into(), PowerAction::Shutdown, true, t0);
        assert_eq!(coord.defer_until_all_finish(), Some(PowerAction::Shutdown));
        assert!(!coord.has_active_countdown());
        assert_eq!(coord.global_action(), PowerAction::Shutdown);

        // When last download finishes, deferred global action triggers.
        assert_eq!(
            coord.on_download_completed(7, "final.iso".into(), false, t0),
            TriggerOutcome::Started(PowerAction::Shutdown)
        );
        let exec = coord.execute_now().unwrap();
        assert_eq!(exec.action, PowerAction::Shutdown);
        assert!(!coord.has_active_countdown());

        // Cancel clears countdown and global one-shot action.
        coord.set_global_action(PowerAction::Hibernate);
        coord.on_queue_empty(1, "Overnight".into(), PowerAction::Sleep, true, t0);
        assert!(coord.cancel().is_some());
        assert!(!coord.has_active_countdown());
        assert_eq!(coord.global_action(), PowerAction::None);

        // Removing a download clears its armed one-shot action.
        coord.set_download_action(10, PowerAction::Sleep);
        coord.on_download_removed(10);
        assert_eq!(coord.download_action(10), PowerAction::None);
    }
}
