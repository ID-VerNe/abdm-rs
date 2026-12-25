use abdm_core::{
    normalize_host_pattern, validate_host_rule, PerHostRuleValidationError, PerHostSettingsItem,
};

use crate::i18n::Strings;

/// Converts bytes/sec into KB/s for UI display (rounding sub-KB positive values up to 1 KB/s).
pub(in crate::gui) fn bytes_per_sec_to_kbps(bps: u64) -> u64 {
    if bps == 0 {
        0
    } else {
        (bps / 1024).max(1)
    }
}

/// Concise non-secret override summary for a rule (never includes raw passwords).
pub(in crate::gui) fn format_rule_summary(rule: &PerHostSettingsItem, s: &Strings) -> String {
    let mut parts = Vec::new();
    let has_auth = rule
        .username
        .as_deref()
        .is_some_and(|u| !u.trim().is_empty())
        || rule
            .password
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());
    if has_auth {
        parts.push(s.per_host_rules.badge_auth.to_string());
    }
    if rule
        .user_agent
        .as_deref()
        .is_some_and(|ua| !ua.trim().is_empty())
    {
        parts.push(s.per_host_rules.badge_ua.to_string());
    }
    if let Some(threads) = rule.thread_count.filter(|&n| n > 0) {
        parts.push(s.fmt_host_rule_threads(threads));
    }
    if let Some(limit) = rule.speed_limit.filter(|&l| l > 0) {
        parts.push(s.fmt_host_rule_speed_kbps(bytes_per_sec_to_kbps(limit)));
    }
    if parts.is_empty() {
        s.per_host_rules.badge_no_overrides.to_string()
    } else {
        parts.join(" · ")
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let t = raw.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[derive(Debug, Clone, Default)]
pub(super) struct RuleEditorForm {
    pub host: String,
    pub username: String,
    pub password: String,
    pub show_password: bool,
    pub user_agent: String,
    pub thread_count_text: String,
    pub speed_limit_kbps_text: String,
}

impl RuleEditorForm {
    pub fn from_item(item: &PerHostSettingsItem) -> Self {
        Self {
            host: item.host.clone(),
            username: item.username.clone().unwrap_or_default(),
            password: item.password.clone().unwrap_or_default(),
            show_password: false,
            user_agent: item.user_agent.clone().unwrap_or_default(),
            thread_count_text: item
                .thread_count
                .filter(|&n| n > 0)
                .map(|n| n.to_string())
                .unwrap_or_default(),
            speed_limit_kbps_text: item
                .speed_limit
                .filter(|&l| l > 0)
                .map(|l| bytes_per_sec_to_kbps(l).to_string())
                .unwrap_or_default(),
        }
    }

    pub fn is_blank(&self) -> bool {
        self.host.trim().is_empty()
            && self.username.trim().is_empty()
            && self.password.trim().is_empty()
            && self.user_agent.trim().is_empty()
            && self.thread_count_text.trim().is_empty()
            && self.speed_limit_kbps_text.trim().is_empty()
    }

    /// Parse and validate the editor fields against `existing` rules.
    pub fn parse_and_validate(
        &self,
        existing: &[PerHostSettingsItem],
        editing_index: Option<usize>,
        s: &Strings,
    ) -> Result<PerHostSettingsItem, Vec<&'static str>> {
        let mut errors: Vec<&'static str> = Vec::new();

        let thread_count = match self.thread_count_text.trim() {
            "" => None,
            raw => match raw.parse::<u32>() {
                Ok(n) if n > 0 => Some(n),
                _ => {
                    errors.push(s.per_host_rules.err_threads_invalid);
                    None
                }
            },
        };

        let speed_limit = match self.speed_limit_kbps_text.trim() {
            "" => None,
            raw => match raw.parse::<u64>() {
                Ok(kbps) if kbps > 0 => Some(kbps.saturating_mul(1024)),
                _ => {
                    errors.push(s.per_host_rules.err_speed_limit_invalid);
                    None
                }
            },
        };

        let candidate = PerHostSettingsItem {
            host: normalize_host_pattern(&self.host),
            username: non_empty_trimmed(&self.username),
            password: non_empty_trimmed(&self.password),
            user_agent: non_empty_trimmed(&self.user_agent),
            thread_count,
            speed_limit,
        };

        for err in validate_host_rule(&candidate, existing, editing_index) {
            let msg = match err {
                PerHostRuleValidationError::EmptyHost => s.per_host_rules.err_host_empty,
                PerHostRuleValidationError::DuplicateHost => s.per_host_rules.err_host_duplicate,
                PerHostRuleValidationError::ZeroThreadCount => s.per_host_rules.err_threads_invalid,
                PerHostRuleValidationError::InvalidSpeedLimit => {
                    s.per_host_rules.err_speed_limit_invalid
                }
            };
            if !errors.contains(&msg) {
                errors.push(msg);
            }
        }

        if errors.is_empty() {
            Ok(candidate)
        } else {
            Err(errors)
        }
    }
}

