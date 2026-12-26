//! Background Tokio queue scheduler and execution coordinator owned by [`DownloadManager`].
//!
//! Mirrors upstream ABDownloadManager's `DownloadQueue.kt` (`setUpAutoStartJob`,
//! `setUpAutoStopJob`) while remaining resilient to minimized/tray-hidden GUI
//! frame throttling, system sleep/wake jumps, and local clock changes.

use crate::error::{EngineError, EngineResult};
use crate::job::DownloadManagerEvent;
use crate::manager::DownloadManager;
use abdm_core::{
    CoreError, DownloadId, DownloadJobStatus, DownloadStatus, QueueChange, QueueEvent, QueueModel,
    ScheduleTimes,
};
use abdm_win::keep_awake::KeepAwakeGuard;
use chrono::{Local, NaiveTime};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const DEFAULT_MAX_SLEEP_CHUNK: Duration = Duration::from_secs(30);
const DEFAULT_CLOCK_JUMP_THRESHOLD_MS: i64 = 5_000;
const DEFAULT_STALE_BOUNDARY_GRACE_MS: i64 = 60_000;

/// Wall-clock and local-schedule abstraction used by the background queue scheduler.
pub trait SchedulerClock: Send + Sync {
    /// Current wall-clock epoch time in milliseconds.
    fn now_ms(&self) -> i64;

    /// Next local occurrence of `target_time` strictly after now, in epoch milliseconds.
    fn next_occurrence_ms(
        &self,
        schedule: &ScheduleTimes,
        target_time: NaiveTime,
    ) -> abdm_core::Result<i64>;
}

/// Default production clock backed by `chrono::Local`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl SchedulerClock for SystemClock {
    fn now_ms(&self) -> i64 {
        Local::now().timestamp_millis()
    }

    fn next_occurrence_ms(
        &self,
        schedule: &ScheduleTimes,
        target_time: NaiveTime,
    ) -> abdm_core::Result<i64> {
        schedule.next_occurrence_ms(&Local::now(), target_time)
    }
}

/// Tuning parameters for the background queue scheduler owned by [`DownloadManager`].
#[derive(Clone)]
pub struct SchedulerConfig {
    pub clock: Arc<dyn SchedulerClock>,
    /// Maximum duration a timer sleeps before re-checking wall-clock drift.
    pub max_sleep_chunk: Duration,
    /// Absolute difference between wall-clock delta and monotonic elapsed time
    /// considered a clock jump (sleep/wake, DST transition, or manual clock change).
    pub clock_jump_threshold_ms: i64,
    /// Maximum overshoot past a scheduled boundary that still fires normally.
    /// Overshoots larger than this are treated as stale past boundaries and skipped.
    pub stale_boundary_grace_ms: i64,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            clock: Arc::new(SystemClock),
            max_sleep_chunk: DEFAULT_MAX_SLEEP_CHUNK,
            clock_jump_threshold_ms: DEFAULT_CLOCK_JUMP_THRESHOLD_MS,
            stale_boundary_grace_ms: DEFAULT_STALE_BOUNDARY_GRACE_MS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundaryKind {
    Start,
    Stop,
}

/// Decision computed for a running queue on a reconciliation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueTickPlan {
    pub stop_queue: bool,
    pub items_to_start: Vec<DownloadId>,
}

/// Pure planner deciding which queued downloads to start and whether an empty
/// queue should stop.
pub fn plan_queue_starts(
    queue: &QueueModel,
    active_ids: &HashSet<DownloadId>,
    unfinished_can_resume: &HashMap<DownloadId, bool>,
    skipped_ids: &HashSet<DownloadId>,
) -> QueueTickPlan {
    let current_in_q = queue
        .queue_items
        .iter()
        .filter(|id| active_ids.contains(id))
        .count();
    let limit = queue.max_concurrent.max(1) as usize;
    let mut remaining_unfinished = 0usize;
    let mut items_to_start = Vec::new();
    let mut slots_left = limit.saturating_sub(current_in_q);

    for &item_id in &queue.queue_items {
        if let Some(&can_resume) = unfinished_can_resume.get(&item_id) {
            remaining_unfinished += 1;
            if slots_left > 0 && can_resume && !skipped_ids.contains(&item_id) {
                items_to_start.push(item_id);
                slots_left -= 1;
            }
        }
    }

    QueueTickPlan {
        stop_queue: (queue.stop_queue_on_empty || queue.power_action.is_active())
            && remaining_unfinished == 0,
        items_to_start,
    }
}

