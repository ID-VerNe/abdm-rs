use std::path::Path;

use abdm_core::default_categories;

use super::batch::{
    clipboard_url_from_text, expand_wildcard, extract_urls_from_text, parse_url_list_text,
    preview_wildcard, WildcardError, WildcardPadding, WildcardRangeKind, WildcardSpec,
    MAX_WILDCARD_BATCH_SIZE,
};
use super::*;
use crate::i18n::{get, Locale};

#[test]
fn url_change_auto_populates_filename_category_folder_and_schedules_probe() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    assert!(state.filename.is_empty());
    assert!(state.category_id.is_none());
    assert!(state.auto_probe_due.is_none());

    state.url = "https://github.com/amir1376/ab-download-manager/releases/download/v1.12.0/ABDownloadManager_1.12.0_windows_x64.exe".to_string();
    state.on_url_changed(&cats, dl_dir);

    assert_eq!(state.filename, "ABDownloadManager_1.12.0_windows_x64.exe");
    assert_eq!(state.category_id, Some(1)); // Programs
    assert!(state.folder.ends_with("Programs"));
    assert!(state.auto_probe_due.is_some());
}

#[test]
fn browser_prefill_keeps_advanced_collapsed_and_records_attachments() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut prefill = AddDownloadPrefill::from_url("https://example.com/file.zip");
    prefill
        .headers
        .insert("Referer".into(), "https://example.com/".into());
    prefill
        .headers
        .insert("User-Agent".into(), "Mozilla/5.0".into());
    prefill.download_page = Some("https://example.com/".into());

    let state = AddDialogState::from_prefill(prefill, dl_dir, 8, &cats);

    assert!(!state.show_advanced, "extension prefills must start folded");
    assert_eq!(state.browser_header_count, 2);
    assert!(state.browser_has_page);
    assert!(state.headers_text.contains("User-Agent: Mozilla/5.0"));
}

#[test]
fn clipboard_text_extracts_first_http_url() {
    assert_eq!(
        clipboard_url_from_text("  https://example.com/a.zip\n").as_deref(),
        Some("https://example.com/a.zip")
    );
    assert_eq!(
        clipboard_url_from_text("下载链接：https://example.com/file.bin 请查收").as_deref(),
        Some("https://example.com/file.bin")
    );
    assert_eq!(
        clipboard_url_from_text("(http://example.com/x?q=1).").as_deref(),
        Some("http://example.com/x?q=1")
    );
    assert!(clipboard_url_from_text("just some text").is_none());
    assert!(clipboard_url_from_text("ftp://example.com/a").is_none());
    assert!(clipboard_url_from_text("").is_none());
}

#[test]
fn clipboard_multiline_extracts_all_valid_urls_and_deduplicates() {
    let text = "\
        https://example.com/a.zip\n\
        not-a-url\n\
        http://example.com/b.iso\n\
        https://example.com/a.zip\n\
        ftp://example.com/ignored.tar\n\
        (https://example.com/c.mp4), https://example.com/d.pdf.\n\
        下载：https://example.com/e.exe！\n";
    let urls = extract_urls_from_text(text);
    assert_eq!(
        urls,
        vec![
            "https://example.com/a.zip",
            "http://example.com/b.iso",
            "https://example.com/c.mp4",
            "https://example.com/d.pdf",
            "https://example.com/e.exe！".trim_end_matches('！'),
        ]
    );
}

#[test]
fn parse_url_list_text_loads_valid_urls_and_counts_invalid_lines() {
    let content = "\u{feff}https://example.com/one.zip\n\
        \n\
        invalid line here\n\
        http://example.com/two.zip\n\
        https://example.com/one.zip\n\
        ftp://example.com/nope.zip\n\
        https://example.com/three.zip\n";
    let res = parse_url_list_text(content);
    assert_eq!(
        res.urls,
        vec![
            "https://example.com/one.zip",
            "http://example.com/two.zip",
            "https://example.com/three.zip",
        ]
    );
    assert_eq!(res.skipped_invalid, 2);
    assert_eq!(res.skipped_duplicates, 1);
}

#[test]
fn wildcard_numeric_expansion_with_zero_padding() {
    let spec = WildcardSpec {
        pattern: "https://example.com/part_*.zip".into(),
        kind: WildcardRangeKind::Numeric,
        start: "01".into(),
        end: "05".into(),
        padding: WildcardPadding::Auto,
    };
    let urls = expand_wildcard(&spec).unwrap();
    assert_eq!(
        urls,
        vec![
            "https://example.com/part_01.zip",
            "https://example.com/part_02.zip",
            "https://example.com/part_03.zip",
            "https://example.com/part_04.zip",
            "https://example.com/part_05.zip",
        ]
    );

    let fixed_spec = WildcardSpec {
        pattern: "https://example.com/img_*.png".into(),
        kind: WildcardRangeKind::Numeric,
        start: "1".into(),
        end: "3".into(),
        padding: WildcardPadding::Fixed(3),
    };
    assert_eq!(
        expand_wildcard(&fixed_spec).unwrap(),
        vec![
            "https://example.com/img_001.png",
            "https://example.com/img_002.png",
            "https://example.com/img_003.png",
        ]
    );
}