pub(in crate::gui) struct PerHostRulesDialogState {
    pub rules: Vec<PerHostSettingsItem>,
    pub selected_index: Option<usize>,
    pub(super) editor: RuleEditorForm,
    pub submitted_once: bool,
    pub dirty: bool,
    pub feedback_error: Option<String>,
}

impl PerHostRulesDialogState {
    pub fn new(rules: Vec<PerHostSettingsItem>) -> Self {
        let (selected_index, editor) = if let Some(first) = rules.first() {
            (Some(0), RuleEditorForm::from_item(first))
        } else {
            (None, RuleEditorForm::default())
        };
        Self {
            rules,
            selected_index,
            editor,
            submitted_once: false,
            dirty: false,
            feedback_error: None,
        }
    }

    /// Open prefilled from a download item's host & settings ("Save as Host Rule").
    /// If an exact rule for the normalized host already exists, selects it and
    /// populates the editor with the download's values for user confirmation.
    pub fn with_prefill(rules: Vec<PerHostSettingsItem>, prefill: PerHostSettingsItem) -> Self {
        let target_host = normalize_host_pattern(&prefill.host);
        let existing_idx = rules
            .iter()
            .position(|r| normalize_host_pattern(&r.host) == target_host);
        Self {
            rules,
            selected_index: existing_idx,
            editor: RuleEditorForm::from_item(&prefill),
            submitted_once: false,
            dirty: true,
            feedback_error: None,
        }
    }

    pub fn start_new_rule(&mut self) {
        self.selected_index = None;
        self.editor = RuleEditorForm::default();
        self.submitted_once = false;
        self.feedback_error = None;
    }

    pub fn select_rule(&mut self, index: usize) {
        if let Some(rule) = self.rules.get(index) {
            self.selected_index = Some(index);
            self.editor = RuleEditorForm::from_item(rule);
            self.submitted_once = false;
            self.feedback_error = None;
        }
    }

    pub fn validate_editor(&self, s: &Strings) -> Vec<&'static str> {
        match self
            .editor
            .parse_and_validate(&self.rules, self.selected_index, s)
        {
            Ok(_) => Vec::new(),
            Err(errs) => errs,
        }
    }

    /// Commit the current editor form into `self.rules` (add or update in place).
    pub fn apply_editor_to_list(&mut self, s: &Strings) -> Result<(), Vec<&'static str>> {
        self.submitted_once = true;
        let item = self
            .editor
            .parse_and_validate(&self.rules, self.selected_index, s)?;
        if let Some(idx) = self.selected_index {
            if let Some(slot) = self.rules.get_mut(idx) {
                *slot = item;
            }
        } else {
            self.rules.push(item);
            self.selected_index = Some(self.rules.len() - 1);
        }
        self.dirty = true;
        self.submitted_once = false;
        self.feedback_error = None;
        Ok(())
    }

    /// Delete the currently selected rule from `self.rules`.
    pub fn delete_selected_rule(&mut self) -> bool {
        let Some(idx) = self.selected_index else {
            return false;
        };
        if idx >= self.rules.len() {
            return false;
        }
        self.rules.remove(idx);
        self.dirty = true;
        self.submitted_once = false;
        self.feedback_error = None;
        if self.rules.is_empty() {
            self.selected_index = None;
            self.editor = RuleEditorForm::default();
        } else {
            let next = idx.min(self.rules.len() - 1);
            self.selected_index = Some(next);
            self.editor = RuleEditorForm::from_item(&self.rules[next]);
        }
        true
    }

    /// Commit any non-blank editor changes before persisting the whole rule list.
    pub fn commit_for_save(&mut self, s: &Strings) -> Result<(), Vec<&'static str>> {
        if self.selected_index.is_none() && self.editor.is_blank() {
            return Ok(());
        }
        self.apply_editor_to_list(s)
    }
}
