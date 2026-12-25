//! Download progress monitoring, smoothed speed calculation, ETA, and UI state snapshots.
//!
//! Mirrors Kotlin `downloader/monitor/**` (`DownloadMonitor.kt`,
//! `ProcessingDownloadItemState.kt`, `CompletedDownloadItemState.kt`, `UiPart.kt`).

use abdm_core::{
    DownloadId, DownloadItem, DownloadJobStatus, DownloadStatus, MediaSegment, PartDownloadStatus,
    RangedPart, LENGTH_UNKNOWN,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// UI representation of a single download part/segment for segmented progress bars.
#[derive(Debug, Clone, PartialEq)]
pub struct UiPart {
    pub id: i64,
    pub status: PartDownloadStatus,
    pub from: i64,
    pub to: Option<i64>,
    pub current: i64,
    pub how_much_proceed: i64,
    pub percent: Option<u8>,
    pub length: Option<i64>,
    /// Normalized fraction of the whole download represented by this part (`0.0..=1.0`).
    pub part_space: f32,
}

impl UiPart {
    pub fn from_ranged(part: &RangedPart, status: PartDownloadStatus, total_length: i64) -> Self {
        let length = part.part_length();
        let part_space = match length {
            Some(l) if total_length > 0 && l > 0 => (l as f64 / total_length as f64) as f32,
            _ => 0.0,
        };
        Self {
            id: part.get_id(),
            status,
            from: part.from,
            to: part.to,
            current: part.current,
            how_much_proceed: part.how_much_proceed(),
            percent: part.percent(),
            length,
            part_space,
        }
    }

    pub fn from_segment(
        seg: &MediaSegment,
        status: PartDownloadStatus,
        total_segments: usize,
    ) -> Self {
        let part_space = if total_segments == 0 {
            0.0
        } else {
            1.0 / total_segments as f32
        };
        let how_much_proceed = if seg.is_completed {
            seg.length.unwrap_or(seg.current)
        } else {
            seg.current
        };
        let percent = if seg.is_completed {
            Some(100)
        } else {
            seg.percent()
        };
        Self {
            id: seg.segment_index,
            status,
            from: seg.segment_index,
            to: Some(seg.segment_index),
            current: how_much_proceed,
            how_much_proceed,
            percent,
            length: seg.length,
            part_space,
        }
    }
}

/// Snapshot of an active / non-completed download item.
#[derive(Debug, Clone)]
pub struct ProcessingDownloadItemState {
    pub id: DownloadId,
    pub folder: String,
    pub name: String,
    pub download_link: String,
    pub content_length: i64,
    pub save_location: String,
    pub date_added: i64,
    pub start_time: Option<i64>,
    pub complete_time: Option<i64>,
    pub status: DownloadJobStatus,
    pub download_status: DownloadStatus,
    pub speed: u64,
    pub average_speed: u64,
    pub support_resume: Option<bool>,
    pub parts: Vec<UiPart>,
    pub progress: i64,
    pub percent: Option<u8>,
    /// Estimated remaining time in seconds, if determinable.
    pub remaining_time: Option<u64>,
    pub is_waiting: bool,
    pub is_hls: bool,
    pub duration: Option<f64>,
    pub total_segments: usize,
    pub completed_segments: usize,
}

impl ProcessingDownloadItemState {
    pub fn can_be_paused(&self) -> bool {
        self.is_waiting || self.status.is_active()
    }

    pub fn can_be_resumed(&self) -> bool {
        self.status.can_be_resumed() && !self.is_waiting
    }
}

/// Snapshot of a completed download item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedDownloadItemState {
    pub id: DownloadId,
    pub folder: String,
    pub name: String,
    pub download_link: String,
    pub content_length: i64,
    pub save_location: String,
    pub date_added: i64,
    pub start_time: Option<i64>,
    pub complete_time: Option<i64>,
}