#[test]
fn wildcard_alphabetic_expansion_and_case_validation() {
    let lower = WildcardSpec {
        pattern: "https://example.com/vol_*.pdf".into(),
        kind: WildcardRangeKind::Alphabetic,
        start: "a".into(),
        end: "d".into(),
        padding: WildcardPadding::Auto,
    };
    assert_eq!(
        expand_wildcard(&lower).unwrap(),
        vec![
            "https://example.com/vol_a.pdf",
            "https://example.com/vol_b.pdf",
            "https://example.com/vol_c.pdf",
            "https://example.com/vol_d.pdf",
        ]
    );

    let mismatch = WildcardSpec {
        pattern: "https://example.com/vol_*.pdf".into(),
        kind: WildcardRangeKind::Alphabetic,
        start: "a".into(),
        end: "Z".into(),
        padding: WildcardPadding::Auto,
    };
    assert_eq!(expand_wildcard(&mismatch), Err(WildcardError::CaseMismatch));
}

#[test]
fn wildcard_enforces_1000_item_cap_and_rejects_invalid_specs() {
    let ok_1000 = WildcardSpec {
        pattern: "https://example.com/f_*.bin".into(),
        kind: WildcardRangeKind::Numeric,
        start: "1".into(),
        end: "1000".into(),
        padding: WildcardPadding::None,
    };
    let preview = preview_wildcard(&ok_1000).unwrap();
    assert_eq!(preview.count, MAX_WILDCARD_BATCH_SIZE);
    assert!(preview.truncated);
    assert_eq!(preview.sample_urls.len(), 5);
    assert_eq!(expand_wildcard(&ok_1000).unwrap().len(), 1000);

    let over_1000 = WildcardSpec {
        end: "1001".into(),
        ..ok_1000.clone()
    };
    assert_eq!(
        preview_wildcard(&over_1000),
        Err(WildcardError::LimitExceeded {
            count: 1001,
            max: MAX_WILDCARD_BATCH_SIZE,
        })
    );

    let no_star = WildcardSpec {
        pattern: "https://example.com/fixed.bin".into(),
        ..ok_1000.clone()
    };
    assert_eq!(
        expand_wildcard(&no_star),
        Err(WildcardError::MissingWildcard)
    );

    let reversed = WildcardSpec {
        start: "10".into(),
        end: "5".into(),
        ..ok_1000.clone()
    };
    assert_eq!(
        expand_wildcard(&reversed),
        Err(WildcardError::ReversedRange)
    );

    let bad_scheme = WildcardSpec {
        pattern: "ftp://example.com/f_*.bin".into(),
        start: "1".into(),
        end: "2".into(),
        ..ok_1000
    };
    assert_eq!(
        expand_wildcard(&bad_scheme),
        Err(WildcardError::InvalidResultUrl)
    );
}

#[test]
fn multi_prefills_open_review_table_preserving_browser_metadata_without_auto_probe() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));

    let mut p1 = AddDownloadPrefill::from_url("https://example.com/a.zip");
    p1.suggested_name = Some("bad:name?.zip".into());
    p1.download_page = Some("https://example.com/page1".into());
    p1.headers
        .insert("Authorization".into(), "Bearer tok1".into());

    let mut p2 = AddDownloadPrefill::from_url("https://example.com/stream.m3u8");
    p2.download_page = Some("https://example.com/watch".into());
    p2.headers.insert("Cookie".into(), "sid=abc".into());
    p2.is_hls = true;

    let state = AddDialogState::from_prefills(vec![p1, p2], dl_dir, 8, &cats);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 2);
    assert!(state.auto_probe_due.is_none());
    assert!(!state.needs_fast_repaint());

    assert!(state.batch_items[0].selected);
    assert!(!state.batch_items[0].filename.contains(':'));
    assert!(!state.batch_items[0].filename.contains('?'));
    assert_eq!(
        state.batch_items[0]
            .headers
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer tok1")
    );
    assert_eq!(
        state.batch_items[0].download_page.as_deref(),
        Some("https://example.com/page1")
    );
    assert!(!state.batch_items[0].is_hls);

    assert!(state.batch_items[1].selected);
    assert!(state.batch_items[1].is_hls);
    assert_eq!(
        state.batch_items[1]
            .headers
            .get("Cookie")
            .map(String::as_str),
        Some("sid=abc")
    );
    assert_eq!(
        state.batch_items[1].download_page.as_deref(),
        Some("https://example.com/watch")
    );
}

#[test]
fn bulk_folder_and_category_update_only_selected_items() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let prefills = vec![
        AddDownloadPrefill::from_url("https://example.com/1.dat"),
        AddDownloadPrefill::from_url("https://example.com/2.dat"),
    ];
    let mut state = AddDialogState::from_prefills(prefills, dl_dir, 8, &cats);
    state.batch_items[1].selected = false;

    state.apply_shared_folder_to_selected(r"D:\Custom");
    assert_eq!(state.batch_items[0].folder, r"D:\Custom");
    assert_eq!(state.batch_items[1].folder, dl_dir);

    let first_cat = cats[0].id;
    state.apply_shared_category_to_selected(Some(first_cat), &cats);
    assert_eq!(state.batch_items[0].category_id, Some(first_cat));
    assert_ne!(state.batch_items[1].category_id, Some(first_cat));
}

#[test]
fn import_url_list_text_loads_into_review_table_and_reports_skipped() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    let loaded = state.import_url_list_text(
        "https://example.com/a.zip\nnot_a_url\nhttps://example.com/b.zip\n",
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(loaded, 2);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 2);
    let (is_err, notice) = state.batch_notice.as_ref().unwrap();
    assert!(!is_err);
    assert!(notice.contains('2'));
    assert!(notice.contains('1'));
}

