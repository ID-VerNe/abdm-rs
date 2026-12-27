use abdm_core::DownloadId;
use egui::RichText;

use super::widgets::{danger_button, secondary_button, show_modal_window, ModalWindowConfig};
use super::AbdmApp;
use crate::i18n::Strings;
use crate::view_model::RowSummary;

pub(super) const DELETE_CONFIRM_MODAL_ID: &str = "abdm_delete_confirm_modal";
pub(super) const CONFIRM_ACTION_MODAL_ID: &str = "abdm_confirm_action_modal";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ConfirmActionState {
    ResetDownload {
        id: DownloadId,
        name: String,
    },
    DeleteQueue {
        id: i64,
        name: String,
        item_count: usize,
        is_running: bool,
    },
    DeleteCategory {
        id: i64,
        name: String,
        item_count: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfirmActionPresentation {
    pub title: &'static str,
    pub prompt: String,
    pub impact: String,
    pub confirm_label: &'static str,
}

impl ConfirmActionState {
    pub(super) fn presentation(&self, s: &Strings) -> ConfirmActionPresentation {
        match self {
            Self::ResetDownload { name, .. } => ConfirmActionPresentation {
                title: s.delete_confirm.reset_title,
                prompt: s.fmt_reset_prompt(name),
                impact: s.delete_confirm.reset_impact.to_string(),
                confirm_label: s.delete_confirm.reset_action,
            },
            Self::DeleteQueue {
                name,
                item_count,
                is_running,
                ..
            } => ConfirmActionPresentation {
                title: s.delete_confirm.delete_queue_title,
                prompt: s.fmt_delete_queue_prompt(name),
                impact: s.fmt_delete_queue_impact(*item_count, *is_running),
                confirm_label: s.delete_confirm.delete,
            },
            Self::DeleteCategory {
                name, item_count, ..
            } => ConfirmActionPresentation {
                title: s.delete_confirm.delete_category_title,
                prompt: s.fmt_delete_category_prompt(name),
                impact: s.fmt_delete_category_impact(*item_count),
                confirm_label: s.delete_confirm.delete,
            },
        }
    }
}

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

        show_modal_window(
            ctx,
            &mut self.modal_focus,
            ModalWindowConfig {
                id: egui::Id::new(DELETE_CONFIRM_MODAL_ID),
                title: s.delete_confirm.title,
                default_width: 380.0,
                default_height: None,
                resizable: false,
                order: egui::Order::Middle,
                render_scrim: true,
                interactive: true,
            },
            &mut keep_open,
            p,
            |ui, focus| {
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
                        let cancel_resp = secondary_button(ui, s.delete_confirm.cancel, p);
                        focus.set_initial_focus_response(&cancel_resp);
                        if cancel_resp.clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            },
        );

        if confirmed {
            self.delete_downloads(ctx, &del.targets, del.also_delete_file);
        } else if keep_open && !cancel_clicked {
            self.delete_confirm = Some(del);
        }
    }

    pub(super) fn render_confirm_action(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm_action.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let pres = action.presentation(s);
        let mut keep_open = true;
        let mut cancel_clicked = false;
        let mut confirmed = false;

        show_modal_window(
            ctx,
            &mut self.modal_focus,
            ModalWindowConfig {
                id: egui::Id::new(CONFIRM_ACTION_MODAL_ID),
                title: pres.title,
                default_width: 390.0,
                default_height: None,
                resizable: false,
                order: egui::Order::Foreground,
                render_scrim: true,
                interactive: true,
            },
            &mut keep_open,
            p,
            |ui, focus| {
                ui.add(egui::Label::new(pres.prompt).wrap());
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(pres.impact).small().color(p.muted)).wrap());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(ui, pres.confirm_label, p).clicked() {
                            confirmed = true;
                        }
                        let cancel_resp = secondary_button(ui, s.delete_confirm.cancel, p);
                        focus.set_initial_focus_response(&cancel_resp);
                        if cancel_resp.clicked() {
                            cancel_clicked = true;
                        }
                    });
                });
            },
        );

        if confirmed {
            match action {
                ConfirmActionState::ResetDownload { id, .. } => self.spawn_reset(id),
                ConfirmActionState::DeleteQueue { id, .. } => self.confirm_delete_queue(ctx, id),
                ConfirmActionState::DeleteCategory { id, .. } => {
                    self.confirm_delete_category(ctx, id)
                }
            }
        } else if keep_open && !cancel_clicked {
            self.confirm_action = Some(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get, Locale};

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

    #[test]
    fn confirm_action_presentation_includes_concrete_impact_in_all_locales() {
        for loc in Locale::ALL {
            let s = get(loc);

            let reset = ConfirmActionState::ResetDownload {
                id: 7,
                name: "archive.tar.gz".into(),
            }
            .presentation(s);
            assert_eq!(reset.title, s.delete_confirm.reset_title);
            assert_eq!(reset.confirm_label, s.delete_confirm.reset_action);
            assert!(reset.prompt.contains("archive.tar.gz"));
            assert!(!reset.impact.trim().is_empty());

            let running_queue = ConfirmActionState::DeleteQueue {
                id: 2,
                name: "Night".into(),
                item_count: 5,
                is_running: true,
            }
            .presentation(s);
            assert_eq!(running_queue.title, s.delete_confirm.delete_queue_title);
            assert!(running_queue.prompt.contains("Night"));
            assert!(running_queue.impact.contains('5'));

            let empty_queue = ConfirmActionState::DeleteQueue {
                id: 3,
                name: "Idle".into(),
                item_count: 0,
                is_running: false,
            }
            .presentation(s);
            assert!(empty_queue.prompt.contains("Idle"));
            assert_ne!(running_queue.impact, empty_queue.impact);

            let cat = ConfirmActionState::DeleteCategory {
                id: 9,
                name: "Videos".into(),
                item_count: 12,
            }
            .presentation(s);
            assert_eq!(cat.title, s.delete_confirm.delete_category_title);
            assert!(cat.prompt.contains("Videos"));
            assert!(cat.impact.contains("12"));
        }
    }
}
