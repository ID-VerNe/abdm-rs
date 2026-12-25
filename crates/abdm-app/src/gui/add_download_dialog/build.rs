use std::collections::HashMap;

use abdm_core::{
    DownloadCredentials, DownloadItem, HlsDownloadCredentials, HlsDownloadItem,
    HttpDownloadCredentials, HttpDownloadItem,
};

pub(super) struct DownloadBuildSpec<'a> {
    pub(super) url: String,
    pub(super) folder: &'a str,
    pub(super) file_name: &'a str,
    pub(super) headers: HashMap<String, String>,
    pub(super) download_page: Option<String>,
    pub(super) file_checksum: Option<String>,
    pub(super) is_hls: bool,
    pub(super) threads: Option<u32>,
    pub(super) speed_limit_kbps: Option<u64>,
}

pub(super) fn build_download_item(spec: DownloadBuildSpec<'_>) -> DownloadItem {
    let DownloadBuildSpec {
        url,
        folder,
        file_name,
        headers,
        download_page,
        file_checksum,
        is_hls,
        threads,
        speed_limit_kbps,
    } = spec;
    let user_agent = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.clone());
    let is_hls = is_hls || url.to_ascii_lowercase().contains(".m3u8");
    let creds = if is_hls {
        DownloadCredentials::Hls(HlsDownloadCredentials {
            link: url,
            headers: (!headers.is_empty()).then_some(headers),
            username: None,
            password: None,
            download_page,
            user_agent,
        })
    } else {
        DownloadCredentials::Http(HttpDownloadCredentials {
            link: url,
            headers: (!headers.is_empty()).then_some(headers),
            username: None,
            password: None,
            download_page,
            user_agent,
        })
    };

    let mut item = match creds {
        DownloadCredentials::Http(c) => {
            DownloadItem::Http(HttpDownloadItem::from_credentials(c, 0, folder, file_name))
        }
        DownloadCredentials::Hls(c) => {
            DownloadItem::Hls(HlsDownloadItem::from_credentials(c, 0, folder, file_name))
        }
    };
    if let Some(t) = threads {
        item.set_preferred_connection_count(Some(t.max(1)));
    }
    if let Some(kbps) = speed_limit_kbps {
        item.set_speed_limit(kbps.saturating_mul(1024));
    }
    item.set_file_checksum(file_checksum);
    item
}
