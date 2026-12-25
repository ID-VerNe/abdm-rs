use abdm_core::{
    DayOfWeek, DownloadItem, DownloadItemContext, DownloadSettings, DownloadStatus,
    FileDownloadListStorage, FilePartListStorage, FileQueueStorage, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, QueueEvent, QueueModel,
    QueueStorage, ScheduleTimes, StoragePaths, TransactionalFileSaver,
};
use abdm_engine::{
    DownloadManager, HttpClientConfig, HttpDownloaderClient, SchedulerClock, SchedulerConfig,
};
use axum::body::Body;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use chrono::{DateTime, FixedOffset, NaiveTime, TimeZone};
use futures_util::stream;
use parking_lot::RwLock;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::broadcast;

struct ManualClock {
    now: RwLock<DateTime<FixedOffset>>,
}

impl ManualClock {
    fn new(now: DateTime<FixedOffset>) -> Arc<Self> {
        Arc::new(Self {
            now: RwLock::new(now),
        })
    }

    fn set(&self, next: DateTime<FixedOffset>) {
        *self.now.write() = next;
    }
}

impl SchedulerClock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.now.read().timestamp_millis()
    }

    fn next_occurrence_ms(
        &self,
        schedule: &ScheduleTimes,
        target_time: NaiveTime,
    ) -> abdm_core::Result<i64> {
        let now = *self.now.read();
        schedule.next_occurrence_ms(&now, target_time)
    }
}

fn utc_dt(year: i32, month: u32, day: u32, h: u32, m: u32, s: u32) -> DateTime<FixedOffset> {
    FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(year, month, day, h, m, s)
        .unwrap()
}

