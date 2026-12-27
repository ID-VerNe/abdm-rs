mod state;
#[cfg(test)]
mod tests;
mod view;

use abdm_core::{PerHostSettingsItem, PerHostSettingsStorage};

use super::{AbdmApp, ToastKind};
pub(super) use state::{bytes_per_sec_to_kbps, format_rule_summary, PerHostRulesDialogState};
pub(super) use view::PER_HOST_RULES_MODAL_ID;
use view::{render_per_host_rules_modal, PerHostDialogOutcome};

impl AbdmApp {
    pub(super) fn open_per_host_rules_dialog(&mut self, prefill: Option<PerHostSettingsItem>) {
        let current = self.manager.per_host_settings();
        let state = match prefill {
            Some(item) => PerHostRulesDialogState::with_prefill(current, item),
            None => PerHostRulesDialogState::new(current),
        };
        self.per_host_rules_dialog = Some(state);
    }

    pub(super) fn render_per_host_rules_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.per_host_rules_dialog.take() else {
            return;
        };
        let p = self.palette;
        let s = self.strings;

        match render_per_host_rules_modal(ctx, &mut self.modal_focus, &mut state, s, p) {
            PerHostDialogOutcome::KeepOpen => {
                self.per_host_rules_dialog = Some(state);
            }
            PerHostDialogOutcome::Cancel => {}
            PerHostDialogOutcome::Save => {
                if state.commit_for_save(s).is_err() {
                    self.per_host_rules_dialog = Some(state);
                    return;
                }
                match self
                    .rt
                    .block_on(self.per_host_settings_storage.set_all(&state.rules))
                {
                    Ok(()) => {
                        self.manager.set_per_host_settings(state.rules);
                        self.set_toast(ToastKind::Success, s.per_host_rules.saved_toast);
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        tracing::warn!("Failed to persist per-host rules: {e}");
                        state.feedback_error = Some(s.fmt_host_rules_save_failed(&e.to_string()));
                        self.per_host_rules_dialog = Some(state);
                    }
                }
            }
        }
    }
}
