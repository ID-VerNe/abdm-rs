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
    Manual(ProxyConfig),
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
    pub fn to_strategy(&self) -> ProxyStrategy {
        match self.proxy_mode {
            ProxyMode::Direct => ProxyStrategy::Direct,
            ProxyMode::UseSystem => ProxyStrategy::UseSystem,
            ProxyMode::Manual => ProxyStrategy::Manual(self.proxy_with_rules.proxy.clone()),
            ProxyMode::Pac => ProxyStrategy::ByScript {
                script_path: self.pac.uri.clone(),
            },
        }
    }
}
