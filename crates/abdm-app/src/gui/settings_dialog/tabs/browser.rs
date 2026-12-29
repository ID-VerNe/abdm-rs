use abdm_bridge::native_messaging::Browser;
use abdm_bridge::CHROME_WEB_STORE_DETAIL_URL;

use super::super::SettingsDraft;
use super::{hint_label, ITEM_GAP, SECTION_GAP};
use crate::gui::widgets::{
    danger_outline_button, focus_hover_disclosure, primary_button, secondary_button,
    section_heading, status_badge,
};
use crate::i18n::Strings;
use crate::native_host::{
    install_browser_extension, install_native_messaging, query_all_extension_statuses,
    query_all_manifest_statuses, uninstall_browser_extension_registration,
    uninstall_native_messaging,
};
use crate::theme::ThemePalette;

fn refresh_browser_statuses(draft: &mut SettingsDraft) {
    draft.manifest_statuses = query_all_manifest_statuses().unwrap_or_default();
    draft.extension_statuses = query_all_extension_statuses().unwrap_or_default();
}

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
        ui.checkbox(
            &mut draft.settings.api_enabled,
            s.settings.browser_enable_bridge,
        );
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

    // 2. One-click browser extension installation (native host + CWS external
    //    extension registration). This is the primary flow for normal users.
    ui.add_space(SECTION_GAP);
    section_heading(ui, s.settings.browser_extension_heading, p);
    hint_label(ui, s.settings.browser_extension_hint, p);
    ui.add_space(ITEM_GAP);
    let custom_id = draft.custom_extension_id.trim().to_string();
    let extra_id = (!custom_id.is_empty()).then_some(custom_id.as_str());

    ui.horizontal(|ui| {
        if primary_button(ui, s.settings.browser_install_chrome_extension, true, p).clicked() {
            draft.feedback = Some(
                match install_browser_extension(vec![Browser::Chrome], extra_id) {
                    Ok(_) => (true, s.fmt_browser_extension_submitted("Chrome")),
                    Err(e) => (false, s.fmt_browser_extension_failed(&e.to_string())),
                },
            );
            refresh_browser_statuses(draft);
        }
        if secondary_button(ui, s.settings.browser_install_edge_extension, p).clicked() {
            draft.feedback = Some(
                match install_browser_extension(vec![Browser::Edge], extra_id) {
                    Ok(_) => (true, s.fmt_browser_extension_submitted("Edge")),
                    Err(e) => (false, s.fmt_browser_extension_failed(&e.to_string())),
                },
            );
            refresh_browser_statuses(draft);
        }
        if secondary_button(ui, s.settings.browser_open_extension_store, p).clicked() {
            draft.feedback = Some(
                match abdm_win::shell::open_url(CHROME_WEB_STORE_DETAIL_URL) {
                    Ok(()) => (true, s.settings.browser_extension_store_opened.to_string()),
                    Err(e) => (false, s.fmt_browser_extension_failed(&e.to_string())),
                },
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_outline_button(ui, s.settings.browser_remove_extension_registration, p)
                .on_hover_text(s.settings.browser_remove_extension_registration_hint)
                .clicked()
            {
                draft.feedback = Some(match uninstall_browser_extension_registration() {
                    Ok(()) => (true, s.settings.browser_extension_removed_ok.to_string()),
                    Err(e) => (false, s.fmt_browser_extension_failed(&e.to_string())),
                });
                refresh_browser_statuses(draft);
            }
        });
    });

    ui.add_space(6.0);
    for st in &draft.extension_statuses {
        let ok = st.is_registered();
        let line = s.fmt_browser_extension_status(st.browser.display_name(), ok);
        let tip = format!(
            "{}\n{}\n{}",
            st.registry_key,
            st.extension_id,
            st.update_url.as_deref().unwrap_or("-")
        );
        ui.horizontal(|ui| {
            let resp = status_badge(ui, ok, &line, &line, p);
            focus_hover_disclosure(ui, &resp, &tip, p);
        });
    }

    // 3. Native Messaging host registration (advanced / manual). The custom
    //    extension ID is an input to these registration buttons, so it sits
    //    right beside them.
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
        let targets: [(&str, Vec<Browser>, &str); 3] = [
            (
                s.settings.browser_install_chrome,
                vec![Browser::Chrome],
                "Chrome",
            ),
            (s.settings.browser_install_edge, vec![Browser::Edge], "Edge"),
            (
                s.settings.browser_install_all,
                Browser::ALL.to_vec(),
                s.fmt_browser_all_target(),
            ),
        ];
        for (btn_lbl, browsers, msg_lbl) in targets {
            if secondary_button(ui, btn_lbl, p).clicked() {
                draft.feedback = Some(match install_native_messaging(browsers, extra_id) {
                    Ok(_) => (true, s.fmt_native_host_installed(msg_lbl)),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                refresh_browser_statuses(draft);
            }
        }
        // Keep the destructive bulk action visually separated from the install group.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if danger_outline_button(ui, s.settings.browser_uninstall_all, p).clicked() {
                draft.feedback = Some(match uninstall_native_messaging(Browser::ALL.to_vec()) {
                    Ok(()) => (true, s.settings.browser_uninstalled_ok.to_string()),
                    Err(e) => (false, s.fmt_native_host_failed(&e.to_string())),
                });
                refresh_browser_statuses(draft);
            }
        });
    });

    ui.add_space(6.0);
    for st in &draft.manifest_statuses {
        let ok = st.is_installed();
        let line = s.fmt_native_host_status(st.browser.display_name(), ok);
        let tip = format!("{}\n{}", st.registry_key, st.manifest_path.display());
        ui.horizontal(|ui| {
            let resp = status_badge(ui, ok, &line, &line, p);
            focus_hover_disclosure(ui, &resp, &tip, p);
        });
    }
}
