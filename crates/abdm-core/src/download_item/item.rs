use super::{
    validate_http_url, DownloadCredentials, DownloadStatus, HlsDownloadCredentials,
    HttpDownloadCredentials,
};
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub type DownloadId = i64;

/// Sentinel value matching Kotlin `IDownloadItem.LENGTH_UNKNOWN`.
pub const LENGTH_UNKNOWN: i64 = -1;

fn default_content_length() -> i64 {
    LENGTH_UNKNOWN
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpDownloadItem {
    pub id: DownloadId,
    pub folder: String,
    pub name: String,
    pub link: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "downloadPage"
    )]
    pub download_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "userAgent")]
    pub user_agent: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "serverETag"
    )]
    pub server_etag: Option<String>,
    #[serde(default = "default_content_length", rename = "contentLength")]
    pub content_length: i64,
    #[serde(default, rename = "dateAdded")]
    pub date_added: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "startTime"
    )]
    pub start_time: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "completeTime"
    )]
    pub complete_time: Option<i64>,
    #[serde(default)]
    pub status: DownloadStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "preferredConnectionCount"
    )]
    pub preferred_connection_count: Option<u32>,
    #[serde(default, rename = "speedLimit")]
    pub speed_limit: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "fileChecksum"
    )]
    pub file_checksum: Option<String>,
}

impl HttpDownloadItem {
    pub fn from_credentials(
        credentials: HttpDownloadCredentials,
        id: DownloadId,
        folder: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self {
            id,
            folder: folder.into(),
            name: name.into(),
            link: credentials.link,
            headers: credentials.headers,
            username: credentials.username,
            password: credentials.password,
            download_page: credentials.download_page,
            user_agent: credentials.user_agent,
            server_etag: None,
            content_length: LENGTH_UNKNOWN,
            date_added: chrono::Utc::now().timestamp_millis(),
            start_time: None,
            complete_time: None,
            status: DownloadStatus::Added,
            preferred_connection_count: None,
            speed_limit: 0,
            file_checksum: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_http_url(&self.link)?;
        Ok(())
    }

    pub fn apply_credentials(&mut self, credentials: HttpDownloadCredentials) {
        self.link = credentials.link;
        self.headers = credentials.headers;
        self.username = credentials.username;
        self.password = credentials.password;
        self.download_page = credentials.download_page;
        self.user_agent = credentials.user_agent;
    }

    pub fn credentials(&self) -> HttpDownloadCredentials {
        HttpDownloadCredentials {
            link: self.link.clone(),
            headers: self.headers.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            download_page: self.download_page.clone(),
            user_agent: self.user_agent.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlsDownloadItem {
    pub id: DownloadId,
    pub folder: String,
    pub name: String,
    pub link: String,
    #[serde(default = "default_content_length", rename = "contentLength")]
    pub content_length: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "downloadPage"
    )]
    pub download_page: Option<String>,
    #[serde(default, rename = "dateAdded")]
    pub date_added: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "startTime"
    )]
    pub start_time: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "completeTime"
    )]
    pub complete_time: Option<i64>,
    #[serde(default)]
    pub status: DownloadStatus,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "preferredConnectionCount"
    )]
    pub preferred_connection_count: Option<u32>,
    #[serde(default, rename = "speedLimit")]
    pub speed_limit: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "fileChecksum"
    )]
    pub file_checksum: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "userAgent")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
}

impl HlsDownloadItem {
    pub fn from_credentials(
        credentials: HlsDownloadCredentials,
        id: DownloadId,
        folder: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self {
            id,
            folder: folder.into(),
            name: name.into(),
            link: credentials.link,
            content_length: LENGTH_UNKNOWN,
            download_page: credentials.download_page,
            date_added: chrono::Utc::now().timestamp_millis(),
            start_time: None,
            complete_time: None,
            status: DownloadStatus::Added,
            preferred_connection_count: None,
            speed_limit: 0,
            file_checksum: None,
            headers: credentials.headers,
            username: credentials.username,
            password: credentials.password,
            user_agent: credentials.user_agent,
            duration: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_http_url(&self.link)?;
        Ok(())
    }

    pub fn apply_credentials(&mut self, credentials: HlsDownloadCredentials) {
        self.link = credentials.link;
        self.headers = credentials.headers;
        self.username = credentials.username;
        self.password = credentials.password;
        self.download_page = credentials.download_page;
        self.user_agent = credentials.user_agent;
    }

    pub fn credentials(&self) -> HlsDownloadCredentials {
        HlsDownloadCredentials {
            link: self.link.clone(),
            headers: self.headers.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            download_page: self.download_page.clone(),
            user_agent: self.user_agent.clone(),
        }
    }
}

/// Polymorphic download item persisted to disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DownloadItem {
    #[serde(rename = "http")]
    Http(HttpDownloadItem),
    #[serde(rename = "hls")]
    Hls(HlsDownloadItem),
}

