use std::sync::Arc;

use egui::RichText;

use super::widgets::{primary_button, secondary_button};
use super::{AbdmApp, ToastKind};
use crate::updater::{self, CheckTrigger, UpdateState};
use crate::view_model::{format_bytes, format_speed};

const ERROR_DISMISS_KEY: &str = "__error__";

impl AbdmApp {
    /// Manual "Check for updates" action; ignored while a check/download is running.
    pub(super) fn spawn_update_check(&mut self, ctx: &egui::Context) {
        self.spawn_update_check_with(ctx, CheckTrigger::Manual);
    }

    pub(super) fn spawn_update_check_with(&mut self, ctx: &egui::Context, trigger: CheckTrigger) {
        if self.updater.current_state().is_busy() {
            return;
        }
        if matches!(trigger, CheckTrigger::Manual) {
            self.updater.clear_error_dismiss();
        }
        let updater = Arc::clone(&self.updater);
        let auto_download = self.settings.auto_download_updates;
        let task_ctx = ctx.clone();
        self.rt.spawn(async move {
            updater.check(trigger, auto_download, task_ctx).await;
        });
        ctx.request_repaint();
    }

    /// Downloads the installer for the currently available update.
    pub(super) fn start_update_download(&mut self, ctx: &egui::Context) {
        let Some(info) = self.updater.available_for_download() else {
            return;
        };
        let updater = Arc::clone(&self.updater);
        let task_ctx = ctx.clone();
        self.rt.spawn(async move {
            updater.start_download(info, task_ctx).await;
        });
        ctx.request_repaint();
    }

    /// Called after settings are applied so enabling auto-download takes effect immediately.
    pub(super) fn maybe_auto_download_update(&mut self, ctx: &egui::Context) {
        if !self.settings.auto_download_updates {
            return;
        }
        if self.updater.available_for_download().is_some() {
            self.start_update_download(ctx);
        }
    }

    /// Launches the staged installer and closes the app so the installer can replace it.
    pub(super) fn install_ready_update(&mut self, ctx: &egui::Context) {
        let installer = match self.updater.current_state() {
            UpdateState::Ready { installer, .. } => installer,
            _ => return,
        };
        match updater::launch_installer(&installer) {
            Ok(()) => {
                self.begin_quit(ctx);
            }
            Err(e) => {
                tracing::warn!(
                    installer = %installer.display(),
                    "Failed to launch update installer: {e}"
                );
                self.updater.set_failed(e.to_string());
                let msg = self.strings.fmt_update_failed(&e.to_string());
                self.set_toast(ToastKind::Error, msg);
                ctx.request_repaint();
            }
        }
    }

    /// Startup-delayed check, daily download retry, and 6-hour periodic check.
    pub(super) fn tick_update_scheduler(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.update_startup_due_at {
            if std::time::Instant::now() >= due {
                self.update_startup_due_at = None;
                if self.settings.check_updates_on_startup {
                    self.spawn_update_check_with(ctx, CheckTrigger::Startup);
                    return;
                }
            }
        }
        if self.updater.current_state().is_busy() {
            return;
        }
        let now = updater::unix_now();
        if self.settings.check_updates_on_startup
            && self.settings.auto_download_updates
            && self.updater.take_due_retry(now)
        {
            self.spawn_update_check_with(ctx, CheckTrigger::Retry);
            return;
        }
        if self.settings.check_updates_on_startup && self.updater.periodic_check_due(now) {
            self.spawn_update_check_with(ctx, CheckTrigger::Scheduled);
        }
    }

    /// Optional automatic restart once a staged update is ready and no downloads are active.
    pub(super) fn maybe_auto_restart_update(&mut self, ctx: &egui::Context) {
        if self.auto_restart_launched || !self.settings.auto_restart_after_update {
            return;
        }
        if self.snapshot.active_count != 0
            || self.power.has_active_countdown()
            || self.settings_dialog.is_some()
            || self.per_host_rules_dialog.is_some()
            || self.add_dialog.is_some()
            || self.edit_dialog.is_some()
            || self.checksum_dialog.is_some()
            || self.queue_dialog.is_some()
            || self.category_dialog.is_some()
            || self.delete_confirm.is_some()
            || self.confirm_action.is_some()
        {
            return;
        }
        if matches!(self.updater.current_state(), UpdateState::Ready { .. }) {
            self.auto_restart_launched = true;
            self.install_ready_update(ctx);
        }
    }

