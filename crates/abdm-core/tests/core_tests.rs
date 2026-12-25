use abdm_core::*;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Download item & serde round-trips
// ---------------------------------------------------------------------------

#[test]
fn download_item_http_and_hls_serde_roundtrip() {
    let mut headers = HashMap::new();
    headers.insert("Referer".to_string(), "https://example.com".to_string());

    let http_item: DownloadItem = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials {
            link: "https://example.com/archive.zip".to_string(),
            headers: Some(headers.clone()),
            username: Some("alice".to_string()),
            password: Some("secret".to_string()),
            download_page: Some("https://example.com/page".to_string()),
            user_agent: Some("ABDM-rs/0.1".to_string()),
        },
        42,
        r"C:\Downloads",
        "archive.zip",
    )
    .into();
    assert!(http_item.validate().is_ok());

    let json = serde_json::to_string(&http_item).unwrap();
    assert!(json.contains("\"type\":\"http\""));
    let back: DownloadItem = serde_json::from_str(&json).unwrap();
    assert_eq!(back, http_item);
    assert_eq!(back.content_length(), LENGTH_UNKNOWN);

    let hls_item: DownloadItem = HlsDownloadItem::from_credentials(
        HlsDownloadCredentials {
            link: "https://example.com/video/master.m3u8".to_string(),
            headers: Some(headers),
            ..Default::default()
        },
        7,
        r"C:\Downloads\Videos",
        "video.ts",
    )
    .into();
    assert!(hls_item.validate().is_ok());
    let json = serde_json::to_string(&hls_item).unwrap();
    assert!(json.contains("\"type\":\"hls\""));
    let back: DownloadItem = serde_json::from_str(&json).unwrap();
    assert_eq!(back, hls_item);
}

#[test]
fn download_url_validation_rejects_bad_urls() {
    assert!(validate_http_url("https://example.com/file.bin").is_ok());
    assert!(validate_http_url("http://127.0.0.1:8080/a").is_ok());
    assert!(validate_http_url("ftp://example.com/file.bin").is_err());
    assert!(validate_http_url("not-a-url").is_err());
    assert!(validate_http_url("http://").is_err());
}

#[test]
fn download_job_status_mapping() {
    assert_eq!(
        DownloadJobStatus::Downloading.as_download_status(),
        DownloadStatus::Downloading
    );
    assert!(DownloadJobStatus::Downloading.is_active());
    assert!(!DownloadJobStatus::Downloading.can_be_resumed());

    assert_eq!(
        DownloadJobStatus::Canceled {
            reason: "user".into(),
            is_normal: true
        }
        .as_download_status(),
        DownloadStatus::Paused
    );
    assert_eq!(
        DownloadJobStatus::Canceled {
            reason: "io".into(),
            is_normal: false
        }
        .as_download_status(),
        DownloadStatus::Error
    );
    assert!(DownloadJobStatus::Idle.can_be_resumed());
    assert_eq!(
        DownloadJobStatus::Finished.as_download_status(),
        DownloadStatus::Completed
    );
}

// ---------------------------------------------------------------------------
// Parts & PartSplitSupport & split_to_range
// ---------------------------------------------------------------------------

#[test]
fn split_to_range_partitions_contiguously_and_respects_limits() {
    let ranges = split_to_range(100, 10, 4).unwrap();
    assert_eq!(ranges, vec![0..=24, 25..=49, 50..=74, 75..=99]);

    let odd = split_to_range(10, 1, 3).unwrap();
    assert_eq!(odd, vec![0..=3, 4..=6, 7..=9]);

    // Size smaller than max_part_count * min_part_size caps part count.
    let small = split_to_range(500, 200, 8).unwrap();
    assert_eq!(small.len(), 3);
    assert_eq!(*small.first().unwrap().start(), 0);
    assert_eq!(*small.last().unwrap().end(), 499);
    for w in small.windows(2) {
        assert_eq!(*w[0].end() + 1, *w[1].start());
    }

    assert!(split_to_range(0, 10, 2).is_err());
    assert!(split_to_range(10, 0, 2).is_err());
    assert!(split_to_range(10, 10, 0).is_err());
}

#[test]
fn ranged_part_progress_and_blind_completion() {
    let mut part = RangedPart::new(100, Some(199));
    assert_eq!(part.part_length(), Some(100));
    assert_eq!(part.remaining_length(), Some(100));
    assert_eq!(part.percent(), Some(0));
    assert!(!part.is_completed());

    part.current = 150;
    assert_eq!(part.how_much_proceed(), 50);
    assert_eq!(part.remaining_length(), Some(50));
    assert_eq!(part.percent(), Some(50));

    part.current = 200;
    assert!(part.is_completed());
    assert_eq!(part.remaining_length(), Some(0));
    assert_eq!(part.percent(), Some(100));

    let mut blind = RangedPart::new(0, None);
    assert!(blind.is_blind());
    assert!(!blind.is_completed());
    blind.current = 4096;
    blind.set_blind_as_completed();
    assert_eq!(blind.to, Some(4095));
    assert!(blind.is_completed());
}