/// Computes the next boundary timestamp in epoch millis.
///
/// For overnight windows (`enabled_start_time && enabled_end_time && start_time > end_time`),
/// an enabled day `d` starts at `(d, start_time)` and stops on `(d.next(), end_time)`,
/// matching [`ScheduleTimes::is_within_window`].
fn compute_next_boundary_ms(
    clock: &dyn SchedulerClock,
    schedule: &ScheduleTimes,
    kind: BoundaryKind,
) -> abdm_core::Result<i64> {
    match kind {
        BoundaryKind::Start => clock.next_occurrence_ms(schedule, schedule.start_time),
        BoundaryKind::Stop => {
            if schedule.enabled_start_time
                && schedule.enabled_end_time
                && schedule.start_time > schedule.end_time
            {
                let mut shifted = schedule.clone();
                shifted.days_of_week = schedule.days_of_week.iter().map(|d| d.next()).collect();
                clock.next_occurrence_ms(&shifted, schedule.end_time)
            } else {
                clock.next_occurrence_ms(schedule, schedule.end_time)
            }
        }
    }
}

enum SchedulerCommand {
    StartManual {
        queue_id: i64,
        reply: oneshot::Sender<EngineResult<()>>,
    },
    StopManual {
        queue_id: i64,
        reply: oneshot::Sender<EngineResult<()>>,
    },
    StartBoundaryFired {
        queue_id: i64,
    },
    StopBoundaryFired {
        queue_id: i64,
    },
    ReleaseKeepAwake {
        reply: oneshot::Sender<()>,
    },
}

struct QueueTimerHandles {
    schedule: ScheduleTimes,
    cancel: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
}

impl QueueTimerHandles {
    async fn stop(self) {
        self.cancel.cancel();
        for task in self.tasks {
            let _ = task.await;
        }
    }
}

struct SchedulerRuntime {
    cancel: CancellationToken,
    cmd_tx: mpsc::UnboundedSender<SchedulerCommand>,
    coordinator: JoinHandle<()>,
}

/// Owns running-queue state, queue lifecycle events, and background schedule timers.
pub(crate) struct QueueScheduler {
    config: SchedulerConfig,
    running_queues: Arc<RwLock<HashSet<i64>>>,
    skipped_items: Arc<RwLock<HashMap<i64, HashSet<DownloadId>>>>,
    queue_event_tx: broadcast::Sender<QueueEvent>,
    runtime: RwLock<Option<SchedulerRuntime>>,
    lifecycle_lock: AsyncMutex<()>,
}

impl QueueScheduler {
    pub(crate) fn new(config: SchedulerConfig) -> Self {
        let (queue_event_tx, _rx) = broadcast::channel(64);
        Self {
            config,
            running_queues: Arc::new(RwLock::new(HashSet::new())),
            skipped_items: Arc::new(RwLock::new(HashMap::new())),
            queue_event_tx,
            runtime: RwLock::new(None),
            lifecycle_lock: AsyncMutex::new(()),
        }
    }

    pub(crate) fn subscribe_events(&self) -> broadcast::Receiver<QueueEvent> {
        self.queue_event_tx.subscribe()
    }

    pub(crate) fn is_running(&self, queue_id: i64) -> bool {
        self.running_queues.read().contains(&queue_id)
    }

    pub(crate) fn running_queues(&self) -> HashSet<i64> {
        self.running_queues.read().clone()
    }

    /// Marks `download_id` as manually paused so its running queue does not immediately
    /// override the user's pause action.
    pub(crate) fn mark_item_skipped(&self, queue_id: i64, download_id: DownloadId) {
        if self.running_queues.read().contains(&queue_id) {
            self.skipped_items
                .write()
                .entry(queue_id)
                .or_default()
                .insert(download_id);
        }
    }

