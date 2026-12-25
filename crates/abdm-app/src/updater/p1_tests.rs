use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use abdm_core::{
    DownloadSettings, ProxyConfig, ProxyRules, ProxyStrategy, ProxyType, ProxyWithRules,
};
use abdm_engine::{HttpClientConfig, HttpDownloaderClient};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::feed::UpdateEndpoints;
use super::service::UpdateService;
use super::state::{
    cleanup_old_installers, unix_now, PersistedUpdateState, UpdateSchedule, CHECK_INTERVAL_SECS,
    DISMISS_SECS, DOWNLOAD_THROTTLE_SECS, RETRY_DELAY_SECS,
};
use super::types::{CheckTrigger, UpdateState};

fn test_key() -> SigningKey {
    SigningKey::from_bytes(&[9u8; 32])
}

fn manifest_for(version: &str, sums: &str, key: &SigningKey, url: &str, size: usize) -> String {
    let message = format!("abdm-rs release {version}\n{sums}");
    let sig = BASE64.encode(key.sign(message.as_bytes()).to_bytes());
    let sha = sums
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    format!(
        r###"{{
            "schema": 1,
            "version": "{version}",
            "html_url": "https://example.test/release",
            "notes": "## Fixes\n\n- Auto update polish",
            "installer": {{
                "name": "abdm-rs-{version}-setup.exe",
                "url": "{url}",
                "size": {size},
                "sha256": "{sha}"
            }},
            "signed": {{ "sums": {}, "sig": "{sig}" }}
        }}"###,
        serde_json::to_string(sums).unwrap()
    )
}

#[test]
fn persisted_state_throttle_dismiss_retry_roundtrip_and_corruption() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("update-state.json");

    let mut state = PersistedUpdateState::load(&path);
    assert_eq!(state, PersistedUpdateState::default());
    assert!(state.download_allowed(1_000));
    assert!(!state.periodic_check_due(1_000));

    state.record_check(1_000);
    assert!(!state.periodic_check_due(1_000 + CHECK_INTERVAL_SECS - 1));
    assert!(state.periodic_check_due(1_000 + CHECK_INTERVAL_SECS));
    assert!(!state.periodic_check_due_with(1_000 + 29, 30));
    assert!(state.periodic_check_due_with(1_000 + 30, 30));

    state.record_download(2_000);
    assert!(!state.download_allowed(2_000 + DOWNLOAD_THROTTLE_SECS - 1));
    assert!(state.download_allowed(2_000 + DOWNLOAD_THROTTLE_SECS));
    assert!(!state.download_allowed_with(2_000 + 59, 60));
    assert!(state.download_allowed_with(2_000 + 60, 60));

    state.dismiss("0.2.0", 3_000);
    assert!(state.is_dismissed("0.2.0", 3_000 + DISMISS_SECS - 1));
    assert!(!state.is_dismissed("0.2.0", 3_000 + DISMISS_SECS));
    assert!(!state.is_dismissed("0.3.0", 3_000));

    state.schedule_retry("0.2.0", 4_000);
    assert_eq!(
        state.clone().take_due_retry(4_000 + RETRY_DELAY_SECS - 1),
        None
    );
    assert_eq!(
        state.take_due_retry(4_000 + RETRY_DELAY_SECS).as_deref(),
        Some("0.2.0")
    );
    assert_eq!(state.take_due_retry(4_000 + RETRY_DELAY_SECS + 1), None);
    state.schedule_retry("0.2.0", 5_000);
    assert!(state.retry.as_ref().is_some_and(|r| r.attempted));
    state.schedule_retry("0.3.0", 5_000);
    assert_eq!(
        state.retry.as_ref().map(|r| r.version.as_str()),
        Some("0.3.0")
    );
    assert_eq!(
        state.take_due_retry(5_000 + RETRY_DELAY_SECS).as_deref(),
        Some("0.3.0")
    );
    state.clear_retry();
    assert!(state.retry.is_none());

    state.save(&path).unwrap();
    let loaded = PersistedUpdateState::load(&path);
    assert_eq!(loaded, state);
    assert_eq!(loaded.last_checked_at, Some(1_000));

    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(
        PersistedUpdateState::load(&path),
        PersistedUpdateState::default()
    );
}

