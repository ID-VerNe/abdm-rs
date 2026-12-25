//! Background Tokio queue scheduler managing scheduled auto-start/auto-stop,
//! manual overrides, and per-queue download dispatch independently of the GUI loop.

mod evaluator;
#[cfg(test)]
mod tests;

pub use evaluator::{plan_queue_tick, EvaluationOutcome, QueueTickPlan, ScheduleEvaluator};

use crate::job::DownloadManagerEvent;
use crate::manager::DownloadManager;
use abdm_core::{DownloadId, DownloadJobStatus, QueueEvent, QueueManager};
use chrono::Local;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Maximum sleep between periodic schedule evaluations so OS sleep/hibernate
/// clock jumps cannot stall a pending start or stop boundary.
const MAX_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// Floor applied when a computed boundary is already due so the loop never busy-spins.
const MIN_SLEEP_FLOOR: Duration = Duration::from_millis(50);

/// Background service coordinating queue schedules, authoritative running-queue
/// state, and per-queue concurrency dispatch.
pub struct QueueScheduler {
    queue_manager: Arc<QueueManager>,
    evaluator: Mutex<ScheduleEvaluator>,
    event_tx: broadcast::Sender<QueueEvent>,
    wake: Arc<Notify>,
    cancel: CancellationToken,
    task_handle: Mutex<Option<JoinHandle<()>>>,
}

impl QueueScheduler {
    pub fn new(queue_manager: Arc<QueueManager>) -> Self {
        let (event_tx, _rx) = broadcast::channel(128);
        Self {
            queue_manager,
            evaluator: Mutex::new(ScheduleEvaluator::new()),
            event_tx,
            wake: Arc::new(Notify::new()),
            cancel: CancellationToken::new(),
            task_handle: Mutex::new(None),
        }
    }

    /// Starts the background Tokio scheduler task if it is not already running.
    pub(crate) fn start(self: &Arc<Self>, manager: Weak<DownloadManager>) {
        let mut handle_guard = self.task_handle.lock();
        if handle_guard.is_some() {
            return;
        }
        let scheduler = Arc::clone(self);
        let cancel = self.cancel.clone();
        let wake = Arc::clone(&self.wake);

        let handle = tokio::spawn(async move {
            let mut manager_events = manager
                .upgrade()
                .map(|m| m.subscribe_events());

            // Immediate initial evaluation at boot so queues currently inside an
            // active start+end window begin running right away.
            let mut next_sleep = scheduler.tick_once(&manager).await;

            loop {
                tokio::select! {
                    () = cancel.cancelled() => break,
                    () = wake.notified() => {
                        next_sleep = scheduler.tick_once(&manager).await;
                    }
                    () = tokio::time::sleep(next_sleep) => {
                        next_sleep = scheduler.tick_once(&manager).await;
                    }
                    ev = recv_manager_event(&mut manager_events) => {
                        match ev {
                            Some(
                                DownloadManagerEvent::JobAdded { .. }
                                | DownloadManagerEvent::JobCompleted { .. }
                                | DownloadManagerEvent::JobPaused { .. }
                                | DownloadManagerEvent::JobError { .. }
                                | DownloadManagerEvent::JobRemoved { .. }
                            ) => {
                                next_sleep = scheduler.tick_once(&manager).await;
                            }
                            Some(_) => {}
                            None => {
                                // Channel closed; manager is shutting down.
                                break;
                            }
                        }
                    }
                }
            }
            tracing::debug!("QueueScheduler background loop exited");
        });

        *handle_guard = Some(handle);
    }

    /// Cancels the background task and awaits its completion cleanly.
    pub(crate) async fn shutdown(&self) {
        self.cancel.cancel();
        self.wake.notify_waiters();
        let handle = self.task_handle.lock().take();
        if let Some(h) = handle {
            if let Err(e) = h.await {
                if !e.is_cancelled() {
                    tracing::warn!("QueueScheduler task exited with error: {e}");
                }
            }
        }
    }

    /// Manually starts `queue_id` and wakes the background dispatcher immediately.
    pub fn start_queue(&self, queue_id: i64) {
        let queue = self.queue_manager.get_queue(queue_id);
        let now = Local::now();
        self.evaluator
            .lock()
            .manual_start(queue_id, queue.as_ref(), &now);
        self.wake.notify_one();
    }

    /// Manually stops `queue_id`, suppresses auto-start for the remainder of the
    /// current schedule window, and wakes the scheduler to pause active downloads
    /// belonging to that queue.
    pub fn stop_queue(&self, queue_id: i64) {
        let queue = self.queue_manager.get_queue(queue_id);
        let now = Local::now();
        self.evaluator
            .lock()
            .manual_stop(queue_id, queue.as_ref(), &now);
        self.wake.notify_one();
    }

    /// Returns whether `queue_id` is currently in the authoritative running set.
    pub fn is_queue_running(&self, queue_id: i64) -> bool {
        self.evaluator.lock().is_queue_running(queue_id)
    }