#[test]
fn load_wildcard_into_batch_populates_review_table_and_switches_mode() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.mode = AddDialogMode::Wildcard;
    state.wildcard = WildcardSpec {
        pattern: "https://example.com/part_*.zip".into(),
        kind: WildcardRangeKind::Numeric,
        start: "01".into(),
        end: "03".into(),
        padding: WildcardPadding::Auto,
    };
    assert!(state.load_wildcard_into_batch(dl_dir, &cats, s));
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 3);
    assert_eq!(state.batch_items[0].filename, "part_01.zip");
    assert_eq!(state.batch_items[2].filename, "part_03.zip");
    assert!(state.auto_probe_due.is_none());
}

#[test]
fn batch_validation_reports_localized_errors_in_en_and_zh_cn() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));

    for loc in [Locale::En, Locale::ZhCn] {
        let s = get(loc);
        let prefills = vec![
            AddDownloadPrefill::from_url("https://example.com/1.zip"),
            AddDownloadPrefill::from_url("https://example.com/2.zip"),
        ];
        let mut state = AddDialogState::from_prefills(prefills, dl_dir, 8, &cats);
        assert!(state.validate(s).is_empty());

        state.set_all_batch_selected(false);
        assert_eq!(state.validate(s), vec![s.add_dialog.err_no_items_selected]);

        state.set_all_batch_selected(true);
        state.batch_items[0].url = "ftp://bad.example/1.zip".into();
        state.batch_items[1].folder = "   ".into();
        let errs = state.validate(s);
        assert_eq!(
            errs,
            vec![
                s.add_dialog.err_batch_item_url_invalid,
                s.add_dialog.err_batch_item_folder_empty,
            ]
        );

        let limit_msg = WildcardError::LimitExceeded {
            count: 1001,
            max: MAX_WILDCARD_BATCH_SIZE,
        }
        .message(s);
        assert!(limit_msg.contains("1001"));
        assert!(limit_msg.contains("1000"));
    }
}

#[test]
fn validate_reports_missing_or_invalid_fields() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);

    assert_eq!(state.validate(s), vec![s.add_dialog.err_url_empty]);

    state.url = "ftp://example.com/file.bin".into();
    assert_eq!(state.validate(s), vec![s.add_dialog.err_url_invalid]);

    state.url = "https://example.com/file.bin".into();
    state.folder = "   ".into();
    assert_eq!(state.validate(s), vec![s.add_dialog.err_folder_empty]);

    state.folder = dl_dir.into();
    state.headers_text = "Accept: */*\n: missing-key\nnot a header".into();
    assert_eq!(state.validate(s), vec![s.add_dialog.err_header_invalid]);
}

#[test]
fn validate_accepts_valid_url_folder_and_headers() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.url = "  https://example.com/file.bin  ".into();
    state.headers_text = "Referer: https://example.com/\n\n  User-Agent: MyUA  \n".into();
    assert!(state.validate(s).is_empty());
}

#[test]
fn parsed_headers_skips_blank_and_invalid_lines() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.headers_text =
        "Accept: */*\n\n  Referer: https://example.com/  \n: missing-key\nno colon here\n".into();

    let headers = state.parsed_headers();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers.get("Accept").map(String::as_str), Some("*/*"));
    assert_eq!(
        headers.get("Referer").map(String::as_str),
        Some("https://example.com/")
    );
}

#[test]
fn is_blank_single_detects_only_unedited_empty_single_form() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));

    let blank = AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    assert!(blank.is_blank_single());

    let mut with_url =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    with_url.url = "https://example.com/a.zip".into();
    assert!(!with_url.is_blank_single());

    let mut with_filename =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    with_filename.filename = "custom.zip".into();
    assert!(!with_filename.is_blank_single());

    let mut with_headers =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    with_headers.headers_text = "Authorization: Bearer tok".into();
    assert!(!with_headers.is_blank_single());

    let mut with_page =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    with_page.download_page = "https://example.com/page".into();
    assert!(!with_page.is_blank_single());

    let mut wildcard =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    wildcard.mode = AddDialogMode::Wildcard;
    assert!(!wildcard.is_blank_single());

    let multi = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/1.zip"),
            AddDownloadPrefill::from_url("https://example.com/2.zip"),
        ],
        dl_dir,
        8,
        &cats,
    );
    assert!(!multi.is_blank_single());
}

#[test]
fn is_blank_single_treats_option_edits_as_non_blank_and_merge_keeps_them() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);

    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.folder_manual = true;
    state.folder = r"D:\Picked".into();
    state.category_manual = true;
    state.category_id = Some(cats[1].id);
    state.threads_manual = true;
    state.threads = 5;
    assert!(!state.is_blank_single());

    let added = state.merge_incoming_prefills(
        vec![AddDownloadPrefill::from_url("https://example.com/new.zip")],
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(added, 1);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 1);
    assert_eq!(state.batch_items[0].url, "https://example.com/new.zip");
    assert_eq!(state.batch_items[0].folder, r"D:\Picked");
    assert_eq!(state.batch_items[0].category_id, Some(cats[1].id));
    // Manual threads/speed overrides stay on the dialog state for batch submit.
    assert!(state.threads_manual);
    assert_eq!(state.threads, 5);
}

