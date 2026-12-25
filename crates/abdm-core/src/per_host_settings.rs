use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::download_item::DownloadItem;
use crate::settings::PerHostSettingsItem;

/// Validation errors for a single [`PerHostSettingsItem`] or rule list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerHostRuleValidationError {
    EmptyHost,
    DuplicateHost,
    ZeroThreadCount,
    InvalidSpeedLimit,
}

/// Normalize a host pattern for case-insensitive comparison and storage.
pub fn normalize_host_pattern(pattern: &str) -> String {
    pattern.trim().to_ascii_lowercase()
}

/// Extract a normalized lowercase host from an HTTP/HTTPS URL.
pub fn extract_url_host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    parsed.host_str().map(str::to_ascii_lowercase)
}

/// Full-host case-insensitive wildcard match where `*` matches any sequence of
/// characters within the host name.
pub fn host_wildcard_match(pattern: &str, host: &str) -> bool {
    let normalized_pattern = normalize_host_pattern(pattern);
    if normalized_pattern.is_empty() {
        return false;
    }
    let escaped_parts: Vec<String> = normalized_pattern.split('*').map(regex::escape).collect();
    let regex_str = format!("^(?i){}$", escaped_parts.join(".*"));
    Regex::new(&regex_str).is_ok_and(|re| re.is_match(host.trim()))
}

/// Resolve the best matching [`PerHostSettingsItem`] for `url`.
///
/// Matches URL hosts case-insensitively and prioritizes exact host rules (those
/// without `*`) over wildcard rules containing `*`.
pub fn match_host_rule<'a>(
    rules: &'a [PerHostSettingsItem],
    url: &str,
) -> Option<&'a PerHostSettingsItem> {
    let host = extract_url_host(url)?;

    // 1. Exact host match first (patterns without '*').
    if let Some(exact) = rules.iter().find(|rule| {
        let pat = normalize_host_pattern(&rule.host);
        !pat.is_empty() && !pat.contains('*') && pat == host
    }) {
        return Some(exact);
    }

    // 2. Wildcard host match second (patterns containing '*').
    rules.iter().find(|rule| {
        let pat = normalize_host_pattern(&rule.host);
        pat.contains('*') && host_wildcard_match(&pat, &host)
    })
}

/// Validate a single host rule against existing rules (optionally ignoring
/// `ignore_index` when editing an existing entry in-place).
pub fn validate_host_rule(
    rule: &PerHostSettingsItem,
    existing: &[PerHostSettingsItem],
    ignore_index: Option<usize>,
) -> Vec<PerHostRuleValidationError> {
    let mut errors = Vec::new();
    let normalized = normalize_host_pattern(&rule.host);
    if normalized.is_empty() {
        errors.push(PerHostRuleValidationError::EmptyHost);
    } else if existing.iter().enumerate().any(|(idx, item)| {
        ignore_index != Some(idx) && normalize_host_pattern(&item.host) == normalized
    }) {
        errors.push(PerHostRuleValidationError::DuplicateHost);
    }

    if rule.thread_count == Some(0) {
        errors.push(PerHostRuleValidationError::ZeroThreadCount);
    }

    if rule.speed_limit == Some(0) {
        errors.push(PerHostRuleValidationError::InvalidSpeedLimit);
    }

    errors
}

/// Validate a full list of host rules (checks empty host, duplicates, zero
/// thread count, and zero speed limit).
pub fn validate_host_rules(rules: &[PerHostSettingsItem]) -> Vec<PerHostRuleValidationError> {
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for rule in rules {
        let normalized = normalize_host_pattern(&rule.host);
        if normalized.is_empty() {
            if !errors.contains(&PerHostRuleValidationError::EmptyHost) {
                errors.push(PerHostRuleValidationError::EmptyHost);
            }
        } else if !seen.insert(normalized)
            && !errors.contains(&PerHostRuleValidationError::DuplicateHost)
        {
            errors.push(PerHostRuleValidationError::DuplicateHost);
        }
        if rule.thread_count == Some(0)
            && !errors.contains(&PerHostRuleValidationError::ZeroThreadCount)
        {
            errors.push(PerHostRuleValidationError::ZeroThreadCount);
        }
        if rule.speed_limit == Some(0)
            && !errors.contains(&PerHostRuleValidationError::InvalidSpeedLimit)
        {
            errors.push(PerHostRuleValidationError::InvalidSpeedLimit);
        }
    }
    errors
}