    /// Clears any manual-pause/error skip marker for `download_id`.
    pub(crate) fn clear_item_skipped(&self, download_id: DownloadId) {
        let mut skipped = self.skipped_items.write();
        for set in skipped.values_mut() {
            set.remove(&download_id);
        }
    }

    /// Starts (or restarts) the background coordinator and arms timers for all persisted queues.
    pub(crate) async fn start(&self, manager_weak: Weak<DownloadManager>) {
        let _guard = self.lifecycle_lock.lock().await;
        self.stop_runtime_inner().await;

        let Some(manager) = manager_weak.upgrade() else {
            return;
        };

        let cancel = CancellationToken::new();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let queue_changes_rx = manager.queue_manager().subscribe_changes();
        let manager_events_rx = manager.subscribe_events();

        let state = CoordinatorState {
            manager: manager_weak,
            config: self.config.clone(),
            running_queues: Arc::clone(&self.running_queues),
            skipped_items: Arc::clone(&self.skipped_items),
            queue_event_tx: self.queue_event_tx.clone(),
            cmd_tx: cmd_tx.clone(),
            cancel: cancel.clone(),
            timers: HashMap::new(),
            keep_awake: None,
        };

        let (ready_tx, ready_rx) = oneshot::channel();
        let coordinator = tokio::spawn(run_coordinator(
            state,
            cmd_rx,
            queue_changes_rx,
            manager_events_rx,
            ready_tx,
        ));
        let _ = ready_rx.await;

        *self.runtime.write() = Some(SchedulerRuntime {
            cancel,
            cmd_tx,
            coordinator,
        });
    }

    /// Manually starts a queue and begins dispatching its queued items up to `max_concurrent`.
    pub(crate) async fn start_queue(
        &self,
        manager: &DownloadManager,
        queue_id: i64,
    ) -> EngineResult<()> {
        let cmd_tx = self.runtime.read().as_ref().map(|rt| rt.cmd_tx.clone());
        if let Some(tx) = cmd_tx {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .send(SchedulerCommand::StartManual {
                    queue_id,
                    reply: reply_tx,
                })
                .is_ok()
            {
                if let Ok(res) = reply_rx.await {
                    return res;
                }
            }
        }
        // Fallback when called before `boot()` starts the coordinator.
        start_queue_direct(
            manager,
            &self.running_queues,
            &self.skipped_items,
            &self.queue_event_tx,
            queue_id,
        )
        .await
    }

    /// Manually stops a queue and pauses active downloads belonging to that queue.
    pub(crate) async fn stop_queue(
        &self,
        manager: &DownloadManager,
        queue_id: i64,
    ) -> EngineResult<()> {
        let cmd_tx = self.runtime.read().as_ref().map(|rt| rt.cmd_tx.clone());
        if let Some(tx) = cmd_tx {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .send(SchedulerCommand::StopManual {
                    queue_id,
                    reply: reply_tx,
                })
                .is_ok()
            {
                if let Ok(res) = reply_rx.await {
                    return res;
                }
            }
        }
        stop_queue_direct(manager, &self.running_queues, &self.skipped_items, queue_id).await
    }

    /// Explicitly releases the scheduler's sleep-inhibition guard (if held)
    /// without stopping scheduled timers.
    pub(crate) async fn release_keep_awake(&self) {
        let cmd_tx = self.runtime.read().as_ref().map(|rt| rt.cmd_tx.clone());
        if let Some(tx) = cmd_tx {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .send(SchedulerCommand::ReleaseKeepAwake { reply: reply_tx })
                .is_ok()
            {
                let _ = reply_rx.await;
            }
        }
    }

    /// Cancels and awaits all scheduler tasks cleanly, clearing running-queue state.
    pub(crate) async fn shutdown(&self) {
        let _guard = self.lifecycle_lock.lock().await;
        self.stop_runtime_inner().await;
        self.running_queues.write().clear();
        self.skipped_items.write().clear();
    }

    /// Non-blocking abort used by `Drop` if `shutdown()` was not awaited.
    pub(crate) fn abort_sync(&self) {
        if let Some(rt) = self.runtime.write().take() {
            rt.cancel.cancel();
            rt.coordinator.abort();
        }
        self.running_queues.write().clear();
        self.skipped_items.write().clear();
    }

