use std::path::Path;

use abdm_core::{expand_path_vars, normalize_portable_path};
use abdm_win::SoundEvent;
use egui::RichText;

use super::super::validation::SoundValidationErrors;
use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::{
    folder_picker_row_labeled, form_error_label, optical_button_text, secondary_button,
    secondary_button_enabled, section_heading,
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

fn sound_picker_row(
    ui: &mut egui::Ui,
    path: &mut String,
    fallback_path: &str,
    event: SoundEvent,
    error: Option<&str>,
    s: &Strings,
    p: ThemePalette,
) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(path)
                    .hint_text(s.settings.sound_placeholder)
                    .desired_width(250.0),
            );
            if secondary_button(ui, s.common.browse, p).clicked() {
                let mut dialog =
                    rfd::FileDialog::new().add_filter(s.settings.sound_filter_wav, &["wav"]);
                let expanded = expand_path_vars(path);
                let current = Path::new(expanded.trim());
                if let Some(dir) = current.parent().filter(|d| d.is_dir()) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(file) = dialog.pick_file() {
                    *path = normalize_portable_path(&file.to_string_lossy());
                }
            }
            if secondary_button_enabled(ui, s.settings.sound_test, error.is_none(), p).clicked() {
                let target = if !path.trim().is_empty() {
                    Some(path.trim())
                } else if !fallback_path.trim().is_empty() {
                    Some(fallback_path.trim())
                } else {
                    None
                };
                abdm_win::audio::play_notification_sound(target, event);
            }
        });
        if let Some(err) = error {
            form_error_label(ui, err, p);
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(in crate::gui::settings_dialog) fn render_general_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    folder_error: Option<&str>,
    sound_errors: &SoundValidationErrors,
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

    // 5. Notifications & Sound.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.section_notifications, p);
    ui.checkbox(
        &mut draft.settings.show_download_completion_dialog,
        s.settings.show_completion_dialog,
    );
    hint_label(ui, s.settings.show_completion_dialog_hint, p);
    ui.add_space(ITEM_GAP);
    ui.checkbox(
        &mut draft.settings.notification_sound,
        s.settings.notification_sound,
    );
    hint_label(ui, s.settings.notification_sound_hint, p);
    ui.add_space(ITEM_GAP);
    let general_fallback = draft.settings.general_notification_sound.clone();
    ui.add_enabled_ui(draft.settings.notification_sound, |ui| {
        egui::Grid::new("set_sound_grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(s.settings.sound_success);
                sound_picker_row(
                    ui,
                    &mut draft.settings.success_notification_sound,
                    &general_fallback,
                    SoundEvent::Success,
                    sound_errors.success,
                    s,
                    p,
                );
                ui.end_row();

                ui.label(s.settings.sound_error);
                sound_picker_row(
                    ui,
                    &mut draft.settings.error_notification_sound,
                    &general_fallback,
                    SoundEvent::Error,
                    sound_errors.error,
                    s,
                    p,
                );
                ui.end_row();

                ui.label(s.settings.sound_general);
                sound_picker_row(
                    ui,
                    &mut draft.settings.general_notification_sound,
                    "",
                    SoundEvent::General,
                    sound_errors.general,
                    s,
                    p,
                );
                ui.end_row();
            });
    });

    // 6. Maintenance: software updates last.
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
        if crate::gui::widgets::secondary_button_enabled(ui, check_label, !update_busy, p).clicked()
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
