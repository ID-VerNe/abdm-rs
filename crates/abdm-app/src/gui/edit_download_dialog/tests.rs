use std::collections::HashMap;

use abdm_core::{
    DownloadCredentials, DownloadItem, HlsDownloadCredentials, HlsDownloadItem,
    HttpDownloadCredentials, HttpDownloadItem,
};

use super::state::EditDialogState;
use crate::backend::AddDownloadPrefill;
use crate::i18n::{get, Locale};

fn sample_http_item() -> DownloadItem {
    let mut headers = HashMap::new();
    headers.insert("Cookie".into(), "session=abc".into());
    headers.insert("Accept".into(), "*/*".into());
    let creds = HttpDownloadCredentials {
        link: "https://example.com/archive.zip".into(),
        headers: Some(headers),
        username: Some("alice".into()),
        password: Some("secret".into()),
        download_page: Some("https://example.com/download".into()),
        user_agent: Some("CustomUA/1.0".into()),
    };
    DownloadItem::Http(HttpDownloadItem::from_credentials(
        creds,
        42,
        r"C:\Downloads",
        "archive.zip",
    ))
}

fn sample_hls_item() -> DownloadItem {
    let creds = HlsDownloadCredentials {
        link: "https://cdn.example.com/stream/master.m3u8".into(),
        headers: None,
        username: None,
        password: None,
        download_page: Some("https://example.com/watch".into()),
        user_agent: None,
    };
    DownloadItem::Hls(HlsDownloadItem::from_credentials(
        creds,
        7,
        r"C:\Downloads",
        "stream.ts",
    ))
}

#[test]
fn from_item_populates_http_and_hls_credentials() {
    let http = EditDialogState::from_item(&sample_http_item());
    assert_eq!(http.id, 42);
    assert_eq!(http.name, "archive.zip");
    assert!(!http.is_hls);
    assert_eq!(http.url, "https://example.com/archive.zip");
    assert_eq!(http.download_page, "https://example.com/download");
    assert_eq!(http.user_agent, "CustomUA/1.0");
    assert_eq!(http.username, "alice");
    assert_eq!(http.password, "secret");
    assert_eq!(http.headers_text, "Accept: */*\nCookie: session=abc");
    assert!(!http.capture_from_browser);

    let hls = EditDialogState::from_item(&sample_hls_item());
    assert_eq!(hls.id, 7);
    assert!(hls.is_hls);
    assert_eq!(hls.url, "https://cdn.example.com/stream/master.m3u8");
    assert_eq!(hls.download_page, "https://example.com/watch");
    assert!(hls.headers_text.is_empty());
}

#[test]
fn validate_rejects_empty_invalid_url_malformed_headers_and_protocol_mismatch() {
    let s = get(Locale::En);
    let mut state = EditDialogState::from_item(&sample_http_item());
    assert!(state.validate(s).is_empty());

    state.url = "   ".into();
    assert_eq!(state.validate(s), vec![s.edit_dialog.err_url_empty]);

    state.url = "ftp://example.com/file.zip".into();
    assert_eq!(state.validate(s), vec![s.edit_dialog.err_url_invalid]);

    // HTTP item cannot be switched to an HLS (.m3u8) URL.
    state.url = "https://cdn.example.com/live/playlist.m3u8".into();
    assert_eq!(
        state.validate(s),
        vec![s.edit_dialog.err_protocol_mismatch_http]
    );

    state.url = "https://example.com/fresh.zip".into();
    state.headers_text = "Authorization: Bearer tok\nbad header line".into();
    assert_eq!(state.validate(s), vec![s.edit_dialog.err_header_invalid]);

    state.headers_text = "Authorization: Bearer tok\n\nCookie: sid=123".into();
    assert!(state.validate(s).is_empty());
}

#[test]
fn browser_capture_populates_matching_prefill_and_disables_capture() {
    let s = get(Locale::En);
    let mut state = EditDialogState::from_item(&sample_http_item());
    state.capture_from_browser = true;

    let mut prefill = AddDownloadPrefill::from_url("https://cdn.example.com/fresh.zip?sig=99");
    prefill.download_page = Some("https://example.com/fresh-page".into());
    prefill
        .headers
        .insert("Cookie".into(), "session=refreshed".into());
    prefill
        .headers
        .insert("User-Agent".into(), "BrowserUA/2.0".into());

    assert!(state.apply_browser_prefill(&prefill, s).is_ok());
    assert!(!state.capture_from_browser, "capture must auto-disable");
    assert!(!state.captured_protocol_mismatch);
    assert_eq!(state.url, "https://cdn.example.com/fresh.zip?sig=99");
    assert_eq!(state.download_page, "https://example.com/fresh-page");
    assert_eq!(state.user_agent, "BrowserUA/2.0");
    assert_eq!(state.headers_text, "Cookie: session=refreshed");
    assert!(state.capture_notice.is_some());
    assert!(state.validate(s).is_empty());
}

#[test]
fn browser_capture_rejects_protocol_mismatch_without_overwriting_fields() {
    let s = get(Locale::En);
    let mut hls_state = EditDialogState::from_item(&sample_hls_item());
    hls_state.capture_from_browser = true;
    let orig_url = hls_state.url.clone();

    let http_prefill = AddDownloadPrefill::from_url("https://example.com/not-hls.zip");
    let err = hls_state
        .apply_browser_prefills(&[http_prefill], s)
        .unwrap_err();
    assert_eq!(err, s.edit_dialog.err_protocol_mismatch_hls);
    assert_eq!(hls_state.url, orig_url, "original URL must stay intact");
    assert!(hls_state.captured_protocol_mismatch);
    assert_eq!(
        hls_state.validate(s),
        vec![s.edit_dialog.err_protocol_mismatch_hls]
    );

    // Editing URL clears the captured mismatch flag.
    hls_state.url = "https://cdn.example.com/stream/new.m3u8".into();
    hls_state.on_url_changed();
    assert!(!hls_state.captured_protocol_mismatch);
    assert!(hls_state.validate(s).is_empty());
}