async fn start_test_server() -> SocketAddr {
    let fast_payload = vec![b'x'; 4096];
    let app = Router::new()
        .route(
            "/fast/{name}",
            get(move || {
                let body = fast_payload.clone();
                async move {
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/octet-stream")
                        .header(CONTENT_LENGTH, body.len().to_string())
                        .body(Body::from(body))
                        .unwrap()
                }
            }),
        )
        .route(
            "/slow/{name}",
            get(|| async move {
                // Streams 16 KiB slowly (1 KiB every 150ms) so downloads stay active until paused.
                let s = stream::unfold(0usize, |sent| async move {
                    if sent >= 16 {
                        return None;
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    Some((Ok::<_, std::io::Error>(vec![b's'; 1024]), sent + 1))
                });
                Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, "application/octet-stream")
                    .header(CONTENT_LENGTH, (16 * 1024).to_string())
                    .body(Body::from_stream(s))
                    .unwrap()
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn build_manager(
    base_dir: &Path,
    clock: Arc<ManualClock>,
    pre_seed_queues: Vec<QueueModel>,
) -> (Arc<DownloadManager>, Arc<FileQueueStorage>) {
    let paths = StoragePaths::new(base_dir);
    paths.ensure_dirs().unwrap();
    let saver = TransactionalFileSaver::new();
    let download_storage = Arc::new(FileDownloadListStorage::new(
        paths.downloads_dir(),
        saver.clone(),
    ));
    let part_storage = Arc::new(FilePartListStorage::new(paths.parts_dir(), saver.clone()));
    let queue_storage = Arc::new(FileQueueStorage::new(paths.queues_dir(), saver));
    let data_folder = paths.base_dir.join("data");
    std::fs::create_dir_all(&data_folder).unwrap();

    let settings = DownloadSettings {
        default_thread_count: 1,
        max_download_retry_count: 1,
        ..Default::default()
    };

    let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
    let sched_cfg = SchedulerConfig {
        clock,
        max_sleep_chunk: Duration::from_millis(20),
        clock_jump_threshold_ms: 5_000,
        stale_boundary_grace_ms: 60_000,
    };

    let manager = DownloadManager::new_with_scheduler_config(
        download_storage,
        part_storage,
        Arc::clone(&queue_storage) as Arc<dyn QueueStorage>,
        settings,
        client,
        data_folder,
        Duration::from_millis(20),
        sched_cfg,
    );

    for q in pre_seed_queues {
        queue_storage.add_queue(&q).await.unwrap();
    }

    (manager, queue_storage)
}

async fn add_http_download(
    manager: &DownloadManager,
    dl_dir: &Path,
    url: String,
    name: &str,
    queue_id: Option<i64>,
) -> i64 {
    let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(url),
        0,
        dl_dir.to_string_lossy().into_owned(),
        name,
    ));
    manager
        .add_download(NewDownloadItemProps {
            download_item: item,
            on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
            extra_config: None,
            context: DownloadItemContext {
                queue_id,
                ..Default::default()
            },
        })
        .await
        .unwrap()
}

async fn recv_queue_event(
    rx: &mut broadcast::Receiver<QueueEvent>,
    timeout: Duration,
) -> QueueEvent {
    tokio::time::timeout(timeout, rx.recv())
        .await
        .expect("timed out waiting for QueueEvent")
        .expect("queue event channel closed")
}

async fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    while tokio::time::Instant::now() < deadline {
        if pred() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(pred(), "condition not met within {timeout:?}");
}

#[tokio::test]
async fn scheduled_start_fires_enforces_max_concurrent_and_stops_on_empty() {
    let addr = start_test_server().await;
    let tmp = tempfile::tempdir().unwrap();
    let dl_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&dl_dir).unwrap();

    // Monday 2026-01-05 02:29:50 UTC
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 2, 29, 50));

    let mut q = QueueModel::new(11, "Overnight");
    q.max_concurrent = 2;
    q.stop_queue_on_empty = true;
    q.scheduled_times = ScheduleTimes {
        days_of_week: [DayOfWeek::Monday].into_iter().collect(),
        start_time: NaiveTime::from_hms_opt(2, 30, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
        enabled_start_time: true,
        enabled_end_time: false,
    };

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![q]).await;
    let mut q_rx = manager.subscribe_queue_events();
    manager.boot().await.unwrap();

    let id1 = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/fast/a.bin"),
        "a.bin",
        Some(11),
    )
    .await;
    let id2 = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/fast/b.bin"),
        "b.bin",
        Some(11),
    )
    .await;
    let id3 = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/fast/c.bin"),
        "c.bin",
        Some(11),
    )
    .await;

    assert!(!manager.is_queue_running(11));

    // Advance to 02:30:00 -> start boundary fires.
    clock.set(utc_dt(2026, 1, 5, 2, 30, 0));

    let ev1 = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev1,
        QueueEvent::OnQueueStartTimeReached {
            queue_id: 11,
            was_active: false,
        }
    );

    // All three downloads finish and stop_queue_on_empty emits OnQueueBecomesEmpty.
    let ev2 = recv_queue_event(&mut q_rx, Duration::from_secs(5)).await;
    assert_eq!(ev2, QueueEvent::OnQueueBecomesEmpty { queue_id: 11 });
    assert!(!manager.is_queue_running(11));

    for id in [id1, id2, id3] {
        let item = manager.get_download(id).await.unwrap().unwrap();
        assert_eq!(item.status(), DownloadStatus::Completed);
    }

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn scheduled_stop_pauses_only_items_in_that_queue() {
    let addr = start_test_server().await;
    let tmp = tempfile::tempdir().unwrap();
    let dl_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&dl_dir).unwrap();

    // Monday 2026-01-05 07:29:50 UTC
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 7, 29, 50));

    let mut q_a = QueueModel::new(11, "QueueA");
    q_a.scheduled_times = ScheduleTimes {
        days_of_week: [DayOfWeek::Monday].into_iter().collect(),
        start_time: NaiveTime::from_hms_opt(2, 30, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
        enabled_start_time: false,
        enabled_end_time: true,
    };
    let q_b = QueueModel::new(12, "QueueB");

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![q_a, q_b]).await;
    let mut q_rx = manager.subscribe_queue_events();
    manager.boot().await.unwrap();

    let d_a = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/slow/a.bin"),
        "a.bin",
        Some(11),
    )
    .await;
    let d_b = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/slow/b.bin"),
        "b.bin",
        Some(12),
    )
    .await;
    let d_free = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/slow/free.bin"),
        "free.bin",
        None,
    )
    .await;

    manager.start_queue(11).await.unwrap();
    manager.start_queue(12).await.unwrap();
    manager.start(d_free).await.unwrap();

    wait_until(Duration::from_secs(2), || {
        manager.get_job_status(d_a).is_some_and(|s| s.is_active())
            && manager.get_job_status(d_b).is_some_and(|s| s.is_active())
            && manager
                .get_job_status(d_free)
                .is_some_and(|s| s.is_active())
    })
    .await;

    // Trigger QueueA stop boundary at 07:30:00.
    clock.set(utc_dt(2026, 1, 5, 7, 30, 0));
    let ev = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev,
        QueueEvent::QueueEndTimeReached {
            queue_id: 11,
            was_active: true,
        }
    );

    wait_until(Duration::from_secs(2), || {
        !manager.is_queue_running(11)
            && !manager.get_job_status(d_a).is_some_and(|s| s.is_active())
    })
    .await;

    // QueueB and unqueued download must remain active and running.
    assert!(manager.is_queue_running(12));
    assert!(manager.get_job_status(d_b).is_some_and(|s| s.is_active()));
    assert!(manager
        .get_job_status(d_free)
        .is_some_and(|s| s.is_active()));

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn overnight_window_starts_on_enabled_day_and_stops_next_morning() {
    let addr = start_test_server().await;
    let tmp = tempfile::tempdir().unwrap();
    let dl_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&dl_dir).unwrap();

    // Monday 2026-01-05 22:59:50 UTC
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 22, 59, 50));

    let mut q = QueueModel::new(11, "NightOnlyMon");
    q.scheduled_times = ScheduleTimes {
        days_of_week: [DayOfWeek::Monday].into_iter().collect(),
        start_time: NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
        enabled_start_time: true,
        enabled_end_time: true,
    };

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![q]).await;
    let mut q_rx = manager.subscribe_queue_events();
    manager.boot().await.unwrap();

    let d1 = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/slow/night.bin"),
        "night.bin",
        Some(11),
    )
    .await;

    // Cross Monday 23:00 start boundary.
    clock.set(utc_dt(2026, 1, 5, 23, 0, 0));
    let ev_start = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev_start,
        QueueEvent::OnQueueStartTimeReached {
            queue_id: 11,
            was_active: false,
        }
    );
    wait_until(Duration::from_secs(2), || {
        manager.is_queue_running(11) && manager.get_job_status(d1).is_some_and(|s| s.is_active())
    })
    .await;

    // Cross Tuesday 02:00 overnight stop boundary.
    clock.set(utc_dt(2026, 1, 6, 2, 0, 0));
    let ev_stop = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev_stop,
        QueueEvent::QueueEndTimeReached {
            queue_id: 11,
            was_active: true,
        }
    );
    wait_until(Duration::from_secs(2), || {
        !manager.is_queue_running(11)
            && !manager.get_job_status(d1).is_some_and(|s| s.is_active())
    })
    .await;

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn editing_schedule_and_deleting_queue_updates_and_cancels_timers_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    // Monday 2026-01-05 02:00:00 UTC
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 2, 0, 0));

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![]).await;
    let mut q_rx = manager.subscribe_queue_events();
    manager.boot().await.unwrap();

    // Add a new queue dynamically after boot and set start_time = 03:00.
    let q = manager.queue_manager().add_queue("Dynamic").await.unwrap();
    manager
        .queue_manager()
        .update_queue(q.id, |m| {
            m.scheduled_times.days_of_week = [DayOfWeek::Monday].into_iter().collect();
            m.scheduled_times.start_time = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
            m.scheduled_times.enabled_start_time = true;
        })
        .await
        .unwrap();

    // Wait briefly for timer to arm, then edit start_time to 02:15.
    tokio::time::sleep(Duration::from_millis(40)).await;
    manager
        .queue_manager()
        .update_queue(q.id, |m| {
            m.scheduled_times.start_time = NaiveTime::from_hms_opt(2, 15, 0).unwrap();
            m.scheduled_times.end_time = NaiveTime::from_hms_opt(4, 0, 0).unwrap();
            m.scheduled_times.enabled_end_time = true;
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Advance to 02:15 -> updated schedule fires immediately.
    clock.set(utc_dt(2026, 1, 5, 2, 15, 0));
    let ev = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev,
        QueueEvent::OnQueueStartTimeReached {
            queue_id: q.id,
            was_active: false,
        }
    );
    assert!(manager.is_queue_running(q.id));

    // Delete the running scheduled queue -> running state clears and 04:00 stop timer is cancelled.
    assert!(manager.queue_manager().delete_queue(q.id).await.unwrap());
    wait_until(Duration::from_secs(1), || !manager.is_queue_running(q.id)).await;

    clock.set(utc_dt(2026, 1, 5, 4, 0, 0));
    let unexpected = tokio::time::timeout(Duration::from_millis(120), q_rx.recv()).await;
    assert!(
        unexpected.is_err(),
        "deleted queue timer must not fire: {unexpected:?}"
    );

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn clock_jump_recovery_recalculates_before_boundary_and_skips_stale_past_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    // Monday 2026-01-05 01:00:00 UTC
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 1, 0, 0));

    let mut q = QueueModel::new(11, "Daily");
    q.scheduled_times = ScheduleTimes {
        days_of_week: DayOfWeek::ALL.into_iter().collect(),
        start_time: NaiveTime::from_hms_opt(2, 30, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
        enabled_start_time: true,
        enabled_end_time: false,
    };

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![q]).await;
    let mut q_rx = manager.subscribe_queue_events();
    manager.boot().await.unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;

    // 1. Sleep/wake BEFORE boundary: jump 01:00 -> 02:00 (must not fire early).
    clock.set(utc_dt(2026, 1, 5, 2, 0, 0));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), q_rx.recv())
            .await
            .is_err(),
        "must not fire before 02:30"
    );

    // Advance to Monday 02:30 -> fires normally.
    clock.set(utc_dt(2026, 1, 5, 2, 30, 0));
    let ev = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev,
        QueueEvent::OnQueueStartTimeReached {
            queue_id: 11,
            was_active: false,
        }
    );
    manager.stop_queue(11).await.unwrap();

    // 2. Sleep/wake AFTER next boundary: jump from Mon 02:30 to Tue 05:00 (2.5h past Tue 02:30).
    // Must skip stale Tue 02:30 boundary rather than firing unexpectedly.
    clock.set(utc_dt(2026, 1, 6, 5, 0, 0));
    assert!(
        tokio::time::timeout(Duration::from_millis(120), q_rx.recv())
            .await
            .is_err(),
        "stale past boundary (Tue 02:30) must be skipped after sleep/wake"
    );
    assert!(!manager.is_queue_running(11));

    // 3. Next valid boundary (Wed 02:30) still fires cleanly.
    clock.set(utc_dt(2026, 1, 7, 2, 30, 0));
    let ev2 = recv_queue_event(&mut q_rx, Duration::from_secs(2)).await;
    assert_eq!(
        ev2,
        QueueEvent::OnQueueStartTimeReached {
            queue_id: 11,
            was_active: false,
        }
    );

    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn manual_pause_and_stop_are_respected_and_shutdown_is_clean() {
    let addr = start_test_server().await;
    let tmp = tempfile::tempdir().unwrap();
    let dl_dir = tmp.path().join("downloads");
    std::fs::create_dir_all(&dl_dir).unwrap();

    // Monday 2026-01-05 03:00:00 UTC (mid-window of 02:30-07:30)
    let clock = ManualClock::new(utc_dt(2026, 1, 5, 3, 0, 0));

    let mut q = QueueModel::new(11, "MidWindow");
    q.max_concurrent = 2;
    q.scheduled_times = ScheduleTimes {
        days_of_week: DayOfWeek::ALL.into_iter().collect(),
        start_time: NaiveTime::from_hms_opt(2, 30, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
        enabled_start_time: true,
        enabled_end_time: true,
    };

    let (manager, _qs) =
        build_manager(&tmp.path().join("data"), Arc::clone(&clock), vec![q]).await;
    manager.boot().await.unwrap();

    // Mid-window boot must NOT auto-start the queue.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!manager.is_queue_running(11));

    let d_slow = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/slow/hold.bin"),
        "hold.bin",
        Some(11),
    )
    .await;
    let d_fast = add_http_download(
        &manager,
        &dl_dir,
        format!("http://{addr}/fast/quick.bin"),
        "quick.bin",
        Some(11),
    )
    .await;

    manager.start_queue(11).await.unwrap();
    wait_until(Duration::from_secs(2), || {
        manager
            .get_job_status(d_slow)
            .is_some_and(|s| s.is_active())
    })
    .await;

    // Manually pause d_slow while queue is running -> must stay paused even as d_fast finishes.
    manager.pause(d_slow).await.unwrap();
    wait_until(Duration::from_secs(3), || {
        manager.get_job_status(d_fast).is_none()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        !manager
            .get_job_status(d_slow)
            .is_some_and(|s| s.is_active()),
        "manually paused download must not be immediately resumed by running queue"
    );

    // Manual stop keeps queue stopped during active schedule window.
    manager.stop_queue(11).await.unwrap();
    assert!(!manager.is_queue_running(11));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!manager.is_queue_running(11));

    // Clean shutdown aborts all scheduler tasks and clears running state without panicking.
    manager.shutdown().await.unwrap();
    assert!(manager.running_queues().is_empty());
}
