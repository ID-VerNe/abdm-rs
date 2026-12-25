use abdm_core::{
    DayOfWeek, DownloadItem, DownloadItemContext, DownloadStatus, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, QueueEvent, ScheduleTimes,
    StoragePaths, DEFAULT_QUEUE_ID,
};
use abdm_engine::{DownloadManager, DownloadManagerConfig};
use axum::{routing::get, Router};
use chrono::{Duration as ChronoDuration, Local};
use std::time::Duration;

async fn spawn_test_server(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let body = payload.clone();
    let app = Router::new().route(
        "/file.bin",
        get(move || {
            let data = body.clone();
            async move { data }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/file.bin"), handle)
}

#[tokio::test]
async fn queue_scheduler_auto_starts_active_window_dispatches_and_stops_on_empty() {
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("downloads");
    std::fs::create_dir_all(&out_dir).unwrap();
    let (url, server) = spawn_test_server(vec![b'x'; 4096]).await;

    let manager = DownloadManager::from_config(DownloadManagerConfig {
        storage_paths: StoragePaths::new(dir.path().join("store")),
        ..Default::default()
    })
    .unwrap();
    manager.boot().await.unwrap();

    let scheduler = manager.queue_scheduler();
    let mut q_events = scheduler.subscribe_events();

    // Add a download to the default Main queue.
    let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(&url),
        0,
        out_dir.to_string_lossy().into_owned(),
        "scheduled.bin",
    ));
    let dl_id = manager
        .add_download(NewDownloadItemProps {
            download_item: item,
            on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
            context: DownloadItemContext {
                queue_id: Some(DEFAULT_QUEUE_ID),
                ..Default::default()
            },
            extra_config: None,
        })
        .await
        .unwrap();

    // Configure an active window around Local::now() (start 10m ago, end 10m from now)
    // and stop_queue_on_empty = true, then notify the scheduler.
    let now = Local::now();
    let start_time = (now - ChronoDuration::minutes(10)).time();
    let end_time = (now + ChronoDuration::minutes(10)).time();
    manager
        .queue_manager()
        .update_queue(DEFAULT_QUEUE_ID, |q| {
            q.stop_queue_on_empty = true;
            q.scheduled_times = ScheduleTimes {
                days_of_week: DayOfWeek::ALL.into_iter().collect(),
                start_time,
                end_time,
                enabled_start_time: true,
                enabled_end_time: true,
            };
        })
        .await
        .unwrap();
    scheduler.notify_schedule_changed(DEFAULT_QUEUE_ID);

    // Wait for the download to complete purely via the background scheduler (no GUI).
    let ev = tokio::time::timeout(Duration::from_secs(10), manager.wait_for_download(dl_id))
        .await
        .expect("scheduled download should complete promptly")
        .unwrap();
    assert!(matches!(ev, abdm_engine::DownloadManagerEvent::JobCompleted { .. }));

    // Verify downloaded file contents and persisted Completed status.
    let saved = manager.get_download(dl_id).await.unwrap().unwrap();
    assert_eq!(saved.status(), DownloadStatus::Completed);
    assert_eq!(std::fs::read(out_dir.join("scheduled.bin")).unwrap().len(), 4096);

    // Verify scheduler emitted OnQueueStartTimeReached and OnQueueBecomesEmpty and stopped the queue.
    let mut saw_start = false;
    let mut saw_empty = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && (!saw_start || !saw_empty) {
        if let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(200), q_events.recv()).await
        {
            match ev {
                QueueEvent::OnQueueStartTimeReached {
                    queue_id: DEFAULT_QUEUE_ID,
                    was_active: false,
                } => saw_start = true,
                QueueEvent::OnQueueBecomesEmpty {
                    queue_id: DEFAULT_QUEUE_ID,
                } => saw_empty = true,
                _ => {}
            }
        }
    }
    assert!(saw_start, "expected OnQueueStartTimeReached event");
    assert!(saw_empty, "expected OnQueueBecomesEmpty event");
    assert!(!scheduler.is_queue_running(DEFAULT_QUEUE_ID));

    manager.shutdown().await.unwrap();
    server.abort();
}