impl CompletedDownloadItemState {
    pub fn from_download_item(item: &DownloadItem) -> Self {
        Self {
            id: item.id(),
            folder: item.folder().to_string(),
            name: item.name().to_string(),
            download_link: item.link().to_string(),
            content_length: item.content_length(),
            save_location: item.file_path().to_string_lossy().into_owned(),
            date_added: item.date_added(),
            start_time: item.start_time(),
            complete_time: item.complete_time(),
        }
    }
}

/// Combined snapshot published by [`DownloadMonitor`].
#[derive(Debug, Clone, Default)]
pub struct MonitorSnapshot {
    pub active: Vec<ProcessingDownloadItemState>,
    pub completed: Vec<CompletedDownloadItemState>,
    pub total_speed: u64,
    pub active_count: usize,
}

/// Raw progress snapshot returned by a job to the monitor.
#[derive(Debug, Clone)]
pub struct JobProgressSnapshot {
    pub item: DownloadItem,
    pub status: DownloadJobStatus,
    pub downloaded_bytes: i64,
    pub support_resume: Option<bool>,
    pub parts: Vec<UiPart>,
    pub is_hls: bool,
    pub duration: Option<f64>,
    pub total_segments: usize,
    pub completed_segments: usize,
}

const SPEED_HISTORY_WINDOW: usize = 5;

/// Tracks instantaneous and moving-average speeds for each download ID.
pub struct SpeedTracker {
    last_bytes: HashMap<DownloadId, (i64, Instant)>,
    history: HashMap<DownloadId, VecDeque<u64>>,
    window_size: usize,
}

impl Default for SpeedTracker {
    fn default() -> Self {
        Self::new(SPEED_HISTORY_WINDOW)
    }
}

impl SpeedTracker {
    pub fn new(window_size: usize) -> Self {
        Self {
            last_bytes: HashMap::new(),
            history: HashMap::new(),
            window_size: window_size.max(1),
        }
    }

    /// Record a new byte counter for `id` at timestamp `now`.
    /// Returns `(instantaneous_bps, moving_average_bps)`.
    pub fn record(&mut self, id: DownloadId, downloaded_bytes: i64, now: Instant) -> (u64, u64) {
        let instant_speed = match self.last_bytes.insert(id, (downloaded_bytes, now)) {
            Some((prev_bytes, prev_time)) => {
                let elapsed = now.saturating_duration_since(prev_time).as_secs_f64();
                if elapsed <= 0.0 {
                    0
                } else if downloaded_bytes < prev_bytes {
                    // Download was restarted/reset.
                    (downloaded_bytes.max(0) as f64 / elapsed) as u64
                } else {
                    ((downloaded_bytes - prev_bytes) as f64 / elapsed) as u64
                }
            }
            None => 0,
        };

        let hist = self.history.entry(id).or_default();
        hist.push_back(instant_speed);
        while hist.len() > self.window_size {
            hist.pop_front();
        }
        let sum: u128 = hist.iter().map(|&v| v as u128).sum();
        let avg = (sum / hist.len() as u128) as u64;
        (instant_speed, avg)
    }

    pub fn remove(&mut self, id: DownloadId) {
        self.last_bytes.remove(&id);
        self.history.remove(&id);
    }

    pub fn retain_ids(&mut self, keep: &std::collections::HashSet<DownloadId>) {
        self.last_bytes.retain(|id, _| keep.contains(id));
        self.history.retain(|id, _| keep.contains(id));
    }
}

/// Computes ETA in seconds given remaining bytes and speed in bytes/sec.
pub fn compute_eta_seconds(content_length: i64, progress: i64, speed_bps: u64) -> Option<u64> {
    if content_length <= 0 || speed_bps == 0 {
        return None;
    }
    let remaining = (content_length - progress).max(0) as u64;
    Some(remaining / speed_bps)
}

