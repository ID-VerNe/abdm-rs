//! Standalone always-on-top cancelable countdown alert for post-download power actions.
//!
//! Opens in its own native top-level viewport so it remains visible even when the
//! main window is minimized to the system tray.

use std::time::Instant;

use abdm_core::PowerAction;
use egui::{RichText, Vec2};

use super::add_download_dialog::centered_dialog_position;
use super::widgets::{
    danger_outline_button, dialog_footer_divider, dialog_footer_frame, inline_banner,
    primary_button, progress_bar, secondary_button,
};
use super::{AbdmApp, ToastKind};
use crate::i18n::Strings;
use crate::power::{to_win_power_action, PowerTrigger, TriggerOutcome};
use crate::theme::ThemePalette;

const COUNTDOWN_DEFAULT_SIZE: Vec2 = Vec2::new(450.0, 230.0);
const COUNTDOWN_WARNING_SIZE: Vec2 = Vec2::new(450.0, 285.0);
const COUNTDOWN_MIN_SIZE: Vec2 = Vec2::new(380.0, 210.0);

#[derive(Default)]
pub(super) struct PowerCountdownWindowMeta {
    title: Option<String>,
    position: Option<egui::Pos2>,
}

impl PowerCountdownWindowMeta {
    fn position_for(&mut self, ctx: &egui::Context, size: Vec2) -> egui::Pos2 {
        if let Some(pos) = self.position {
            return pos;
        }
        let pos = centered_dialog_position(ctx, size);
        self.position = Some(pos);
        pos
    }

    fn sync_title(&mut self, ctx: &egui::Context, viewport: egui::ViewportId, title: &str) {
        match self.title.as_deref() {
            Some(prev) if prev == title => {}
            Some(_) => {
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Title(title.to_owned()));
                self.title = Some(title.to_owned());
            }
            None => self.title = Some(title.to_owned()),
        }
    }

    fn reset(&mut self) {
        self.title = None;
        self.position = None;
    }
}

fn power_countdown_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("abdm_power_countdown_window")
}

fn format_trigger_reason(trigger: &PowerTrigger, s: &Strings) -> String {
    match trigger {
        PowerTrigger::QueueCompleted { queue_name, .. } => {
            s.fmt_power_trigger_queue_completed(queue_name)
        }
        PowerTrigger::QueueEndTimeReached { queue_name, .. } => {
            s.fmt_power_trigger_queue_end_time(queue_name)
        }
        PowerTrigger::DownloadCompleted { download_name, .. } => {
            s.fmt_power_trigger_download_completed(download_name)
        }
        PowerTrigger::AllDownloadsCompleted => s.power.trigger_all_downloads.to_string(),
    }
}

fn countdown_panel_frame(p: ThemePalette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.background)
        .inner_margin(egui::Margin::same(16))
}

impl AbdmApp {
    pub(super) fn handle_power_trigger_outcome(
        &mut self,
        ctx: &egui::Context,
        outcome: TriggerOutcome,
    ) {
        let started_or_upgraded = match outcome {
            TriggerOutcome::Started(action) => Some((action, true)),
            TriggerOutcome::Deduplicated {
                upgraded_to: Some(action),
            } => Some((action, false)),
            TriggerOutcome::Ignored | TriggerOutcome::Deduplicated { upgraded_to: None } => None,
        };
        if let Some((action, is_new)) = started_or_upgraded {
            self.focus_power_countdown_frames = 2;
            abdm_win::taskbar::allow_foreground();
            if is_new {
                let secs = self
                    .power
                    .active_countdown()
                    .map(|c| c.remaining_secs_ceil(Instant::now()))
                    .unwrap_or(30);
                if let Some(tray) = &self.tray_icon {
                    let body = self.strings.fmt_power_tray_notification(action, secs);
                    tray.notify(self.strings.power.countdown_title, &body);
                }
            }
            ctx.request_repaint();
        }
    }