    async fn stop_runtime_inner(&self) {
        let rt = self.runtime.write().take();
        if let Some(rt) = rt {
            rt.cancel.cancel();
            let _ = rt.coordinator.await;
        }
    }
}

struct CoordinatorState {
    manager: Weak<DownloadManager>,
    config: SchedulerConfig,
    running_queues: Arc<RwLock<HashSet<i64>>>,
    skipped_items: Arc<RwLock<HashMap<i64, HashSet<DownloadId>>>>,
    queue_event_tx: broadcast::Sender<QueueEvent>,
    cmd_tx: mpsc::UnboundedSender<SchedulerCommand>,
    cancel: CancellationToken,
    timers: HashMap<i64, QueueTimerHandles>,
    keep_awake: Option<KeepAwakeGuard>,
}

impl CoordinatorState {
    async fn arm_all_queues(&mut self, manager: &DownloadManager) {
        let old = std::mem::take(&mut self.timers);
        for (_, handles) in old {
            handles.stop().await;
        }
        for queue in manager.queue_manager().get_all() {
            self.arm_queue(&queue).await;
        }
        // Drop any running queue IDs that no longer exist.
        let existing: HashSet<i64> = manager
            .queue_manager()
            .get_all()
            .into_iter()
            .map(|q| q.id)
            .collect();
        self.running_queues
            .write()
            .retain(|id| existing.contains(id));
        self.skipped_items
            .write()
            .retain(|id, _| existing.contains(id));
    }

    async fn arm_queue(&mut self, queue: &QueueModel) {
        if let Some(existing) = self.timers.get(&queue.id) {
            if existing.schedule == queue.scheduled_times {
                return;
            }
        }
        if let Some(old) = self.timers.remove(&queue.id) {
            old.stop().await;
        }
        let sched = &queue.scheduled_times;
        if !sched.enabled_start_time && !sched.enabled_end_time {
            return;
        }
        if let Err(e) = sched.validate() {
            tracing::warn!(
                queue_id = queue.id,
                queue_name = %queue.name,
                "Skipping invalid schedule: {e}"
            );
            return;
        }

        let child_cancel = self.cancel.child_token();
        let mut tasks = Vec::new();
        if sched.enabled_start_time {
            tasks.push(tokio::spawn(run_boundary_timer(
                queue.id,
                BoundaryKind::Start,
                sched.clone(),
                self.config.clone(),
                child_cancel.clone(),
                self.cmd_tx.clone(),
            )));
        }
        if sched.enabled_end_time {
            tasks.push(tokio::spawn(run_boundary_timer(
                queue.id,
                BoundaryKind::Stop,
                sched.clone(),
                self.config.clone(),
                child_cancel.clone(),
                self.cmd_tx.clone(),
            )));
        }
        self.timers.insert(
            queue.id,
            QueueTimerHandles {
                schedule: sched.clone(),
                cancel: child_cancel,
                tasks,
            },
        );
    }

    async fn remove_queue(&mut self, queue_id: i64) {
        if let Some(old) = self.timers.remove(&queue_id) {
            old.stop().await;
        }
        self.running_queues.write().remove(&queue_id);
        self.skipped_items.write().remove(&queue_id);
    }

    async fn reconcile_running_queues(&mut self, manager: &DownloadManager) {
        let running: Vec<i64> = self.running_queues.read().iter().copied().collect();
        for queue_id in running {
            reconcile_single_queue(
                manager,
                &self.running_queues,
                &self.skipped_items,
                &self.queue_event_tx,
                queue_id,
            )
            .await;
        }
        self.sync_keep_awake(manager);
    }

    fn sync_keep_awake(&mut self, manager: &DownloadManager) {
        let should_hold = !self.running_queues.read().is_empty() && manager.get_active_count() > 0;
        if should_hold && self.keep_awake.is_none() {
            self.keep_awake = KeepAwakeGuard::new()
                .map_err(|e| tracing::debug!("Scheduler keep-awake guard unavailable: {e}"))
                .ok();
        } else if !should_hold {
            if let Some(guard) = self.keep_awake.take() {
                guard.release();
            }
        }
    }

    async fn cleanup(mut self) {
        let old = std::mem::take(&mut self.timers);
        for (_, handles) in old {
            handles.stop().await;
        }
        if let Some(guard) = self.keep_awake.take() {
            guard.release();
        }
    }
}

