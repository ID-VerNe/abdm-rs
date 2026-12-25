//! Wire-protocol JSON models matching AB Download Manager's Kotlin
//! `integration/core/src/main/kotlin/com/abdownloadmanager/integration/model/*.kt`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Polymorphic download credentials sent by the browser extension or CLI API.
///
/// Matches Kotlin `IDownloadCredentialsFromIntegration` with kotlinx.serialization's
/// default `"type"` class discriminator (`"http"` or `"hls"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DownloadCredentialsFromIntegration {
    #[serde(rename = "http")]
    Http(HttpDownloadCredentialsFromIntegration),
    #[serde(rename = "hls")]
    Hls(HlsDownloadCredentialsFromIntegration),
}

impl DownloadCredentialsFromIntegration {
    pub fn link(&self) -> &str {
        match self {
            Self::Http(c) => &c.link,
            Self::Hls(c) => &c.link,
        }
    }

    pub fn headers(&self) -> Option<&BTreeMap<String, String>> {
        match self {
            Self::Http(c) => c.headers.as_ref(),
            Self::Hls(c) => c.headers.as_ref(),
        }
    }

    pub fn download_page(&self) -> Option<&str> {
        match self {
            Self::Http(c) => c.download_page.as_deref(),
            Self::Hls(c) => c.download_page.as_deref(),
        }
    }

    pub fn suggested_name(&self) -> Option<&str> {
        match self {
            Self::Http(c) => c.suggested_name.as_deref(),
            Self::Hls(c) => c.suggested_name.as_deref(),
        }
    }

    pub fn http(link: impl Into<String>) -> Self {
        Self::Http(HttpDownloadCredentialsFromIntegration {
            link: link.into(),
            headers: None,
            download_page: None,
            suggested_name: None,
        })
    }

    pub fn hls(link: impl Into<String>) -> Self {
        Self::Hls(HlsDownloadCredentialsFromIntegration {
            link: link.into(),
            headers: None,
            download_page: None,
            suggested_name: None,
        })
    }
}

/// HTTP download credentials from browser integration (`@SerialName("http")`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpDownloadCredentialsFromIntegration {
    pub link: String,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub download_page: Option<String>,
    #[serde(default)]
    pub suggested_name: Option<String>,
}

/// HLS download credentials from browser integration (`@SerialName("hls")`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HlsDownloadCredentialsFromIntegration {
    pub link: String,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub download_page: Option<String>,
    #[serde(default)]
    pub suggested_name: Option<String>,
}

/// Import options accompanying `/add` and native messaging `add` requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDownloadOptionsFromIntegration {
    #[serde(default)]
    pub silent_add: bool,
    #[serde(default)]
    pub silent_start: bool,
}

/// Request body for `POST /add` and payload for native messaging `"add"` action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDownloadsFromIntegration {
    pub items: Vec<DownloadCredentialsFromIntegration>,
    #[serde(default)]
    pub options: AddDownloadOptionsFromIntegration,
    /// Same ID is sent across retries/transports of one logical request for deduplication.
    #[serde(default)]
    pub request_id: Option<String>,
}

impl AddDownloadsFromIntegration {
    /// Parse from a JSON string (matching Kotlin `AddDownloadsFromIntegration.createFromRequest`).
    pub fn from_json_str(data: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(data)
    }
}

/// Queue summary returned by `GET /queues`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiQueueModel {
    pub id: i64,
    pub name: String,
}

/// Request body for `POST /start-headless-download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDownloadTask {
    pub download_source: DownloadCredentialsFromIntegration,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub queue_id: Option<i64>,
    #[serde(default)]
    pub category_id: Option<i64>,
    #[serde(default)]
    pub start_download: bool,
    #[serde(default)]
    pub start_queue: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserialize_http_and_hls_credentials() {
        let raw = r#"{
            "items": [
                {
                    "type": "http",
                    "link": "https://example.com/file.zip",
                    "headers": { "User-Agent": "Chrome", "Referer": "https://example.com" },
                    "downloadPage": "https://example.com/dl",
                    "suggestedName": "archive.zip",
                    "futureField": 123
                },
                {
                    "type": "hls",
                    "link": "https://example.com/stream.m3u8"
                }
            ],
            "options": { "silentAdd": true, "silentStart": false },
            "requestId": "req-42"
        }"#;

        let req = AddDownloadsFromIntegration::from_json_str(raw).unwrap();
        assert_eq!(req.items.len(), 2);
        assert_eq!(req.request_id.as_deref(), Some("req-42"));
        assert!(req.options.silent_add);
        assert!(!req.options.silent_start);

        match &req.items[0] {
            DownloadCredentialsFromIntegration::Http(c) => {
                assert_eq!(c.link, "https://example.com/file.zip");
                assert_eq!(c.download_page.as_deref(), Some("https://example.com/dl"));
                assert_eq!(c.suggested_name.as_deref(), Some("archive.zip"));
                assert_eq!(
                    c.headers
                        .as_ref()
                        .unwrap()
                        .get("Referer")
                        .map(String::as_str),
                    Some("https://example.com")
                );
            }
            _ => panic!("expected http"),
        }

        match &req.items[1] {
            DownloadCredentialsFromIntegration::Hls(c) => {
                assert_eq!(c.link, "https://example.com/stream.m3u8");
                assert!(c.headers.is_none());
                assert!(c.download_page.is_none());
                assert!(c.suggested_name.is_none());
            }
            _ => panic!("expected hls"),
        }
    }

    #[test]
    fn defaults_applied_for_optional_fields() {
        let raw = r#"{"items":[{"type":"http","link":"https://a.test/x"}]}"#;
        let req = AddDownloadsFromIntegration::from_json_str(raw).unwrap();
        assert!(!req.options.silent_add);
        assert!(!req.options.silent_start);
        assert!(req.request_id.is_none());

        let task_raw = r#"{"downloadSource":{"type":"http","link":"https://a.test/y"}}"#;
        let task: NewDownloadTask = serde_json::from_str(task_raw).unwrap();
        assert!(!task.start_download);
        assert!(!task.start_queue);
        assert!(task.folder.is_none());
        assert!(task.name.is_none());
        assert!(task.queue_id.is_none());
        assert!(task.category_id.is_none());
    }

    #[test]
    fn serializes_camel_case_and_type_tag() {
        let req = AddDownloadsFromIntegration {
            items: vec![DownloadCredentialsFromIntegration::http(
                "https://example.com/a.bin",
            )],
            options: AddDownloadOptionsFromIntegration {
                silent_add: true,
                silent_start: true,
            },
            request_id: Some("r1".into()),
        };
        let v: serde_json::Value = serde_json::to_value(&req).unwrap();
        assert_eq!(v["items"][0]["type"], "http");
        assert_eq!(v["options"]["silentAdd"], true);
        assert_eq!(v["options"]["silentStart"], true);
        assert_eq!(v["requestId"], "r1");
    }
}
