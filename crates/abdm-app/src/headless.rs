use std::collections::HashMap;
use std::time::Duration;

use abdm_core::{
    default_download_dir, extract_file_name_from_url, sanitize_windows_filename,
    DownloadCredentials, DownloadItem, DownloadItemContext, DownloadSettings,
    HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials, HttpDownloadItem,
    NewDownloadItemProps, OnDuplicateStrategy, StoragePaths,
};
use abdm_engine::{
    is_hls_content_type, DownloadManager, DownloadManagerConfig, DownloadManagerEvent,
    HttpClientConfig, RequestCredentials,
};
use anyhow::{bail, Context, Result};

use crate::cli::{parse_header_arg, DownloadArgs};
use crate::view_model::format_bytes;

pub async fn run_headless_download(args: DownloadArgs) -> Result<()> {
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

    let output_dir = args.output_dir.clone().unwrap_or_else(default_download_dir);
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
        DownloadCredentials::Http(c) => {
            DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, &folder_str, &file_name))
        }
        DownloadCredentials::Hls(c) => {
            DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, &folder_str, &file_name))
        }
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
        if let Some(len) = info.total_length.or(info.content_length).filter(|&n| n >= 0) {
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
