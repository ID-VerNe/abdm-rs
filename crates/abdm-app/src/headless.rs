use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use abdm_core::{
    default_download_dir, expand_path_vars, extract_file_name_from_url, sanitize_windows_filename,
    DownloadCredentials, DownloadItem, DownloadItemContext, DownloadSettings,
    FilePerHostSettingsStorage, HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials,
    HttpDownloadItem, NewDownloadItemProps, OnDuplicateStrategy, PerHostSettingsStorage,
    StoragePaths, TransactionalFileSaver,
};
use abdm_engine::{
    is_hls_content_type, DownloadManager, DownloadManagerConfig, DownloadManagerEvent,
    HttpClientConfig, RequestCredentials,
};
use anyhow::{bail, Context, Result};

use crate::cli::{parse_header_arg, DownloadArgs};
use crate::view_model::format_bytes;

#[cfg(test)]
pub async fn run_headless_download(args: DownloadArgs) -> Result<()> {
    run_headless_download_with_data_dir(args, None).await
}

pub async fn run_headless_download_with_data_dir(
    args: DownloadArgs,
    data_dir: Option<&Path>,
) -> Result<()> {
    let mut headers = HashMap::new();
    for raw in &args.headers {
        if let Some((k, v)) = parse_header_arg(raw) {
            headers.insert(k, v);
        } else {
            bail!("Invalid header format (expected 'Key: Value'): {raw}");
        }
    }
    if let Some(referer) = &args.referer {
        headers
            .entry("Referer".to_string())
            .or_insert_with(|| referer.clone());
    }

    let user_agent = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.clone());

    let output_dir = args
        .output_dir
        .as_ref()
        .map(|p| std::path::PathBuf::from(expand_path_vars(&p.to_string_lossy())))
        .unwrap_or_else(default_download_dir);
    std::fs::create_dir_all(&output_dir)
        .with_context(|| format!("creating output directory {}", output_dir.display()))?;

    struct TempStateDir(std::path::PathBuf);
    impl Drop for TempStateDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let tmp_dir = std::env::temp_dir().join(format!("abdm-rs-cli-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_dir).context("creating temporary CLI download state dir")?;
    let tmp_state = TempStateDir(tmp_dir);
    let mut settings = DownloadSettings::default();
    if let Some(threads) = args.threads {
        settings.default_thread_count = threads.max(1);
    }
    if let Some(limit) = args.speed_limit {
        settings.global_speed_limit = limit;
    }

    let manager = DownloadManager::from_config(DownloadManagerConfig {
        storage_paths: StoragePaths::new(&tmp_state.0),
        settings,
        http_config: HttpClientConfig::default(),
        retry_base_delay: Duration::from_millis(250),
    })?;
    manager.boot().await?;

    let user_paths = match data_dir {
        Some(dir) => StoragePaths::new(dir),
        None => StoragePaths::default_paths(),
    };
    let per_host_storage = FilePerHostSettingsStorage::new(
        user_paths.per_host_settings_file(),
        TransactionalFileSaver::new(),
    );
    match per_host_storage.get_all().await {
        Ok(rules) if !rules.is_empty() => manager.set_per_host_settings(rules),
        Ok(_) => {}
        Err(e) => tracing::warn!("Failed to load per-host rules for CLI download: {e}"),
    }

    let probe_creds = RequestCredentials {
        link: args.url.clone(),
        headers: if headers.is_empty() {
            None
        } else {
            Some(headers.clone())
        },
        username: None,
        password: None,
        download_page: args.referer.clone(),
        user_agent: user_agent.clone(),
        if_range: None,
    };

    let probe_info = manager.probe_url(&probe_creds).await.ok();
    let is_hls = args.url.to_ascii_lowercase().contains(".m3u8")
        || probe_info
            .as_ref()
            .and_then(|p| p.mime_type.as_deref())
            .is_some_and(is_hls_content_type);

    let resolved_name = args
        .name
        .clone()
        .or_else(|| probe_info.as_ref().and_then(|p| p.file_name.clone()))
        .or_else(|| extract_file_name_from_url(&args.url))
        .unwrap_or_else(|| {
            if is_hls {
                "stream.ts".to_string()
            } else {
                "download.bin".to_string()
            }
        });
    let file_name = sanitize_windows_filename(&resolved_name);

    let creds = if is_hls {
        DownloadCredentials::Hls(HlsDownloadCredentials {
            link: args.url.clone(),
            headers: probe_creds.headers.clone(),
            username: None,
            password: None,
            download_page: args.referer.clone(),
            user_agent,
        })
    } else {
        DownloadCredentials::Http(HttpDownloadCredentials {
            link: args.url.clone(),
            headers: probe_creds.headers.clone(),
            username: None,
            password: None,
            download_page: args.referer.clone(),
            user_agent,
        })
    };

    let folder_str = output_dir.to_string_lossy().into_owned();
    let mut item = match creds {
        DownloadCredentials::Http(c) => DownloadItem::Http(HttpDownloadItem::from_credentials(
            c,
            0,
            &folder_str,
            &file_name,
        )),
        DownloadCredentials::Hls(c) => DownloadItem::Hls(HlsDownloadItem::from_credentials(
            c,
            0,
            &folder_str,
            &file_name,
        )),
    };
    if let Some(threads) = args.threads {
        item.set_preferred_connection_count(Some(threads.max(1)));
    }
    if let Some(limit) = args.speed_limit {
        item.set_speed_limit(limit);
    }

    let id = manager
        .add_download(NewDownloadItemProps {
            download_item: item,
            on_duplicate_strategy: OnDuplicateStrategy::AddNumber,
            extra_config: None,
            context: DownloadItemContext {
                added_by: Some("cli".to_string()),
                ..Default::default()
            },
        })
        .await?;

    let saved_item = manager
        .get_download(id)
        .await?
        .context("added item missing from storage")?;
    println!(
        "Downloading {} -> {}",
        args.url,
        saved_item.file_path().display()
    );
    if let Some(info) = &probe_info {
        if let Some(len) = info
            .total_length
            .or(info.content_length)
            .filter(|&n| n >= 0)
        {
            println!(
                "Size: {} | Resume: {}",
                format_bytes(len as u64),
                if info.resume_support { "yes" } else { "no" }
            );
        }
    }

    manager.start(id).await?;

    let final_ev = manager.wait_for_download(id).await?;
    match final_ev {
        DownloadManagerEvent::JobCompleted { item, .. } => {
            let size = std::fs::metadata(item.file_path())
                .map(|m| m.len())
                .unwrap_or(0);
            println!(
                "Completed: {} ({})",
                item.file_path().display(),
                format_bytes(size)
            );
            Ok(())
        }
        DownloadManagerEvent::JobError { reason, .. } => {
            bail!("Download failed: {reason}");
        }
        DownloadManagerEvent::JobPaused { .. } => {
            bail!("Download paused before completion");
        }
        DownloadManagerEvent::JobRemoved { .. } => {
            bail!("Download removed before completion");
        }
        other => bail!("Unexpected final download event: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    const BODY: &[u8] = b"hello-headless-download-body";
    const HLS_BODY: &[u8] = &[0x47; 96];

    fn args(url: String, out: &std::path::Path) -> DownloadArgs {
        DownloadArgs {
            url,
            output_dir: Some(out.to_path_buf()),
            name: None,
            threads: None,
            headers: Vec::new(),
            referer: None,
            speed_limit: None,
        }
    }

    fn write_response(
        stream: &mut TcpStream,
        method: &str,
        status: &str,
        content_type: &str,
        extra_headers: &str,
        body: &[u8],
    ) {
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n{extra_headers}\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        if method != "HEAD" {
            let _ = stream.write_all(body);
        }
        let _ = stream.flush();
    }

    fn handle_mock_connection(
        mut stream: TcpStream,
        log: Arc<Mutex<Vec<String>>>,
        root_is_hls: bool,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 64 * 1024 {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
        let head = String::from_utf8_lossy(&buf).to_string();
        log.lock().unwrap().push(head.clone());
        let mut first = head.lines().next().unwrap_or_default().split_whitespace();
        let method = first.next().unwrap_or("GET");
        let target = first.next().unwrap_or("/");
        let path = target.split('?').next().unwrap_or("/");

        let hls_master =
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=500000,RESOLUTION=640x360\nindex.m3u8\n";
        let hls_media = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-ENDLIST\n";

        match path {
            "/file.bin" => write_response(
                &mut stream,
                method,
                "200 OK",
                "application/octet-stream",
                "ETag: \"mock-file\"\r\n",
                BODY,
            ),
            "/noext" => write_response(
                &mut stream,
                method,
                "200 OK",
                "application/octet-stream",
                "",
                BODY,
            ),
            "/named" => write_response(
                &mut stream,
                method,
                "200 OK",
                "application/octet-stream",
                "Content-Disposition: attachment; filename=\"probe-name.bin\"\r\n",
                BODY,
            ),
            "/" => {
                if root_is_hls {
                    write_response(
                        &mut stream,
                        method,
                        "200 OK",
                        "application/vnd.apple.mpegurl",
                        "",
                        hls_media.as_bytes(),
                    );
                } else {
                    write_response(
                        &mut stream,
                        method,
                        "200 OK",
                        "application/octet-stream",
                        "",
                        BODY,
                    );
                }
            }
            "/hls/master.m3u8" => write_response(
                &mut stream,
                method,
                "200 OK",
                "application/vnd.apple.mpegurl",
                "",
                hls_master.as_bytes(),
            ),
            "/hls/index.m3u8" => write_response(
                &mut stream,
                method,
                "200 OK",
                "application/vnd.apple.mpegurl",
                "",
                hls_media.as_bytes(),
            ),
            "/hls/seg0.ts" => {
                write_response(&mut stream, method, "200 OK", "video/mp2t", "", HLS_BODY)
            }
            "/seg0.ts" => write_response(&mut stream, method, "200 OK", "video/mp2t", "", HLS_BODY),
            _ => write_response(
                &mut stream,
                method,
                "404 Not Found",
                "text/plain",
                "",
                b"not found",
            ),
        }
    }

    fn spawn_mock_server_with_root(root_is_hls: bool) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log_thread = Arc::clone(&log);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let log = Arc::clone(&log_thread);
                std::thread::spawn(move || handle_mock_connection(stream, log, root_is_hls));
            }
        });
        (addr, log)
    }

    fn spawn_mock_server() -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        spawn_mock_server_with_root(true)
    }

    #[tokio::test]
    async fn invalid_header_is_rejected_before_touching_filesystem() {
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("should-not-exist");
        let mut a = args("http://127.0.0.1:1/file.bin".into(), &out);
        a.headers = vec!["not-a-header".into()];
        let err = run_headless_download(a).await.unwrap_err();
        assert!(err.to_string().contains("Invalid header format"));
        assert!(!out.exists());
    }

    #[tokio::test]
    async fn http_download_writes_named_file_and_forwards_headers() {
        let (addr, log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("out");
        let mut a = args(format!("http://{addr}/file.bin"), &out);
        a.name = Some("cli-test.bin".into());
        a.threads = Some(0); // clamped to 1
        a.speed_limit = Some(0);
        a.referer = Some("https://example.test/page".into());
        a.headers = vec!["X-Test: 1".into(), "User-Agent=HeadlessUA/1.0".into()];

        run_headless_download(a).await.unwrap();

        let saved = out.join("cli-test.bin");
        assert_eq!(std::fs::read(&saved).unwrap(), BODY);

        let requests = log.lock().unwrap().clone();
        let lower: Vec<String> = requests.iter().map(|r| r.to_ascii_lowercase()).collect();
        assert!(lower.iter().any(|r| r.starts_with("get /file.bin")));
        assert!(
            lower.iter().all(|r| r.contains("x-test: 1"))
                || lower.iter().any(|r| r.contains("x-test: 1"))
        );
        assert!(lower
            .iter()
            .any(|r| r.contains("user-agent: headlessua/1.0")));
        assert!(lower
            .iter()
            .any(|r| r.contains("referer: https://example.test/page")));
    }

    #[tokio::test]
    async fn filename_falls_back_to_url_probe_disposition_and_default() {
        let (addr, _log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();

        // URL path segment is used when --name and probe filename are absent.
        let out1 = tmp.path().join("out1");
        run_headless_download(args(format!("http://{addr}/noext"), &out1))
            .await
            .unwrap();
        assert_eq!(std::fs::read(out1.join("noext")).unwrap(), BODY);

        // Probe Content-Disposition filename wins over the URL path.
        let out2 = tmp.path().join("out2");
        run_headless_download(args(format!("http://{addr}/named"), &out2))
            .await
            .unwrap();
        assert_eq!(std::fs::read(out2.join("probe-name.bin")).unwrap(), BODY);

        // Root URL + probe filename absent -> generic download.bin fallback.
        let (http_addr, _) = spawn_mock_server_with_root(false);
        let out3 = tmp.path().join("out3");
        run_headless_download(args(format!("http://{http_addr}/"), &out3))
            .await
            .unwrap();
        assert_eq!(std::fs::read(out3.join("download.bin")).unwrap(), BODY);
    }

    #[tokio::test]
    async fn hls_download_uses_stream_ts_default_and_concatenates_segment() {
        let (addr, _log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("hls-out");

        // Root URL has no filename segment; probe MIME marks it as HLS.
        run_headless_download(args(format!("http://{addr}/"), &out))
            .await
            .unwrap();
        assert_eq!(std::fs::read(out.join("stream.ts")).unwrap(), HLS_BODY);

        // Master playlist URL downloads through the resolved media playlist.
        let out2 = tmp.path().join("hls-master-out");
        let mut a = args(format!("http://{addr}/hls/master.m3u8"), &out2);
        a.name = Some("video.ts".into());
        run_headless_download(a).await.unwrap();
        assert_eq!(std::fs::read(out2.join("video.ts")).unwrap(), HLS_BODY);
    }

    #[tokio::test]
    async fn duplicate_name_gets_numbered_suffix_instead_of_overwriting() {
        let (addr, _log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("dup-out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("dup.bin"), b"existing").unwrap();

        let mut a = args(format!("http://{addr}/file.bin"), &out);
        a.name = Some("dup.bin".into());
        run_headless_download(a).await.unwrap();

        assert_eq!(std::fs::read(out.join("dup.bin")).unwrap(), b"existing");
        let files: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(files.len(), 2, "files: {files:?}");
        let downloaded: Vec<_> = files
            .iter()
            .filter(|f| f.as_str() != "dup.bin")
            .map(|f| std::fs::read(out.join(f)).unwrap())
            .collect();
        assert_eq!(downloaded, vec![BODY.to_vec()]);
    }

    #[tokio::test]
    async fn missing_remote_file_returns_error() {
        let (addr, _log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();
        let out = tmp.path().join("missing-out");
        let mut a = args(format!("http://{addr}/missing.bin"), &out);
        a.name = Some("never.bin".into());
        let err = run_headless_download(a).await.unwrap_err();
        assert!(
            err.to_string().contains("Download failed"),
            "err was: {err}"
        );
        let produced: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(produced.is_empty(), "unexpected files: {produced:?}");
    }

    #[tokio::test]
    async fn headless_download_applies_saved_per_host_rules_from_data_dir() {
        let (addr, log) = spawn_mock_server();
        let tmp = TempDir::new().unwrap();
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let rules = vec![abdm_core::PerHostSettingsItem {
            host: addr.ip().to_string(),
            username: Some("cli-user".into()),
            password: Some("cli-pass".into()),
            user_agent: Some("CliRuleUA/1.0".into()),
            thread_count: Some(2),
            speed_limit: None,
        }];
        std::fs::write(
            data_dir.join("per_host_settings.json"),
            serde_json::to_vec(&rules).unwrap(),
        )
        .unwrap();

        let out = tmp.path().join("out");
        let mut a = args(format!("http://{addr}/file.bin"), &out);
        a.name = Some("authed.bin".into());
        run_headless_download_with_data_dir(a, Some(&data_dir))
            .await
            .unwrap();

        assert_eq!(std::fs::read(out.join("authed.bin")).unwrap(), BODY);
        let requests = log.lock().unwrap();
        assert!(
            requests.iter().any(|r| {
                let lower = r.to_ascii_lowercase();
                lower.contains("user-agent: cliruleua/1.0")
                    && lower.contains("authorization: basic ")
            }),
            "expected Basic Auth and User-Agent from per_host_settings.json, got: {requests:?}"
        );
    }
}
