use std::path::PathBuf;

use abdm_core::{DownloadId, DownloadJobStatus};
use egui::RichText;

use super::widgets::{
    inline_banner, progress_bar, render_segmented_part_bar_labeled, secondary_button, RowAction,
};
use super::AbdmApp;
use crate::i18n::Strings;
use crate::view_model::{
    format_bytes, format_elapsed_ms, format_eta_localized, format_optional_bytes_localized,
    format_speed,
};

impl AbdmApp {
    pub(super) fn render_progress_windows(&mut self, ctx: &egui::Context) {
        let p = self.palette;
        let s = self.strings;
        let ids: Vec<DownloadId> = self.open_progress_windows.iter().copied().collect();
        let mut to_close = Vec::new();
        let mut actions = Vec::new();

        for id in ids {
            let active = self.snapshot.active.iter().find(|a| a.id == id);
            let completed = self.snapshot.completed.iter().find(|c| c.id == id);

            let mut open = true;
            let mut close_clicked = false;
            if active.is_some() || completed.is_some() {
                self.pending_progress_opens.remove(&id);
            }
            if let Some(a) = active {
                let elapsed_ms = a
                    .start_time
                    .map(|st| (chrono::Utc::now().timestamp_millis() - st).max(0) as u64)
                    .unwrap_or(0);
                let title = s.fmt_progress_window_title(a.percent.unwrap_or(0), &a.name);
                let error_reason = match &a.status {
                    DownloadJobStatus::Canceled {
                        reason,
                        is_normal: false,
                    } => Some(reason.as_str()),
                    _ => None,
                };

                egui::Window::new(title)
                    .id(egui::Id::new(("progress_win", id)))
                    .open(&mut open)
                    .default_width(540.0)
                    .show(ctx, |ui| {
                        ui.label(RichText::new(&a.name).strong());
                        ui.label(RichText::new(&a.download_link).small().color(p.muted));
                        ui.add_space(6.0);

                        if let Some(err) = error_reason {
                            let banner = format!(
                                "{}: {}\n{}",
                                s.progress.error_label, err, s.progress.error_fix_hint
                            );
                            inline_banner(ui, &banner, p.error, p.error_bg, p.error.linear_multiply(0.45));
                            ui.add_space(6.0);
                        }

                        egui::Grid::new(("prog_grid", id))
                            .num_columns(2)
                            .spacing([14.0, 4.0])
                            .show(ui, |ui| {
                                ui.label(s.progress.status);
                                ui.label(status_text_long_localized(&a.status, a.is_waiting, s));
                                ui.end_row();
                                ui.label(s.progress.downloaded);
                                ui.label(
                                    RichText::new(format!(
                                        "{} / {}",
                                        format_bytes(a.progress.max(0) as u64),
                                        format_optional_bytes_localized(
                                            (a.content_length > 0)
                                                .then_some(a.content_length as u64),
                                            s,
                                        )
                                    ))
                                    .monospace(),
                                );
                                ui.end_row();
                                ui.label(s.progress.speed);
                                ui.label(
                                    RichText::new(s.fmt_speed_with_avg(
                                        &format_speed(a.speed),
                                        &format_speed(a.average_speed),
                                    ))
                                    .monospace(),
                                );
                                ui.end_row();
                                ui.label(s.progress.eta_elapsed);
                                ui.label(
                                    RichText::new(format!(
                                        "{} / {}",
                                        format_eta_localized(a.remaining_time, s),
                                        format_elapsed_ms(elapsed_ms)
                                    ))
                                    .monospace(),
                                );
                                ui.end_row();
                                ui.label(s.progress.resume_support);
                                let (txt, col) = match a.support_resume {
                                    Some(true) => (s.progress.resume_yes, p.success),
                                    Some(false) => (s.progress.resume_no, p.warning),
                                    None => (s.progress.resume_unknown, p.muted),
                                };
                                ui.label(RichText::new(txt).color(col));
                                ui.end_row();
                                ui.label(s.progress.save_path);
                                ui.label(RichText::new(&a.save_location).small());
                                ui.end_row();
                            });

                        ui.add_space(8.0);
                        let frac = a.percent.map(|v| v as f32 / 100.0).unwrap_or(0.0);
                        let pct_txt = format!("{}%", a.percent.unwrap_or(0));
                        progress_bar(ui, frac, p.primary, 18.0, Some(&pct_txt), p);

                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(s.fmt_segments_count(a.parts.len()))
                                .small()
                                .color(p.muted),
                        );
                        render_segmented_part_bar_labeled(ui, &a.parts, s.progress.no_segments, p);

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if a.can_be_paused() {
                                if secondary_button(ui, s.progress.pause, p).clicked() {
                                    actions.push(RowAction::Pause(id));
                                }
                            } else if a.can_be_resumed()
                                && secondary_button(ui, s.progress.resume, p).clicked()
                            {
                                actions.push(RowAction::Resume(id));
                            }
                            if secondary_button(ui, s.progress.reset, p).clicked() {
                                actions.push(RowAction::Reset(id));
                            }
                            if secondary_button(ui, s.progress.show_in_folder, p).clicked() {
                                actions.push(RowAction::OpenFolder(PathBuf::from(&a.save_location)));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(s.progress.close).clicked() {
                                    close_clicked = true;
                                }
                            });
                        });
                    });
            } else if let Some(c) = completed {
                egui::Window::new(s.fmt_completed_window_title(&c.name))
                    .id(egui::Id::new(("progress_win", id)))
                    .open(&mut open)
                    .default_width(480.0)
                    .show(ctx, |ui| {
                        ui.label(RichText::new(s.progress.completed_heading).color(p.success).strong());
                        ui.add_space(4.0);
                        ui.label(&c.name);
                        ui.label(
                            RichText::new(format_optional_bytes_localized(
                                (c.content_length > 0).then_some(c.content_length as u64),
                                s,
                            ))
                            .small()
                            .color(p.muted),
                        );
                        ui.label(RichText::new(&c.save_location).small());
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if secondary_button(ui, s.progress.open_file, p).clicked() {
                                actions.push(RowAction::OpenFile(PathBuf::from(&c.save_location)));
                            }
                            if secondary_button(ui, s.progress.show_in_folder, p).clicked() {
                                actions.push(RowAction::OpenFolder(PathBuf::from(&c.save_location)));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(s.progress.close).clicked() {
                                    close_clicked = true;
                                }
                            });
                        });
                    });
            } else if self
                .pending_progress_opens
                .get(&id)
                .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3))
                || self.manager.get_job_status(id).is_some()
            {
                egui::Window::new(s.table.status_preparing)
                    .id(egui::Id::new(("progress_win", id)))
                    .open(&mut open)
                    .default_width(360.0)
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(s.table.status_preparing);
                        });
                    });
            } else {
                open = false;
            }

            if !open || close_clicked {
                self.pending_progress_opens.remove(&id);
                to_close.push(id);
            }
        }

        for id in to_close {
            self.open_progress_windows.remove(&id);
        }
        for action in actions {
            self.execute_row_action(ctx, action);
        }
    }
}

fn status_text_long_localized(status: &DownloadJobStatus, is_waiting: bool, s: &Strings) -> String {
    if is_waiting {
        return s.table.status_waiting_in_queue.to_string();
    }
    match status {
        DownloadJobStatus::Downloading => s.table.status_downloading.to_string(),
        DownloadJobStatus::Resuming => s.table.status_resuming.to_string(),
        DownloadJobStatus::PreparingFile { percent: Some(pct) } => {
            s.fmt_status_preparing_pct((*pct).clamp(0, 100) as u8)
        }
        DownloadJobStatus::PreparingFile { percent: None } => s.table.status_preparing.to_string(),
        DownloadJobStatus::Retrying {
            time_until_retry_ms,
        } => s.fmt_status_retrying(*time_until_retry_ms as f64 / 1000.0),
        DownloadJobStatus::Canceled {
            reason,
            is_normal: false,
        } => s.fmt_status_error(reason),
        DownloadJobStatus::Canceled {
            is_normal: true, ..
        } => s.table.status_paused.to_string(),
        DownloadJobStatus::Idle => s.table.status_idle.to_string(),
        DownloadJobStatus::Finished => s.table.status_finished.to_string(),
    }
}