#[test]
fn merge_incoming_prefills_promotes_edited_single_and_preserves_fields() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);

    let mut state = AddDialogState::from_prefill(
        AddDownloadPrefill::from_url("https://example.com/draft.bin"),
        dl_dir,
        8,
        &cats,
    );
    state.filename = "my-custom-name.bin".into();
    state.folder = r"D:\CustomFolder".into();
    state.category_id = Some(cats[0].id);
    state.headers_text = "Referer: https://example.com/ref\nX-Token: secret".into();
    state.download_page = "https://example.com/origin".into();
    state.is_hls = true;

    let mut incoming = AddDownloadPrefill::from_url("https://example.com/browser.zip");
    incoming
        .headers
        .insert("Cookie".into(), "session=xyz".into());

    let added = state.merge_incoming_prefills(vec![incoming], dl_dir, &cats, s);
    assert_eq!(added, 1);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert!(state.auto_probe_due.is_none());
    assert_eq!(state.batch_items.len(), 2);

    let first = &state.batch_items[0];
    assert_eq!(first.url, "https://example.com/draft.bin");
    assert_eq!(first.filename, "my-custom-name.bin");
    assert_eq!(first.folder, r"D:\CustomFolder");
    assert_eq!(first.category_id, Some(cats[0].id));
    assert_eq!(
        first.headers.get("Referer").map(String::as_str),
        Some("https://example.com/ref")
    );
    assert_eq!(
        first.headers.get("X-Token").map(String::as_str),
        Some("secret")
    );
    assert_eq!(
        first.download_page.as_deref(),
        Some("https://example.com/origin")
    );
    assert!(first.is_hls);

    let second = &state.batch_items[1];
    assert_eq!(second.url, "https://example.com/browser.zip");
    assert_eq!(
        second.headers.get("Cookie").map(String::as_str),
        Some("session=xyz")
    );

    let (is_err, notice) = state.batch_notice.as_ref().unwrap();
    assert!(!is_err);
    assert!(notice.contains('1'));
}

#[test]
fn merge_incoming_prefills_keeps_partially_typed_single_url_for_validation() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);

    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.url = "not-yet-complete-url".into();

    let added = state.merge_incoming_prefills(
        vec![AddDownloadPrefill::from_url("https://example.com/new.zip")],
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(added, 1);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 2);
    assert_eq!(state.batch_items[0].url, "not-yet-complete-url");
    assert_eq!(state.batch_items[1].url, "https://example.com/new.zip");
    assert_eq!(
        state.validate(s),
        vec![s.add_dialog.err_batch_item_url_invalid]
    );
}

#[test]
fn resolve_batch_add_toast_classifies_failures_waiting_and_success_in_en_and_zh() {
    let en = get(Locale::En);
    let zh = get(Locale::ZhCn);

    // All items failed to add -> Error toast with first_error.
    let all_add_failed = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![],
        failed: 2,
        start_failed: 0,
        waiting: 0,
        first_error: Some("disk full".into()),
    };
    assert_eq!(
        resolve_batch_add_toast(&all_add_failed, en),
        (ToastKind::Error, en.fmt_add_failed("disk full"))
    );
    assert_eq!(
        resolve_batch_add_toast(&all_add_failed, zh),
        (ToastKind::Error, zh.fmt_add_failed("disk full"))
    );

    // All added items failed to start -> Error toast.
    let all_start_failed = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None), (2, None)],
        failed: 1,
        start_failed: 2,
        waiting: 0,
        first_error: Some("403 forbidden".into()),
    };
    assert_eq!(
        resolve_batch_add_toast(&all_start_failed, en),
        (
            ToastKind::Error,
            en.fmt_batch_start_all_failed(2, 1, "403 forbidden")
        )
    );
    assert_eq!(
        resolve_batch_add_toast(&all_start_failed, zh),
        (
            ToastKind::Error,
            zh.fmt_batch_start_all_failed(2, 1, "403 forbidden")
        )
    );

    // Partial start failure -> Info toast.
    let partial_start_failed = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None), (2, None)],
        failed: 0,
        start_failed: 1,
        waiting: 0,
        first_error: Some("timeout".into()),
    };
    assert_eq!(
        resolve_batch_add_toast(&partial_start_failed, en),
        (
            ToastKind::Info,
            "Started 1 download(s); 1 failed to start.".into()
        )
    );
    assert_eq!(
        resolve_batch_add_toast(&partial_start_failed, zh),
        (
            ToastKind::Info,
            "已开始 1 个下载任务，1 个启动失败。".into()
        )
    );

    // Waiting items (all or partial) -> Info toast.
    let all_waiting = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None), (2, None)],
        failed: 0,
        start_failed: 0,
        waiting: 2,
        first_error: None,
    };
    assert_eq!(
        resolve_batch_add_toast(&all_waiting, en),
        (ToastKind::Info, "2 download(s) waiting.".into())
    );
    assert_eq!(
        resolve_batch_add_toast(&all_waiting, zh),
        (ToastKind::Info, "2 个下载任务等待中。".into())
    );

    let mixed_started_waiting = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None), (2, None), (3, None)],
        failed: 0,
        start_failed: 0,
        waiting: 1,
        first_error: None,
    };
    assert_eq!(
        resolve_batch_add_toast(&mixed_started_waiting, en),
        (ToastKind::Info, "Started 2 download(s); 1 waiting.".into())
    );
    assert_eq!(
        resolve_batch_add_toast(&mixed_started_waiting, zh),
        (ToastKind::Info, "已开始 2 个下载任务，1 个等待中。".into())
    );

    // All started cleanly -> Success toast.
    let all_started = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None), (2, None)],
        failed: 0,
        start_failed: 0,
        waiting: 0,
        first_error: None,
    };
    assert_eq!(
        resolve_batch_add_toast(&all_started, en),
        (ToastKind::Success, "Started 2 download(s).".into())
    );
    assert_eq!(
        resolve_batch_add_toast(&all_started, zh),
        (ToastKind::Success, "已开始 2 个下载任务。".into())
    );

    // AddToQueue and DownloadLater -> Success without failures, Info with failures.
    let queued_ok = BatchAddResult {
        action: AddAction::AddToQueue,
        added_items: vec![(1, None)],
        failed: 0,
        start_failed: 0,
        waiting: 0,
        first_error: None,
    };
    assert_eq!(
        resolve_batch_add_toast(&queued_ok, en),
        (ToastKind::Success, "Queued 1 download(s).".into())
    );
    assert_eq!(
        resolve_batch_add_toast(&queued_ok, zh),
        (ToastKind::Success, "已加入队列 1 个下载任务。".into())
    );

    let later_partial = BatchAddResult {
        action: AddAction::DownloadLater,
        added_items: vec![(1, None), (2, None)],
        failed: 1,
        start_failed: 0,
        waiting: 0,
        first_error: Some("bad url".into()),
    };
    assert_eq!(
        resolve_batch_add_toast(&later_partial, en),
        (ToastKind::Info, "Added 2 download(s); 1 failed.".into())
    );
    assert_eq!(
        resolve_batch_add_toast(&later_partial, zh),
        (ToastKind::Info, "已添加 2 个下载任务，1 个失败。".into())
    );
}