#[test]
fn browser_capture_picks_first_matching_protocol_in_batch() {
    let s = get(Locale::En);
    let mut hls_state = EditDialogState::from_item(&sample_hls_item());
    hls_state.capture_from_browser = true;

    let prefills = vec![
        AddDownloadPrefill::from_url("https://example.com/poster.jpg"),
        AddDownloadPrefill::from_url("https://cdn.example.com/refreshed/index.m3u8"),
    ];
    assert!(hls_state.apply_browser_prefills(&prefills, s).is_ok());
    assert_eq!(
        hls_state.url,
        "https://cdn.example.com/refreshed/index.m3u8"
    );
    assert!(!hls_state.capture_from_browser);
}

#[test]
fn to_credentials_preserves_protocol_and_fields() {
    let mut state = EditDialogState::from_item(&sample_http_item());
    state.url = "  https://example.com/v2.zip  ".into();
    state.user_agent = "  MyAgent/3.0  ".into();
    state.username = "bob".into();
    state.password = "pw".into();
    state.download_page = "https://example.com/ref".into();
    state.headers_text = "Authorization: Bearer xyz\n".into();

    match state.to_credentials() {
        DownloadCredentials::Http(c) => {
            assert_eq!(c.link, "https://example.com/v2.zip");
            assert_eq!(c.user_agent.as_deref(), Some("MyAgent/3.0"));
            assert_eq!(c.username.as_deref(), Some("bob"));
            assert_eq!(c.password.as_deref(), Some("pw"));
            assert_eq!(c.download_page.as_deref(), Some("https://example.com/ref"));
            assert_eq!(
                c.headers
                    .as_ref()
                    .and_then(|h| h.get("Authorization"))
                    .map(String::as_str),
                Some("Bearer xyz")
            );
        }
        DownloadCredentials::Hls(_) => panic!("expected HTTP credentials"),
    }

    let hls_state = EditDialogState::from_item(&sample_hls_item());
    assert!(matches!(
        hls_state.to_credentials(),
        DownloadCredentials::Hls(_)
    ));
}

#[test]
fn file_checksum_prepopulates_validates_and_normalizes() {
    let s = get(Locale::En);
    let mut item = sample_http_item();
    let sha256 = "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    item.set_file_checksum(Some(sha256.to_string()));

    let mut state = EditDialogState::from_item(&item);
    assert_eq!(state.file_checksum, sha256);
    assert!(state.validate(s).is_empty());
    assert_eq!(state.normalized_file_checksum().as_deref(), Some(sha256));

    state.file_checksum = "invalid-hash".into();
    assert_eq!(state.validate(s), vec![s.edit_dialog.err_checksum_invalid]);

    state.file_checksum = "   ".into();
    assert!(state.validate(s).is_empty());
    assert_eq!(state.normalized_file_checksum(), None);
}

#[test]
fn threads_speed_limit_and_to_per_host_rule_round_trip() {
    let s = get(Locale::En);
    let mut item = sample_http_item();
    item.set_preferred_connection_count(Some(4));
    item.set_speed_limit(512 * 1024);

    let mut state = EditDialogState::from_item(&item);
    assert_eq!(state.threads_text, "4");
    assert_eq!(state.speed_limit_kbps, 512);
    assert_eq!(state.parsed_threads(), Some(4));
    assert_eq!(state.speed_limit_bytes(), 512 * 1024);
    assert!(state.validate(s).is_empty());

    // Invalid thread counts are rejected.
    for bad in ["0", "33", "abc", "-2"] {
        state.threads_text = bad.into();
        assert_eq!(
            state.validate(s),
            vec![s.edit_dialog.err_threads_invalid],
            "expected {bad:?} to fail validation"
        );
    }

    // Blank threads means inherit (None).
    state.threads_text = "   ".into();
    assert!(state.validate(s).is_empty());
    assert_eq!(state.parsed_threads(), None);

    // Export to PerHostSettingsItem preserves host, credentials, UA, threads, and speed limit.
    state.threads_text = "6".into();
    state.speed_limit_kbps = 1024;
    let rule = state.to_per_host_rule().expect("valid URL host");
    assert_eq!(rule.host, "example.com");
    assert_eq!(rule.username.as_deref(), Some("alice"));
    assert_eq!(rule.password.as_deref(), Some("secret"));
    assert_eq!(rule.user_agent.as_deref(), Some("CustomUA/1.0"));
    assert_eq!(rule.thread_count, Some(6));
    assert_eq!(rule.speed_limit, Some(1024 * 1024));
}

#[test]
fn download_page_validation_rejects_non_http_schemes() {
    let s = get(Locale::En);
    let mut state = EditDialogState::from_item(&sample_http_item());

    for bad in [
        "file:///C:/inert/marker.txt",
        r"\\127.0.0.1\share\marker.txt",
        r"C:\Windows\System32\notepad.exe",
        "javascript:void(0)",
        "ms-msdt:inert-marker",
    ] {
        state.download_page = bad.into();
        assert_eq!(
            state.validate(s),
            vec![s.edit_dialog.err_url_invalid],
            "expected invalid download_page {bad:?}"
        );
        assert_eq!(state.to_credentials().download_page(), None);
    }

    state.download_page = "http://example.com/page".into();
    assert!(state.validate(s).is_empty());
    assert_eq!(
        state.to_credentials().download_page(),
        Some("http://example.com/page")
    );
}
