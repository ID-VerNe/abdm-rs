use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use reqwest::Client;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::download::{download_installer, sha256_file, DownloadTuning};
use super::feed::{
    decode_public_key, evaluate_latest_release, evaluate_update_manifest, fetch_latest_update_with,
    parse_sha256sums, sanitize_asset_name, verify_signed_sums, UpdateEndpoints,
    EMBEDDED_PUBLIC_KEY_B64,
};
use super::types::{is_newer_version, parse_version, UpdateInfo, Version};
use super::*;

fn test_key() -> SigningKey {
    SigningKey::from_bytes(&[7u8; 32])
}

fn sign_sums(version: &str, sums: &str, key: &SigningKey) -> String {
    let message = format!("abdm-rs release {version}\n{sums}");
    BASE64.encode(key.sign(message.as_bytes()).to_bytes())
}

fn manifest_json(version: &str, sums: &str, key: &SigningKey) -> String {
    format!(
        r###"{{
            "schema": 1,
            "version": "{version}",
            "html_url": "https://example.test/release",
            "notes": "## Changes\n\n- Fixed things",
            "installer": {{
                "name": "abdm-rs-{version}-setup.exe",
                "url": "https://example.test/setup.exe",
                "size": 200,
                "sha256": "{}"
            }},
            "signed": {{ "sums": {}, "sig": "{}" }}
        }}"###,
        sums.lines().next().unwrap().split_whitespace().next().unwrap(),
        serde_json::to_string(sums).unwrap(),
        sign_sums(version, sums, key)
    )
}

#[test]
fn version_parsing_and_ordering() {
    assert_eq!(
        parse_version("v0.1.2"),
        Some(Version {
            major: 0,
            minor: 1,
            patch: 2
        })
    );
    assert_eq!(parse_version("1.2"), Some(Version { major: 1, minor: 2, patch: 0 }));
    assert_eq!(parse_version("nope"), None);
    assert!(is_newer_version("v0.1.2", "0.1.1"));
    assert!(!is_newer_version("v0.1.1", "0.1.1"));
    assert!(!is_newer_version("v0.1.0", "0.1.1"));
    assert!(!is_newer_version("garbage", "0.1.0"));
}

#[test]
fn timestamp_versions_compare_chronologically() {
    assert_eq!(
        parse_version("v2026.1222.201635"),
        Some(Version {
            major: 2026,
            minor: 1222,
            patch: 201635
        })
    );
    assert!(is_newer_version("v2026.1222.201636", "2026.1222.201635"));
    assert!(is_newer_version("v2026.1222.210000", "2026.1222.201635"));
    assert!(is_newer_version("v2026.1223.000001", "2026.1222.235959"));
    assert!(is_newer_version("v2027.0101.000000", "2026.1231.235959"));
    assert!(is_newer_version("v2026.1222.201635", "0.1.0"));
    assert!(!is_newer_version("v2026.1222.201635", "2026.1222.201635"));
    assert!(!is_newer_version("v2026.1222.201634", "2026.1222.201635"));
    assert!(!is_newer_version("v2026.1221.235959", "2026.1222.201635"));
}

#[test]
fn evaluates_release_and_selects_setup_asset() {
    let json = r#"{
        "tag_name": "v0.2.0",
        "html_url": "https://github.com/ID-VerNe/abdm-rs/releases/tag/v0.2.0",
        "body": "Release notes",
        "assets": [
            { "name": "abdm-rs-0.2.0-portable-x64.zip", "browser_download_url": "https://example.test/portable.zip", "size": 100 },
            { "name": "abdm-rs-0.2.0-setup.exe", "browser_download_url": "https://example.test/setup.exe", "size": 200 }
        ]
    }"#;
    let info = evaluate_latest_release(json, "0.1.0")
        .unwrap()
        .expect("newer release");
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.download_url.as_deref(), Some("https://example.test/setup.exe"));
    assert_eq!(info.asset_name.as_deref(), Some("abdm-rs-0.2.0-setup.exe"));
    assert_eq!(info.asset_size, Some(200));
    assert_eq!(info.notes, "Release notes");
    assert!(info.sha256.is_none());
}