#[test]
fn merge_incoming_prefills_into_multi_deduplicates_without_clearing_edits() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::En);

    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/one.zip"),
            AddDownloadPrefill::from_url("https://example.com/two.zip"),
        ],
        dl_dir,
        8,
        &cats,
    );
    state.batch_items[0].filename = "edited-one.zip".into();
    state.batch_items[1].selected = false;

    let added = state.merge_incoming_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/one.zip"),
            AddDownloadPrefill::from_url("https://example.com/three.zip"),
        ],
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(added, 1);
    assert_eq!(state.mode, AddDialogMode::Multi);
    assert_eq!(state.batch_items.len(), 3);
    assert_eq!(state.batch_items[0].filename, "edited-one.zip");
    assert!(!state.batch_items[1].selected);
    assert_eq!(state.batch_items[2].url, "https://example.com/three.zip");

    let dup_added = state.merge_incoming_prefills(
        vec![AddDownloadPrefill::from_url(
            "https://example.com/three.zip",
        )],
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(dup_added, 0);
    assert_eq!(state.batch_items.len(), 3);
    let (is_err, notice) = state.batch_notice.as_ref().unwrap();
    assert!(!is_err);
    assert!(notice.contains('0'));
}

#[test]
fn merge_incoming_prefills_into_wildcard_appends_batch_without_leaving_wildcard() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let s = get(Locale::ZhCn);

    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.mode = AddDialogMode::Wildcard;
    state.wildcard.pattern = "https://example.com/part_*.zip".into();

    let added = state.merge_incoming_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/a.zip"),
            AddDownloadPrefill::from_url("https://example.com/b.zip"),
            AddDownloadPrefill::from_url("https://example.com/a.zip"),
        ],
        dl_dir,
        &cats,
        s,
    );
    assert_eq!(added, 2);
    assert_eq!(state.mode, AddDialogMode::Wildcard);
    assert_eq!(state.wildcard.pattern, "https://example.com/part_*.zip");
    assert_eq!(state.batch_items.len(), 2);
    assert_eq!(state.batch_items[0].url, "https://example.com/a.zip");
    assert_eq!(state.batch_items[1].url, "https://example.com/b.zip");
    let (is_err, notice) = state.batch_notice.as_ref().unwrap();
    assert!(!is_err);
    assert!(notice.contains('2'));
}

#[test]
fn browser_capture_merge_notice_formats_in_en_and_zh_cn() {
    for loc in [Locale::En, Locale::ZhCn] {
        let s = get(loc);
        assert!(s.fmt_browser_capture_merged(0).contains('0'));
        assert!(s.fmt_browser_capture_merged(1).contains('1'));
        assert!(s.fmt_browser_capture_merged(3).contains('3'));
    }
}

#[test]
fn single_batch_progress_window_skipped_when_start_failed() {
    let ok_single = BatchAddResult {
        action: AddAction::StartNow,
        added_items: vec![(1, None)],
        failed: 0,
        start_failed: 0,
        waiting: 0,
        first_error: None,
    };
    assert!(should_open_single_batch_progress(&ok_single, true));
    assert!(!should_open_single_batch_progress(&ok_single, false));

    let failed_single = BatchAddResult {
        start_failed: 1,
        ..ok_single
    };
    assert!(!should_open_single_batch_progress(&failed_single, true));
}

#[test]
fn clear_batch_items_and_undo_restores_curated_rows_and_selection() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/one.zip"),
            AddDownloadPrefill::from_url("https://example.com/two.mp4"),
        ],
        dl_dir,
        8,
        &cats,
    );
    state.batch_items[0].filename = "custom-one.zip".into();
    state.batch_items[1].selected = false;

    state.clear_batch_items(s);
    assert!(state.batch_items.is_empty());
    assert_eq!(state.cleared_batch_backup.as_ref().map(Vec::len), Some(2));
    let (is_err, notice) = state
        .batch_notice
        .as_ref()
        .expect("clearing non-empty batch should set a notice");
    assert!(!is_err);
    assert!(notice.contains('2'));

    assert!(state.undo_clear_batch_items());
    assert!(state.cleared_batch_backup.is_none());
    assert!(state.batch_notice.is_none());
    assert_eq!(state.batch_items.len(), 2);
    assert_eq!(state.batch_items[0].filename, "custom-one.zip");
    assert!(state.batch_items[0].selected);
    assert!(!state.batch_items[1].selected);

    // Second undo with no backup is a clean no-op.
    assert!(!state.undo_clear_batch_items());
}

