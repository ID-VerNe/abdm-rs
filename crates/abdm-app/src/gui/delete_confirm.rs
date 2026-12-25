use abdm_core::DownloadId;
use egui::{RichText, Vec2};

use super::widgets::{danger_button, dialog_screen_limit, modal_scrim, secondary_button};
use super::AbdmApp;
use crate::view_model::RowSummary;

#[derive(Debug, Clone)]
pub(super) struct DeleteTarget {
    pub id: DownloadId,
    pub name: String,
    pub is_finished: bool,
}

pub(super) struct DeleteConfirmState {
    pub targets: Vec<DeleteTarget>,
    pub also_delete_file: bool,
}

impl DeleteConfirmState {
    pub fn for_rows(rows: &[&RowSummary], default_delete_local_file: bool) -> Self {
        let targets: Vec<DeleteTarget> = rows
            .iter()
            .map(|row| DeleteTarget {
                id: row.id,
                name: row.name.clone(),
                is_finished: row.status.is_finished(),
            })
            .collect();
        let any_finished = targets.iter().any(|target| target.is_finished);
        Self {
            targets,
            also_delete_file: any_finished && default_delete_local_file,
        }
    }

    pub fn for_target(
        id: DownloadId,
        name: impl Into<String>,
        is_finished: bool,
        default_delete_local_file: bool,
    ) -> Self {
        Self {
            targets: vec![DeleteTarget {
                id,
                name: name.into(),
                is_finished,
            }],
            also_delete_file: is_finished && default_delete_local_file,
        }
    }

    pub fn any_finished(&self) -> bool {
        self.targets.iter().any(|target| target.is_finished)
    }

    pub fn any_unfinished(&self) -> bool {
        self.targets.iter().any(|target| !target.is_finished)
    }
}

impl AbdmApp {
    pub(super) fn render_delete_confirm(&mut self, ctx: &egui::Context) {
        let Some(mut del) = self.delete_confirm.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut confirmed = false;

        let limit = dialog_screen_limit(ctx);
        modal_scrim(ctx, p);
        egui::Window::new(s.delete_confirm.title)
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(false)
            .default_width(380.0_f32.min(limit.x))
            .max_width(limit.x)
            .max_height(limit.y)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let prompt = match del.targets.as_slice() {
                    [only] => s.fmt_delete_prompt(&only.name),
                    targets => s.fmt_delete_prompt_count(targets.len()),
                };
                ui.label(prompt);
                if del.any_unfinished() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(s.fmt_delete_unfinished_temp_warning())
                            .small()
                            .color(p.muted),
                    );
                }
                if del.any_finished() {
                    ui.add_space(6.0);
                    ui.checkbox(&mut del.also_delete_file, s.delete_confirm.also_delete_file);
                    ui.label(
                        RichText::new(s.delete_confirm.also_delete_file_hint)
                            .small()
                            .color(p.muted),
                    );
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, s.delete_confirm.delete, p).clicked() {
                            confirmed = true;
                        }
                        if secondary_button(ui, s.delete_confirm.cancel, p).clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            });

        if confirmed {
            self.delete_downloads(ctx, &del.targets, del.also_delete_file);
        } else if keep_open && !cancel_clicked {
            self.delete_confirm = Some(del);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_warning_flag_covers_unfinished_and_mixed_selections() {
        let finished = DeleteConfirmState::for_target(1, "done.bin", true, false);
        assert!(finished.any_finished());
        assert!(!finished.any_unfinished());

        let unfinished = DeleteConfirmState::for_target(2, "part.bin", false, true);
        assert!(!unfinished.any_finished());
        assert!(unfinished.any_unfinished());
        assert!(!unfinished.also_delete_file);

        let mixed = DeleteConfirmState {
            targets: vec![
                DeleteTarget {
                    id: 1,
                    name: "done.bin".into(),
                    is_finished: true,
                },
                DeleteTarget {
                    id: 2,
                    name: "part.bin".into(),
                    is_finished: false,
                },
            ],
            also_delete_file: false,
        };
        assert!(mixed.any_finished());
        assert!(mixed.any_unfinished());
    }
}