#[test]
fn same_or_older_release_is_not_an_update() {
    let json = r#"{"tag_name":"v0.1.0","assets":[]}"#;
    assert!(evaluate_latest_release(json, "0.1.0").unwrap().is_none());
    assert!(evaluate_latest_release(json, "0.2.0").unwrap().is_none());
}

#[test]
fn release_without_installer_falls_back_to_release_page() {
    let json = r#"{
        "tag_name": "v0.3.0",
        "html_url": "https://example.test/release",
        "assets": [{ "name": "notes.txt", "browser_download_url": "https://example.test/notes.txt" }]
    }"#;
    let info = evaluate_latest_release(json, "0.1.0")
        .unwrap()
        .expect("newer release");
    assert!(info.download_url.is_none());
    assert_eq!(info.html_url, "https://example.test/release");
}

#[test]
fn asset_name_sanitization_blocks_path_traversal() {
    assert_eq!(sanitize_asset_name("../../evil.exe"), "evil.exe");
    assert_eq!(sanitize_asset_name("setup.zip"), "abdm-rs-setup.exe");
    assert_eq!(
        sanitize_asset_name("abdm-rs-0.2.0-setup.exe"),
        "abdm-rs-0.2.0-setup.exe"
    );
}

#[test]
fn update_state_busy_flags() {
    assert!(UpdateState::Checking.is_busy());
    assert!(UpdateState::Downloading {
        info: UpdateInfo {
            version: "0.2.0".into(),
            html_url: String::new(),
            download_url: None,
            asset_name: None,
            asset_size: None,
            sha256: None,
            notes: String::new(),
        },
        downloaded: 0,
        total: None,
        speed_bps: 0,
    }
    .is_busy());
    assert!(!UpdateState::UpToDate.is_busy());
    assert!(!UpdateState::Idle.is_busy());
}

#[test]
fn parses_signed_manifest_and_rejects_tampering() {
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sums = format!("{}  abdm-rs-0.2.0-setup.exe\n", "ab".repeat(32));
    let json = manifest_json("0.2.0", &sums, &key);
    let info = evaluate_update_manifest(&json, "0.1.0", &public_key)
        .unwrap()
        .expect("newer signed update");
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.sha256.as_deref(), Some("ab".repeat(32).as_str()));
    assert_eq!(info.notes, "## Changes\n\n- Fixed things");
    assert_eq!(info.asset_name.as_deref(), Some("abdm-rs-0.2.0-setup.exe"));
    assert!(evaluate_update_manifest(&json, "0.3.0", &public_key).unwrap().is_none());

    let tampered = json.replace(&"ab".repeat(32), &"cd".repeat(32));
    assert!(evaluate_update_manifest(&tampered, "0.1.0", &public_key).is_err());
    let wrong_key = SigningKey::from_bytes(&[9u8; 32]).verifying_key().to_bytes();
    assert!(evaluate_update_manifest(&json, "0.1.0", &wrong_key).is_err());
    assert!(verify_signed_sums("0.2.0", &sums, "not-base64!", &public_key).is_err());
    assert!(evaluate_update_manifest(
        r#"{"version":"9.9.9","signed":null}"#,
        "0.1.0",
        &public_key
    )
    .is_err());
}

#[test]
fn embedded_key_verifies_manifest_generator_signature() {
    let public_key = decode_public_key(EMBEDDED_PUBLIC_KEY_B64).unwrap();
    let sums = "9c89df599c586660f88fd1a576d9f76e65993b9b03ba6223cba870b24524648b  abdm-rs-2027.0101.000000-setup.exe\nfd49005ce2e32e0d226f7cb1b02b5c2dd88c5d0ebc0da81267577ded96b60814  abdm-rs-2027.0101.000000-portable-x64.zip\n";
    let sig = "IlwDOdApsYtKXxhqxvru1NHi3I+g6RVNsm8b2Z5JH+n08WD/qpbARCt/DOESsPBfttXzG/cQDzurSKAiBUCkCQ==";
    verify_signed_sums("2027.0101.000000", sums, sig, &public_key).unwrap();
    assert!(verify_signed_sums("2027.0101.000001", sums, sig, &public_key).is_err());
}

