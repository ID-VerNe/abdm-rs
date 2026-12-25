use egui::RichText;

use super::super::{SettingsDraft, DEEPLINK_SCHEME};
use super::hint_label;
use crate::gui::widgets::{
    card_frame, danger_outline_button, secondary_button, section_heading, status_badge,
};
use crate::i18n::Strings;
use crate::theme::ThemePalette;

/// Rarely needed Windows shell integration (protocol handler). Kept in its own
/// tab so the everyday tabs stay focused on download behavior.
pub(in crate::gui::settings_dialog) fn render_windows_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    s: &Strings,
    p: ThemePalette,
) {
    section_heading(ui, s.settings.windows_heading, p);

    let registered = draft.deeplink_registered;
    let mut action_clicked = false;
    card_frame(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(s.settings.windows_deeplink)
                        .strong()
                        .color(p.on_surface),
                );
                ui.add_space(2.0);
                hint_label(ui, s.settings.windows_deeplink_hint, p);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if registered {
                    if danger_outline_button(ui, s.common.unregister, p).clicked() {
                        action_clicked = true;
                    }
                } else if secondary_button(ui, s.common.register, p).clicked() {
                    action_clicked = true;
                }
                ui.add_space(4.0);
                status_badge(
                    ui,
                    registered,
                    s.settings.windows_deeplink_registered,
                    s.settings.windows_deeplink_unregistered,
                    p,
                );
            });
        });
    });

    if action_clicked {
        if registered {
            draft.feedback = Some(match abdm_win::deeplink::unregister(DEEPLINK_SCHEME) {
                Ok(_) => {
                    draft.deeplink_registered = false;
                    (true, s.settings.windows_deeplink_removed.to_string())
                }
                Err(e) => (false, e.to_string()),
            });
        } else if let Ok(exe) = std::env::current_exe() {
            draft.feedback = Some(
                match abdm_win::deeplink::register(DEEPLINK_SCHEME, s.common.app_title, &exe) {
                    Ok(()) => {
                        draft.deeplink_registered = true;
                        (true, s.settings.windows_deeplink_installed.to_string())
                    }
                    Err(e) => (false, e.to_string()),
                },
            );
        }
    }
}