macro_rules! delegate_item {
    ($self:expr, |$i:ident| $body:expr) => {
        match $self {
            Self::Http($i) => $body,
            Self::Hls($i) => $body,
        }
    };
}

impl DownloadItem {
    pub fn id(&self) -> DownloadId {
        delegate_item!(self, |i| i.id)
    }

    pub fn set_id(&mut self, id: DownloadId) {
        delegate_item!(self, |i| i.id = id);
    }

    pub fn folder(&self) -> &str {
        delegate_item!(self, |i| &i.folder)
    }

    pub fn set_folder(&mut self, folder: impl Into<String>) {
        delegate_item!(self, |i| i.folder = folder.into());
    }

    pub fn name(&self) -> &str {
        delegate_item!(self, |i| &i.name)
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        delegate_item!(self, |i| i.name = name.into());
    }

    pub fn file_path(&self) -> PathBuf {
        PathBuf::from(self.folder()).join(self.name())
    }

    pub fn link(&self) -> &str {
        delegate_item!(self, |i| &i.link)
    }

    pub fn headers(&self) -> Option<&HashMap<String, String>> {
        delegate_item!(self, |i| i.headers.as_ref())
    }

    pub fn username(&self) -> Option<&str> {
        delegate_item!(self, |i| i.username.as_deref())
    }

    pub fn password(&self) -> Option<&str> {
        delegate_item!(self, |i| i.password.as_deref())
    }

    pub fn download_page(&self) -> Option<&str> {
        delegate_item!(self, |i| i.download_page.as_deref())
    }

    pub fn user_agent(&self) -> Option<&str> {
        delegate_item!(self, |i| i.user_agent.as_deref())
    }

    pub fn content_length(&self) -> i64 {
        delegate_item!(self, |i| i.content_length)
    }

    pub fn set_content_length(&mut self, len: i64) {
        delegate_item!(self, |i| i.content_length = len);
    }

    pub fn date_added(&self) -> i64 {
        delegate_item!(self, |i| i.date_added)
    }

    pub fn start_time(&self) -> Option<i64> {
        delegate_item!(self, |i| i.start_time)
    }

    pub fn set_start_time(&mut self, time: Option<i64>) {
        delegate_item!(self, |i| i.start_time = time);
    }

    pub fn complete_time(&self) -> Option<i64> {
        delegate_item!(self, |i| i.complete_time)
    }

    pub fn set_complete_time(&mut self, time: Option<i64>) {
        delegate_item!(self, |i| i.complete_time = time);
    }

    pub fn status(&self) -> DownloadStatus {
        delegate_item!(self, |i| i.status)
    }

    pub fn set_status(&mut self, status: DownloadStatus) {
        delegate_item!(self, |i| i.status = status);
    }

    pub fn preferred_connection_count(&self) -> Option<u32> {
        delegate_item!(self, |i| i.preferred_connection_count)
    }

    pub fn set_preferred_connection_count(&mut self, count: Option<u32>) {
        delegate_item!(self, |i| i.preferred_connection_count = count);
    }

    pub fn speed_limit(&self) -> u64 {
        delegate_item!(self, |i| i.speed_limit)
    }

    pub fn set_speed_limit(&mut self, limit: u64) {
        delegate_item!(self, |i| i.speed_limit = limit);
    }

    pub fn file_checksum(&self) -> Option<&str> {
        delegate_item!(self, |i| i.file_checksum.as_deref())
    }

    pub fn set_file_checksum(&mut self, checksum: Option<String>) {
        delegate_item!(self, |i| i.file_checksum = checksum);
    }

    pub fn validate(&self) -> Result<()> {
        delegate_item!(self, |i| i.validate())
    }

    pub fn credentials(&self) -> DownloadCredentials {
        match self {
            Self::Http(i) => DownloadCredentials::Http(i.credentials()),
            Self::Hls(i) => DownloadCredentials::Hls(i.credentials()),
        }
    }

    pub fn apply_credentials(&mut self, credentials: DownloadCredentials) {
        match (self, credentials) {
            (Self::Http(item), DownloadCredentials::Http(c)) => item.apply_credentials(c),
            (Self::Hls(item), DownloadCredentials::Hls(c)) => item.apply_credentials(c),
            _ => {}
        }
    }
}

impl From<HttpDownloadItem> for DownloadItem {
    fn from(value: HttpDownloadItem) -> Self {
        Self::Http(value)
    }
}

impl From<HlsDownloadItem> for DownloadItem {
    fn from(value: HlsDownloadItem) -> Self {
        Self::Hls(value)
    }
}