#[test]
fn part_split_support_respects_safe_zone_and_min_part_size() {
    let part = RangedPart::new(0, Some(999));
    let splitter = PartSplitSupport::new(part, Arc::new(FixedMinPartSize(250)));

    assert_eq!(splitter.remaining_safe(), 0);
    assert!(splitter.can_split());

    // Advance safe zone by 100 bytes.
    splitter.set_safe_zone(99);
    assert_eq!(splitter.remaining_safe(), 100);

    // Remaining after safe zone = 999 - 99 = 900 -> half = 450 >= 250.
    let new_part = splitter.split_part().expect("should split");
    let reduced = splitter.part();
    assert_eq!(reduced.from, 0);
    assert_eq!(reduced.to, Some(549));
    assert_eq!(new_part.from, 550);
    assert_eq!(new_part.to, Some(999));
    assert_eq!(reduced.to.unwrap() + 1, new_part.from);

    // Now remaining after safe zone = 549 - 99 = 450 -> half = 225 < 250.
    assert!(!splitter.can_split());
    assert!(splitter.split_part().is_none());

    // Blind part cannot split.
    let blind_splitter =
        PartSplitSupport::new(RangedPart::new(0, None), Arc::new(FixedMinPartSize(10)));
    assert!(!blind_splitter.can_split());
    assert!(blind_splitter.split_part().is_none());
}

// ---------------------------------------------------------------------------
// Atomic storage round-trips
// ---------------------------------------------------------------------------

#[tokio::test]
async fn transactional_file_saver_and_all_storages_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path());
    paths.ensure_dirs().unwrap();
    let saver = TransactionalFileSaver::new();

    // Atomic overwrite leaves no .tmp artifacts.
    let target = tmp.path().join("atomic.json");
    saver.write_text(&target, r#"{"v":1}"#).unwrap();
    saver.write_text(&target, r#"{"v":2}"#).unwrap();
    assert_eq!(
        saver.read_text(&target).unwrap().as_deref(),
        Some(r#"{"v":2}"#)
    );
    let leftovers: Vec<_> = fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("tmp"))
        .collect();
    assert!(leftovers.is_empty());

    // DownloadListStorage
    let dl_store = FileDownloadListStorage::new(paths.downloads_dir(), saver.clone());
    assert_eq!(dl_store.get_last_id().await.unwrap(), -1);
    let id1 = dl_store.next_id().await.unwrap();
    assert_eq!(id1, 0);
    let item = DownloadItem::Http(HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new("https://example.com/a.bin"),
        id1,
        r"C:\Downloads",
        "a.bin",
    ));
    dl_store.add(&item).await.unwrap();
    assert_eq!(dl_store.get_by_id(id1).await.unwrap(), Some(item.clone()));
    assert_eq!(dl_store.get_all().await.unwrap(), vec![item.clone()]);
    assert_eq!(dl_store.next_id().await.unwrap(), 1);
    dl_store.remove_by_id(id1).await.unwrap();
    assert!(dl_store.get_by_id(id1).await.unwrap().is_none());

    // PartListStorage (ranged + media segments)
    let part_store = FilePartListStorage::new(paths.parts_dir(), saver.clone());
    let ranged = Parts::Ranged {
        list: vec![
            RangedPart::with_current(0, Some(99), 50),
            RangedPart::new(100, Some(199)),
        ],
    };
    part_store.set_parts(1, &ranged).await.unwrap();
    assert_eq!(part_store.get_parts(1).await.unwrap(), Some(ranged));
    let segs = Parts::MediaSegments {
        list: vec![MediaSegment::new(0, "https://cdn/0.ts", 6.0)],
    };
    part_store.set_parts(2, &segs).await.unwrap();
    assert_eq!(part_store.get_parts(2).await.unwrap(), Some(segs));
    part_store.remove_parts(1).await.unwrap();
    assert!(part_store.get_parts(1).await.unwrap().is_none());
    part_store.clear().await.unwrap();
    assert!(part_store.get_parts(2).await.unwrap().is_none());

    // CategoryStorage
    let cat_store = FileCategoryStorage::new(paths.categories_file(), saver.clone());
    assert!(!cat_store.is_categories_set().await);
    let cats = default_categories(Path::new(r"C:\Downloads"));
    cat_store.set_categories(&cats).await.unwrap();
    assert!(cat_store.is_categories_set().await);
    assert_eq!(cat_store.get_categories().await.unwrap(), cats);

    // PerHostSettingsStorage
    let host_store = FilePerHostSettingsStorage::new(paths.per_host_settings_file(), saver.clone());
    let hosts = vec![PerHostSettingsItem {
        host: "cdn.example.com".to_string(),
        username: Some("u".to_string()),
        password: Some("p".to_string()),
        user_agent: None,
        thread_count: Some(4),
        speed_limit: Some(1024 * 1024),
    }];
    host_store.set_all(&hosts).await.unwrap();
    assert_eq!(host_store.get_all().await.unwrap(), hosts);

    // AppSettingsStorage
    let settings_store = FileAppSettingsStorage::new(paths.app_settings_file(), saver.clone());
    let settings = AppSettings {
        api_port: 16161,
        use_speed_limit: SpeedLimitMode::Enabled,
        speed_limit: 512 * 1024,
        ..Default::default()
    };
    settings_store.save(&settings).await.unwrap();
    let loaded = settings_store.load().await.unwrap();
    assert_eq!(loaded.api_port, 16161);
    assert_eq!(loaded.to_download_settings().global_speed_limit, 512 * 1024);

    // ProxyStorage
    let proxy_store = FileProxyStorage::new(paths.proxy_file(), saver);
    let mut proxy_data = ProxyData {
        proxy_mode: ProxyMode::Manual,
        ..Default::default()
    };
    proxy_data.proxy_with_rules.proxy = ProxyConfig {
        proxy_type: ProxyType::Socks,
        host: "127.0.0.1".to_string(),
        port: 1080,
        username: None,
        password: None,
    };
    proxy_data
        .proxy_with_rules
        .rules
        .exclude_url_patterns
        .push("*.local*".to_string());
    proxy_store.save(&proxy_data).await.unwrap();
    let loaded_proxy = proxy_store.load().await.unwrap();
    assert_eq!(loaded_proxy, proxy_data);
    assert!(loaded_proxy
        .proxy_with_rules
        .rules
        .is_excluded("http://myhost.local/file"));
    assert_eq!(
        loaded_proxy.proxy_with_rules.proxy.to_url_string(),
        "socks5h://127.0.0.1:1080"
    );
}

