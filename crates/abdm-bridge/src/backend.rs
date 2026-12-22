//! Backend trait implemented by the desktop app (or test doubles / HTTP adapter)
//! plus request-ID deduplication matching `IntegrationHandlerImp.kt`.

use crate::error::Result;
use crate::models::{AddDownloadsFromIntegration, ApiQueueModel, NewDownloadTask};
use crate::REQUEST_ID_TTL;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Application backend handling browser integration and CLI API requests.
#[async_trait]
pub trait IntegrationBackend: Send + Sync + 'static {
    /// Enqueue download(s) via the GUI flow (matching `IntegrationHandler.addDownloadByGui`).
    async fn add_download_ui(&self, request: AddDownloadsFromIntegration) -> Result<()>;

    /// Create a download task headlessly and return its assigned ID
    /// (matching `IntegrationHandler.addDownload`).
    async fn add_download_headless(&self, task: NewDownloadTask) -> Result<i64>;

    /// List available queues (matching `IntegrationHandler.listQueues`).
    async fn list_queues(&self) -> Result<Vec<ApiQueueModel>>;

    /// Health check (matching `POST /ping` and native messaging `"ping"` action).
    async fn ping(&self) -> Result<()> {
        Ok(())
    }

    /// Bring the main application window to the foreground.
    async fn focus_window(&self) -> Result<()> {
        Ok(())
    }

    /// Return the active HTTP integration port, or `None` if inactive.
    async fn get_integration_port(&self) -> Result<Option<u16>> {
        Ok(None)
    }
}

/// Tracks recently seen `requestId` values to ignore duplicate retries across
/// transports (HTTP vs. Native Messaging), matching `IntegrationHandlerImp.kt`.
#[derive(Debug)]
pub struct RequestDeduplicator {
    ttl: Duration,
    seen: Mutex<HashMap<String, Instant>>,
}

impl Default for RequestDeduplicator {
    fn default() -> Self {
        Self::new(REQUEST_ID_TTL)
    }
}

impl RequestDeduplicator {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            seen: Mutex::new(HashMap::new()),
        }
    }

    /// Records `request_id` if present. Returns `true` if the same ID was already
    /// recorded within the TTL window (meaning this request is a duplicate).
    pub fn is_duplicate(&self, request_id: Option<&str>) -> bool {
        let Some(id) = request_id else {
            return false;
        };
        let now = Instant::now();
        let mut guard = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, ts| now.saturating_duration_since(*ts) <= self.ttl);
        if guard.contains_key(id) {
            return true;
        }
        guard.insert(id.to_owned(), now);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_ignores_none_and_tracks_ids_within_ttl() {
        let dedup = RequestDeduplicator::new(Duration::from_millis(80));
        assert!(!dedup.is_duplicate(None));
        assert!(!dedup.is_duplicate(None));

        assert!(!dedup.is_duplicate(Some("abc")));
        assert!(dedup.is_duplicate(Some("abc")));
        assert!(!dedup.is_duplicate(Some("xyz")));

        std::thread::sleep(Duration::from_millis(100));
        assert!(!dedup.is_duplicate(Some("abc")));
    }
}