#[test]
fn cleanup_old_installers_removes_stale_and_part_files_but_keeps_newer() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("abdm-rs-0.2.0-setup.exe");
    let current = dir.path().join("abdm-rs-0.3.0-setup.exe");
    let newer = dir.path().join("abdm-rs-0.4.0-setup.exe");
    let part = dir.path().join("abdm-rs-0.4.0-setup.exe.part");
    let unrelated = dir.path().join("notes.txt");
    for path in [&old, &current, &newer, &part, &unrelated] {
        std::fs::write(path, b"x").unwrap();
    }

    let removed = cleanup_old_installers(dir.path(), "0.3.0", Some(&current));
    assert_eq!(removed, 2, "old installer and .part file should be removed");
    assert!(!old.exists());
    assert!(!part.exists());
    assert!(current.exists(), "kept installer must survive");
    assert!(newer.exists(), "newer installer must survive");
    assert!(unrelated.exists(), "unrelated files must survive");
    assert_eq!(
        cleanup_old_installers(&dir.path().join("missing"), "0.3.0", None),
        0
    );
}

#[derive(Clone)]
struct TestRoute {
    path: String,
    status: u16,
    body: String,
}

async fn spawn_routes_with<F>(fail_setup: Option<Arc<AtomicBool>>, build: F) -> String
where
    F: FnOnce(&str) -> Vec<TestRoute>,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = build(&base);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let routes = routes.clone();
            let fail_setup = fail_setup.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut req = String::new();
                while !req.contains("\r\n\r\n") {
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    req.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let fail = path == "/setup.exe"
                    && fail_setup
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::SeqCst));
                let (status, body) = if fail {
                    (500, "boom")
                } else {
                    routes
                        .iter()
                        .find(|r| r.path == path)
                        .map(|r| (r.status, r.body.as_str()))
                        .unwrap_or((404, "not found"))
                };
                let reason = if status == 200 { "OK" } else { "ERR" };
                let header = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
            });
        }
    });
    base
}

fn update_routes(manifest: String, setup: &str) -> Vec<TestRoute> {
    vec![
        TestRoute {
            path: "/update.json".into(),
            status: 200,
            body: manifest,
        },
        TestRoute {
            path: "/setup.exe".into(),
            status: 200,
            body: setup.to_string(),
        },
    ]
}

fn endpoints_for(base: &str) -> UpdateEndpoints {
    UpdateEndpoints {
        manifest_url: format!("{base}/update.json"),
        api_url: format!("{base}/api/latest"),
        releases_page: base.to_string(),
    }
}

fn test_client(strategy: ProxyStrategy, read_timeout: Duration) -> HttpDownloaderClient {
    HttpDownloaderClient::new(HttpClientConfig {
        proxy_strategy: strategy,
        read_timeout,
        connect_timeout: Duration::from_secs(2),
        ..Default::default()
    })
    .unwrap()
}

fn test_settings() -> DownloadSettings {
    DownloadSettings {
        max_download_retry_count: 0,
        ..Default::default()
    }
}

fn service_for_with_schedule(
    strategy: ProxyStrategy,
    state_path: PathBuf,
    updates_dir: PathBuf,
    endpoints: UpdateEndpoints,
    public_key: [u8; 32],
    schedule: UpdateSchedule,
) -> UpdateService {
    std::fs::create_dir_all(&updates_dir).unwrap();
    UpdateService::new_for_test(
        test_client(strategy, Duration::from_millis(500)),
        test_settings(),
        schedule,
        state_path,
        updates_dir,
        endpoints,
        public_key,
        "0.1.0",
    )
}

fn service_for(
    strategy: ProxyStrategy,
    state_path: PathBuf,
    updates_dir: PathBuf,
    endpoints: UpdateEndpoints,
    public_key: [u8; 32],
) -> UpdateService {
    service_for_with_schedule(
        strategy,
        state_path,
        updates_dir,
        endpoints,
        public_key,
        UpdateSchedule::default(),
    )
}

