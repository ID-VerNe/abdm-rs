//! Stateful update coordinator: signed feed checks, engine-backed downloads, persisted
//! throttling/retries/dismissals, and configurable scheduler queries.

use std::path::{Path, PathBuf};

use abdm_core::{DownloadSettings, ProxyStrategy};
use abdm_engine::HttpDownloaderClient;
use parking_lot::{Mutex, RwLock};

use super::download::download_installer;
use super::feed::{embedded_public_key, fetch_latest_update_with, UpdateEndpoints};
use super::state::{
    self, default_state_path, PersistedUpdateState, UpdateSchedule,
};
use super::types::{current_version, CheckTrigger, UpdateInfo, UpdateState};

/// Coordinates all updater state transitions shared by the UI and background tasks.
pub struct UpdateService {
    state: Mutex<UpdateState>,
    persisted: Mutex<PersistedUpdateState>,
    state_path: PathBuf,
    updates_dir: PathBuf,
    client: HttpDownloaderClient,
    download_settings: RwLock<DownloadSettings>,
    schedule: RwLock<UpdateSchedule>,
    endpoints: UpdateEndpoints,
    public_key: [u8; 32],
    current_version: String,
}

impl UpdateService {
    /// Creates the production updater reusing the app's shared download HTTP client.
    pub fn new(
        client: HttpDownloaderClient,
        settings: DownloadSettings,
        schedule: UpdateSchedule,
    ) -> Self {
        let state_path = default_state_path();
        let persisted = PersistedUpdateState::load(&state_path);
        let public_key = embedded_public_key().expect("embedded update public key must be valid");
        Self {
            state: Mutex::new(UpdateState::Idle),
            persisted: Mutex::new(persisted),
            state_path,
            updates_dir: super::updates_dir(),
            client,
            download_settings: RwLock::new(settings),
            schedule: RwLock::new(schedule),
            endpoints: UpdateEndpoints::default(),
            public_key,
            current_version: current_version().to_string(),
        }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_for_test(
        client: HttpDownloaderClient,
        settings: DownloadSettings,
        schedule: UpdateSchedule,
        state_path: PathBuf,
        updates_dir: PathBuf,
        endpoints: UpdateEndpoints,
        public_key: [u8; 32],
        current_version: &str,
    ) -> Self {
        let persisted = PersistedUpdateState::load(&state_path);
        Self {
            state: Mutex::new(UpdateState::Idle),
            persisted: Mutex::new(persisted),
            state_path,
            updates_dir,
            client,
            download_settings: RwLock::new(settings),
            schedule: RwLock::new(schedule),
            endpoints,
            public_key,
            current_version: current_version.to_string(),
        }
    }

    pub fn current_state(&self) -> UpdateState {
        self.state.lock().clone()
    }

    /// Switches proxy routing and clears cached system/PAC lookups on the shared client.
    pub fn update_proxy(&self, strategy: ProxyStrategy) {
        let mut config = self.client.config();
        config.proxy_strategy = strategy;
        if let Err(err) = self.client.update_config(config) {
            tracing::warn!("failed to update updater HTTP proxy: {err}");
        }
    }

    /// Applies live download settings (threads, speed limit, retries, sparse allocation).
    pub fn update_download_settings(&self, settings: DownloadSettings) {
        *self.download_settings.write() = settings;
    }

    /// Applies configurable background check interval and auto-download throttle.
    pub fn update_schedule(&self, schedule: UpdateSchedule) {
        *self.schedule.write() = schedule;
    }

    /// Returns an `Available` update that has a URL and verified checksum to download.
    pub fn available_for_download(&self) -> Option<UpdateInfo> {
        match &*self.state.lock() {
            UpdateState::Available(info)
                if info.download_url.is_some() && info.sha256.is_some() =>
            {
                Some(info.clone())
            }
            _ => None,
        }
    }

    pub fn is_dismissed(&self, version: &str) -> bool {
        self.persisted
            .lock()
            .is_dismissed(version, state::unix_now())
    }

    pub fn dismiss(&self, version: &str) {
        self.persisted
            .lock()
            .dismiss(version, state::unix_now());
        self.persist_snapshot();
    }

    /// Clears a dismissed error banner so a manual check can surface failures again.
    pub fn clear_error_dismiss(&self) {
        let changed = {
            let mut persisted = self.persisted.lock();
            if persisted.dismissed_version.as_deref() == Some("__error__") {
                persisted.dismissed_version = None;
                persisted.dismissed_at = None;
                true
            } else {
                false
            }
        };
        if changed {
            self.persist_snapshot();
        }
    }

    pub fn periodic_check_due(&self, now: u64) -> bool {
        let interval = self.schedule.read().check_interval_secs;
        !self.state.lock().is_busy()
            && self
                .persisted
                .lock()
                .periodic_check_due_with(now, interval)
    }

    /// Consumes one due download retry; returns false when not due or the state is busy.
    pub fn take_due_retry(&self, now: u64) -> bool {
        if self.state.lock().is_busy() {
            return false;
        }
        let due = self.persisted.lock().take_due_retry(now).is_some();
        if due {
            self.persist_snapshot();
        }
        due
    }

    pub fn set_failed(&self, message: impl Into<String>) {
        *self.state.lock() = UpdateState::Failed(message.into());
    }

    /// Runs a check; automatic triggers respect the configured auto-download throttle and
    /// manual/retry triggers bypass it.
    pub async fn check(&self, trigger: CheckTrigger, auto_download: bool, ctx: egui::Context) {
        {
            let mut state = self.state.lock();
            if state.is_busy() {
                return;
            }
            *state = UpdateState::Checking;
        }
        tracing::info!(trigger = ?trigger, auto_download, "Checking for updates");
        ctx.request_repaint();

        let user_agent = format!("abdm-rs/{}", self.current_version);
        let result = fetch_latest_update_with(
            &self.client,
            &self.endpoints,
            &self.public_key,
            &self.current_version,
            &user_agent,
        )
        .await;
        let now = state::unix_now();
        match result {
            Ok(Some(info)) => {
                tracing::info!(
                    version = %info.version,
                    auto_download = auto_download,
                    "Update available"
                );
                self.persisted.lock().record_check(now);
                self.persist_snapshot();
                let can_auto = auto_download
                    && info.download_url.is_some()
                    && info.sha256.is_some()
                    && self.allow_auto_download(trigger, now);
                *self.state.lock() = UpdateState::Available(info.clone());
                ctx.request_repaint();
                if can_auto {
                    self.download_and_stage(info, ctx).await;
                }
            }
            Ok(None) => {
                tracing::info!("No update available");
                {
                    let mut persisted = self.persisted.lock();
                    persisted.record_check(now);
                    persisted.clear_retry();
                }
                self.persist_snapshot();
                *self.state.lock() = UpdateState::UpToDate;
                ctx.request_repaint();
            }
            Err(err) => {
                tracing::warn!("update check failed: {err}");
                self.persisted.lock().record_check(now);
                self.persist_snapshot();
                *self.state.lock() = UpdateState::Failed(err.to_string());
                ctx.request_repaint();
            }
        }
    }

    /// Downloads the installer for a known available update and marks it ready.
    pub async fn start_download(&self, info: UpdateInfo, ctx: egui::Context) {
        if info.download_url.is_none() || info.asset_name.is_none() || info.sha256.is_none() {
            tracing::warn!("update download skipped: signed manifest is missing URL/name/checksum");
            *self.state.lock() = UpdateState::Available(info);
            ctx.request_repaint();
            return;
        }
        self.download_and_stage(info, ctx).await;
    }

    /// Removes stale partial files and installers not newer than `current`.
    pub fn cleanup_old_installers(&self, current: &str, keep: Option<&Path>) -> usize {
        state::cleanup_old_installers(&self.updates_dir, current, keep)
    }

    fn allow_auto_download(&self, trigger: CheckTrigger, now: u64) -> bool {
        match trigger {
            CheckTrigger::Manual | CheckTrigger::Retry => true,
            CheckTrigger::Startup | CheckTrigger::Scheduled => {
                let throttle = self.schedule.read().download_throttle_secs;
                self.persisted
                    .lock()
                    .download_allowed_with(now, throttle)
            }
        }
    }

    fn persist_snapshot(&self) {
        let snapshot = self.persisted.lock().clone();
        if let Err(err) = snapshot.save(&self.state_path) {
            tracing::warn!("failed to persist update state: {err}");
        }
    }

    fn begin_download(&self, info: &UpdateInfo) -> bool {
        let mut state = self.state.lock();
        if state.is_busy() {
            return false;
        }
        *state = UpdateState::Downloading {
            info: info.clone(),
            downloaded: 0,
            total: info.asset_size,
            speed_bps: 0,
        };
        true
    }

    async fn download_and_stage(&self, info: UpdateInfo, ctx: egui::Context) {
        if !self.begin_download(&info) {
            return;
        }
        tracing::info!(version = %info.version, "Starting update installer download");
        ctx.request_repaint();
        self.persisted
            .lock()
            .record_download(state::unix_now());
        self.persist_snapshot();

        let info_for_progress = info.clone();
        let state_ref = &self.state;
        let progress_ctx = ctx.clone();
        let on_progress = move |downloaded: u64, total: Option<u64>, speed_bps: u64| {
            *state_ref.lock() = UpdateState::Downloading {
                info: info_for_progress.clone(),
                downloaded,
                total,
                speed_bps,
            };
            progress_ctx.request_repaint();
        };
        let settings = self.download_settings.read().clone();
        let user_agent = format!("abdm-rs/{}", self.current_version);
        match download_installer(
            &self.client,
            &info,
            &self.updates_dir,
            &settings,
            &user_agent,
            &on_progress,
        )
        .await
        {
            Ok(installer) => {
                tracing::info!(
                    version = %info.version,
                    installer = %installer.display(),
                    "Update installer staged and verified"
                );
                self.persisted.lock().clear_retry();
                self.persist_snapshot();
                self.cleanup_old_installers(&info.version, Some(&installer));
                *self.state.lock() = UpdateState::Ready { info, installer };
                ctx.request_repaint();
            }
            Err(err) => {
                tracing::warn!("update download failed: {err}");
                self.persisted
                    .lock()
                    .schedule_retry(&info.version, state::unix_now());
                self.persist_snapshot();
                *self.state.lock() = UpdateState::Failed(err.to_string());
                ctx.request_repaint();
            }
        }
    }
}