    /// Returns a snapshot of all currently running queue IDs.
    pub fn running_queue_ids(&self) -> HashSet<i64> {
        self.evaluator.lock().running_queues()
    }

    /// Notifies the scheduler that a queue's settings or schedule were edited so
    /// it re-evaluates immediately without restarting the application.
    pub fn notify_schedule_changed(&self, queue_id: i64) {
        let current_sched = self
            .queue_manager
            .get_queue(queue_id)
            .map(|q| q.scheduled_times);
        self.evaluator
            .lock()
            .on_schedule_changed(queue_id, current_sched.as_ref());
        self.wake.notify_one();
    }

    /// Notifies the scheduler that a queue was deleted so its running and
    /// override state are cleaned up immediately.
    pub fn notify_queue_deleted(&self, queue_id: i64) {
        self.evaluator.lock().on_queue_deleted(queue_id);
        self.wake.notify_one();
    }

    /// Subscribes to [`QueueEvent`] notifications emitted by the scheduler.
    pub fn subscribe_events(&self) -> broadcast::Receiver<QueueEvent> {
        self.event_tx.subscribe()
    }

    /// Runs one evaluation + dispatch cycle and returns how long to sleep next.
    async fn tick_once(&self, manager_weak: &Weak<DownloadManager>) -> Duration {
        let Some(manager) = manager_weak.upgrade() else {
            return MAX_POLL_INTERVAL;
        };

        let queues = self.queue_manager.get_all();
        let now = Local::now();
        let outcome = self.evaluator.lock().evaluate(&queues, &now);

        for ev in outcome.events {
            let _ = self.event_tx.send(ev);
        }

        // Pause active downloads for any auto-stopped or manually-stopped queues.
        for qid in outcome.queues_to_pause {
            if let Some(q) = queues.iter().find(|q| q.id == qid) {
                manager.pause_queue_downloads(&q.queue_items).await;
            }
        }

        // Dispatch pending items for all currently running queues.
        self.dispatch_running_queues(&manager, &queues).await;

        let now_ms = Local::now().timestamp_millis();
        compute_sleep_duration(outcome.next_boundary_ms, now_ms)
    }

    async fn dispatch_running_queues(
        &self,
        manager: &DownloadManager,
        queues: &[abdm_core::QueueModel],
    ) {
        let running_ids = self.evaluator.lock().running_queues();
        if running_ids.is_empty() {
            return;
        }

        let statuses = manager.job_statuses();
        let mut active_ids: HashSet<DownloadId> = HashSet::new();
        let mut unfinished_can_resume: HashMap<DownloadId, bool> = HashMap::new();
        for (id, status) in statuses {
            if status == DownloadJobStatus::Finished {
                continue;
            }
            if status.is_active() {
                active_ids.insert(id);
            }
            unfinished_can_resume.insert(id, status.can_be_resumed());
        }

        for qid in running_ids {
            let Some(q) = queues.iter().find(|q| q.id == qid) else {
                self.evaluator.lock().mark_queue_stopped_empty(qid);
                continue;
            };

            // Dispatch up to `max_concurrent` resumable items in this queue.
            loop {
                let plan = plan_queue_tick(q, &active_ids, &unfinished_can_resume);
                if plan.stop_queue {
                    self.evaluator.lock().mark_queue_stopped_empty(qid);
                    let _ = self
                        .event_tx
                        .send(QueueEvent::OnQueueBecomesEmpty { queue_id: qid });
                    break;
                }
                let Some(item_id) = plan.spawn_item else {
                    break;
                };
                match manager.start(item_id).await {
                    Ok(()) => {
                        active_ids.insert(item_id);
                        unfinished_can_resume.insert(item_id, false);
                    }
                    Err(e) => {
                        tracing::warn!(
                            queue_id = qid,
                            download_id = item_id,
                            "QueueScheduler failed to start download: {e}"
                        );
                        // Avoid spinning on a broken item within the same tick.
                        unfinished_can_resume.insert(item_id, false);
                    }
                }
            }
        }
    }
}

impl Drop for QueueScheduler {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(h) = self.task_handle.lock().take() {
            h.abort();
        }
    }
}

async fn recv_manager_event(
    rx: &mut Option<broadcast::Receiver<DownloadManagerEvent>>,
) -> Option<DownloadManagerEvent> {
    let Some(receiver) = rx.as_mut() else {
        std::future::pending::<()>().await;
        return None;
    };
    loop {
        match receiver.recv().await {
            Ok(ev) => return Some(ev),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

fn compute_sleep_duration(next_boundary_ms: Option<i64>, now_ms: i64) -> Duration {
    match next_boundary_ms {
        Some(target_ms) => {
            let diff_ms = target_ms.saturating_sub(now_ms);
            if diff_ms <= 0 {
                MIN_SLEEP_FLOOR
            } else {
                Duration::from_millis(diff_ms as u64).min(MAX_POLL_INTERVAL)
            }
        }
        None => MAX_POLL_INTERVAL,
    }
}
