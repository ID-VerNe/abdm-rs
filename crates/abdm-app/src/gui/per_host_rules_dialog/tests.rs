use abdm_core::PerHostSettingsItem;

use super::state::{format_rule_summary, PerHostRulesDialogState};
use crate::i18n::{get, Locale};

#[test]
fn add_update_delete_rules_and_reject_invalid_inputs() {
    let s = get(Locale::En);
    let mut state = PerHostRulesDialogState::new(Vec::new());

    // Empty host is rejected.
    let errs = state.apply_editor_to_list(s).unwrap_err();
    assert!(errs.contains(&s.per_host_rules.err_host_empty));

    // Zero threads and invalid speed limit are rejected.
    state.editor.host = "*.Mirror.Example.com".to_string();
    state.editor.thread_count_text = "0".to_string();
    state.editor.speed_limit_kbps_text = "abc".to_string();
    let errs = state.apply_editor_to_list(s).unwrap_err();
    assert!(errs.contains(&s.per_host_rules.err_threads_invalid));
    assert!(errs.contains(&s.per_host_rules.err_speed_limit_invalid));

    // Valid wildcard rule succeeds and normalizes host.
    state.editor.thread_count_text = "2".to_string();
    state.editor.speed_limit_kbps_text = "500".to_string();
    state.apply_editor_to_list(s).unwrap();
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].host, "*.mirror.example.com");
    assert_eq!(state.rules[0].thread_count, Some(2));
    assert_eq!(state.rules[0].speed_limit, Some(500 * 1024));

    // Duplicate normalized host is rejected for a new rule.
    state.start_new_rule();
    state.editor.host = "  *.MIRROR.EXAMPLE.COM ".to_string();
    let errs = state.apply_editor_to_list(s).unwrap_err();
    assert!(errs.contains(&s.per_host_rules.err_host_duplicate));

    // Adding an exact host rule succeeds.
    state.editor.host = "files.example.org".to_string();
    state.editor.username = "alice".to_string();
    state.editor.password = "top-secret-password".to_string();
    state.editor.user_agent = "CustomUA/1.0".to_string();
    state.apply_editor_to_list(s).unwrap();
    assert_eq!(state.rules.len(), 2);

    // Deleting the selected rule removes it cleanly.
    assert!(state.delete_selected_rule());
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].host, "*.mirror.example.com");
}

#[test]
fn summary_never_exposes_raw_password_and_prefill_matches_existing_host() {
    let s = get(Locale::En);
    let rule = PerHostSettingsItem {
        host: "files.example.org".to_string(),
        username: Some("alice".to_string()),
        password: Some("super-secret-value-123".to_string()),
        user_agent: Some("CustomUA/1.0".to_string()),
        thread_count: Some(3),
        speed_limit: Some(250 * 1024),
    };
    let summary = format_rule_summary(&rule, s);
    assert!(!summary.contains("super-secret-value-123"));
    assert!(summary.contains("Auth"));
    assert!(summary.contains("UA"));
    assert!(summary.contains("3 threads"));
    assert!(summary.contains("250 KB/s"));

    // Prefill selects existing matching rule for confirmation.
    let updated_prefill = PerHostSettingsItem {
        host: "FILES.EXAMPLE.ORG".to_string(),
        username: Some("bob".to_string()),
        password: Some("new-secret".to_string()),
        user_agent: Some("NewUA/2.0".to_string()),
        thread_count: Some(4),
        speed_limit: Some(600 * 1024),
    };
    let mut state = PerHostRulesDialogState::with_prefill(vec![rule], updated_prefill);
    assert_eq!(state.selected_index, Some(0));
    assert!(!state.editor.show_password);
    assert_eq!(state.editor.username, "bob");
    assert_eq!(state.editor.thread_count_text, "4");
    assert_eq!(state.editor.speed_limit_kbps_text, "600");

    state.commit_for_save(s).unwrap();
    assert_eq!(state.rules.len(), 1);
    assert_eq!(state.rules[0].username.as_deref(), Some("bob"));
    assert_eq!(state.rules[0].thread_count, Some(4));
}