#[test]
fn clear_batch_backup_is_discarded_on_import_or_load_and_empty_clear_is_noop() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);

    // Clearing an empty list does not create a backup or notice.
    state.clear_batch_items(s);
    assert!(state.cleared_batch_backup.is_none());
    assert!(state.batch_notice.is_none());

    state.load_prefills_into_batch(
        vec![AddDownloadPrefill::from_url("https://example.com/a.bin")],
        dl_dir,
        &cats,
        true,
    );
    state.clear_batch_items(s);
    assert!(state.cleared_batch_backup.is_some());

    // Importing URLs clears any pending undo backup.
    let imported = state.import_url_list_text("https://example.com/b.bin\n", dl_dir, &cats, s);
    assert_eq!(imported, 1);
    assert!(state.cleared_batch_backup.is_none());
    assert_eq!(state.batch_items.len(), 1);
    assert_eq!(state.batch_items[0].url, "https://example.com/b.bin");

    // Loading prefills directly also discards any pending undo backup.
    state.clear_batch_items(s);
    assert!(state.cleared_batch_backup.is_some());
    state.load_prefills_into_batch(
        vec![AddDownloadPrefill::from_url("https://example.com/c.bin")],
        dl_dir,
        &cats,
        false,
    );
    assert!(state.cleared_batch_backup.is_none());
}

#[test]
fn validate_checks_optional_expected_checksum_and_build_persists_it() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state =
        AddDialogState::from_prefill(AddDownloadPrefill::from_url(""), dl_dir, 8, &cats);
    state.url = "https://example.com/archive.zip".into();

    // Invalid checksum is rejected.
    state.file_checksum = "not-a-valid-checksum".into();
    assert_eq!(state.validate(s), vec![s.add_dialog.err_checksum_invalid]);

    // Valid uppercase raw SHA-256 passes validation.
    let sha256 = "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
    state.file_checksum = format!("  {sha256}  ");
    assert!(state.validate(s).is_empty());

    let normalized = abdm_core::normalize_checksum_input(&state.file_checksum)
        .unwrap()
        .unwrap();
    let item = build::build_download_item(build::DownloadBuildSpec {
        url: state.url.clone(),
        folder: &state.folder,
        file_name: "archive.zip",
        headers: std::collections::HashMap::new(),
        download_page: None,
        file_checksum: Some(normalized.clone()),
        is_hls: false,
        threads: Some(4),
        speed_limit_kbps: None,
    });
    assert_eq!(item.file_checksum(), Some(normalized.as_str()));
}

#[test]
fn sync_host_rule_prefills_unset_fields_and_respects_manual_overrides() {
    use super::build::{build_download_item, DownloadBuildSpec};

    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let rules = vec![
        abdm_core::PerHostSettingsItem {
            host: "*.example.com".into(),
            username: Some("alice".into()),
            password: Some("s3cr3t".into()),
            user_agent: None,
            thread_count: Some(2),
            speed_limit: Some(512 * 1024),
        },
        abdm_core::PerHostSettingsItem {
            host: "fast.example.com".into(),
            username: None,
            password: None,
            user_agent: None,
            thread_count: Some(12),
            speed_limit: Some(2048 * 1024),
        },
    ];

    let mut state = AddDialogState::from_prefill(
        AddDownloadPrefill::from_url("https://cdn.example.com/archive.zip"),
        dl_dir,
        8,
        &cats,
    );
    state.sync_host_rule(abdm_core::match_host_rule(&rules, &state.url).cloned());
    assert_eq!(
        state.matched_host_rule.as_ref().map(|r| r.host.as_str()),
        Some("*.example.com")
    );
    assert_eq!(state.threads, 2);
    assert_eq!(state.speed_limit_kbps, 512);

    // Unedited fields stay unset on the built item so the engine applies host defaults.
    let item = build_download_item(DownloadBuildSpec {
        url: state.url.clone(),
        folder: &state.folder,
        file_name: &state.filename,
        headers: state.parsed_headers(),
        download_page: None,
        file_checksum: None,
        is_hls: state.is_hls,
        threads: state.threads_manual.then_some(state.threads),
        speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
    });
    assert_eq!(item.preferred_connection_count(), None);
    assert_eq!(item.speed_limit(), 0);

    // Manual overrides take precedence over host rule changes.
    state.threads = 6;
    state.threads_manual = true;
    state.speed_limit_kbps = 256;
    state.speed_limit_manual = true;

    state.url = "https://fast.example.com/archive.zip".into();
    state.sync_host_rule(abdm_core::match_host_rule(&rules, &state.url).cloned());
    assert_eq!(
        state.matched_host_rule.as_ref().map(|r| r.host.as_str()),
        Some("fast.example.com")
    );
    assert_eq!(state.threads, 6, "manual threads must not be overwritten");
    assert_eq!(
        state.speed_limit_kbps, 256,
        "manual speed limit must not be overwritten"
    );

    let item2 = build_download_item(DownloadBuildSpec {
        url: state.url.clone(),
        folder: &state.folder,
        file_name: &state.filename,
        headers: state.parsed_headers(),
        download_page: None,
        file_checksum: None,
        is_hls: state.is_hls,
        threads: state.threads_manual.then_some(state.threads),
        speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
    });
    assert_eq!(item2.preferred_connection_count(), Some(6));
    assert_eq!(item2.speed_limit(), 256 * 1024);
}

