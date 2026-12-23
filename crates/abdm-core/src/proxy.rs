use crate::utils::wildcard_match;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ProxyType {
    #[default]
    #[serde(rename = "http", alias = "HTTP")]
    Http,
    #[serde(rename = "socks", alias = "SOCKS")]
    Socks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyConfig {
    #[serde(rename = "type")]
    pub proxy_type: ProxyType,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            proxy_type: ProxyType::Http,
            host: "127.0.0.1".to_string(),
            port: 2080,
            username: None,
            password: None,
        }
    }
}

impl ProxyConfig {
    pub fn to_url_string(&self) -> String {
        let scheme = match self.proxy_type {
            ProxyType::Http => "http",
            ProxyType::Socks => "socks5h",
        };
        format!("{scheme}://{}:{}", self.host, self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ProxyRules {
    #[serde(default, rename = "excludeURLPatterns")]
    pub exclude_url_patterns: Vec<String>,
}

impl ProxyRules {
    pub fn is_excluded(&self, url: &str) -> bool {
        self.exclude_url_patterns
            .iter()
            .any(|pattern| !pattern.trim().is_empty() && wildcard_match(pattern.trim(), url))
    }

    /// Parse the space-separated bypass patterns edited in the settings UI.
    pub fn from_whitespace_separated(raw: &str) -> Self {
        Self {
            exclude_url_patterns: raw
                .split_whitespace()
                .map(ToOwned::to_owned)
                .collect(),
        }
    }

    /// Render patterns as a single space-separated line for editing.
    pub fn to_whitespace_separated(&self) -> String {
        self.exclude_url_patterns
            .iter()
            .map(|pattern| pattern.trim())
            .filter(|pattern| !pattern.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ProxyWithRules {
    pub proxy: ProxyConfig,
    #[serde(default)]
    pub rules: ProxyRules,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PacProxy {
    pub uri: String,
}

impl Default for PacProxy {
    fn default() -> Self {
        Self {
            uri: "http://localhost/some.pac".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ProxyMode {
    #[default]
    #[serde(rename = "direct", alias = "Direct")]
    Direct,
    #[serde(rename = "system", alias = "UseSystem")]
    UseSystem,
    #[serde(rename = "manual", alias = "Manual")]
    Manual,
    #[serde(rename = "pac", alias = "Pac")]
    Pac,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "strategy")]
pub enum ProxyStrategy {
    #[default]
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "system")]
    UseSystem,
    #[serde(rename = "manual")]
    Manual(ProxyWithRules),
    #[serde(rename = "script")]
    ByScript { script_path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyData {
    #[serde(rename = "proxyMode")]
    pub proxy_mode: ProxyMode,
    #[serde(rename = "proxyWithRules")]
    pub proxy_with_rules: ProxyWithRules,
    pub pac: PacProxy,
}

impl Default for ProxyData {
    fn default() -> Self {
        Self {
            proxy_mode: ProxyMode::Direct,
            proxy_with_rules: ProxyWithRules::default(),
            pac: PacProxy::default(),
        }
    }
}

impl ProxyData {
    /// Default proxy configuration for a fresh install or a missing `proxy.json`.
    ///
    /// Keeps [`ProxyData::default`] aligned with upstream Kotlin (`Direct`), while
    /// new Windows installations follow the current Windows system proxy.
    pub fn install_default() -> Self {
        Self {
            proxy_mode: ProxyMode::UseSystem,
            ..Self::default()
        }
    }

    pub fn to_strategy(&self) -> ProxyStrategy {
        match self.proxy_mode {
            ProxyMode::Direct => ProxyStrategy::Direct,
            ProxyMode::UseSystem => ProxyStrategy::UseSystem,
            ProxyMode::Manual => ProxyStrategy::Manual(self.proxy_with_rules.clone()),
            ProxyMode::Pac => ProxyStrategy::ByScript {
                script_path: self.pac.uri.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_strategy_preserves_exclude_rules() {
        let mut data = ProxyData {
            proxy_mode: ProxyMode::Manual,
            ..Default::default()
        };
        data.proxy_with_rules.rules =
            ProxyRules::from_whitespace_separated("  *.local*   example.com  ");
        assert_eq!(
            data.proxy_with_rules.rules.exclude_url_patterns,
            vec!["*.local*".to_string(), "example.com".to_string()]
        );
        let ProxyStrategy::Manual(manual) = data.to_strategy() else {
            panic!("manual mode must produce a manual strategy");
        };
        assert_eq!(manual.rules, data.proxy_with_rules.rules);
        assert!(manual.rules.is_excluded("http://printer.local/file"));
        assert!(manual.rules.is_excluded("https://EXAMPLE.COM/file"));
        assert!(!manual.rules.is_excluded("https://example.org/file"));
    }

    #[test]
    fn proxy_rules_ignore_blank_patterns_and_round_trip() {
        let rules = ProxyRules::from_whitespace_separated("  \t \n ");
        assert!(rules.exclude_url_patterns.is_empty());
        assert!(!rules.is_excluded("http://anything"));
        assert_eq!(rules.to_whitespace_separated(), "");

        let rules = ProxyRules {
            exclude_url_patterns: vec![
                String::new(),
                "  ".to_string(),
                "localhost:*".to_string(),
            ],
        };
        assert!(!rules.is_excluded("https://example.com/"));
        assert!(rules.is_excluded("http://localhost:8080/"));
        assert_eq!(rules.to_whitespace_separated(), "localhost:*");
    }
}