#[tokio::test]
async fn missing_proxy_file_defaults_to_system_proxy_but_saved_direct_is_preserved() {
    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path());
    let store = FileProxyStorage::new(paths.proxy_file(), TransactionalFileSaver::new());

    // Core library default keeps Kotlin parity; fresh installs use Windows system proxy.
    assert_eq!(ProxyData::default().proxy_mode, ProxyMode::Direct);
    let fresh = store.load().await.unwrap();
    assert_eq!(fresh.proxy_mode, ProxyMode::UseSystem);

    let explicit_direct = ProxyData::default();
    store.save(&explicit_direct).await.unwrap();
    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.proxy_mode, ProxyMode::Direct);
}

#[tokio::test]
async fn settings_storage_recovers_per_field_and_tolerates_broken_json() {
    let tmp = TempDir::new().unwrap();
    let paths = StoragePaths::new(tmp.path());
    let store =
        FileAppSettingsStorage::new(paths.app_settings_file(), TransactionalFileSaver::new());
    fs::create_dir_all(paths.app_settings_file().parent().unwrap()).unwrap();
    fs::write(
        paths.app_settings_file(),
        r#"{
            "theme": "light",
            "thread_count": "not-a-number",
            "api_port": 70000,
            "speed_limit": 0,
            "min_part_size": 1,
            "default_download_folder": "D:/custom"
        }"#,
    )
    .unwrap();
    let loaded = store.load().await.unwrap();
    let defaults = AppSettings::default();
    assert_eq!(loaded.theme, "light");
    assert_eq!(loaded.default_download_folder, "D:/custom");
    assert_eq!(loaded.thread_count, defaults.thread_count);
    assert_eq!(loaded.api_port, defaults.api_port);
    assert!(loaded.auto_start_on_boot);
    assert_eq!(loaded.speed_limit, defaults.speed_limit);
    assert_eq!(loaded.min_part_size, defaults.min_part_size);

    fs::write(paths.app_settings_file(), "{ broken json").unwrap();
    let recovered = store.load().await.unwrap();
    assert_eq!(recovered, defaults);
}

// ---------------------------------------------------------------------------
// QueueManager & ScheduleTimes
// ---------------------------------------------------------------------------

