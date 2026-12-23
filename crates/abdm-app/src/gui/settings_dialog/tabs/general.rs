use egui::RichText;

use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::{
    folder_picker_row_labeled, form_error_label, optical_button_text, section_heading,
};
use crate::i18n::{LanguagePref, Strings};
use crate::theme::{ThemePalette, ThemePreference};

fn theme_pref_label(pref: ThemePreference, s: &Strings) -> &'static str {
    match pref {
        ThemePreference::System => s.common.theme_system,
        ThemePreference::Dark => s.common.theme_dark,
        ThemePreference::Light => s.common.theme_light,
        ThemePreference::Obsidian => s.common.theme_obsidian,
        ThemePreference::DeepOcean => s.common.theme_deep_ocean,
    }
}

pub(in crate::gui::settings_dialog) fn render_general_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    folder_error: Option<&str>,
    update_status: &str,
    update_busy: bool,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Identity & visibility: what the app looks like — instant feedback.
    section_heading(ui, s.settings.section_appearance, p);
    egui::Grid::new("set_gen_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.language);
            ui.vertical(|ui| {
                let current_lang = LanguagePref::from_option(draft.settings.language.as_deref());
                egui::ComboBox::from_id_salt("lang_combo")
                    .selected_text(optical_button_text(ui, current_lang.label(s)))
                    .show_ui(ui, |ui| {
                        for pref in LanguagePref::ALL {
                            if ui
                                .selectable_label(
                                    current_lang == pref,
                                    optical_button_text(ui, pref.label(s)),
                                )
                                .clicked()
                            {
                                draft.settings.language = pref.to_option();
                            }
                        }
                    });
                hint_label(ui, s.settings.language_hint, p);
            });
            ui.end_row();

            ui.label(s.settings.theme);
            ui.vertical(|ui| {
                let current_pref = ThemePreference::from_id(&draft.settings.theme);
                egui::ComboBox::from_id_salt("theme_combo")
                    .selected_text(optical_button_text(ui, theme_pref_label(current_pref, s)))
                    .show_ui(ui, |ui| {
                        for pref in ThemePreference::ALL {
                            if ui
                                .selectable_label(
                                    current_pref == pref,
                                    optical_button_text(ui, theme_pref_label(pref, s)),
                                )
                                .clicked()
                            {
                                draft.settings.theme = pref.id().to_string();
                            }
                        }
                    });
                hint_label(ui, s.settings.theme_hint, p);
            });
            ui.end_row();
        });

    // 2. Where downloaded files land.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_location, p);
    folder_picker_row_labeled(
        ui,
        &mut draft.settings.default_download_folder,
        320.0,
        s.common.browse,
        p,
    );
    hint_label(ui, s.settings.default_folder_hint, p);
    if let Some(err) = folder_error {
        ui.add_space(4.0);
        form_error_label(ui, err, p);
    }

    // 3. Startup behavior: follows the same Save/Apply/Cancel contract as
    //    every other preference instead of mutating the registry immediately.
    #[cfg(windows)]
    {
        ui.add_space(SECTION_GAP);
        section_heading(ui, s.settings.section_startup, p);
        ui.checkbox(
            &mut draft.settings.auto_start_on_boot,
            s.settings.windows_autostart,
        );
        hint_label(ui, s.settings.windows_autostart_hint, p);
    }

    // 4. Download-time feedback: windows and ETA display.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_display, p);
    ui.checkbox(
        &mut draft.settings.show_download_progress_dialog,
        s.settings.show_progress_dialog,
    );
    hint_label(ui, s.settings.show_progress_dialog_hint, p);
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.use_average_speed,
        s.settings.use_average_speed,
    );
    hint_label(ui, s.settings.use_average_speed_hint, p);

    // 5. Maintenance: software updates last.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.update.section_title, p);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(s.fmt_current_version(crate::updater::current_version()))
                .small()
                .color(p.on_surface),
        );
        let check_label = if update_busy {
            s.update.checking
        } else {
            s.update.check
        };
        if crate::gui::widgets::secondary_button_enabled(ui, check_label, !update_busy, p)
            .clicked()
        {
            draft.check_update_requested = true;
        }
    });
    hint_label(ui, update_status, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.check_updates_on_startup,
        s.update.startup_check,
    );
    hint_label(ui, s.update.startup_check_hint, p);
    ui.horizontal(|ui| {
        ui.label(s.update.check_interval);
        ui.add_sized(
            [90.0, 24.0],
            egui::DragValue::new(&mut draft.settings.update_check_interval_hours)
                .range(
                    abdm_core::settings::UPDATE_CHECK_INTERVAL_HOURS_MIN
                        ..=abdm_core::settings::UPDATE_CHECK_INTERVAL_HOURS_MAX,
                )
                .speed(1.0),
        );
    });
    hint_label(ui, s.update.check_interval_hint, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.auto_download_updates,
        s.update.auto_download,
    );
    hint_label(ui, s.update.auto_download_hint, p);
    ui.horizontal(|ui| {
        ui.label(s.update.download_throttle);
        ui.add_sized(
            [90.0, 24.0],
            egui::DragValue::new(&mut draft.settings.update_download_throttle_hours)
                .range(
                    abdm_core::settings::UPDATE_DOWNLOAD_THROTTLE_HOURS_MIN
                        ..=abdm_core::settings::UPDATE_DOWNLOAD_THROTTLE_HOURS_MAX,
                )
                .speed(1.0),
        );
    });
    hint_label(ui, s.update.download_throttle_hint, p);
    ui.add_space(4.0);
    ui.checkbox(
        &mut draft.settings.auto_restart_after_update,
        s.update.auto_restart,
    );
    hint_label(ui, s.update.auto_restart_hint, p);
}