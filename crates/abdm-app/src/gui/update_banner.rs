use std::sync::Arc;

use egui::RichText;

use super::widgets::{primary_button, secondary_button};
use super::{AbdmApp, ToastKind};
use crate::updater::{self, UpdateState};
use crate::view_model::{format_bytes, format_speed};

impl AbdmApp {
    /// Starts a background GitHub Releases check; ignored while one is already running.
    pub(super) fn spawn_update_check(&mut self, ctx: &egui::Context) {
        {
            let mut state = self.update_state.lock();
            if state.is_busy() {
                return;
            }
            *state = UpdateState::Checking;
        }
        self.update_dismissed_version = None;
        let shared = Arc::clone(&self.update_state);
        let auto_download = self.settings.auto_download_updates;
        let task_ctx = ctx.clone();
        self.rt.spawn(async move {
            updater::check_and_update(shared, auto_download, task_ctx).await;
        });
        ctx.request_repaint();
    }

    /// Downloads the installer for the currently available update.
    pub(super) fn start_update_download(&mut self, ctx: &egui::Context) {
        let info = {
            let mut state = self.update_state.lock();
            match state.clone() {
                UpdateState::Available(info) if info.download_url.is_some() => {
                    *state = UpdateState::Downloading {
                        info: info.clone(),
                        downloaded: 0,
                        total: info.asset_size,
                        speed_bps: 0,
                    };
                    info
                }
                _ => return,
            }
        };
        self.update_dismissed_version = None;
        let shared = Arc::clone(&self.update_state);
        let task_ctx = ctx.clone();
        self.rt.spawn(async move {
            updater::start_download(shared, info, task_ctx).await;
        });
        ctx.request_repaint();
    }

    /// Called after settings are applied so enabling auto-download takes effect immediately.
    pub(super) fn maybe_auto_download_update(&mut self, ctx: &egui::Context) {
        if !self.settings.auto_download_updates {
            return;
        }
        let available = matches!(
            &*self.update_state.lock(),
            UpdateState::Available(info) if info.download_url.is_some()
        );
        if available {
            self.start_update_download(ctx);
        }
    }

    /// Launches the staged installer and closes the app so the installer can replace it.
    pub(super) fn install_ready_update(&mut self, ctx: &egui::Context) {
        let installer = match &*self.update_state.lock() {
            UpdateState::Ready { installer, .. } => installer.clone(),
            _ => return,
        };
        match updater::launch_installer(&installer) {
            Ok(()) => {
                self.begin_quit(ctx);
            }
            Err(e) => {
                let msg = self.strings.fmt_update_failed(&e.to_string());
                self.set_toast(ToastKind::Error, msg);
            }
        }
    }

    /// Localized one-line description of the current update state (used in Settings).
    pub(super) fn update_status_text(&self, state: &UpdateState) -> String {
        let s = self.strings;
        match state {
            UpdateState::Idle => s.update.status_idle.to_string(),
            UpdateState::Checking => s.update.checking.to_string(),
            UpdateState::UpToDate => s.update.up_to_date.to_string(),
            UpdateState::Available(info) => s.fmt_update_available(&info.version),
            UpdateState::Downloading {
                downloaded, total, ..
            } => {
                let pct = progress_percent(*downloaded, *total);
                s.fmt_update_downloading(pct)
            }
            UpdateState::Ready { info, .. } => s.fmt_update_ready(&info.version),
            UpdateState::Failed(err) => s.fmt_update_failed(&short_reason(err)),
        }
    }

    /// Renders the update banner above the download table when a new release is known.
    pub(super) fn render_update_banner(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let s = self.strings;
        let state = self.update_state.lock().clone();
        let version = match &state {
            UpdateState::Available(info)
            | UpdateState::Downloading { info, .. }
            | UpdateState::Ready { info, .. } => info.version.clone(),
            _ => return,
        };
        if self.update_dismissed_version.as_deref() == Some(version.as_str()) {
            return;
        }

        let mut dismiss = false;
        let mut download = false;
        let mut install = false;
        let mut open_release: Option<String> = None;

        egui::Frame::NONE
            .fill(p.info_bg)
            .stroke(egui::Stroke::new(1.0_f32, p.info.linear_multiply(0.45)))
            .corner_radius(egui::CornerRadius::same(
                crate::theme::CONTROL_CORNER_RADIUS,
            ))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    match &state {
                        UpdateState::Available(info) => {
                            ui.label(
                                RichText::new(s.fmt_update_available(&info.version))
                                    .strong()
                                    .color(p.info),
                            );
                            if info.download_url.is_some() {
                                if primary_button(ui, s.update.download, true, p).clicked() {
                                    download = true;
                                }
                            } else if secondary_button(ui, s.update.open_release, p).clicked() {
                                open_release = Some(info.html_url.clone());
                            }
                        }
                        UpdateState::Downloading {
                            downloaded,
                            total,
                            speed_bps,
                            ..
                        } => {
                            let pct = progress_percent(*downloaded, *total);
                            let mut label = s.fmt_update_downloading(pct);
                            if total.is_none() {
                                label.push_str(&format!(" ({})", format_bytes(*downloaded)));
                            }
                            if *speed_bps > 0 {
                                label.push_str(&format!(" · {}", format_speed(*speed_bps)));
                            }
                            ui.label(RichText::new(label).strong().color(p.info));
                        }
                        UpdateState::Ready { info, .. } => {
                            ui.label(
                                RichText::new(s.fmt_update_ready(&info.version))
                                    .strong()
                                    .color(p.success),
                            );
                            if primary_button(ui, s.update.install_restart, true, p).clicked() {
                                install = true;
                            }
                        }
                        _ => {}
                    }
                    if secondary_button(ui, s.update.later, p).clicked() {
                        dismiss = true;
                    }
                });
            });
        ui.add_space(6.0);

        if dismiss {
            self.update_dismissed_version = Some(version);
        }
        if download {
            self.start_update_download(ui.ctx());
        }
        if let Some(url) = open_release {
            if let Err(e) = abdm_win::shell::open_url(&url) {
                self.set_toast(ToastKind::Error, e.to_string());
            }
        }
        if install {
            self.install_ready_update(ui.ctx());
        }
    }
}

fn progress_percent(downloaded: u64, total: Option<u64>) -> u8 {
    match total {
        Some(total) if total > 0 => {
            ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0).round() as u8
        }
        _ => 0,
    }
}

fn short_reason(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.chars().count() <= 120 {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(119).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_percent_handles_missing_zero_and_clamped_totals() {
        assert_eq!(progress_percent(10, None), 0);
        assert_eq!(progress_percent(10, Some(0)), 0);
        assert_eq!(progress_percent(50, Some(200)), 25);
        assert_eq!(progress_percent(1, Some(3)), 33);
        assert_eq!(progress_percent(250, Some(200)), 100);
        assert_eq!(progress_percent(0, Some(200)), 0);
    }

    #[test]
    fn short_reason_trims_and_truncates_long_unicode_reason() {
        assert_eq!(short_reason("   "), "");
        assert_eq!(short_reason("  network down  "), "network down");
        let exact = "a".repeat(120);
        assert_eq!(short_reason(&exact), exact);
        let long = "下载失败原因".repeat(30);
        let shortened = short_reason(&long);
        assert_eq!(shortened.chars().count(), 120);
        assert!(shortened.ends_with('…'));
        assert!(shortened.chars().take(119).all(|c| long.contains(c)));
    }
}