#[tokio::test]
async fn queue_manager_crud_ordering_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let storage: Arc<dyn QueueStorage> = Arc::new(FileQueueStorage::new(
        tmp.path().join("queues"),
        TransactionalFileSaver::new(),
    ));
    let qm = QueueManager::new(storage.clone());
    qm.boot().await.unwrap();

    let main = qm.get_main_queue().unwrap();
    assert_eq!(main.id, DEFAULT_QUEUE_ID);
    assert_eq!(main.name, DEFAULT_QUEUE_NAME);
    assert!(!qm.can_delete(DEFAULT_QUEUE_ID));
    assert!(!qm.delete_queue(DEFAULT_QUEUE_ID).await.unwrap());

    let night = qm.add_queue("Night").await.unwrap();
    assert!(night.id > RESERVED_UNTIL_QUEUE_ID);
    assert!(qm.can_delete(night.id));

    qm.add_to_queue(main.id, 1).await.unwrap();
    qm.add_to_queue(main.id, 2).await.unwrap();
    qm.add_to_queue(main.id, 3).await.unwrap();
    qm.move_up(main.id, &[2, 3]).await.unwrap();
    assert_eq!(qm.get_queue(main.id).unwrap().queue_items, vec![2, 3, 1]);
    qm.move_down(main.id, &[2]).await.unwrap();
    assert_eq!(qm.get_queue(main.id).unwrap().queue_items, vec![3, 2, 1]);

    // Moving an item to another queue removes it from the previous queue.
    qm.add_to_queue(night.id, 2).await.unwrap();
    assert_eq!(qm.get_queue(main.id).unwrap().queue_items, vec![3, 1]);
    assert_eq!(qm.get_queue(night.id).unwrap().queue_items, vec![2]);
    assert_eq!(qm.find_item_in_queue(2), Some(night.id));

    // Reload from disk and verify persistence.
    let qm2 = QueueManager::new(storage);
    qm2.boot().await.unwrap();
    assert_eq!(qm2.get_queue(main.id).unwrap().queue_items, vec![3, 1]);
    assert_eq!(qm2.get_queue(night.id).unwrap().queue_items, vec![2]);

    assert!(qm2.delete_queue(night.id).await.unwrap());
    assert!(qm2.get_queue(night.id).is_none());
}

#[test]
fn schedule_times_next_occurrence_and_overnight_window() {
    // 2026-12-22 is a Tuesday.
    let now = Utc.from_utc_datetime(&NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(),
        NaiveTime::from_hms_opt(10, 0, 0).unwrap(),
    ));

    let mut days = BTreeSet::new();
    days.insert(DayOfWeek::Tuesday);
    days.insert(DayOfWeek::Thursday);
    let schedule = ScheduleTimes {
        days_of_week: days,
        start_time: NaiveTime::from_hms_opt(22, 0, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(6, 0, 0).unwrap(),
        enabled_start_time: true,
        enabled_end_time: true,
    };

    // Start time 22:00 is later today (offset 0).
    assert_eq!(
        schedule
            .nearest_day_offset(&now, schedule.start_time)
            .unwrap(),
        0
    );
    // End time 06:00 already passed today -> Thursday (offset 2).
    assert_eq!(
        schedule
            .nearest_day_offset(&now, schedule.end_time)
            .unwrap(),
        2
    );

    // Overnight window check: Tuesday 23:00 and Wednesday 02:00 are inside.
    let tue_night = Utc.from_utc_datetime(&NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(),
        NaiveTime::from_hms_opt(23, 0, 0).unwrap(),
    ));
    let wed_early = Utc.from_utc_datetime(&NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
        NaiveTime::from_hms_opt(2, 0, 0).unwrap(),
    ));
    let wed_day = Utc.from_utc_datetime(&NaiveDateTime::new(
        NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
        NaiveTime::from_hms_opt(12, 0, 0).unwrap(),
    ));
    assert!(schedule.is_within_window(&tue_night));
    assert!(schedule.is_within_window(&wed_early));
    assert!(!schedule.is_within_window(&wed_day));

    // Serde round-trip.
    let json = serde_json::to_string(&schedule).unwrap();
    let parsed: ScheduleTimes = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, schedule);

    // Empty days fails validation.
    let bad = ScheduleTimes {
        days_of_week: BTreeSet::new(),
        ..schedule
    };
    assert!(bad.validate().is_err());
}

// ---------------------------------------------------------------------------
// Categories
// ---------------------------------------------------------------------------

