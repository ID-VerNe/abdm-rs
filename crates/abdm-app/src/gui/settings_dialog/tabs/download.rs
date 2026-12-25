use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::section_heading;
use crate::i18n::Strings;
use crate::theme::ThemePalette;

pub(in crate::gui::settings_dialog) fn render_download_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Throughput: how many files/connections run in parallel.
    section_heading(ui, s.settings.section_concurrency, p);
    egui::Grid::new("set_dl_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.max_concurrent);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.max_concurrent_downloads).range(1..=32),
            );
            ui.end_row();

            ui.label(s.settings.default_threads);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.thread_count).range(1..=32),
            );
            ui.end_row();
        });
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.dynamic_part_creation,
        s.settings.dynamic_part_split,
    );
    hint_label(ui, s.settings.dynamic_part_split_hint, p);

    // 2. On-disk behavior while a file is being written.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_file_handling, p);
    ui.checkbox(
        &mut draft.settings.use_sparse_file_allocation,
        s.settings.sparse_file,
    );
    hint_label(ui, s.settings.sparse_file_hint, p);
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.append_extension_to_incomplete_downloads,
        s.settings.incomplete_suffix,
    );
    hint_label(ui, s.settings.incomplete_suffix_hint, p);

    // 3. Destructive default last, so it is never mistaken for a safe toggle.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_deletion, p);
    ui.checkbox(
        &mut draft.settings.delete_local_file_by_default,
        s.settings.delete_file_by_default,
    );
    hint_label(ui, s.settings.delete_file_by_default_hint, p);
}