#[tokio::test]
async fn service_auto_downloads_honors_throttle_and_manual_bypasses_it() {
    let payload = "verified installer bytes".to_string();
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let sums = format!("{sha}  abdm-rs-0.2.0-setup.exe\n");
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("update-state.json");
    let updates_dir = dir.path().join("updates");
    let base = spawn_routes_with(None, |base| {
        let manifest = manifest_for(
            "0.2.0",
            &sums,
            &key,
            &format!("{base}/setup.exe"),
            payload.len(),
        );
        update_routes(manifest, &payload)
    })
    .await;

    let service = service_for(
        ProxyStrategy::Direct,
        state_path.clone(),
        updates_dir.clone(),
        endpoints_for(&base),
        public_key,
    );
    service
        .check(CheckTrigger::Startup, true, egui::Context::default())
        .await;
    let installer = match service.current_state() {
        UpdateState::Ready { info, installer } => {
            assert_eq!(info.version, "0.2.0");
            assert_eq!(std::fs::read(&installer).unwrap(), payload.as_bytes());
            installer
        }
        other => panic!("expected Ready, got {other:?}"),
    };
    let persisted = PersistedUpdateState::load(&state_path);
    assert!(persisted.last_checked_at.is_some());
    assert!(persisted.last_download_at.is_some());
    assert!(persisted.retry.is_none());
    let checked_at = persisted.last_checked_at.unwrap();
    service.update_schedule(UpdateSchedule {
        check_interval_secs: 30,
        download_throttle_secs: 60,
    });
    assert!(!service.periodic_check_due(checked_at + 29));
    assert!(service.periodic_check_due(checked_at + 30));
    let app = abdm_core::AppSettings {
        update_check_interval_hours: 12,
        update_download_throttle_hours: 48,
        ..Default::default()
    };
    assert_eq!(
        UpdateSchedule::from_settings(&app),
        UpdateSchedule {
            check_interval_secs: 12 * 3600,
            download_throttle_secs: 48 * 3600,
        }
    );
    std::fs::remove_file(&installer).unwrap();

    // Background auto-download is throttled for 24h after the previous download.
    let service2 = service_for(
        ProxyStrategy::Direct,
        state_path.clone(),
        updates_dir.clone(),
        endpoints_for(&base),
        public_key,
    );
    service2
        .check(CheckTrigger::Startup, true, egui::Context::default())
        .await;
    assert!(
        matches!(service2.current_state(), UpdateState::Available(info) if info.version == "0.2.0")
    );
    assert_eq!(
        PersistedUpdateState::load(&state_path).last_download_at,
        persisted.last_download_at
    );
    assert!(
        !installer.exists(),
        "throttled startup must not download again"
    );

    // Manual checks bypass the throttle and download immediately.
    service2
        .check(CheckTrigger::Manual, true, egui::Context::default())
        .await;
    assert!(matches!(
        service2.current_state(),
        UpdateState::Ready { .. }
    ));
    assert!(installer.exists());
}

#[tokio::test]
async fn service_auto_download_honors_custom_throttle_interval() {
    let payload = "custom throttle installer".to_string();
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let sums = format!("{sha}  abdm-rs-0.2.0-setup.exe\n");
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("update-state.json");
    let updates_dir = dir.path().join("updates");
    let base = spawn_routes_with(None, |base| {
        let manifest = manifest_for(
            "0.2.0",
            &sums,
            &key,
            &format!("{base}/setup.exe"),
            payload.len(),
        );
        update_routes(manifest, &payload)
    })
    .await;
    let schedule = UpdateSchedule {
        check_interval_secs: 3600,
        download_throttle_secs: 60,
    };

    let mut blocked = PersistedUpdateState::default();
    blocked.record_download(unix_now().saturating_sub(30));
    blocked.save(&state_path).unwrap();
    let service = service_for_with_schedule(
        ProxyStrategy::Direct,
        state_path.clone(),
        updates_dir.clone(),
        endpoints_for(&base),
        public_key,
        schedule,
    );
    service
        .check(CheckTrigger::Startup, true, egui::Context::default())
        .await;
    assert!(matches!(service.current_state(), UpdateState::Available(_)));

    let mut allowed = PersistedUpdateState::default();
    allowed.record_download(unix_now().saturating_sub(61));
    allowed.save(&state_path).unwrap();
    let service = service_for_with_schedule(
        ProxyStrategy::Direct,
        state_path,
        updates_dir,
        endpoints_for(&base),
        public_key,
        schedule,
    );
    service
        .check(CheckTrigger::Startup, true, egui::Context::default())
        .await;
    assert!(matches!(service.current_state(), UpdateState::Ready { .. }));
}