/// Computes integer percentage `0..=100`.
pub fn compute_percent(progress: i64, total: i64) -> Option<u8> {
    if total == LENGTH_UNKNOWN || total <= 0 {
        return None;
    }
    let pct = ((progress.max(0) as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
    Some(pct as u8)
}

/// Builds a [`ProcessingDownloadItemState`] from a [`JobProgressSnapshot`].
pub fn build_processing_state(
    snap: JobProgressSnapshot,
    speed: u64,
    average_speed: u64,
    effective_speed_for_eta: u64,
    is_waiting: bool,
) -> ProcessingDownloadItemState {
    let content_length = snap.item.content_length();
    let progress = snap.downloaded_bytes.max(0);
    let percent = if snap.is_hls && (content_length == LENGTH_UNKNOWN || content_length <= 0) {
        if snap.total_segments > 0 {
            Some(((snap.completed_segments as f64 / snap.total_segments as f64) * 100.0).clamp(0.0, 100.0) as u8)
        } else {
            None
        }
    } else {
        compute_percent(progress, content_length)
    };
    let remaining_time = compute_eta_seconds(content_length, progress, effective_speed_for_eta);
    let is_active = snap.status.is_active();
    let shown_speed = if is_active { speed } else { 0 };
    let shown_avg = if is_active { average_speed } else { 0 };

    ProcessingDownloadItemState {
        id: snap.item.id(),
        folder: snap.item.folder().to_string(),
        name: snap.item.name().to_string(),
        download_link: snap.item.link().to_string(),
        content_length,
        save_location: snap.item.file_path().to_string_lossy().into_owned(),
        date_added: snap.item.date_added(),
        start_time: snap.item.start_time(),
        complete_time: snap.item.complete_time(),
        download_status: snap.item.status(),
        status: snap.status,
        speed: shown_speed,
        average_speed: shown_avg,
        support_resume: snap.support_resume,
        parts: snap.parts,
        progress,
        percent,
        remaining_time: if is_active { remaining_time } else { None },
        is_waiting,
        is_hls: snap.is_hls,
        duration: snap.duration,
        total_segments: snap.total_segments,
        completed_segments: snap.completed_segments,
    }
}

/// Live monitor polling [`crate::manager::DownloadManager`] and publishing [`MonitorSnapshot`] updates.
pub struct DownloadMonitor {
    manager: Arc<crate::manager::DownloadManager>,
    tx: watch::Sender<MonitorSnapshot>,
    rx: watch::Receiver<MonitorSnapshot>,
    tracker: Arc<parking_lot::Mutex<SpeedTracker>>,
    cancel: CancellationToken,
    use_average_speed: Arc<std::sync::atomic::AtomicBool>,
}

impl DownloadMonitor {
    pub fn start(manager: Arc<crate::manager::DownloadManager>, poll_interval: Duration) -> Self {
        let tracker = Arc::new(parking_lot::Mutex::new(SpeedTracker::default()));
        let use_average_speed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let initial = match tokio::runtime::Handle::try_current() {
            Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(|| {
                    handle.block_on(collect_snapshot(
                        &manager,
                        &tracker,
                        use_average_speed.load(std::sync::atomic::Ordering::Relaxed),
                    ))
                })
            }
            _ => MonitorSnapshot::default(),
        };
        let (tx, rx) = watch::channel(initial);
        let cancel = CancellationToken::new();

        let monitor = Self {
            manager: Arc::clone(&manager),
            tx: tx.clone(),
            rx,
            tracker: Arc::clone(&tracker),
            cancel: cancel.clone(),
            use_average_speed: Arc::clone(&use_average_speed),
        };

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(poll_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut events = manager.subscribe_events();

            loop {
                let should_refresh = tokio::select! {
                    () = cancel.cancelled() => break,
                    _ = ticker.tick() => true,
                    ev = events.recv() => match ev {
                        Ok(_) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => false,
                    },
                };
                if should_refresh {
                    let snap = collect_snapshot(
                        &manager,
                        &tracker,
                        use_average_speed.load(std::sync::atomic::Ordering::Relaxed),
                    )
                    .await;
                    let _ = tx.send_replace(snap);
                }
            }
        });

        monitor
    }

    pub fn set_use_average_speed(&self, enabled: bool) {
        self.use_average_speed
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn subscribe(&self) -> watch::Receiver<MonitorSnapshot> {
        self.tx.subscribe()
    }

    pub fn snapshot(&self) -> MonitorSnapshot {
        self.rx.borrow().clone()
    }

    /// Force an immediate snapshot collection (useful for tests or UI refresh)
    /// without resetting the active speed tracker.
    pub async fn refresh_now(&self) -> MonitorSnapshot {
        let snap = collect_snapshot(
            &self.manager,
            &self.tracker,
            self.use_average_speed
                .load(std::sync::atomic::Ordering::Relaxed),
        )
        .await;
        let _ = self.tx.send_replace(snap.clone());
        snap
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for DownloadMonitor {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

async fn collect_snapshot(
    manager: &crate::manager::DownloadManager,
    tracker: &parking_lot::Mutex<SpeedTracker>,
    use_average_speed: bool,
) -> MonitorSnapshot {
    let now = Instant::now();
    let job_snaps = manager.active_job_snapshots();
    let waiting_ids: std::collections::HashSet<DownloadId> =
        manager.waiting_ids().into_iter().collect();
    let mut active_ids = std::collections::HashSet::with_capacity(job_snaps.len());
    let mut active = Vec::with_capacity(job_snaps.len());
    let mut total_speed = 0u64;
    let mut active_count = 0usize;

    {
        let mut tr = tracker.lock();
        for js in job_snaps {
            if js.status == DownloadJobStatus::Finished {
                continue;
            }
            let id = js.item.id();
            active_ids.insert(id);
            let (inst, avg) = tr.record(id, js.downloaded_bytes, now);
            let eta_speed = if use_average_speed { avg } else { inst };
            if js.status.is_active() {
                active_count += 1;
                total_speed = total_speed.saturating_add(eta_speed);
            }
            let is_waiting = !js.status.is_active() && waiting_ids.contains(&id);
            active.push(build_processing_state(
                js, inst, avg, eta_speed, is_waiting,
            ));
        }
        tr.retain_ids(&active_ids);
    }

    let mut completed: Vec<CompletedDownloadItemState> = match manager.list_downloads().await {
        Ok(items) => items
            .into_iter()
            .filter(|item| item.status() == DownloadStatus::Completed)
            .map(|item| CompletedDownloadItemState::from_download_item(&item))
            .collect(),
        Err(e) => {
            tracing::warn!("DownloadMonitor failed to read download list: {e}");
            Vec::new()
        }
    };

    active.sort_by_key(|a| a.id);
    completed.sort_by_key(|c| c.id);

    MonitorSnapshot {
        active,
        completed,
        total_speed,
        active_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_tracker_moving_average() {
        let mut t = SpeedTracker::new(3);
        let t0 = Instant::now();
        assert_eq!(t.record(1, 0, t0), (0, 0));
        assert_eq!(t.record(1, 1000, t0 + Duration::from_secs(1)), (1000, 500));
        assert_eq!(t.record(1, 3000, t0 + Duration::from_secs(2)), (2000, 1000));
        // Window of 3: [1000, 2000, 3000] -> avg 2000
        assert_eq!(t.record(1, 6000, t0 + Duration::from_secs(3)), (3000, 2000));
    }

    #[test]
    fn eta_and_percent_math() {
        assert_eq!(compute_eta_seconds(1000, 250, 250), Some(3));
        assert_eq!(compute_eta_seconds(1000, 250, 0), None);
        assert_eq!(compute_eta_seconds(-1, 250, 100), None);
        assert_eq!(compute_percent(500, 1000), Some(50));
        assert_eq!(compute_percent(1200, 1000), Some(100));
        assert_eq!(compute_percent(10, -1), None);
    }
}