#[test]
fn parses_sha256sums_and_rejects_malformed_lines() {
    let sums = format!(
        "{}  setup.exe\n{} *portable.zip\n",
        "a".repeat(64),
        "b".repeat(64)
    );
    let parsed = parse_sha256sums(&sums).unwrap();
    assert_eq!(parsed.get("setup.exe").map(String::as_str), Some("a".repeat(64).as_str()));
    assert_eq!(parsed.get("portable.zip").map(String::as_str), Some("b".repeat(64).as_str()));
    assert!(parse_sha256sums("nothex  setup.exe").is_err());
    assert!(parse_sha256sums("").is_err());
}

#[derive(Clone)]
struct TestRoute {
    path: String,
    status: u16,
    body: String,
}

async fn serve_loop(listener: TcpListener, routes: Vec<TestRoute>) {
    loop {
        let Ok((mut socket, _)) = listener.accept().await else {
            break;
        };
        let routes = routes.clone();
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
            let (status, body) = routes
                .iter()
                .find(|r| r.path == path)
                .map(|r| (r.status, r.body.as_str()))
                .unwrap_or((404, "not found"));
            let reason = if status == 200 { "OK" } else { "ERR" };
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = socket.write_all(header.as_bytes()).await;
            let _ = socket.write_all(body.as_bytes()).await;
        });
    }
}

async fn spawn_http(routes: Vec<TestRoute>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve_loop(listener, routes));
    format!("http://{addr}")
}

fn test_client(_url: &str) -> anyhow::Result<Client> {
    Ok(Client::builder().no_proxy().http1_only().build()?)
}

#[tokio::test]
async fn signed_manifest_feed_uses_manifest_first_and_api_fallback() {
    let key = test_key();
    let public_key = key.verifying_key().to_bytes();
    let sums = format!(
        "{}  abdm-rs-0.2.0-setup.exe\n{}  abdm-rs-0.2.0-portable-x64.zip\n",
        "a".repeat(64),
        "b".repeat(64)
    );
    let manifest = manifest_json("0.2.0", &sums, &key);
    let base = spawn_http(vec![TestRoute {
        path: "/update.json".into(),
        status: 200,
        body: manifest,
    }])
    .await;
    let endpoints = UpdateEndpoints {
        manifest_url: format!("{base}/update.json"),
        api_url: format!("{base}/api/latest"),
        releases_page: base.clone(),
    };
    let info = fetch_latest_update_with(&endpoints, &public_key, "0.1.0", test_client)
        .await
        .unwrap()
        .expect("manifest update");
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.sha256.as_deref(), Some("a".repeat(64).as_str()));

    // Missing manifest -> GitHub API fallback requiring signed SHA256SUMS assets.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fallback_base = format!("http://{}", listener.local_addr().unwrap());
    let api_json = format!(
        r#"{{
            "tag_name": "v0.2.0",
            "html_url": "https://example.test/release",
            "body": "API notes",
            "assets": [
                {{ "name": "SHA256SUMS", "browser_download_url": "{fallback_base}/SHA256SUMS", "size": 100 }},
                {{ "name": "SHA256SUMS.sig", "browser_download_url": "{fallback_base}/SHA256SUMS.sig", "size": 88 }},
                {{ "name": "abdm-rs-0.2.0-setup.exe", "browser_download_url": "{fallback_base}/setup.exe", "size": 200 }}
            ]
        }}"#
    );
    let routes = vec![
        TestRoute { path: "/api/latest".into(), status: 200, body: api_json },
        TestRoute { path: "/SHA256SUMS".into(), status: 200, body: sums.clone() },
        TestRoute {
            path: "/SHA256SUMS.sig".into(),
            status: 200,
            body: sign_sums("0.2.0", &sums, &key),
        },
        TestRoute { path: "/update.json".into(), status: 404, body: "missing".into() },
    ];
    tokio::spawn(serve_loop(listener, routes));
    let fallback_endpoints = UpdateEndpoints {
        manifest_url: format!("{fallback_base}/update.json"),
        api_url: format!("{fallback_base}/api/latest"),
        releases_page: fallback_base.clone(),
    };
    let info = fetch_latest_update_with(&fallback_endpoints, &public_key, "0.1.0", test_client)
        .await
        .unwrap()
        .expect("API fallback update");
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.notes, "API notes");
    assert_eq!(info.sha256.as_deref(), Some("a".repeat(64).as_str()));
    assert_eq!(
        info.download_url.as_deref(),
        Some(format!("{fallback_base}/setup.exe").as_str())
    );
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let mut buf = vec![0u8; 4096];
    let mut req = String::new();
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        req.push_str(&String::from_utf8_lossy(&buf[..n]));
        if req.contains("\r\n\r\n") {
            break;
        }
    }
    req
}