    /// Localized one-line description of the current update state (used in Settings).
    pub(super) fn update_status_text(&self, state: &UpdateState) -> String {
        let s = self.strings;
        match state {
            UpdateState::Idle => s.update.status_idle.to_string(),
            UpdateState::Checking => s.update.checking.to_string(),
            UpdateState::UpToDate => s.update.up_to_date.to_string(),
            UpdateState::Available(info) => {
                let mut text = match info.asset_size {
                    Some(size) => {
                        s.fmt_update_available_with_size(&info.version, &format_bytes(size))
                    }
                    None => s.fmt_update_available(&info.version),
                };
                if let Some(preview) = notes_preview(&info.notes) {
                    text.push_str(&format!(", {preview}"));
                }
                text
            }
            UpdateState::Downloading {
                downloaded,
                total,
                speed_bps,
                ..
            } => {
                let pct = progress_percent(*downloaded, *total);
                let mut text = s.fmt_update_downloading(pct);
                if *speed_bps > 0 {
                    text.push_str(&format!(", {}", format_speed(*speed_bps)));
                }
                text
            }
            UpdateState::Ready { info, .. } => s.fmt_update_ready(&info.version),
            UpdateState::Failed(err) => s.fmt_update_failed(&short_reason(err)),
        }
    }

    /// Renders the update banner above the download table.
    pub(super) fn render_update_banner(&mut self, ui: &mut egui::Ui) {
        let p = self.palette;
        let s = self.strings;
        let state = self.updater.current_state();
        let dismiss_key = match &state {
            UpdateState::Available(info)
            | UpdateState::Downloading { info, .. }
            | UpdateState::Ready { info, .. } => info.version.clone(),
            UpdateState::Failed(_) => ERROR_DISMISS_KEY.to_string(),
            _ => return,
        };
        if self.updater.is_dismissed(&dismiss_key) {
            return;
        }
        let notes = match &state {
            UpdateState::Available(info) | UpdateState::Ready { info, .. } => {
                notes_preview(&info.notes)
            }
            _ => None,
        };
        let is_error = matches!(state, UpdateState::Failed(_));
        let accent = if is_error { p.error } else { p.info };
        let fill = if is_error { p.error_bg } else { p.info_bg };

        let mut dismiss = false;
        let mut download = false;
        let mut install = false;
        let mut retry = false;
        let mut open_release: Option<String> = None;

        egui::Frame::NONE
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, accent.linear_multiply(0.45)))
            .corner_radius(egui::CornerRadius::same(
                crate::theme::CONTROL_CORNER_RADIUS,
            ))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    match &state {
                        UpdateState::Available(info) => {
                            let label = match info.asset_size {
                                Some(size) => s.fmt_update_available_with_size(
                                    &info.version,
                                    &format_bytes(size),
                                ),
                                None => s.fmt_update_available(&info.version),
                            };
                            ui.label(RichText::new(label).strong().color(p.info));
                            if info.download_url.is_some() && info.sha256.is_some() {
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
                            if let Some(total) = total {
                                label.push_str(&format!(
                                    ", {} / {}",
                                    format_bytes(*downloaded),
                                    format_bytes(*total)
                                ));
                            } else {
                                label.push_str(&format!(", {}", format_bytes(*downloaded)));
                            }
                            if *speed_bps > 0 {
                                label.push_str(&format!(", {}", format_speed(*speed_bps)));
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
                        UpdateState::Failed(err) => {
                            ui.label(
                                RichText::new(s.fmt_update_failed(&short_reason(err)))
                                    .strong()
                                    .color(p.error),
                            );
                            if primary_button(ui, s.update.retry, true, p).clicked() {
                                retry = true;
                            }
                        }
                        _ => {}
                    }
                    if secondary_button(ui, s.update.later, p).clicked() {
                        dismiss = true;
                    }
                });
                if let Some(preview) = notes {
                    ui.label(RichText::new(preview).small().color(p.muted));
                }
            });
        ui.add_space(6.0);

        if dismiss {
            self.updater.dismiss(&dismiss_key);
            ui.ctx().request_repaint();
        }
        if retry {
            self.spawn_update_check(ui.ctx());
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
        Some(total) if total > 0 => ((downloaded as f64 / total as f64) * 100.0)
            .clamp(0.0, 100.0)
            .round() as u8,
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

/// Summarizes the first few non-empty release-note lines for compact banner display.
fn notes_preview(notes: &str) -> Option<String> {
    let mut parts = Vec::new();
    for raw in notes.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("```") || line.starts_with("---") {
            continue;
        }
        let cleaned = line.trim_start_matches(['#', '-', '*', ' ']).trim();
        if !cleaned.is_empty() {
            parts.push(cleaned);
        }
        if parts.len() == 2 {
            break;
        }
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(", ");
    if joined.chars().count() <= 180 {
        Some(joined)
    } else {
        let mut out: String = joined.chars().take(179).collect();
        out.push('…');
        Some(out)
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

    #[test]
    fn notes_preview_strips_markdown_and_truncates() {
        assert!(notes_preview("   \n```text\n```").is_none());
        let notes = "# Changes\n\n- First fix\n- Second fix\n- Third fix";
        assert_eq!(notes_preview(notes).as_deref(), Some("Changes, First fix"));
        let long = "长".repeat(300);
        let preview = notes_preview(&long).unwrap();
        assert_eq!(preview.chars().count(), 180);
        assert!(preview.ends_with('…'));
    }
}