#[tokio::test]
async fn service_download_failure_schedules_one_retry_and_retry_trigger_recovers() {
    let payload = "recovered installer".to_string();
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sha = hex::encode(Sha256::digest(payload.as_bytes()));
    let sums = format!("{sha}  abdm-rs-0.2.0-setup.exe\n");
    let fail_setup = Arc::new(AtomicBool::new(true));
    let base = spawn_routes_with(Some(fail_setup.clone()), |base| {
        let manifest = manifest_for(
            "0.2.0",
            &sums,
            &key,
            &format!("{base}/setup.exe"),
            payload.len(),
        );
        update_routes(manifest, &payload)
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("update-state.json");
    let service = service_for(
        ProxyStrategy::Direct,
        state_path.clone(),
        dir.path().join("updates"),
        endpoints_for(&base),
        public_key,
    );

    service
        .check(CheckTrigger::Startup, true, egui::Context::default())
        .await;
    assert!(matches!(service.current_state(), UpdateState::Failed(_)));
    let failed = PersistedUpdateState::load(&state_path);
    let retry = failed
        .retry
        .clone()
        .expect("failed download schedules a retry");
    assert_eq!(retry.version, "0.2.0");
    assert!(!retry.attempted);
    assert!(retry.due_at >= failed.last_download_at.unwrap() + RETRY_DELAY_SECS);

    let now = unix_now();
    assert!(!service.take_due_retry(now), "retry must not be due yet");
    assert!(
        service.take_due_retry(retry.due_at),
        "retry should become due"
    );
    assert!(
        !service.take_due_retry(retry.due_at + 1),
        "retry runs at most once"
    );
    let after_take = PersistedUpdateState::load(&state_path);
    assert!(after_take.retry.as_ref().is_some_and(|r| r.attempted));

    fail_setup.store(false, Ordering::SeqCst);
    service
        .check(CheckTrigger::Retry, true, egui::Context::default())
        .await;
    assert!(matches!(service.current_state(), UpdateState::Ready { .. }));
    let recovered = PersistedUpdateState::load(&state_path);
    assert!(recovered.retry.is_none());
    assert!(recovered.last_download_at.is_some());
}

#[test]
fn state_file_roundtrip_preserves_periodic_check_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let mut state = PersistedUpdateState::default();
    state.record_check(42);
    state.save(&path).unwrap();
    let loaded = PersistedUpdateState::load(&path);
    assert!(!loaded.periodic_check_due(42 + CHECK_INTERVAL_SECS - 1));
    assert!(loaded.periodic_check_due(42 + CHECK_INTERVAL_SECS));
}

async fn spawn_proxy(body: String) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_ref = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let body = body.clone();
            let seen = Arc::clone(&seen_ref);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut req = String::new();
                while !req.contains("\r\n\r\n") {
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    req.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                if let Some(line) = req.lines().next() {
                    seen.lock().unwrap().push(line.to_string());
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(header.as_bytes()).await;
                let _ = socket.write_all(body.as_bytes()).await;
            });
        }
    });
    (port, seen)
}

#[tokio::test]
async fn service_feed_routes_through_manual_proxy_and_switches_to_direct() {
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sums = format!("{}  abdm-rs-0.2.0-setup.exe\n", "a".repeat(64));
    let manifest = manifest_for(
        "0.2.0",
        &sums,
        &key,
        "http://updates.invalid/setup.exe",
        123,
    );
    let (proxy_port, seen) = spawn_proxy(manifest).await;
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead.local_addr().unwrap().port();
    drop(dead);
    let target = format!("http://127.0.0.1:{dead_port}");
    let dir = tempfile::tempdir().unwrap();
    let manual = ProxyStrategy::Manual(ProxyWithRules {
        proxy: ProxyConfig {
            proxy_type: ProxyType::Http,
            host: "127.0.0.1".into(),
            port: proxy_port,
            username: None,
            password: None,
        },
        rules: ProxyRules::default(),
    });
    let service = service_for(
        manual,
        dir.path().join("state.json"),
        dir.path().join("updates"),
        endpoints_for(&target),
        public_key,
    );

    service
        .check(CheckTrigger::Manual, false, egui::Context::default())
        .await;
    assert!(
        matches!(service.current_state(), UpdateState::Available(info) if info.version == "0.2.0"),
        "manual proxy should serve feed, state={:?}",
        service.current_state()
    );
    let lines = seen.lock().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with(&format!("GET {target}/update.json "))),
        "proxy should receive absolute-form request, saw {lines:?}"
    );

    service.update_proxy(ProxyStrategy::Direct);
    service
        .check(CheckTrigger::Manual, false, egui::Context::default())
        .await;
    assert!(
        matches!(service.current_state(), UpdateState::Failed(_)),
        "direct request to closed port must fail"
    );
}