async fn run_coordinator(
    mut state: CoordinatorState,
    mut cmd_rx: mpsc::UnboundedReceiver<SchedulerCommand>,
    mut queue_changes_rx: broadcast::Receiver<QueueChange>,
    mut manager_events_rx: broadcast::Receiver<DownloadManagerEvent>,
    ready_tx: oneshot::Sender<()>,
) {
    if let Some(manager) = state.manager.upgrade() {
        state.arm_all_queues(&manager).await;
        let _ = ready_tx.send(());
    } else {
        let _ = ready_tx.send(());
        return;
    }

    loop {
        tokio::select! {
            biased;
            _ = state.cancel.cancelled() => break,
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                let Some(manager) = state.manager.upgrade() else { break };
                handle_command(&mut state, &manager, cmd).await;
            }
            change = queue_changes_rx.recv() => {
                let Some(manager) = state.manager.upgrade() else { break };
                match change {
                    Ok(QueueChange::Reloaded) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        state.arm_all_queues(&manager).await;
                        state.reconcile_running_queues(&manager).await;
                    }
                    Ok(QueueChange::Added { queue_id }) | Ok(QueueChange::Updated { queue_id }) => {
                        if let Some(queue) = manager.queue_manager().get_queue(queue_id) {
                            state.arm_queue(&queue).await;
                            if state.running_queues.read().contains(&queue_id) {
                                reconcile_single_queue(
                                    &manager,
                                    &state.running_queues,
                                    &state.skipped_items,
                                    &state.queue_event_tx,
                                    queue_id,
                                ).await;
                            }
                        } else {
                            state.remove_queue(queue_id).await;
                        }
                        state.sync_keep_awake(&manager);
                    }
                    Ok(QueueChange::Deleted { queue_id }) => {
                        state.remove_queue(queue_id).await;
                        state.sync_keep_awake(&manager);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            ev = manager_events_rx.recv() => {
                let Some(manager) = state.manager.upgrade() else { break };
                match ev {
                    Ok(DownloadManagerEvent::JobCompleted { .. })
                    | Ok(DownloadManagerEvent::JobRemoved { .. })
                    | Ok(DownloadManagerEvent::JobAdded { .. }) => {
                        state.reconcile_running_queues(&manager).await;
                    }
                    Ok(DownloadManagerEvent::JobError { item, .. }) => {
                        if let Some(qid) = manager.queue_manager().find_item_in_queue(item.id()) {
                            if state.running_queues.read().contains(&qid) {
                                state
                                    .skipped_items
                                    .write()
                                    .entry(qid)
                                    .or_default()
                                    .insert(item.id());
                            }
                        }
                        state.reconcile_running_queues(&manager).await;
                    }
                    Ok(DownloadManagerEvent::JobStarted { .. })
                    | Ok(DownloadManagerEvent::JobStarting { .. })
                    | Ok(DownloadManagerEvent::JobPaused { .. }) => {
                        state.sync_keep_awake(&manager);
                    }
                    Ok(DownloadManagerEvent::JobChanged { .. })
                    | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    state.cleanup().await;
}

async fn handle_command(
    state: &mut CoordinatorState,
    manager: &DownloadManager,
    cmd: SchedulerCommand,
) {
    match cmd {
        SchedulerCommand::StartManual { queue_id, reply } => {
            let res = start_queue_direct(
                manager,
                &state.running_queues,
                &state.skipped_items,
                &state.queue_event_tx,
                queue_id,
            )
            .await;
            state.sync_keep_awake(manager);
            let _ = reply.send(res);
        }
        SchedulerCommand::StopManual { queue_id, reply } => {
            let res = stop_queue_direct(
                manager,
                &state.running_queues,
                &state.skipped_items,
                queue_id,
            )
            .await;
            state.sync_keep_awake(manager);
            let _ = reply.send(res);
        }
        SchedulerCommand::StartBoundaryFired { queue_id } => {
            if manager.queue_manager().get_queue(queue_id).is_none() {
                state.remove_queue(queue_id).await;
                return;
            }
            let was_active = !state.running_queues.write().insert(queue_id);
            state.skipped_items.write().remove(&queue_id);
            tracing::info!(queue_id, was_active, "Scheduled queue start time reached");
            let _ = state
                .queue_event_tx
                .send(QueueEvent::OnQueueStartTimeReached {
                    queue_id,
                    was_active,
                });
            reconcile_single_queue(
                manager,
                &state.running_queues,
                &state.skipped_items,
                &state.queue_event_tx,
                queue_id,
            )
            .await;
            state.sync_keep_awake(manager);
        }
        SchedulerCommand::StopBoundaryFired { queue_id } => {
            let was_active = state.running_queues.write().remove(&queue_id);
            state.skipped_items.write().remove(&queue_id);
            tracing::info!(queue_id, was_active, "Scheduled queue end time reached");
            let _ = state.queue_event_tx.send(QueueEvent::QueueEndTimeReached {
                queue_id,
                was_active,
            });
            pause_queue_items(manager, queue_id).await;
            state.sync_keep_awake(manager);
        }
        SchedulerCommand::ReleaseKeepAwake { reply } => {
            if let Some(guard) = state.keep_awake.take() {
                guard.release();
            }
            let _ = reply.send(());
        }
    }
}

async fn start_queue_direct(
    manager: &DownloadManager,
    running_queues: &RwLock<HashSet<i64>>,
    skipped_items: &RwLock<HashMap<i64, HashSet<DownloadId>>>,
    queue_event_tx: &broadcast::Sender<QueueEvent>,
    queue_id: i64,
) -> EngineResult<()> {
    if manager.queue_manager().get_queue(queue_id).is_none() {
        return Err(EngineError::Core(CoreError::NotFound(format!(
            "queue {queue_id}"
        ))));
    }
    running_queues.write().insert(queue_id);
    skipped_items.write().remove(&queue_id);
    reconcile_single_queue(
        manager,
        running_queues,
        skipped_items,
        queue_event_tx,
        queue_id,
    )
    .await;
    Ok(())
}

async fn stop_queue_direct(
    manager: &DownloadManager,
    running_queues: &RwLock<HashSet<i64>>,
    skipped_items: &RwLock<HashMap<i64, HashSet<DownloadId>>>,
    queue_id: i64,
) -> EngineResult<()> {
    running_queues.write().remove(&queue_id);
    skipped_items.write().remove(&queue_id);
    pause_queue_items(manager, queue_id).await;
    Ok(())
}

async fn pause_queue_items(manager: &DownloadManager, queue_id: i64) {
    let Some(queue) = manager.queue_manager().get_queue(queue_id) else {
        return;
    };
    let mut waiting_in_queue = Vec::new();
    let mut active_in_queue = Vec::new();
    for id in queue.queue_items {
        if manager.is_waiting(id) {
            waiting_in_queue.push(id);
        } else if manager.get_job_status(id).is_some_and(|s| s.is_active()) {
            active_in_queue.push(id);
        }
    }

    futures_util::future::join_all(waiting_in_queue.into_iter().map(|id| async move {
        if let Err(e) = manager.pause_internal(id, false).await {
            tracing::warn!(
                queue_id,
                download_id = id,
                "Failed to pause waiting download on queue stop: {e}"
            );
        }
    }))
    .await;

    futures_util::future::join_all(active_in_queue.into_iter().map(|id| async move {
        if let Err(e) = manager.pause_internal(id, false).await {
            tracing::warn!(
                queue_id,
                download_id = id,
                "Failed to pause queued download on queue stop: {e}"
            );
        }
    }))
    .await;
}

async fn reconcile_single_queue(
    manager: &DownloadManager,
    running_queues: &RwLock<HashSet<i64>>,
    skipped_items: &RwLock<HashMap<i64, HashSet<DownloadId>>>,
    queue_event_tx: &broadcast::Sender<QueueEvent>,
    queue_id: i64,
) {
    let Some(queue) = manager.queue_manager().get_queue(queue_id) else {
        running_queues.write().remove(&queue_id);
        skipped_items.write().remove(&queue_id);
        return;
    };

    let mut active_ids = HashSet::new();
    let mut unfinished_can_resume = HashMap::new();
    for &item_id in &queue.queue_items {
        if let Some(job) = manager.get_job(item_id) {
            let status = job.status();
            let finished = status == DownloadJobStatus::Finished
                || job.download_item().status() == DownloadStatus::Completed;
            if !finished {
                let is_waiting = manager.is_waiting(item_id);
                if status.is_active() || is_waiting {
                    active_ids.insert(item_id);
                }
                unfinished_can_resume.insert(item_id, status.can_be_resumed() && !is_waiting);
            }
        }
    }

    let skipped = skipped_items
        .read()
        .get(&queue_id)
        .cloned()
        .unwrap_or_default();
    let plan = plan_queue_starts(&queue, &active_ids, &unfinished_can_resume, &skipped);

    if plan.stop_queue {
        let was_running = running_queues.write().remove(&queue_id);
        skipped_items.write().remove(&queue_id);
        if was_running {
            tracing::info!(queue_id, "Running queue became empty; stopping queue");
            let _ = queue_event_tx.send(QueueEvent::OnQueueBecomesEmpty { queue_id });
        }
        return;
    }

    for item_id in plan.items_to_start {
        if !running_queues.read().contains(&queue_id) {
            break;
        }
        if let Err(e) = manager.resume(item_id).await {
            tracing::warn!(
                queue_id,
                download_id = item_id,
                "Failed to start queued download: {e}"
            );
            skipped_items
                .write()
                .entry(queue_id)
                .or_default()
                .insert(item_id);
        }
    }
}

async fn run_boundary_timer(
    queue_id: i64,
    kind: BoundaryKind,
    schedule: ScheduleTimes,
    config: SchedulerConfig,
    cancel: CancellationToken,
    cmd_tx: mpsc::UnboundedSender<SchedulerCommand>,
) {
    let mut target_ms = match compute_next_boundary_ms(config.clock.as_ref(), &schedule, kind) {
        Ok(ms) => ms,
        Err(e) => {
            tracing::warn!(
                queue_id,
                ?kind,
                "Cannot compute next scheduled boundary: {e}"
            );
            return;
        }
    };

    loop {
        if cancel.is_cancelled() {
            return;
        }

        let before_wall_ms = config.clock.now_ms();
        let remaining_ms = target_ms - before_wall_ms;

        if remaining_ms <= 0 {
            let overshoot_ms = -remaining_ms;
            if overshoot_ms <= config.stale_boundary_grace_ms {
                let cmd = match kind {
                    BoundaryKind::Start => SchedulerCommand::StartBoundaryFired { queue_id },
                    BoundaryKind::Stop => SchedulerCommand::StopBoundaryFired { queue_id },
                };
                if cmd_tx.send(cmd).is_err() {
                    return;
                }
            } else {
                tracing::info!(
                    queue_id,
                    ?kind,
                    overshoot_ms,
                    "Skipping stale scheduled boundary after wall-clock jump"
                );
            }

            match compute_next_boundary_ms(config.clock.as_ref(), &schedule, kind) {
                Ok(next_ms) if next_ms > target_ms => target_ms = next_ms,
                Ok(_) => {
                    tokio::select! {
                        _ = cancel.cancelled() => return,
                        _ = tokio::time::sleep(config.max_sleep_chunk) => {}
                    }
                }
                Err(e) => {
                    tracing::warn!(queue_id, ?kind, "Failed to recompute next boundary: {e}");
                    return;
                }
            }
            continue;
        }

        let before_mono = tokio::time::Instant::now();
        let chunk = Duration::from_millis(remaining_ms as u64).min(config.max_sleep_chunk);

        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(chunk) => {}
        }

        let after_wall_ms = config.clock.now_ms();
        let elapsed_mono_ms = before_mono.elapsed().as_millis() as i64;
        let wall_delta_ms = after_wall_ms - before_wall_ms;
        let drift_ms = (wall_delta_ms - elapsed_mono_ms).abs();

        if drift_ms > config.clock_jump_threshold_ms && after_wall_ms < target_ms {
            tracing::info!(
                queue_id,
                ?kind,
                drift_ms,
                "Detected wall-clock drift; recalculating next scheduled boundary"
            );
            match compute_next_boundary_ms(config.clock.as_ref(), &schedule, kind) {
                Ok(recalculated) => target_ms = recalculated,
                Err(e) => {
                    tracing::warn!(
                        queue_id,
                        ?kind,
                        "Failed to recalculate boundary after clock drift: {e}"
                    );
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::DayOfWeek;
    use chrono::{DateTime, FixedOffset, TimeZone};

    fn make_queue(id: i64, items: Vec<DownloadId>, max_concurrent: u32) -> QueueModel {
        let mut q = QueueModel::new(id, "TestQueue");
        q.queue_items = items;
        q.max_concurrent = max_concurrent;
        q.stop_queue_on_empty = true;
        q
    }

    struct FixedClock(DateTime<FixedOffset>);

    impl SchedulerClock for FixedClock {
        fn now_ms(&self) -> i64 {
            self.0.timestamp_millis()
        }
        fn next_occurrence_ms(
            &self,
            schedule: &ScheduleTimes,
            target_time: NaiveTime,
        ) -> abdm_core::Result<i64> {
            schedule.next_occurrence_ms(&self.0, target_time)
        }
    }

    #[test]
    fn plan_queue_starts_fills_up_to_max_concurrent_and_respects_skips() {
        let q = make_queue(1, vec![1, 2, 3, 4], 2);
        let active = HashSet::from([1]);
        let unfinished = HashMap::from([(1, false), (2, true), (3, true), (4, true)]);
        let skipped = HashSet::from([2]);

        let plan = plan_queue_starts(&q, &active, &unfinished, &skipped);
        assert_eq!(plan.items_to_start, vec![3]);
        assert!(!plan.stop_queue);

        // Zero max_concurrent clamps to 1.
        let q_zero = make_queue(1, vec![1, 2], 0);
        let plan_zero = plan_queue_starts(&q_zero, &active, &unfinished, &HashSet::new());
        assert!(plan_zero.items_to_start.is_empty());

        // Active items outside this queue do not consume its slots.
        let other_active = HashSet::from([99]);
        let plan_other = plan_queue_starts(&q, &other_active, &unfinished, &HashSet::new());
        assert_eq!(plan_other.items_to_start, vec![2, 3]);
    }

    #[test]
    fn plan_queue_starts_stops_empty_queue_only_when_flag_enabled() {
        let q = make_queue(1, vec![1, 2], 2);
        let plan = plan_queue_starts(&q, &HashSet::new(), &HashMap::new(), &HashSet::new());
        assert!(plan.stop_queue);
        assert!(plan.items_to_start.is_empty());

        let mut keep = q;
        keep.stop_queue_on_empty = false;
        let plan_keep = plan_queue_starts(&keep, &HashSet::new(), &HashMap::new(), &HashSet::new());
        assert!(!plan_keep.stop_queue);

        let mut with_power = keep;
        with_power.power_action = abdm_core::PowerAction::Shutdown;
        let plan_power = plan_queue_starts(
            &with_power,
            &HashSet::new(),
            &HashMap::new(),
            &HashSet::new(),
        );
        assert!(plan_power.stop_queue);
    }

    #[test]
    fn compute_next_boundary_ms_shifts_stop_day_for_overnight_windows() {
        let tz = FixedOffset::east_opt(0).unwrap();
        // Monday 2026-01-05 22:55 UTC
        let clock = FixedClock(tz.with_ymd_and_hms(2026, 1, 5, 22, 55, 0).unwrap());
        let sched = ScheduleTimes {
            days_of_week: [DayOfWeek::Monday].into_iter().collect(),
            start_time: NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
            end_time: NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
            enabled_start_time: true,
            enabled_end_time: true,
        };

        let start_ms = compute_next_boundary_ms(&clock, &sched, BoundaryKind::Start).unwrap();
        assert_eq!(
            start_ms,
            tz.with_ymd_and_hms(2026, 1, 5, 23, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        let stop_ms = compute_next_boundary_ms(&clock, &sched, BoundaryKind::Stop).unwrap();
        assert_eq!(
            stop_ms,
            tz.with_ymd_and_hms(2026, 1, 6, 2, 0, 0)
                .unwrap()
                .timestamp_millis(),
            "overnight stop for Monday 23:00-02:00 must land on Tuesday 02:00"
        );
    }
}