#[test]
fn default_categories_and_auto_categorize() {
    let cats = default_categories(Path::new(r"C:\Downloads"));
    assert_eq!(cats.len(), 6);
    assert_eq!(
        auto_categorize(&cats, "movie.MKV", None).map(|c| c.name.as_str()),
        Some("Videos")
    );
    assert_eq!(
        auto_categorize(&cats, "backup.tar.gz", None).map(|c| c.name.as_str()),
        Some("Compressed")
    );
    assert_eq!(
        auto_categorize(&cats, "setup.exe", None).map(|c| c.name.as_str()),
        Some("Programs")
    );
    assert_eq!(
        auto_categorize(&cats, "song.flac", None).map(|c| c.name.as_str()),
        Some("Music")
    );
    assert_eq!(
        auto_categorize(&cats, "photo.webp", None).map(|c| c.name.as_str()),
        Some("Pictures")
    );
    assert_eq!(
        auto_categorize(&cats, "report.PDF", None).map(|c| c.name.as_str()),
        Some("Documents")
    );
    assert!(auto_categorize(&cats, "readme.unknown", None).is_none());

    // URL pattern matching.
    let custom = vec![Category {
        id: 10,
        name: "GitHub Releases".to_string(),
        icon: "zip".to_string(),
        path: r"C:\Downloads\GH".to_string(),
        use_path: true,
        accepted_file_types: vec!["zip".to_string()],
        accepted_url_patterns: vec!["*github.com/*/releases/*".to_string()],
        items: vec![],
    }];
    assert!(auto_categorize(
        &custom,
        "app.zip",
        Some("https://github.com/org/repo/releases/download/v1/app.zip")
    )
    .is_some());
    assert!(auto_categorize(&custom, "app.zip", Some("https://other.example/app.zip")).is_none());
}

#[test]
fn rebase_category_paths_moves_children_of_previous_default_folder() {
    let base = std::env::temp_dir().join("abdm-rebase-fixture");
    let previous = base.join("Downloads").join("ABDM");
    let current = base.join("Downloads");
    let previous = previous.to_string_lossy().into_owned();
    let current = current.to_string_lossy().into_owned();

    let mut cats = default_categories(Path::new(&previous));
    let custom_path = base
        .join("Elsewhere")
        .join("Custom")
        .to_string_lossy()
        .into_owned();
    cats.push(Category {
        id: 6,
        name: "Custom".to_string(),
        icon: "folder".to_string(),
        path: custom_path.clone(),
        use_path: true,
        accepted_file_types: Vec::new(),
        accepted_url_patterns: Vec::new(),
        items: Vec::new(),
    });

    assert_eq!(rebase_category_paths(&mut cats, &previous, &current), 6);
    for (idx, expected_name) in [
        "Compressed",
        "Programs",
        "Videos",
        "Music",
        "Pictures",
        "Documents",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            cats[idx].path,
            Path::new(&current)
                .join(expected_name)
                .to_string_lossy()
                .into_owned()
        );
    }
    assert_eq!(cats[6].path, custom_path);

    let sibling = Path::new(&current)
        .join("ABDM-old")
        .join("Programs")
        .to_string_lossy()
        .into_owned();
    assert_eq!(rebase_path_from_prefix(&sibling, &previous, &current), None);
    assert_eq!(
        rebase_path_from_prefix(&previous, &previous, &current),
        Some(current.clone())
    );
    assert_eq!(rebase_category_paths(&mut cats, &previous, &current), 0);

    let mut startup_cats = default_categories(Path::new(&previous));
    let custom_in_old_root = Path::new(&previous)
        .join("CustomOld")
        .to_string_lossy()
        .into_owned();
    startup_cats.push(Category {
        id: 6,
        name: "CustomOld".to_string(),
        icon: "folder".to_string(),
        path: custom_in_old_root,
        use_path: true,
        accepted_file_types: Vec::new(),
        accepted_url_patterns: Vec::new(),
        items: Vec::new(),
    });
    assert_eq!(rebase_legacy_category_paths(&mut startup_cats, &current), 7);
    assert_eq!(
        startup_cats[1].path,
        Path::new(&current)
            .join("Programs")
            .to_string_lossy()
            .into_owned()
    );
    assert_eq!(
        startup_cats[6].path,
        Path::new(&current)
            .join("CustomOld")
            .to_string_lossy()
            .into_owned()
    );

    // Arbitrary legacy roots (not Downloads/ABDM) are inferred from the
    // built-in folder-name suffixes.
    let arbitrary_old = base.join("Portable").join("LegacySave");
    let arbitrary_old = arbitrary_old.to_string_lossy().into_owned();
    let mut arbitrary_cats = default_categories(Path::new(&arbitrary_old));
    assert_eq!(
        rebase_legacy_category_paths(&mut arbitrary_cats, &current),
        6
    );
    assert_eq!(
        arbitrary_cats[1].path,
        Path::new(&current)
            .join("Programs")
            .to_string_lossy()
            .into_owned()
    );

    // A single customized built-in category outside the current root is left
    // alone (needs at least two matching siblings to infer a legacy root).
    let mut single_custom = default_categories(Path::new(&current));
    let custom_tools = base
        .join("Tools")
        .join("Programs")
        .to_string_lossy()
        .into_owned();
    single_custom[1].path = custom_tools.clone();
    assert_eq!(
        rebase_legacy_category_paths(&mut single_custom, &current),
        0
    );
    assert_eq!(single_custom[1].path, custom_tools);

    #[cfg(windows)]
    {
        let lower_root = previous.to_lowercase();
        let category_path = format!(r"{lower_root}\Programs");
        assert_eq!(
            rebase_path_from_prefix(&category_path, &previous, &current),
            Some(
                Path::new(&current)
                    .join("Programs")
                    .to_string_lossy()
                    .into_owned()
            )
        );
    }
}

