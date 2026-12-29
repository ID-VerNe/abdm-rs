use abdm_core::{normalize_portable_path, Category};
use egui::RichText;

use super::widgets::{
    folder_picker_row_labeled, form_error_label, primary_button, secondary_button,
    show_modal_window, ModalWindowConfig,
};
use super::AbdmApp;

pub(super) const CATEGORY_MODAL_ID: &str = "abdm_category_modal";

pub(super) struct CategoryDialogState {
    selected_id: Option<i64>,
    name: String,
    path: String,
    use_path: bool,
    extensions_csv: String,
    url_patterns_csv: String,
    submitted_once: bool,
}

impl CategoryDialogState {
    pub(super) fn selected_id(&self) -> Option<i64> {
        self.selected_id
    }

    fn new_empty(default_folder: &str) -> Self {
        Self {
            selected_id: None,
            name: String::new(),
            path: default_folder.to_string(),
            use_path: true,
            extensions_csv: String::new(),
            url_patterns_csv: String::new(),
            submitted_once: false,
        }
    }

    fn from_category(c: &Category) -> Self {
        Self {
            selected_id: Some(c.id),
            name: c.name.clone(),
            path: c.path.clone(),
            use_path: c.use_path,
            extensions_csv: c.accepted_file_types.join(", "),
            url_patterns_csv: c.accepted_url_patterns.join(", "),
            submitted_once: false,
        }
    }
}

impl AbdmApp {
    pub(super) fn open_category_dialog(&mut self, initial_id: Option<i64>) {
        let cats = self.categories.read();
        let state = initial_id
            .and_then(|cid| cats.iter().find(|c| c.id == cid))
            .map(CategoryDialogState::from_category)
            .unwrap_or_else(|| {
                CategoryDialogState::new_empty(&self.settings.default_download_folder)
            });
        self.category_dialog = Some(state);
    }

    pub(super) fn render_category_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.category_dialog.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;
        let mut keep_open = true;
        let mut close_clicked = false;
        let mut saved = false;

        let title = if state.selected_id.is_some() {
            s.category.title_edit
        } else {
            s.category.title_new
        };
        show_modal_window(
            ctx,
            &mut self.modal_focus,
            ModalWindowConfig {
                id: egui::Id::new(CATEGORY_MODAL_ID),
                title,
                default_width: 500.0,
                default_height: None,
                resizable: true,
                order: egui::Order::Middle,
                render_scrim: true,
                interactive: true,
            },
            &mut keep_open,
            p,
            |ui, focus| {
                let content_w = ui.available_width();
                let input_w = (content_w - 140.0).max(160.0);
                let folder_w = (input_w - 84.0).max(120.0);
                egui::Grid::new("cat_edit_grid")
                    .num_columns(2)
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(s.category.name);
                        let name_resp = ui.add(
                            egui::TextEdit::singleline(&mut state.name)
                                .hint_text(s.category.name_placeholder)
                                .desired_width(input_w),
                        );
                        focus.set_initial_focus_response(&name_resp);
                        ui.end_row();

                        ui.label(s.category.extensions);
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.extensions_csv)
                                    .desired_width(input_w)
                                    .hint_text(s.category.extensions_placeholder),
                            );
                            ui.label(
                                RichText::new(s.category.extensions_hint)
                                    .small()
                                    .color(p.muted),
                            );
                        });
                        ui.end_row();

                        ui.label(s.category.url_patterns);
                        ui.add(
                            egui::TextEdit::singleline(&mut state.url_patterns_csv)
                                .desired_width(input_w)
                                .hint_text(s.category.url_patterns_placeholder),
                        );
                        ui.end_row();

                        ui.label(s.category.folder);
                        ui.vertical(|ui| {
                            ui.checkbox(&mut state.use_path, s.category.use_folder_override);
                            ui.add_enabled_ui(state.use_path, |ui| {
                                folder_picker_row_labeled(
                                    ui,
                                    &mut state.path,
                                    folder_w,
                                    s.common.browse,
                                    p,
                                );
                            });
                        });
                        ui.end_row();
                    });

                let name_empty = state.name.trim().is_empty();
                if state.submitted_once && name_empty {
                    ui.add_space(6.0);
                    form_error_label(ui, s.category.err_name_empty, p);
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, s.category.save, true, p).clicked() {
                            state.submitted_once = true;
                            if !name_empty {
                                saved = true;
                            }
                        }
                        if secondary_button(ui, s.category.cancel, p).clicked() {
                            close_clicked = true;
                        }
                    });
                });
            },
        );

        if saved {
            self.save_category_edits(&state);
        } else if keep_open && !close_clicked {
            self.category_dialog = Some(state);
        }
    }

    fn save_category_edits(&self, state: &CategoryDialogState) {
        let name = state.name.trim().to_string();
        let exts: Vec<String> = state
            .extensions_csv
            .split(',')
            .map(|s| s.trim().trim_start_matches('.').to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let patterns: Vec<String> = state
            .url_patterns_csv
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        {
            let mut cats = self.categories.write();
            let portable_path = normalize_portable_path(&state.path);
            if let Some(cid) = state.selected_id {
                if let Some(c) = cats.iter_mut().find(|c| c.id == cid) {
                    c.name = name;
                    c.path = portable_path;
                    c.use_path = state.use_path;
                    c.accepted_file_types = exts;
                    c.accepted_url_patterns = patterns;
                }
            } else {
                let next_id = cats.iter().map(|c| c.id).max().unwrap_or(-1) + 1;
                cats.push(Category {
                    id: next_id,
                    name,
                    icon: "folder".to_string(),
                    path: portable_path,
                    use_path: state.use_path,
                    accepted_file_types: exts,
                    accepted_url_patterns: patterns,
                    items: Vec::new(),
                });
            }
        }
        self.persist_categories();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_empty_uses_default_folder_and_empty_filters() {
        let state = CategoryDialogState::new_empty("D:\\Downloads");
        assert_eq!(state.selected_id, None);
        assert!(state.name.is_empty());
        assert_eq!(state.path, "D:\\Downloads");
        assert!(state.use_path);
        assert!(state.extensions_csv.is_empty());
        assert!(state.url_patterns_csv.is_empty());
        assert!(!state.submitted_once);
    }

    #[test]
    fn from_category_maps_filters_and_path_switch() {
        let category = Category {
            id: 9,
            name: "Videos".to_string(),
            icon: "film".to_string(),
            path: "E:\\Media".to_string(),
            use_path: false,
            accepted_file_types: vec!["mp4".to_string(), "mkv".to_string()],
            accepted_url_patterns: vec!["*youtube*".to_string()],
            items: Vec::new(),
        };
        let state = CategoryDialogState::from_category(&category);
        assert_eq!(state.selected_id, Some(9));
        assert_eq!(state.name, "Videos");
        assert_eq!(state.path, "E:\\Media");
        assert!(!state.use_path);
        assert_eq!(state.extensions_csv, "mp4, mkv");
        assert_eq!(state.url_patterns_csv, "*youtube*");
        assert!(!state.submitted_once);
    }
}
