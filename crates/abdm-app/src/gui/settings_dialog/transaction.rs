//! Transactional persistence of the settings dialog draft.
//!
//! Kept separate from egui/`AbdmApp` so the ordering and rollback behaviour
//! (autostart -> settings -> proxy -> live HTTP client) can be unit-tested with
//! an in-memory backend.

use abdm_core::{AppSettings, ProxyData};
use abdm_engine::HttpClientConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ApplyStage {
    Autostart,
    SettingsSave,
    ProxySave,
    HttpConfig,
}

#[derive(Debug)]
pub(super) struct ApplyFailure {
    pub stage: ApplyStage,
    pub detail: String,
}

pub(super) trait ApplyBackend {
    fn sync_autostart(&mut self, enabled: bool) -> Result<(), String>;
    fn save_settings(&mut self, settings: &AppSettings) -> Result<(), String>;
    fn save_proxy(&mut self, proxy: &ProxyData) -> Result<(), String>;
    fn update_http_config(&mut self, config: &HttpClientConfig) -> Result<(), String>;
}

/// Applies side effects in a fixed order and rolls back earlier effects when a
/// later step fails. Rollback failures are ignored (best-effort) because the
/// original failure is what gets surfaced to the user.
pub(super) fn apply_transaction<B: ApplyBackend + ?Sized>(
    backend: &mut B,
    old_settings: &AppSettings,
    old_proxy: &ProxyData,
    new_settings: &AppSettings,
    new_proxy: &ProxyData,
    http_config: &HttpClientConfig,
) -> Result<(), ApplyFailure> {
    if let Err(detail) = backend.sync_autostart(new_settings.auto_start_on_boot) {
        return Err(ApplyFailure {
            stage: ApplyStage::Autostart,
            detail,
        });
    }
    if let Err(detail) = backend.save_settings(new_settings) {
        if let Err(e) = backend.sync_autostart(old_settings.auto_start_on_boot) {
            tracing::warn!("Failed to roll back auto-start after settings save failure: {e}");
        }
        return Err(ApplyFailure {
            stage: ApplyStage::SettingsSave,
            detail,
        });
    }
    if let Err(detail) = backend.save_proxy(new_proxy) {
        if let Err(e) = backend.save_settings(old_settings) {
            tracing::warn!("Failed to roll back settings after proxy save failure: {e}");
        }
        if let Err(e) = backend.sync_autostart(old_settings.auto_start_on_boot) {
            tracing::warn!("Failed to roll back auto-start after proxy save failure: {e}");
        }
        return Err(ApplyFailure {
            stage: ApplyStage::ProxySave,
            detail,
        });
    }
    if let Err(detail) = backend.update_http_config(http_config) {
        if let Err(e) = backend.save_settings(old_settings) {
            tracing::warn!("Failed to roll back settings after HTTP config failure: {e}");
        }
        if let Err(e) = backend.save_proxy(old_proxy) {
            tracing::warn!("Failed to roll back proxy after HTTP config failure: {e}");
        }
        if let Err(e) = backend.sync_autostart(old_settings.auto_start_on_boot) {
            tracing::warn!("Failed to roll back auto-start after HTTP config failure: {e}");
        }
        return Err(ApplyFailure {
            stage: ApplyStage::HttpConfig,
            detail,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeBackend {
        calls: Vec<String>,
        autostart_fail_on_call: Option<usize>,
        settings_fail_on_call: Option<usize>,
        proxy_fail_on_call: Option<usize>,
        http_fail: Option<String>,
        autostart_calls: usize,
        settings_calls: usize,
        proxy_calls: usize,
        saved_settings: Option<AppSettings>,
        saved_proxy: Option<ProxyData>,
        autostart: Option<bool>,
    }

    impl ApplyBackend for FakeBackend {
        fn sync_autostart(&mut self, enabled: bool) -> Result<(), String> {
            self.autostart_calls += 1;
            self.calls.push(format!("autostart:{enabled}"));
            if self.autostart_fail_on_call == Some(self.autostart_calls) {
                return Err("autostart failed".into());
            }
            self.autostart = Some(enabled);
            Ok(())
        }

        fn save_settings(&mut self, settings: &AppSettings) -> Result<(), String> {
            self.settings_calls += 1;
            self.calls.push(format!("settings:{}", settings.api_port));
            if self.settings_fail_on_call == Some(self.settings_calls) {
                return Err("settings failed".into());
            }
            self.saved_settings = Some(settings.clone());
            Ok(())
        }

        fn save_proxy(&mut self, proxy: &ProxyData) -> Result<(), String> {
            self.proxy_calls += 1;
            self.calls
                .push(format!("proxy:{}", proxy.proxy_with_rules.proxy.port));
            if self.proxy_fail_on_call == Some(self.proxy_calls) {
                return Err("proxy failed".into());
            }
            self.saved_proxy = Some(proxy.clone());
            Ok(())
        }

        fn update_http_config(&mut self, _config: &HttpClientConfig) -> Result<(), String> {
            self.calls.push("http".into());
            match &self.http_fail {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    fn settings(port: u16, autostart: bool) -> AppSettings {
        AppSettings {
            api_port: port,
            auto_start_on_boot: autostart,
            ..Default::default()
        }
    }

    fn proxy(port: u16) -> ProxyData {
        let mut p = ProxyData::default();
        p.proxy_with_rules.proxy.port = port;
        p
    }

    #[test]
    fn success_applies_all_steps_in_order() {
        let mut backend = FakeBackend::default();
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let old_p = proxy(2080);
        let new_p = proxy(2081);
        let cfg = HttpClientConfig::default();

        apply_transaction(&mut backend, &old_s, &old_p, &new_s, &new_p, &cfg).unwrap();
        assert_eq!(
            backend.calls,
            vec!["autostart:true", "settings:15152", "proxy:2081", "http"]
        );
        assert_eq!(backend.saved_settings.as_ref().unwrap().api_port, 15152);
        assert_eq!(
            backend
                .saved_proxy
                .as_ref()
                .unwrap()
                .proxy_with_rules
                .proxy
                .port,
            2081
        );
    }

    #[test]
    fn autostart_failure_has_no_persistent_side_effects() {
        let mut backend = FakeBackend {
            autostart_fail_on_call: Some(1),
            ..Default::default()
        };
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let err = apply_transaction(
            &mut backend,
            &old_s,
            &proxy(2080),
            &new_s,
            &proxy(2081),
            &HttpClientConfig::default(),
        )
        .unwrap_err();
        assert_eq!(err.stage, ApplyStage::Autostart);
        assert_eq!(err.detail, "autostart failed");
        assert_eq!(backend.calls, vec!["autostart:true"]);
        assert!(backend.saved_settings.is_none());
        assert!(backend.saved_proxy.is_none());
    }

    #[test]
    fn settings_save_failure_rolls_back_autostart_only() {
        let mut backend = FakeBackend {
            settings_fail_on_call: Some(1),
            ..Default::default()
        };
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let err = apply_transaction(
            &mut backend,
            &old_s,
            &proxy(2080),
            &new_s,
            &proxy(2081),
            &HttpClientConfig::default(),
        )
        .unwrap_err();
        assert_eq!(err.stage, ApplyStage::SettingsSave);
        assert_eq!(err.detail, "settings failed");
        assert_eq!(
            backend.calls,
            vec!["autostart:true", "settings:15152", "autostart:false"]
        );
        assert_eq!(backend.autostart, Some(false));
        assert!(backend.saved_settings.is_none());
    }

    #[test]
    fn proxy_save_failure_rolls_back_settings_and_autostart() {
        let mut backend = FakeBackend {
            proxy_fail_on_call: Some(1),
            ..Default::default()
        };
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let old_p = proxy(2080);
        let new_p = proxy(2081);
        let err = apply_transaction(
            &mut backend,
            &old_s,
            &old_p,
            &new_s,
            &new_p,
            &HttpClientConfig::default(),
        )
        .unwrap_err();
        assert_eq!(err.stage, ApplyStage::ProxySave);
        assert_eq!(err.detail, "proxy failed");
        assert_eq!(
            backend.calls,
            vec![
                "autostart:true",
                "settings:15152",
                "proxy:2081",
                "settings:15151",
                "autostart:false"
            ]
        );
        assert_eq!(backend.saved_settings.as_ref().unwrap().api_port, 15151);
        assert!(backend.saved_proxy.is_none());
    }

    #[test]
    fn http_update_failure_rolls_back_proxy_settings_and_autostart() {
        let mut backend = FakeBackend {
            http_fail: Some("bad proxy url".into()),
            ..Default::default()
        };
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let old_p = proxy(2080);
        let new_p = proxy(2081);
        let err = apply_transaction(
            &mut backend,
            &old_s,
            &old_p,
            &new_s,
            &new_p,
            &HttpClientConfig::default(),
        )
        .unwrap_err();
        assert_eq!(err.stage, ApplyStage::HttpConfig);
        assert_eq!(err.detail, "bad proxy url");
        assert_eq!(
            backend.calls,
            vec![
                "autostart:true",
                "settings:15152",
                "proxy:2081",
                "http",
                "settings:15151",
                "proxy:2080",
                "autostart:false"
            ]
        );
        assert_eq!(backend.saved_settings.as_ref().unwrap().api_port, 15151);
        assert_eq!(
            backend
                .saved_proxy
                .as_ref()
                .unwrap()
                .proxy_with_rules
                .proxy
                .port,
            2080
        );
    }

    #[test]
    fn rollback_failures_are_ignored_and_original_error_is_returned() {
        let mut backend = FakeBackend {
            http_fail: Some("client rebuild failed".into()),
            settings_fail_on_call: Some(2),
            proxy_fail_on_call: Some(2),
            autostart_fail_on_call: Some(2),
            ..Default::default()
        };
        let old_s = settings(15151, false);
        let new_s = settings(15152, true);
        let err = apply_transaction(
            &mut backend,
            &old_s,
            &proxy(2080),
            &new_s,
            &proxy(2081),
            &HttpClientConfig::default(),
        )
        .unwrap_err();
        assert_eq!(err.stage, ApplyStage::HttpConfig);
        assert_eq!(err.detail, "client rebuild failed");
        assert_eq!(
            backend.calls,
            vec![
                "autostart:true",
                "settings:15152",
                "proxy:2081",
                "http",
                "settings:15151",
                "proxy:2080",
                "autostart:false"
            ]
        );
    }
}