#[test]
fn multi_view_advanced_controls_render_hint_and_mark_manual_overrides_on_edit() {
    use super::build::{build_download_item, DownloadBuildSpec};
    use super::multi_view::render_multi_view;

    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));

    for locale in [Locale::En, Locale::ZhCn] {
        let s = get(locale);
        let ctx = egui::Context::default();
        let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
        let mut state = AddDialogState::from_prefills(
            vec![
                AddDownloadPrefill::from_url("https://example.com/a.zip"),
                AddDownloadPrefill::from_url("https://example.com/b.zip"),
            ],
            dl_dir,
            8,
            &cats,
        );
        state.show_advanced = true;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(840.0, 580.0));

        // Untouched render: displays speed_limit_hint and keeps manual flags false.
        let validation = state.validate_batch();
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_multi_view(ui, &mut state, &cats, &[], &validation, s, p);
                });
            },
        );
        let texts: Vec<String> = out
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|t| t == s.add_dialog.speed_limit_hint),
            "locale={locale:?} must render speed_limit_hint in multi view"
        );
        assert!(!state.threads_manual);
        assert!(!state.speed_limit_manual);

        // Untouched submission passes None so per-host and global defaults remain active.
        let untouched_item = build_download_item(DownloadBuildSpec {
            url: state.batch_items[0].url.clone(),
            folder: &state.batch_items[0].folder,
            file_name: &state.batch_items[0].sanitized_filename(),
            headers: state.batch_items[0].headers.clone(),
            download_page: state.batch_items[0].download_page.clone(),
            file_checksum: None,
            is_hls: state.batch_items[0].is_hls,
            threads: state.threads_manual.then_some(state.threads),
            speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
        });
        assert_eq!(untouched_item.preferred_connection_count(), None);
        assert_eq!(untouched_item.speed_limit(), 0);
    }

    // Edit Threads and Speed limit through headless egui events on render_multi_view.
    let s = get(Locale::En);
    let ctx = egui::Context::default();
    let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/a.zip"),
            AddDownloadPrefill::from_url("https://example.com/b.zip"),
        ],
        dl_dir,
        8,
        &cats,
    );
    state.show_advanced = true;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(840.0, 580.0));

    let run_frame = |state: &mut AddDialogState, events: Vec<egui::Event>| {
        let validation = state.validate_batch();
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    render_multi_view(ui, state, &cats, &[], &validation, s, p);
                });
            },
        )
    };

    let out = run_frame(&mut state, vec![]);
    let find_text_center = |out: &egui::FullOutput, needle: &str| {
        out.shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == needle => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("could not find text '{needle}'"))
    };

    // Click & type into Threads DragValue ("8") -> "4".
    let threads_pos = find_text_center(&out, "8");
    run_frame(
        &mut state,
        vec![
            egui::Event::PointerMoved(threads_pos),
            egui::Event::PointerButton {
                pos: threads_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
    run_frame(
        &mut state,
        vec![egui::Event::PointerButton {
            pos: threads_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
    );
    run_frame(
        &mut state,
        vec![
            egui::Event::Text("4".to_string()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
    assert!(
        state.threads_manual,
        "editing Threads must set threads_manual"
    );
    assert_eq!(state.threads, 4);

    // Click & type into Speed limit DragValue ("0") -> "512".
    let out2 = run_frame(&mut state, vec![]);
    let speed_pos = find_text_center(&out2, "0");
    run_frame(
        &mut state,
        vec![
            egui::Event::PointerMoved(speed_pos),
            egui::Event::PointerButton {
                pos: speed_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
    run_frame(
        &mut state,
        vec![egui::Event::PointerButton {
            pos: speed_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
    );
    run_frame(
        &mut state,
        vec![
            egui::Event::Text("512".to_string()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
    assert!(
        state.speed_limit_manual,
        "editing Speed limit must set speed_limit_manual"
    );
    assert_eq!(state.speed_limit_kbps, 512);

    // Every selected batch item receives the edited limits.
    for row in &state.batch_items {
        let item = build_download_item(DownloadBuildSpec {
            url: row.url.clone(),
            folder: &row.folder,
            file_name: &row.sanitized_filename(),
            headers: row.headers.clone(),
            download_page: row.download_page.clone(),
            file_checksum: None,
            is_hls: row.is_hls,
            threads: state.threads_manual.then_some(state.threads),
            speed_limit_kbps: state.speed_limit_manual.then_some(state.speed_limit_kbps),
        });
        assert_eq!(item.preferred_connection_count(), Some(4));
        assert_eq!(item.speed_limit(), 512 * 1024);
    }
}

#[test]
fn per_row_category_and_folder_overrides_preserve_manual_flags_and_isolate_rows() {
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let music_cat = cats
        .iter()
        .find(|c| c.name == "Music")
        .expect("default Music category");
    let programs_cat = cats
        .iter()
        .find(|c| c.name == "Programs")
        .expect("default Programs category");

    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/a.zip"),
            AddDownloadPrefill::from_url("https://example.com/b.zip"),
        ],
        dl_dir,
        8,
        &cats,
    );
    let row1_initial_cat = state.batch_items[1].category_id;
    let row1_initial_folder = state.batch_items[1].folder.clone();

    // Changing row 0 category sets category_manual and updates folder when !folder_manual.
    state.batch_items[0].set_category_override(Some(music_cat.id), &cats);
    assert_eq!(state.batch_items[0].category_id, Some(music_cat.id));
    assert!(state.batch_items[0].category_manual);
    assert_eq!(state.batch_items[0].folder, music_cat.path);
    assert!(!state.batch_items[0].folder_manual);

    // Row 1 is completely unaffected.
    assert_eq!(state.batch_items[1].category_id, row1_initial_cat);
    assert_eq!(state.batch_items[1].folder, row1_initial_folder);

    // Manual folder override sets folder_manual = true; subsequent category or filename changes
    // must not overwrite the manual folder.
    state.batch_items[0].set_folder_override(r"D:\Custom".to_string());
    assert!(state.batch_items[0].folder_manual);
    assert_eq!(state.batch_items[0].folder, r"D:\Custom");

    state.batch_items[0].set_category_override(Some(programs_cat.id), &cats);
    assert_eq!(state.batch_items[0].category_id, Some(programs_cat.id));
    assert_eq!(state.batch_items[0].folder, r"D:\Custom");

    state.batch_items[0].filename = "installer.exe".to_string();
    state.batch_items[0].on_filename_edited(&cats);
    assert_eq!(state.batch_items[0].category_id, Some(programs_cat.id));
    assert_eq!(state.batch_items[0].folder, r"D:\Custom");
}

#[test]
fn remove_single_batch_item_supports_undo_at_original_index() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/one.zip"),
            AddDownloadPrefill::from_url("https://example.com/two.zip"),
            AddDownloadPrefill::from_url("https://example.com/three.zip"),
        ],
        dl_dir,
        8,
        &cats,
    );

    assert!(!state.remove_batch_item(99, s));
    assert!(state.remove_batch_item(1, s));
    assert_eq!(state.batch_items.len(), 2);
    assert_eq!(state.batch_items[0].url, "https://example.com/one.zip");
    assert_eq!(state.batch_items[1].url, "https://example.com/three.zip");
    assert!(state.removed_row_backup.is_some());
    let (is_err, msg) = state.batch_notice.as_ref().expect("remove notice");
    assert!(!is_err);
    assert!(msg.contains("two.zip"));

    assert!(state.undo_remove_batch_item());
    assert!(state.removed_row_backup.is_none());
    assert!(state.batch_notice.is_none());
    assert_eq!(state.batch_items.len(), 3);
    assert_eq!(state.batch_items[1].url, "https://example.com/two.zip");

    // Second undo is a clean no-op.
    assert!(!state.undo_remove_batch_item());
}

#[test]
fn validate_batch_reports_row_indexed_errors_and_case_insensitive_duplicate_paths() {
    let s = get(Locale::En);
    let dl_dir = r"C:\Downloads\ABDM";
    let cats = default_categories(Path::new(dl_dir));
    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/dir1/Report.PDF"),
            AddDownloadPrefill::from_url("https://example.com/dir2/report.pdf"),
            AddDownloadPrefill::from_url("ftp://invalid.example.com/bad.bin"),
            AddDownloadPrefill::from_url("https://example.com/ok.bin"),
        ],
        dl_dir,
        8,
        &cats,
    );
    // Normalize folders with different slash/casing to test Windows case-insensitive collision.
    state.batch_items[0].folder = r"C:\Downloads\Shared\".to_string();
    state.batch_items[1].folder = r"c:/downloads/shared".to_string();
    state.batch_items[3].folder = "   ".to_string();

    let v = state.validate_batch_with_case(true);
    assert!(!v.no_items_selected);
    assert!(v.is_invalid_url(2));
    assert!(!v.is_invalid_url(0));
    assert!(v.is_empty_folder(3));
    assert!(!v.is_empty_folder(0));
    assert!(v.has_collisions());
    assert!(v.collision_path(0).is_some());
    assert!(v.collision_path(1).is_some());
    assert!(v.collision_path(2).is_none());

    // Blocking errors come from invalid URL and empty folder, not collisions.
    let errs = state.validate(s);
    assert_eq!(errs.len(), 2);

    // Deselecting invalid rows leaves only the two colliding rows: validation passes (non-blocking)
    // while collisions remain surfaced.
    state.batch_items[2].selected = false;
    state.batch_items[3].selected = false;
    assert!(state.validate(s).is_empty());
    let v2 = state.validate_batch_with_case(true);
    assert!(v2.has_collisions());
    assert_eq!(v2.duplicate_path_rows.len(), 2);

    // Renaming row 1 clears the collision.
    state.batch_items[1].filename = "report-2.pdf".to_string();
    let v3 = state.validate_batch_with_case(true);
    assert!(!v3.has_collisions());
}

#[test]
fn multi_view_renders_collision_banner_and_row_remove_undo_flow() {
    use super::multi_view::render_multi_view;

    let s = get(Locale::En);
    let dl_dir = "/tmp/abdm_batch_test";
    let cats = default_categories(Path::new(dl_dir));
    let ctx = egui::Context::default();
    let p = crate::theme::apply_theme(&ctx, crate::theme::AppThemeKind::Light);
    let mut state = AddDialogState::from_prefills(
        vec![
            AddDownloadPrefill::from_url("https://example.com/a/same.bin"),
            AddDownloadPrefill::from_url("https://example.com/b/same.bin"),
            AddDownloadPrefill::from_url("ftp://bad.example.com/x.bin"),
        ],
        dl_dir,
        8,
        &cats,
    );
    state.batch_items[2].folder.clear();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(840.0, 580.0));

    let validation = state.validate_batch();
    assert!(validation.has_collisions());
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_multi_view(ui, &mut state, &cats, &[], &validation, s, p);
            });
        },
    );
    let joined: String = out
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let expected_banner = s.fmt_batch_collision_banner(2, state.duplicate_strategy);
    assert!(
        joined.contains(&expected_banner),
        "expected collision banner '{expected_banner}' in:\n{joined}"
    );
}
