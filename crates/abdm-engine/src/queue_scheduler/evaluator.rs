//! Pure, timezone-generic schedule evaluation and queue tick planning.

use abdm_core::{DownloadId, QueueEvent, QueueModel, ScheduleTimes};
use chrono::{DateTime, NaiveDate, TimeZone};
use std::collections::{HashMap, HashSet};

/// Decision produced for one running queue during a dispatch tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueTickPlan {
    pub stop_queue: bool,
    pub spawn_item: Option<DownloadId>,
}

/// Decides whether one running queue should start a single item or be removed
/// from the running set on this tick.
pub fn plan_queue_tick(
    queue: &QueueModel,
    active_ids: &HashSet<DownloadId>,
    unfinished_can_resume: &HashMap<DownloadId, bool>,
) -> QueueTickPlan {
    let current_in_q = queue
        .queue_items
        .iter()
        .filter(|id| active_ids.contains(id))
        .count();
    let limit = queue.max_concurrent.max(1) as usize;
    let mut remaining_unfinished = 0usize;
    let mut spawn_item = None;

    for &item_id in &queue.queue_items {
        if let Some(&can_resume) = unfinished_can_resume.get(&item_id) {
            remaining_unfinished += 1;
            if current_in_q < limit && can_resume {
                spawn_item = Some(item_id);
                break;
            }
        }
    }
    QueueTickPlan {
        stop_queue: queue.stop_queue_on_empty && remaining_unfinished == 0,
        spawn_item,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManualOverride {
    /// User manually stopped this queue while inside the scheduled window
    /// identified by `NaiveDate`. Suppresses auto-start for the rest of that window.
    StoppedInWindow(NaiveDate),
}

#[derive(Debug, Clone)]
struct QueueScheduleState {
    last_schedule: ScheduleTimes,
    next_start_ms: Option<i64>,
    next_stop_ms: Option<i64>,
    last_auto_started_window: Option<NaiveDate>,
    manual_override: Option<ManualOverride>,
}

/// Output of a single [`ScheduleEvaluator::evaluate`] pass.
#[derive(Debug, Default)]
pub struct EvaluationOutcome {
    pub events: Vec<QueueEvent>,
    pub queues_to_pause: Vec<i64>,
    pub next_boundary_ms: Option<i64>,
}

/// Pure, deterministic schedule state machine tracking running queues,
/// scheduled boundaries, and per-window manual overrides.
#[derive(Debug, Default)]
pub struct ScheduleEvaluator {
    running_queues: HashSet<i64>,
    states: HashMap<i64, QueueScheduleState>,
    pending_pause_queues: HashSet<i64>,
}

impl ScheduleEvaluator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn running_queues(&self) -> HashSet<i64> {
        self.running_queues.clone()
    }

    pub fn is_queue_running(&self, queue_id: i64) -> bool {
        self.running_queues.contains(&queue_id)
    }

    pub fn mark_queue_stopped_empty(&mut self, queue_id: i64) {
        self.running_queues.remove(&queue_id);
    }

    /// Manually starts `queue_id`. Clears any `StoppedInWindow` override so the
    /// user can resume within the current window, and ensures a future stop boundary
    /// is tracked without immediately halting a queue started outside its window.
    pub fn manual_start<Tz: TimeZone>(
        &mut self,
        queue_id: i64,
        queue: Option<&QueueModel>,
        now: &DateTime<Tz>,
    ) {
        self.running_queues.insert(queue_id);
        self.pending_pause_queues.remove(&queue_id);
        if let Some(state) = self.states.get_mut(&queue_id) {
            state.manual_override = None;
            if let Some(q) = queue {
                if q.scheduled_times.enabled_end_time
                    && !q.scheduled_times.days_of_week.is_empty()
                    && state.next_stop_ms.is_none()
                {
                    state.next_stop_ms = q.scheduled_times.next_stop_occurrence_ms(now).ok().flatten();
                }
            }
        }
    }

    /// Manually stops `queue_id`, enqueues its active downloads to be paused, and
    /// records a window-keyed override if currently inside a both-enabled window.
    pub fn manual_stop<Tz: TimeZone>(
        &mut self,
        queue_id: i64,
        queue: Option<&QueueModel>,
        now: &DateTime<Tz>,
    ) {
        self.running_queues.remove(&queue_id);
        self.pending_pause_queues.insert(queue_id);

        if let Some(q) = queue {
            let sched = &q.scheduled_times;
            if sched.enabled_start_time && sched.enabled_end_time {
                if let Some(win_date) = sched.current_window_start_date(now) {
                    let entry = self.states.entry(queue_id).or_insert_with(|| {
                        QueueScheduleState {
                            last_schedule: sched.clone(),
                            next_start_ms: sched.next_occurrence_ms(now, sched.start_time).ok(),
                            next_stop_ms: sched.next_stop_occurrence_ms(now).ok().flatten(),
                            last_auto_started_window: Some(win_date),
                            manual_override: None,
                        }
                    });
                    entry.manual_override = Some(ManualOverride::StoppedInWindow(win_date));
                    entry.last_auto_started_window = Some(win_date);
                }
            }
        }
    }

    /// Clears cached schedule tracking for `queue_id` if its schedule changed,
    /// forcing immediate re-initialization on the next `evaluate` call.
    pub fn on_schedule_changed(&mut self, queue_id: i64, current_schedule: Option<&ScheduleTimes>) {
        if let Some(state) = self.states.get(&queue_id) {
            if let Some(sched) = current_schedule {
                if state.last_schedule == *sched {
                    return;
                }
            }
        }
        self.states.remove(&queue_id);
    }

    /// Removes all tracking state for a deleted queue.
    pub fn on_queue_deleted(&mut self, queue_id: i64) {
        self.running_queues.remove(&queue_id);
        self.states.remove(&queue_id);
        self.pending_pause_queues.remove(&queue_id);
    }

    /// Evaluates all queues against `now`, updating running state, firing
    /// `QueueEvent`s, and returning the earliest upcoming boundary timestamp.
    pub fn evaluate<Tz: TimeZone>(
        &mut self,
        queues: &[QueueModel],
        now: &DateTime<Tz>,
    ) -> EvaluationOutcome {
        let mut outcome = EvaluationOutcome::default();
        let valid_ids: HashSet<i64> = queues.iter().map(|q| q.id).collect();
        self.running_queues.retain(|id| valid_ids.contains(id));
        self.states.retain(|id, _| valid_ids.contains(id));

        for qid in self.pending_pause_queues.drain() {
            if valid_ids.contains(&qid) {
                outcome.queues_to_pause.push(qid);
            }
        }

        let now_ms = now.timestamp_millis();

        for queue in queues {
            let qid = queue.id;
            let sched = &queue.scheduled_times;

            if sched.days_of_week.is_empty()
                || (!sched.enabled_start_time && !sched.enabled_end_time)
            {
                self.states.insert(
                    qid,
                    QueueScheduleState {
                        last_schedule: sched.clone(),
                        next_start_ms: None,
                        next_stop_ms: None,
                        last_auto_started_window: None,
                        manual_override: None,
                    },
                );
                continue;
            }

            let needs_init = match self.states.get(&qid) {
                Some(state) => state.last_schedule != *sched,
                None => true,
            };

            if needs_init {
                let next_start_ms = if sched.enabled_start_time {
                    sched.next_occurrence_ms(now, sched.start_time).ok()
                } else {
                    None
                };
                let next_stop_ms = if sched.enabled_end_time {
                    sched.next_stop_occurrence_ms(now).ok().flatten()
                } else {
                    None
                };

                let mut last_auto_started_window = None;
                // Constraint: start on launch / schedule-init ONLY when both start and end
                // are enabled and `now` is inside `is_within_window`.
                if sched.enabled_start_time && sched.enabled_end_time {
                    if let Some(win_date) = sched.current_window_start_date(now) {
                        last_auto_started_window = Some(win_date);
                        let was_active = !self.running_queues.insert(qid);
                        if !was_active {
                            outcome.events.push(QueueEvent::OnQueueStartTimeReached {
                                queue_id: qid,
                                was_active: false,
                            });
                        }
                    }
                }

                update_earliest(&mut outcome.next_boundary_ms, next_start_ms);
                update_earliest(&mut outcome.next_boundary_ms, next_stop_ms);

                self.states.insert(
                    qid,
                    QueueScheduleState {
                        last_schedule: sched.clone(),
                        next_start_ms,
                        next_stop_ms,
                        last_auto_started_window,
                        manual_override: None,
                    },
                );
                continue;
            }

            let state = self.states.get_mut(&qid).expect("state checked above");
            match (sched.enabled_start_time, sched.enabled_end_time) {
                (true, true) => {
                    let win_date = sched.current_window_start_date(now);
                    let stop_crossed = state.next_stop_ms.is_some_and(|t| now_ms >= t);
                    if stop_crossed {
                        state.next_stop_ms = sched.next_stop_occurrence_ms(now).ok().flatten();
                        if let Some(ManualOverride::StoppedInWindow(d)) = state.manual_override {
                            if Some(d) != win_date {
                                state.manual_override = None;
                            }
                        }
                        if win_date.is_none() {
                            let was_active = self.running_queues.remove(&qid);
                            if was_active && !outcome.queues_to_pause.contains(&qid) {
                                outcome.queues_to_pause.push(qid);
                            }
                            outcome.events.push(QueueEvent::QueueEndTimeReached {
                                queue_id: qid,
                                was_active,
                            });
                            // Advance start past `now` so waking from sleep after a missed
                            // window does not spuriously start the queue.
                            state.next_start_ms =
                                sched.next_occurrence_ms(now, sched.start_time).ok();
                            update_earliest(&mut outcome.next_boundary_ms, state.next_start_ms);
                            update_earliest(&mut outcome.next_boundary_ms, state.next_stop_ms);
                            continue;
                        }
                    }

                    if let Some(cur_win) = win_date {
                        if state.next_start_ms.is_some_and(|t| now_ms >= t) {
                            state.next_start_ms =
                                sched.next_occurrence_ms(now, sched.start_time).ok();
                        }
                        let suppressed = matches!(
                            state.manual_override,
                            Some(ManualOverride::StoppedInWindow(d)) if d == cur_win
                        );
                        if !suppressed && state.last_auto_started_window != Some(cur_win) {
                            state.manual_override = None;
                            state.last_auto_started_window = Some(cur_win);
                            let was_active = !self.running_queues.insert(qid);
                            outcome.events.push(QueueEvent::OnQueueStartTimeReached {
                                queue_id: qid,
                                was_active,
                            });
                        }
                    } else {
                        state.manual_override = None;
                        if state.next_start_ms.is_some_and(|t| now_ms >= t) {
                            state.next_start_ms =
                                sched.next_occurrence_ms(now, sched.start_time).ok();
                        }
                    }
                }
                (true, false) => {
                    if state.next_start_ms.is_some_and(|t| now_ms >= t) {
                        state.next_start_ms = sched.next_occurrence_ms(now, sched.start_time).ok();
                        let was_active = !self.running_queues.insert(qid);
                        outcome.events.push(QueueEvent::OnQueueStartTimeReached {
                            queue_id: qid,
                            was_active,
                        });
                    }
                }
                (false, true) => {
                    if state.next_stop_ms.is_some_and(|t| now_ms >= t) {
                        state.next_stop_ms = sched.next_stop_occurrence_ms(now).ok().flatten();
                        let was_active = self.running_queues.remove(&qid);
                        if was_active && !outcome.queues_to_pause.contains(&qid) {
                            outcome.queues_to_pause.push(qid);
                        }
                        outcome.events.push(QueueEvent::QueueEndTimeReached {
                            queue_id: qid,
                            was_active,
                        });
                    }
                }
                (false, false) => {}
            }

            update_earliest(&mut outcome.next_boundary_ms, state.next_start_ms);
            update_earliest(&mut outcome.next_boundary_ms, state.next_stop_ms);
        }

        outcome
    }
}

fn update_earliest(slot: &mut Option<i64>, candidate: Option<i64>) {
    if let Some(c) = candidate {
        *slot = Some(match *slot {
            Some(existing) => existing.min(c),
            None => c,
        });
    }
}