// ---------------------------------------------------------------------------
// Filename extraction & Windows sanitization
// ---------------------------------------------------------------------------

#[test]
fn content_disposition_and_url_filename_extraction() {
    // RFC 5987 UTF-8 takes precedence over ASCII filename, preserving `+`.
    let cd = r#"attachment; filename="fallback.txt"; filename*=UTF-8''%E4%B8%AD%E6%96%87+file%20name.pdf"#;
    assert_eq!(
        extract_file_name_from_content_disposition(cd).as_deref(),
        Some("中文+file name.pdf")
    );

    // Quoted filename with escaped quotes.
    assert_eq!(
        extract_file_name_from_content_disposition(r#"attachment; filename="hello world.zip""#)
            .as_deref(),
        Some("hello world.zip")
    );

    // Unquoted filename.
    assert_eq!(
        extract_file_name_from_content_disposition("inline; filename=report.csv").as_deref(),
        Some("report.csv")
    );

    // RFC 2047 Base64 MIME word.
    assert_eq!(
        extract_file_name_from_content_disposition(
            r#"attachment; filename="=?UTF-8?B?5rWL6K+V?=.txt""#
        )
        .as_deref(),
        Some("测试.txt")
    );

    // RFC 2047 Quoted-Printable MIME word.
    assert_eq!(
        extract_file_name_from_content_disposition(
            r#"attachment; filename="=?UTF-8?Q?my_file=20v1.zip?=""#
        )
        .as_deref(),
        Some("my file v1.zip")
    );

    // URL path extraction.
    assert_eq!(
        extract_file_name_from_url("https://example.com/dir/%E6%96%87%E4%BB%B6.zip?token=abc")
            .as_deref(),
        Some("文件.zip")
    );
    assert_eq!(extract_file_name_from_url("https://example.com/"), None);

    // Plain `filename=` must NOT perform percent-decoding (RFC 6266).
    assert_eq!(
        extract_file_name_from_content_disposition(r#"attachment; filename="report%20100%25.pdf""#)
            .as_deref(),
        Some("report%20100%25.pdf")
    );
    assert_eq!(
        extract_file_name_from_content_disposition(
            r#"attachment; filename="=?UTF-8?Q?a=2520b.txt?=""#
        )
        .as_deref(),
        Some("a%20b.txt")
    );
}

#[test]
fn sanitize_windows_filename_handles_illegal_and_reserved_names() {
    assert_eq!(
        sanitize_windows_filename(r#"dir/sub/a<b>c:d"e|f?g*h.txt"#),
        "a_b_c_d_e_f_g_h.txt"
    );
    assert_eq!(sanitize_windows_filename("CON"), "_CON");
    assert_eq!(sanitize_windows_filename("nul.txt"), "_nul.txt");
    assert_eq!(sanitize_windows_filename("com1.tar.gz"), "_com1.tar.gz");
    assert_eq!(sanitize_windows_filename("LPT9"), "_LPT9");
    assert_eq!(sanitize_windows_filename("trailing...   "), "trailing");
    assert_eq!(sanitize_windows_filename("   "), "download");
    assert_eq!(sanitize_windows_filename(".."), "download");
    assert!(is_valid_windows_filename("report_2026.pdf"));
    assert!(!is_valid_windows_filename("CON.txt"));
    assert!(!is_valid_windows_filename("bad:name.txt"));

    let long_name = format!("{}.zip", "a".repeat(300));
    let sanitized = sanitize_windows_filename(&long_name);
    assert!(sanitized.ends_with(".zip"));
    assert!(sanitized.encode_utf16().count() <= 255);

    // DEL (0x7F), C1 controls (0x80..=0x9F), and Unicode bidi controls must be replaced.
    assert_eq!(sanitize_windows_filename("foo\x7fbar.txt"), "foo_bar.txt");
    assert_eq!(
        sanitize_windows_filename("foo\u{0085}bar.txt"),
        "foo_bar.txt"
    );
    assert_eq!(
        sanitize_windows_filename("invoice\u{202E}fdp.exe"),
        "invoice_fdp.exe"
    );
    assert_eq!(
        sanitize_windows_filename("a\u{200E}b\u{200F}c\u{202A}d\u{2066}e\u{2069}f.bin"),
        "a_b_c_d_e_f.bin"
    );
    assert!(!is_valid_windows_filename("invoice\u{202E}fdp.exe"));
    assert!(!is_valid_windows_filename("foo\x7fbar.txt"));
}

// ---------------------------------------------------------------------------
// Content-Range parsing
// ---------------------------------------------------------------------------

#[test]
fn parse_content_range_variants() {
    assert_eq!(
        parse_content_range("bytes 0-99/1000"),
        Some(ContentRangeValue {
            range: Some((0, 99)),
            full_size: Some(1000)
        })
    );
    assert_eq!(
        parse_content_range("Bytes 100-199/*"),
        Some(ContentRangeValue {
            range: Some((100, 199)),
            full_size: None
        })
    );
    assert_eq!(
        parse_content_range("bytes */2048"),
        Some(ContentRangeValue {
            range: None,
            full_size: Some(2048)
        })
    );
    assert_eq!(
        parse_content_range("0-9/10"),
        Some(ContentRangeValue {
            range: Some((0, 9)),
            full_size: Some(10)
        })
    );
    assert_eq!(parse_content_range("bytes 20-10/100"), None);
    assert_eq!(parse_content_range("bytes 0-9/-5"), None);
    assert_eq!(parse_content_range("invalid"), None);
    assert_eq!(parse_content_range(""), None);
    assert_eq!(
        parse_content_range("bytes */*"),
        Some(ContentRangeValue {
            range: None,
            full_size: None
        })
    );
}

// ---------------------------------------------------------------------------
// Duplicate strategies & filter
// ---------------------------------------------------------------------------

#[test]
fn duplicate_strategies_and_path_filter() {
    let tmp = TempDir::new().unwrap();
    let existing = tmp.path().join("file.zip");
    fs::write(&existing, b"data").unwrap();

    // AddNumber returns file_1.zip
    let numbered = resolve_duplicate_path(&existing, OnDuplicateStrategy::AddNumber).unwrap();
    assert_eq!(numbered, tmp.path().join("file_1.zip"));
    fs::write(&numbered, b"data").unwrap();
    let numbered2 = resolve_duplicate_path(&existing, OnDuplicateStrategy::AddNumber).unwrap();
    assert_eq!(numbered2, tmp.path().join("file_2.zip"));

    // Override keeps original path.
    assert_eq!(
        resolve_duplicate_path(&existing, OnDuplicateStrategy::Override).unwrap(),
        existing
    );

    // Abort returns error.
    assert!(matches!(
        resolve_duplicate_path(&existing, OnDuplicateStrategy::Abort),
        Err(CoreError::DuplicateTarget(_))
    ));

    // Kotlin serde aliases work.
    assert_eq!(
        serde_json::from_str::<OnDuplicateStrategy>(r#""AddNumbered""#).unwrap(),
        OnDuplicateStrategy::AddNumber
    );
    assert_eq!(
        serde_json::from_str::<OnDuplicateStrategy>(r#""OverrideDownload""#).unwrap(),
        OnDuplicateStrategy::Override
    );

    // DuplicateFilterByPath
    let item: DownloadItem = HttpDownloadItem::from_credentials(
        HttpDownloadCredentials::new("https://example.com/file.zip"),
        1,
        tmp.path().to_string_lossy(),
        "FILE.ZIP",
    )
    .into();
    let filter = DuplicateFilterByPath::new(&existing);
    if cfg!(windows) {
        assert!(filter.is_duplicate(&item));
    }
}

// ---------------------------------------------------------------------------
// SpeedLimiter
// ---------------------------------------------------------------------------

#[test]
fn speed_limiter_deterministic_evaluation() {
    // 1000 B/s, wait_byte_count=100, max_byte_count=500.
    let limiter = SpeedLimiter::with_tuning(1000, 100, 500);
    assert_eq!(limiter.evaluate_at(0, 500), ThrottleDecision::Allow(500));
    // Bucket now full until 500ms; asking for 100 bytes at t=0 requires waiting 100ms.
    assert_eq!(
        limiter.evaluate_at(0, 100),
        ThrottleDecision::WaitNanos(100_000_000)
    );
    // At t=200ms, 200 bytes have refilled.
    assert_eq!(
        limiter.evaluate_at(200_000_000, 200),
        ThrottleDecision::Allow(200)
    );

    // Unlimited allows immediately.
    limiter.set_bytes_per_second(0);
    assert_eq!(
        limiter.evaluate_at(0, 10_000_000),
        ThrottleDecision::Allow(10_000_000)
    );
}

#[tokio::test]
async fn speed_limiter_async_throttles_throughput() {
    // 200 KiB/s, wait=1 KiB, max=2 KiB -> consuming 40 KiB should take ~190ms.
    let limiter = SpeedLimiter::with_tuning(200 * 1024, 1024, 2048);
    let start = Instant::now();
    limiter.consume(40 * 1024).await;
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(140),
        "expected throttling >= 140ms, got {elapsed:?}"
    );
}

// ---------------------------------------------------------------------------
// Storage fault tolerance
// ---------------------------------------------------------------------------

#[tokio::test]
async fn download_store_skips_corrupt_items_recovers_last_id_and_allocates_concurrently() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("downloads");
    let store = FileDownloadListStorage::new(&dir, TransactionalFileSaver::new());
    let item = |id: i64| {
        DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new(format!("https://example.com/{id}.bin")),
            id,
            r"C:\Downloads",
            format!("{id}.bin"),
        ))
    };

    let ids_of = |items: Vec<DownloadItem>| -> Vec<i64> { items.iter().map(|i| i.id()).collect() };

    store.add(&item(0)).await.unwrap();
    store.add(&item(1)).await.unwrap();
    assert_eq!(ids_of(store.get_all().await.unwrap()), vec![0, 1]);

    // Corrupt item JSON is skipped without hiding healthy entries.
    fs::write(dir.join("2.json"), b"{not valid json").unwrap();
    fs::write(dir.join("notes.txt"), b"ignored").unwrap();
    assert_eq!(ids_of(store.get_all().await.unwrap()), vec![0, 1]);

    // Corrupt last_id.txt is recomputed from existing item files.
    fs::write(dir.join("last_id.txt"), b"garbage").unwrap();
    assert_eq!(store.get_last_id().await.unwrap(), 2);
    assert_eq!(store.next_id().await.unwrap(), 3);

    // add() also recovers when last_id.txt is corrupt and advances the counter.
    fs::write(dir.join("last_id.txt"), b"garbage").unwrap();
    store.add(&item(5)).await.unwrap();
    assert_eq!(store.get_last_id().await.unwrap(), 5);

    // Concurrent next_id calls are serialized and never repeat.
    let store = Arc::new(store);
    let mut handles = Vec::new();
    for _ in 0..16 {
        let s = Arc::clone(&store);
        handles.push(tokio::spawn(async move { s.next_id().await.unwrap() }));
    }
    let mut ids = Vec::new();
    for h in handles {
        ids.push(h.await.unwrap());
    }
    ids.sort_unstable();
    assert_eq!(ids, (6..=21).collect::<Vec<_>>());
}

#[tokio::test]
async fn queue_store_skips_corrupt_files_and_delete_all_is_idempotent() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("queues");
    let store = FileQueueStorage::new(&dir, TransactionalFileSaver::new());

    // Deleting when the queues directory does not exist is a no-op.
    store.delete_all_queues().await.unwrap();

    let q1 = QueueModel::new(1, "Main");
    let q2 = QueueModel::new(2, "Night");
    store
        .set_all_queues(&[q1.clone(), q2.clone()])
        .await
        .unwrap();
    assert_eq!(
        store.get_all_queues().await.unwrap(),
        vec![q1.clone(), q2.clone()]
    );

    fs::write(dir.join("3.json"), b"{broken").unwrap();
    fs::write(dir.join("keep.txt"), b"keep").unwrap();
    assert_eq!(store.get_all_queues().await.unwrap(), vec![q1, q2]);

    // Full replacement removes old json files but leaves non-queue files alone.
    let q9 = QueueModel::new(9, "Replaced");
    store
        .set_all_queues(std::slice::from_ref(&q9))
        .await
        .unwrap();
    assert_eq!(store.get_all_queues().await.unwrap(), vec![q9]);
    assert!(dir.join("keep.txt").exists());

    store.delete_all_queues().await.unwrap();
    assert!(store.get_all_queue_ids().await.unwrap().is_empty());
    store.delete_all_queues().await.unwrap();
    assert!(dir.join("keep.txt").exists());
}

#[tokio::test]
async fn part_store_clear_is_idempotent_and_get_parts_handles_missing_and_corrupt_files() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("parts");
    let store = FilePartListStorage::new(&dir, TransactionalFileSaver::new());

    // clear() on a missing directory succeeds; missing ids return None.
    store.clear().await.unwrap();
    assert!(store.get_parts(42).await.unwrap().is_none());

    let ranged = Parts::Ranged {
        list: vec![RangedPart::new(0, Some(9))],
    };
    store.set_parts(1, &ranged).await.unwrap();
    fs::write(dir.join("2.json"), b"{broken").unwrap();

    // Corrupt part files surface a JSON error instead of being silently dropped.
    assert!(matches!(store.get_parts(2).await, Err(CoreError::Json(_))));

    store.clear().await.unwrap();
    assert!(store.get_parts(1).await.unwrap().is_none());
    assert!(!dir.join("1.json").exists());
    assert!(dir.exists());
    // Idempotent second call.
    store.clear().await.unwrap();
}