    pub(super) fn render_power_countdown_window(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some(expired) = self.power.poll_expired(now) {
            self.power_countdown_window.reset();
            self.focus_power_countdown_frames = 0;
            self.execute_power_action(ctx, expired.action);
            return;
        }

        let Some(countdown) = self.power.active_countdown().cloned() else {
            self.power_countdown_window.reset();
            self.focus_power_countdown_frames = 0;
            return;
        };

        let p = self.palette;
        let s = self.strings;
        let active_downloads = self.manager.active_or_waiting_count();
        let remaining_secs = countdown.remaining_secs_ceil(now);
        let progress = countdown.progress_fraction(now);
        let heading = s.fmt_power_countdown_heading(countdown.action, remaining_secs);
        let reason = format_trigger_reason(&countdown.trigger, s);
        let title = s.power.countdown_title;

        let desired_size = if active_downloads > 0 {
            COUNTDOWN_WARNING_SIZE
        } else {
            COUNTDOWN_DEFAULT_SIZE
        };
        let viewport_id = power_countdown_viewport_id();
        let pos = self.power_countdown_window.position_for(ctx, desired_size);
        self.power_countdown_window
            .sync_title(ctx, viewport_id, title);

        let builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(desired_size)
            .with_min_inner_size(COUNTDOWN_MIN_SIZE)
            .with_resizable(false)
            .with_always_on_top()
            .with_position(pos);

        let mut cancel_clicked = false;
        let mut closed_by_os = false;
        let mut execute_now_clicked = false;
        let mut defer_clicked = false;
        let mut focus_frames = self.focus_power_countdown_frames;

        ctx.show_viewport_immediate(viewport_id, builder, |vp_ctx, _class| {
            closed_by_os = vp_ctx.input(|i| i.viewport().close_requested());
            if vp_ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel_clicked = true;
            }
            if focus_frames > 0 {
                focus_frames -= 1;
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                vp_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }

            egui::TopBottomPanel::bottom(egui::Id::new("power_countdown_footer"))
                .frame(dialog_footer_frame(p))
                .show(vp_ctx, |ui| {
                    dialog_footer_divider(ui, p);
                    ui.horizontal(|ui| {
                        if active_downloads > 0
                            && secondary_button(ui, s.power.wait_for_all, p).clicked()
                        {
                            defer_clicked = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if primary_button(ui, s.power.cancel, true, p).clicked() {
                                cancel_clicked = true;
                            }
                            if danger_outline_button(ui, s.power.execute_now, p).clicked() {
                                execute_now_clicked = true;
                            }
                        });
                    });
                });

            egui::CentralPanel::default()
                .frame(countdown_panel_frame(p))
                .show(vp_ctx, |ui| {
                    let accent = match countdown.action {
                        PowerAction::Shutdown => p.error,
                        PowerAction::Sleep | PowerAction::Hibernate | PowerAction::None => {
                            p.warning
                        }
                    };
                    ui.label(RichText::new(&heading).heading().strong().color(accent));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(&reason).color(p.on_background)).wrap());
                    ui.add_space(12.0);
                    let secs_label = format!("{remaining_secs}s");
                    progress_bar(ui, 1.0 - progress, accent, 16.0, Some(&secs_label), p);

                    if active_downloads > 0 {
                        ui.add_space(12.0);
                        inline_banner(
                            ui,
                            &s.fmt_power_active_downloads_warning(active_downloads),
                            p.warning,
                            p.warning_bg,
                            p.warning.linear_multiply(0.45),
                        );
                    }
                });
        });

        self.focus_power_countdown_frames = focus_frames;

        if cancel_clicked || closed_by_os {
            self.power.cancel();
            self.power_countdown_window.reset();
            self.set_toast(ToastKind::Info, s.power.cancelled_toast);
            ctx.request_repaint();
        } else if defer_clicked {
            if let Some(deferred) = self.power.defer_until_all_finish() {
                self.power_countdown_window.reset();
                self.set_toast(ToastKind::Info, s.fmt_power_deferred_toast(deferred));
                ctx.request_repaint();
            }
        } else if execute_now_clicked {
            if let Some(cd) = self.power.execute_now() {
                self.power_countdown_window.reset();
                self.execute_power_action(ctx, cd.action);
            }
        }
    }

    fn execute_power_action(&mut self, ctx: &egui::Context, action: PowerAction) {
        let Some(win_action) = to_win_power_action(action) else {
            return;
        };
        let s = self.strings;

        if let Err(e) = abdm_win::power::check_available(win_action) {
            tracing::warn!(?action, "Power action unavailable: {e}");
            self.set_toast(
                ToastKind::Error,
                s.fmt_power_action_failed(action, &e.to_string()),
            );
            ctx.request_repaint();
            return;
        }

        match action {
            PowerAction::None => {}
            PowerAction::Shutdown => {
                tracing::info!("Completing clean application shutdown before Windows power-off");
                self.perform_shutdown();
                match abdm_win::power::execute(win_action) {
                    Ok(()) => self.begin_quit(ctx),
                    Err(e) => {
                        tracing::error!("Windows shutdown failed: {e}");
                        self.set_toast(
                            ToastKind::Error,
                            s.fmt_power_action_failed(action, &e.to_string()),
                        );
                        ctx.request_repaint();
                    }
                }
            }
            PowerAction::Sleep | PowerAction::Hibernate => {
                tracing::info!(
                    ?action,
                    "Releasing sleep guards and flushing download metadata before power transition"
                );
                if let Some(guard) = self.keep_awake.take() {
                    guard.release();
                }
                if let Err(e) = self.rt.block_on(self.manager.prepare_for_sleep()) {
                    tracing::warn!("Failed to flush download state before power transition: {e}");
                }
                if let Err(e) = abdm_win::power::execute(win_action) {
                    tracing::error!(?action, "Windows sleep/hibernate failed: {e}");
                    self.set_toast(
                        ToastKind::Error,
                        s.fmt_power_action_failed(action, &e.to_string()),
                    );
                    ctx.request_repaint();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get, Locale};

    #[test]
    fn format_trigger_reason_covers_all_trigger_variants() {
        for locale in Locale::ALL {
            let s = get(locale);
            assert!(format_trigger_reason(
                &PowerTrigger::QueueCompleted {
                    queue_id: 1,
                    queue_name: "Night".into(),
                },
                s,
            )
            .contains("Night"));
            assert!(format_trigger_reason(
                &PowerTrigger::QueueEndTimeReached {
                    queue_id: 1,
                    queue_name: "Night".into(),
                },
                s,
            )
            .contains("Night"));
            assert!(format_trigger_reason(
                &PowerTrigger::DownloadCompleted {
                    download_id: 7,
                    download_name: "archive.iso".into(),
                },
                s,
            )
            .contains("archive.iso"));
            assert!(!format_trigger_reason(&PowerTrigger::AllDownloadsCompleted, s).is_empty());
        }
    }

    #[test]
    fn countdown_window_sizes_respect_minimums() {
        for size in [COUNTDOWN_DEFAULT_SIZE, COUNTDOWN_WARNING_SIZE] {
            assert!(size.x >= COUNTDOWN_MIN_SIZE.x);
            assert!(size.y >= COUNTDOWN_MIN_SIZE.y);
        }
    }
}