/// Returns `true` when `headers` contains a non-empty value for `name`
/// (case-insensitive).
pub fn has_header_case_insensitive(headers: Option<&HashMap<String, String>>, name: &str) -> bool {
    headers.is_some_and(|map| {
        map.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case(name) && !v.trim().is_empty())
    })
}

fn non_empty(opt: Option<&str>) -> Option<&str> {
    opt.map(str::trim).filter(|s| !s.is_empty())
}

/// Apply unset fields from `rule` onto `item` without overwriting explicit
/// per-download credentials, custom `Authorization` / `User-Agent` headers, or
/// explicit thread count / speed limit overrides.
pub fn apply_host_rule_to_download_item(item: &mut DownloadItem, rule: &PerHostSettingsItem) {
    let has_auth_header = has_header_case_insensitive(item.headers(), "authorization");
    let has_ua_header = has_header_case_insensitive(item.headers(), "user-agent");
    let has_explicit_auth = has_auth_header
        || non_empty(item.username()).is_some()
        || non_empty(item.password()).is_some();
    let has_explicit_ua = has_ua_header || non_empty(item.user_agent()).is_some();

    let rule_username = non_empty(rule.username.as_deref()).map(ToString::to_string);
    let rule_password = non_empty(rule.password.as_deref()).map(ToString::to_string);
    let rule_ua = non_empty(rule.user_agent.as_deref()).map(ToString::to_string);

    match item {
        DownloadItem::Http(http) => {
            if !has_explicit_auth {
                if let Some(u) = rule_username {
                    http.username = Some(u);
                }
                if let Some(p) = rule_password {
                    http.password = Some(p);
                }
            }
            if !has_explicit_ua {
                if let Some(ua) = rule_ua {
                    http.user_agent = Some(ua);
                }
            }
            if http.preferred_connection_count.is_none_or(|n| n == 0) {
                if let Some(threads) = rule.thread_count.filter(|&n| n > 0) {
                    http.preferred_connection_count = Some(threads);
                }
            }
            if http.speed_limit == 0 {
                if let Some(limit) = rule.speed_limit.filter(|&l| l > 0) {
                    http.speed_limit = limit;
                }
            }
        }
        DownloadItem::Hls(hls) => {
            if !has_explicit_auth {
                if let Some(u) = rule_username {
                    hls.username = Some(u);
                }
                if let Some(p) = rule_password {
                    hls.password = Some(p);
                }
            }
            if !has_explicit_ua {
                if let Some(ua) = rule_ua {
                    hls.user_agent = Some(ua);
                }
            }
            if hls.preferred_connection_count.is_none_or(|n| n == 0) {
                if let Some(threads) = rule.thread_count.filter(|&n| n > 0) {
                    hls.preferred_connection_count = Some(threads);
                }
            }
            if hls.speed_limit == 0 {
                if let Some(limit) = rule.speed_limit.filter(|&l| l > 0) {
                    hls.speed_limit = limit;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download_item::{HttpDownloadCredentials, HttpDownloadItem};
    use crate::storage::{
        FilePerHostSettingsStorage, PerHostSettingsStorage, TransactionalFileSaver,
    };

    fn make_rule(host: &str) -> PerHostSettingsItem {
        PerHostSettingsItem {
            host: host.to_string(),
            username: None,
            password: None,
            user_agent: None,
            thread_count: None,
            speed_limit: None,
        }
    }

    #[test]
    fn exact_match_takes_precedence_over_wildcard_case_insensitively() {
        let rules = vec![
            PerHostSettingsItem {
                host: "*.Example.COM".to_string(),
                thread_count: Some(2),
                speed_limit: Some(500 * 1024),
                ..make_rule("")
            },
            PerHostSettingsItem {
                host: "  CDN.example.com ".to_string(),
                thread_count: Some(4),
                speed_limit: Some(1024 * 1024),
                ..make_rule("")
            },
        ];

        let exact = match_host_rule(&rules, "https://cdn.example.com/archive.zip").unwrap();
        assert_eq!(exact.thread_count, Some(4));

        let wild = match_host_rule(&rules, "https://FILES.EXAMPLE.COM/iso.img").unwrap();
        assert_eq!(wild.thread_count, Some(2));

        assert!(match_host_rule(&rules, "https://cdn.example.com.evil.org/file.bin").is_none());
        assert!(match_host_rule(&rules, "not-a-url").is_none());
    }

    #[test]
    fn apply_rule_fills_only_unset_fields_and_respects_explicit_headers() {
        let rule = PerHostSettingsItem {
            host: "files.example.org".to_string(),
            username: Some("rule_user".to_string()),
            password: Some("rule_pass".to_string()),
            user_agent: Some("RuleUA/1.0".to_string()),
            thread_count: Some(2),
            speed_limit: Some(512_000),
        };

        // 1. All fields unset -> all rule fields applied.
        let mut unset_item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials::new("https://files.example.org/a.bin"),
            1,
            "/tmp",
            "a.bin",
        ));
        apply_host_rule_to_download_item(&mut unset_item, &rule);
        assert_eq!(unset_item.username(), Some("rule_user"));
        assert_eq!(unset_item.password(), Some("rule_pass"));
        assert_eq!(unset_item.user_agent(), Some("RuleUA/1.0"));
        assert_eq!(unset_item.preferred_connection_count(), Some(2));
        assert_eq!(unset_item.speed_limit(), 512_000);

        // 2. Explicit headers (Authorization + User-Agent) & explicit threads/speed -> preserved.
        let mut headers = HashMap::new();
        headers.insert("Authorization".to_string(), "Bearer tok123".to_string());
        headers.insert("user-agent".to_string(), "BrowserUA/9.0".to_string());
        let mut explicit_item = DownloadItem::Http(HttpDownloadItem::from_credentials(
            HttpDownloadCredentials {
                link: "https://files.example.org/b.bin".to_string(),
                headers: Some(headers),
                username: None,
                password: None,
                download_page: None,
                user_agent: None,
            },
            2,
            "/tmp",
            "b.bin",
        ));
        explicit_item.set_preferred_connection_count(Some(6));
        explicit_item.set_speed_limit(2_000_000);
        apply_host_rule_to_download_item(&mut explicit_item, &rule);
        assert_eq!(explicit_item.username(), None);
        assert_eq!(explicit_item.password(), None);
        assert_eq!(explicit_item.user_agent(), None);
        assert_eq!(explicit_item.preferred_connection_count(), Some(6));
        assert_eq!(explicit_item.speed_limit(), 2_000_000);
    }

    #[test]
    fn validation_rejects_empty_duplicate_zero_threads_and_zero_speed() {
        let existing = vec![make_rule("Example.COM")];

        assert_eq!(
            validate_host_rule(&make_rule("   "), &existing, None),
            vec![PerHostRuleValidationError::EmptyHost]
        );
        assert_eq!(
            validate_host_rule(&make_rule("example.com"), &existing, None),
            vec![PerHostRuleValidationError::DuplicateHost]
        );
        // Editing the same index in-place is allowed.
        assert!(validate_host_rule(&make_rule("example.com"), &existing, Some(0)).is_empty());

        let invalid = PerHostSettingsItem {
            host: "mirror.example.org".to_string(),
            username: None,
            password: None,
            user_agent: None,
            thread_count: Some(0),
            speed_limit: Some(0),
        };
        assert_eq!(
            validate_host_rule(&invalid, &existing, None),
            vec![
                PerHostRuleValidationError::ZeroThreadCount,
                PerHostRuleValidationError::InvalidSpeedLimit,
            ]
        );
    }

    #[tokio::test]
    async fn persistence_round_trip_preserves_abdm_json_schema() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("per_host_settings.json");
        let storage = FilePerHostSettingsStorage::new(&file, TransactionalFileSaver::new());

        let rules = vec![
            PerHostSettingsItem {
                host: "cdn.example.com".to_string(),
                username: Some("alice".to_string()),
                password: Some("s3cr3t".to_string()),
                user_agent: Some("CustomUA/2.0".to_string()),
                thread_count: Some(4),
                speed_limit: Some(512_000),
            },
            PerHostSettingsItem {
                host: "*.mirror.example.org".to_string(),
                username: None,
                password: None,
                user_agent: None,
                thread_count: Some(2),
                speed_limit: None,
            },
        ];
        storage.set_all(&rules).await.unwrap();

        let raw_json = std::fs::read_to_string(&file).unwrap();
        assert!(raw_json.contains("\"userAgent\""));
        assert!(raw_json.contains("\"threadCount\""));
        assert!(raw_json.contains("\"speedLimit\""));

        let loaded = storage.get_all().await.unwrap();
        assert_eq!(loaded, rules);
    }
}