fn header_value<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    req.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

#[tokio::test]
async fn downloads_resume_with_range_after_dropped_connection() {
    let payload: Vec<u8> = (0..50_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let payload = &payload[..100_000];
    let sha = hex::encode(Sha256::digest(payload));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let payload_for_server = payload.to_vec();
    let server = tokio::spawn(async move {
        let mut saw_range = false;
        for request_index in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let req = read_request(&mut socket).await;
            if request_index == 0 {
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload_for_server.len()
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                socket.write_all(&payload_for_server[..50_000]).await.unwrap();
                socket.shutdown().await.ok();
            } else {
                let range = header_value(&req, "range").unwrap_or("");
                saw_range = range == "bytes=50000-";
                let rest = &payload_for_server[50_000..];
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes 50000-{}/{}\r\nConnection: close\r\n\r\n",
                    rest.len(),
                    payload_for_server.len() - 1,
                    payload_for_server.len()
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                socket.write_all(rest).await.unwrap();
            }
        }
        saw_range
    });
    let dir = tempfile::tempdir().unwrap();
    let info = UpdateInfo {
        version: "0.2.0".into(),
        html_url: String::new(),
        download_url: Some(format!("http://{addr}/setup.exe")),
        asset_name: Some("abdm-rs-0.2.0-setup.exe".into()),
        asset_size: Some(payload.len() as u64),
        sha256: Some(sha),
        notes: String::new(),
    };
    let tuning = DownloadTuning {
        stall_timeout: Duration::from_secs(2),
        retry_delays: vec![Duration::from_millis(5)],
    };
    let path = download_installer(
        &info,
        dir.path(),
        &tuning,
        &|url, http1| test_client_sync(url, http1),
        &|_, _, _| {},
    )
    .await
    .unwrap();
    assert_eq!(tokio::fs::read(&path).await.unwrap(), payload);
    assert_eq!(sha256_file(&path).await.unwrap(), info.sha256.clone().unwrap());
    assert!(server.await.unwrap(), "retry must send Range resume header");
    assert!(!dir.path().join("abdm-rs-0.2.0-setup.part").exists());
}

fn test_client_sync(_url: &str, _http1_only: bool) -> anyhow::Result<Client> {
    Ok(Client::builder().no_proxy().http1_only().build()?)
}

#[tokio::test]
async fn download_stall_and_checksum_mismatch_fail_cleanly() {
    let payload = b"hello update payload".to_vec();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = read_request(&mut socket).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        drop(socket);
    });
    let dir = tempfile::tempdir().unwrap();
    let tuning = DownloadTuning {
        stall_timeout: Duration::from_millis(40),
        retry_delays: Vec::new(),
    };
    let info = UpdateInfo {
        version: "0.2.0".into(),
        html_url: String::new(),
        download_url: Some(format!("http://{addr}/setup.exe")),
        asset_name: Some("abdm-rs-0.2.0-setup.exe".into()),
        asset_size: Some(payload.len() as u64),
        sha256: Some(hex::encode(Sha256::digest(&payload))),
        notes: String::new(),
    };
    let err = download_installer(
        &info,
        dir.path(),
        &tuning,
        &|url, http1| test_client_sync(url, http1),
        &|_, _, _| {},
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("stalled"), "unexpected error: {err}");

    let server_base = spawn_http(vec![TestRoute {
        path: "/bad.exe".into(),
        status: 200,
        body: "corrupted bytes".into(),
    }])
    .await;
    let mut bad = info.clone();
    bad.download_url = Some(format!("{server_base}/bad.exe"));
    bad.asset_name = Some("bad.exe".into());
    bad.asset_size = None;
    bad.sha256 = Some("0".repeat(64));
    let err = download_installer(
        &bad,
        dir.path(),
        &tuning,
        &|url, http1| test_client_sync(url, http1),
        &|_, _, _| {},
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("checksum mismatch"), "unexpected error: {err}");
    assert!(!Path::new(dir.path()).join("bad.part").exists());
}