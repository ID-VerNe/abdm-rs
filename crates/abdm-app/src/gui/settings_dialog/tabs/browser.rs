use abdm_bridge::native_messaging::manifest::Browser;

use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::{danger_outline_button, secondary_button, section_heading, status_badge};
use crate::i18n::Strings;
use crate::native_host::{
    install_native_messaging, query_all_manifest_statuses, uninstall_native_messaging,
};
use crate::theme::ThemePalette;

pub(in crate::gui::settings_dialog) fn render_browser_tab(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    live_port: u16,
    s: &Strings,
    p: ThemePalette,
) {
    // 1. Bridge switch and the port it listens on.
    section_heading(ui, s.settings.section_bridge, p);
    ui.horizontal(|ui| {
        ui.checkbox(&mut draft.settings.api_enabled, s.settings.browser_enable_bridge);
        if live_port > 0 {
            let txt = s.fmt_bridge_listening(live_port);
            status_badge(ui, true, &txt, &txt, p);
        } else {
            status_badge(
                ui,
                false,
                s.settings.browser_status_stopped,
                s.settings.browser_status_stopped,
                p,
            );
        }
    });

    ui.add_space(ITEM_GAP);
    egui::Grid::new("set_br_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.browser_http_port);
            ui.add_sized(
                [90.0, 24.0],
                egui::DragValue::new(&mut draft.settings.api_port).range(1024..=65000),
            );
            ui.end_row();
        });
    hint_label(ui, s.settings.browser_local_only_hint, p);

    // 2. Native Messaging host registration. The custom extension ID is an
    //    input to these registration buttons, so it sits right beside them.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.browser_native_heading, p);
    hint_label(ui, s.settings.browser_native_hint, p);
    ui.add_space(ITEM_GAP);
    egui::Grid::new("set_browser_ext_grid")
        .num_columns(2)
        .spacing([12.0, 10.0])
        .striped(false)
        .show(ui, |ui| {
            ui.label(s.settings.browser_extra_ext_id);
            ui.add(
                egui::TextEdit::singleline(&mut draft.custom_extension_id)
                    .desired_width(320.0)
                    .hint_text(s.settings.browser_extra_ext_id_placeholder),
            );
            ui.end_row();
        });
    ui.add_space(4.0);

    ui.horizontal(|ui| {
        let ext_id = (!draft.custom_extension_id.trim().is_empty())
            .then_some(draft.custom_extension_id.trim());
        let targets: [(&str, Vec<Browser>, &str); 3] = [
            (s.settings.browser_install_chrome, vec![Browser::Chrome], "Chrome"),
            (s.settings.browser_install_edge, vec![Browser::Edge], "Edge"),
            (
                s.settings.browser_install_all,
                Browser::ALL.to_vec(),
                s.fmt_browser_all_target(),
            ),
        ];
        for (btn_lbl, browsers, msg_lbl) in targets {
            if secondary_button(ui, btn_lbl, p).clicked() {
                draft.feedback = Some(match install_native_messaging(browsers, ext_id) {
                    Ok(_) => (true, s.fmt_native_host_installed(msg_lbl)),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
            }
        }
        // Keep the destructive bulk action visually separated from the install group.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_outline_button(ui, s.settings.browser_uninstall_all, p).clicked() {
                draft.feedback = Some(match uninstall_native_messaging(Browser::ALL.to_vec()) {
                    Ok(()) => (true, s.settings.browser_uninstalled_ok.to_string()),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
            }
        });
    });

    ui.add_space(6.0);
    for st in &draft.manifest_statuses {
        let ok = st.is_installed();
        let line = s.fmt_native_host_status(st.browser.display_name(), ok);
        let tip = format!("{}\n{}", st.registry_key, st.manifest_path.display());
        ui.horizontal(|ui| {
            status_badge(ui, ok, &line, &line, p);
        })
        .response
        .on_hover_text(tip);
    }
}