#[tokio::test]
async fn queue_scheduler_manual_start_stop_and_delete_sync_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let manager = DownloadManager::from_config(DownloadManagerConfig {
        storage_paths: StoragePaths::new(dir.path().join("store")),
        ..Default::default()
    })
    .unwrap();
    manager.boot().await.unwrap();

    let scheduler = manager.queue_scheduler();
    let custom = manager.queue_manager().add_queue("Nightly").await.unwrap();

    assert!(!scheduler.is_queue_running(custom.id));
    scheduler.start_queue(custom.id);
    assert!(scheduler.is_queue_running(custom.id));
    assert!(scheduler.running_queue_ids().contains(&custom.id));

    scheduler.stop_queue(custom.id);
    assert!(!scheduler.is_queue_running(custom.id));

    scheduler.start_queue(custom.id);
    manager.queue_manager().delete_queue(custom.id).await.unwrap();
    scheduler.notify_queue_deleted(custom.id);
    assert!(!scheduler.is_queue_running(custom.id));

    manager.shutdown().await.unwrap();
}

async fn spawn_slow_stream_server() -> (String, tokio::task::JoinHandle<()>) {
    use axum::body::Body;
    use axum::http::header;
    use axum::response::Response;

    let app = Router::new().route(
        "/slow.bin",
        get(|| async {
            let stream = futures_util::stream::unfold(0usize, |n| async move {
                if n >= 200 {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                Some((Ok::<_, std::io::Error>(vec![b'a'; 1024]), n + 1))
            });
            Response::builder()
                .header(header::CONTENT_LENGTH, 200 * 1024)
                .header(header::ACCEPT_RANGES, "bytes")
                .body(Body::from_stream(stream))
                .unwrap()
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}/slow.bin"), handle)
}

#[tokio::test]
async fn queue_scheduler_auto_stop_boundary_pauses_active_queue_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("downloads");
    std::fs::create_dir_all(&out_dir).unwrap();
    let (url, server) = spawn_slow_stream_server().await;

    let manager = DownloadManager::from_config(DownloadManagerConfig {
        storage_paths: StoragePaths::new(dir.path().join("store")),
        ..Default::default()
    })
    .unwrap();
    manager.boot().await.unwrap();

    let scheduler = manager.queue_scheduler();
    let mut q_events = scheduler.subscribe_events();

    let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new(&url),
        0,
        out_dir.to_string_lossy().into_owned(),
        "slow.bin",
    ));
    let dl_id = manager
        .add_download(NewDownloadItemProps {
            download_item: item,
            on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
            context: DownloadItemContext {
                queue_id: Some(DEFAULT_QUEUE_ID),
                ..Default::default()
            },
            extra_config: None,
        })
        .await
        .unwrap();

    // Configure an active window that starts 1 minute ago and ends 2 seconds from now.
    let now = Local::now();
    let start_time = (now - ChronoDuration::minutes(1)).time();
    let end_time = (now + ChronoDuration::seconds(2)).time();
    manager
        .queue_manager()
        .update_queue(DEFAULT_QUEUE_ID, |q| {
            q.scheduled_times = ScheduleTimes {
                days_of_week: DayOfWeek::ALL.into_iter().collect(),
                start_time,
                end_time,
                enabled_start_time: true,
                enabled_end_time: true,
            };
        })
        .await
        .unwrap();
    scheduler.notify_schedule_changed(DEFAULT_QUEUE_ID);

    // Wait until the download becomes active.
    let active_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < active_deadline {
        if manager.get_job_status(dl_id).is_some_and(|s| s.is_active()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        manager.get_job_status(dl_id).is_some_and(|s| s.is_active()),
        "download should be active inside scheduled window"
    );

    // Wait for the auto-stop boundary (~2s) to fire and pause the active download.
    let mut saw_end = false;
    let stop_deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < stop_deadline && !saw_end {
        if let Ok(Ok(QueueEvent::QueueEndTimeReached {
            queue_id: DEFAULT_QUEUE_ID,
            was_active: true,
        })) = tokio::time::timeout(Duration::from_millis(200), q_events.recv()).await
        {
            saw_end = true;
        }
    }
    assert!(saw_end, "expected QueueEndTimeReached with was_active=true");
    assert!(!scheduler.is_queue_running(DEFAULT_QUEUE_ID));

    // Confirm the active download was paused by the auto-stop handler.
    let pause_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < pause_deadline {
        if manager.get_active_count() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        manager.get_active_count(),
        0,
        "auto-stop must pause all active downloads in the queue"
    );

    manager.shutdown().await.unwrap();
    server.abort();
}
