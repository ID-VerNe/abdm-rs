//! Windows system proxy settings reader from WinINET registry configuration.

use crate::error::WinResult;
use crate::registry::{self, RegRoot};

/// Standard Windows Internet Settings registry subkey.
pub const INTERNET_SETTINGS_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// Parsed Windows system proxy settings from `Internet Settings`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemProxySettings {
    pub enabled: bool,
    pub proxy_server: Option<String>,
    pub proxy_override: Option<String>,
    pub auto_config_url: Option<String>,
    pub http: Option<String>,
    pub https: Option<String>,
    pub ftp: Option<String>,
    pub socks: Option<String>,
    pub bypass_patterns: Vec<String>,
}

/// Read the current user's Windows system proxy settings.
pub fn read_system_proxy() -> WinResult<SystemProxySettings> {
    read_system_proxy_from_key(INTERNET_SETTINGS_KEY)
}

/// Read system proxy settings from an arbitrary HKCU subkey (allows isolated tests).
pub fn read_system_proxy_from_key(subkey: &str) -> WinResult<SystemProxySettings> {
    let enabled = registry::get_u32(RegRoot::CurrentUser, subkey, "ProxyEnable")?
        .unwrap_or(0)
        != 0;
    let proxy_server = registry::get_string(RegRoot::CurrentUser, subkey, Some("ProxyServer"))?
        .filter(|s| !s.trim().is_empty());
    let proxy_override =
        registry::get_string(RegRoot::CurrentUser, subkey, Some("ProxyOverride"))?
            .filter(|s| !s.trim().is_empty());
    let auto_config_url =
        registry::get_string(RegRoot::CurrentUser, subkey, Some("AutoConfigURL"))?
            .filter(|s| !s.trim().is_empty());

    let mut settings = SystemProxySettings {
        enabled,
        proxy_server: proxy_server.clone(),
        proxy_override: proxy_override.clone(),
        auto_config_url,
        ..Default::default()
    };

    if let Some(raw) = &proxy_server {
        settings.apply_proxy_server(raw);
    }
    if let Some(raw) = &proxy_override {
        settings.bypass_patterns = parse_proxy_override(raw);
    }

    Ok(settings)
}

impl SystemProxySettings {
    /// Parse a `ProxyServer` value in either single-proxy (`host:port`) or
    /// per-protocol (`http=...;https=...;socks=...`) format.
    pub fn apply_proxy_server(&mut self, raw: &str) {
        self.http = None;
        self.https = None;
        self.ftp = None;
        self.socks = None;

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }

        if trimmed.contains('=') {
            for part in trimmed.split(';') {
                let part = part.trim();
                if let Some((proto, addr)) = part.split_once('=') {
                    let addr = addr.trim();
                    if addr.is_empty() {
                        continue;
                    }
                    match proto.trim().to_ascii_lowercase().as_str() {
                        "http" => self.http = Some(normalize_proxy_url(addr, "http")),
                        "https" => self.https = Some(normalize_proxy_url(addr, "http")),
                        "ftp" => self.ftp = Some(normalize_proxy_url(addr, "http")),
                        "socks" | "socks4" | "socks5" => {
                            let scheme = if proto.eq_ignore_ascii_case("socks4") {
                                "socks4"
                            } else {
                                "socks5"
                            };
                            self.socks = Some(normalize_proxy_url(addr, scheme));
                        }
                        _ => {}
                    }
                }
            }
        } else {
            let normalized = normalize_proxy_url(trimmed, "http");
            self.http = Some(normalized.clone());
            self.https = Some(normalized.clone());
            self.ftp = Some(normalized);
        }
    }

    /// Resolve the proxy URL to use for a target URL, returning `None` if
    /// system proxy is disabled, bypassed, or has no matching endpoint.
    pub fn proxy_for_url(&self, url: &str) -> Option<&str> {
        if !self.enabled {
            return None;
        }
        let (scheme, host, port) = parse_scheme_host_port(url)?;
        let effective_port = port
            .map(ToOwned::to_owned)
            .or_else(|| default_port_for_scheme(&scheme).map(ToOwned::to_owned));
        if self.should_bypass_host_and_port(&host, effective_port.as_deref()) {
            return None;
        }
        match scheme.as_str() {
            "https" | "wss" => self
                .https
                .as_deref()
                .or(self.http.as_deref())
                .or(self.socks.as_deref()),
            "http" | "ws" => self.http.as_deref().or(self.socks.as_deref()),
            "ftp" => self.ftp.as_deref().or(self.socks.as_deref()),
            _ => self.http.as_deref().or(self.socks.as_deref()),
        }
    }

    /// Return `true` if `host` matches any entry in `bypass_patterns`.
    pub fn should_bypass_host(&self, host: &str) -> bool {
        let (bare, port) = split_host_port(host);
        self.should_bypass_host_and_port(&bare, port)
    }

    fn should_bypass_host_and_port(&self, host: &str, port: Option<&str>) -> bool {
        let host_lower = host.to_ascii_lowercase();

        for pattern in &self.bypass_patterns {
            let pat = pattern.trim().to_ascii_lowercase();
            if pat.is_empty() {
                continue;
            }
            if pat == "<local>" {
                if is_local_host(&host_lower) {
                    return true;
                }
                continue;
            }

            let (pat_host, pat_port) = split_pattern_host_port(&pat);
            if let Some(expected_port) = pat_port {
                let Some(actual_port) = port else {
                    continue;
                };
                if !wildcard_match(&expected_port, actual_port) {
                    continue;
                }
            }

            let host_matches = if let Some(domain) = pat_host.strip_prefix('.') {
                !domain.is_empty() && (host_lower == domain || host_lower.ends_with(&pat_host))
            } else {
                wildcard_match(&pat_host, &host_lower)
            };
            if host_matches {
                return true;
            }
        }
        false
    }
}

/// Split a bypass pattern into host and optional port while keeping IPv6
/// literals (`[::1]:8080`) and bare IPv6 hosts (`::1`) intact.
fn split_pattern_host_port(pattern: &str) -> (String, Option<String>) {
    if let Some(rest) = pattern.strip_prefix('[') {
        if let Some((v6, after)) = rest.split_once(']') {
            let port = after
                .strip_prefix(':')
                .filter(|p| !p.is_empty())
                .map(ToOwned::to_owned);
            return (v6.to_string(), port);
        }
    }
    if pattern.matches(':').count() == 1 {
        if let Some((host, port)) = pattern.split_once(':') {
            if !port.is_empty() {
                return (host.to_string(), Some(port.to_string()));
            }
        }
    }
    (pattern.to_string(), None)
}

fn default_port_for_scheme(scheme: &str) -> Option<&'static str> {
    match scheme {
        "http" | "ws" => Some("80"),
        "https" | "wss" => Some("443"),
        "ftp" => Some("21"),
        _ => None,
    }
}

/// Split Windows semicolon-separated `ProxyOverride` string into trimmed patterns.
pub fn parse_proxy_override(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn normalize_proxy_url(addr: &str, default_scheme: &str) -> String {
    if addr.contains("://") {
        addr.to_string()
    } else {
        format!("{default_scheme}://{addr}")
    }
}

fn is_local_host(host_lower: &str) -> bool {
    !host_lower.contains('.')
        || host_lower == "localhost"
        || host_lower == "127.0.0.1"
        || host_lower == "::1"
        || host_lower == "[::1]"
}

fn parse_scheme_host_port(url: &str) -> Option<(String, String, Option<&str>)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if host_port.is_empty() {
        return None;
    }
    let (host, port) = split_host_port(host_port);
    Some((scheme, host, port))
}

fn split_host_port(host_port: &str) -> (String, Option<&str>) {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some((v6, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':').filter(|p| !p.is_empty());
            return (v6.to_string(), port);
        }
    }
    if host_port.matches(':').count() == 1 {
        if let Some((h, p)) = host_port.split_once(':') {
            return (h.to_string(), (!p.is_empty()).then_some(p));
        }
    }
    (host_port.to_string(), None)
}

/// Simple `*` / `?` case-insensitive glob matcher (inputs should already be lowercased).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_single_and_per_protocol_proxy() {
        let mut single = SystemProxySettings {
            enabled: true,
            ..Default::default()
        };
        single.apply_proxy_server("127.0.0.1:7890");
        assert_eq!(single.proxy_for_url("http://example.com/a"), Some("http://127.0.0.1:7890"));
        assert_eq!(single.proxy_for_url("https://example.com/a"), Some("http://127.0.0.1:7890"));

        let mut per_proto = SystemProxySettings {
            enabled: true,
            bypass_patterns: parse_proxy_override("<local>;*.internal.corp;192.168.*;exact.host:8080"),
            ..Default::default()
        };
        per_proto.apply_proxy_server("http=127.0.0.1:8080;https=127.0.0.1:8443;socks=127.0.0.1:1080");
        assert_eq!(per_proto.proxy_for_url("http://example.com"), Some("http://127.0.0.1:8080"));
        assert_eq!(per_proto.proxy_for_url("https://example.com"), Some("http://127.0.0.1:8443"));
        assert_eq!(per_proto.proxy_for_url("ftp://example.com/file"), Some("socks5://127.0.0.1:1080"));

        // Bypass checks
        assert_eq!(per_proto.proxy_for_url("http://localhost:3000/test"), None);
        assert_eq!(per_proto.proxy_for_url("http://intranet/page"), None);
        assert_eq!(per_proto.proxy_for_url("http://127.0.0.1:9000/"), None);
        assert_eq!(per_proto.proxy_for_url("http://[::1]:8080/"), None);
        assert_eq!(per_proto.proxy_for_url("https://api.internal.corp/v1"), None);
        assert_eq!(per_proto.proxy_for_url("http://192.168.1.10/status"), None);
        assert_eq!(per_proto.proxy_for_url("http://exact.host:8080/"), None);
        assert_eq!(
            per_proto.proxy_for_url("http://exact.host:9090/"),
            Some("http://127.0.0.1:8080")
        );

        per_proto.enabled = false;
        assert_eq!(per_proto.proxy_for_url("https://example.com"), None);
    }

    #[test]
    fn proxy_override_handles_leading_dots_default_ports_and_ipv6() {
        let settings = SystemProxySettings {
            enabled: true,
            proxy_server: Some("127.0.0.1:7890".to_string()),
            proxy_override: Some(
                ".corp.example;exact.host:443;plain.host:80;[::1]:8080;[2001:db8::1];::2;host:*"
                    .to_string(),
            ),
            http: Some("http://127.0.0.1:7890".to_string()),
            https: Some("http://127.0.0.1:7890".to_string()),
            bypass_patterns: parse_proxy_override(
                ".corp.example;exact.host:443;plain.host:80;[::1]:8080;[2001:db8::1];::2;host:*",
            ),
            ..Default::default()
        };
        let proxy = Some("http://127.0.0.1:7890");

        // Leading dot matches the apex and subdomains, not lookalike suffixes.
        assert_eq!(settings.proxy_for_url("https://corp.example/a"), None);
        assert_eq!(settings.proxy_for_url("https://api.corp.example/a"), None);
        assert_eq!(
            settings.proxy_for_url("https://evilcorp.example/a"),
            proxy
        );

        // Port-specific rules match implicit default ports too.
        assert_eq!(settings.proxy_for_url("https://exact.host/"), None);
        assert_eq!(settings.proxy_for_url("https://exact.host:443/"), None);
        assert_eq!(settings.proxy_for_url("https://exact.host:444/"), proxy);
        assert_eq!(settings.proxy_for_url("http://plain.host/"), None);
        assert_eq!(settings.proxy_for_url("https://plain.host/"), proxy);

        // IPv6 literals and wildcard ports follow the same rules.
        assert_eq!(settings.proxy_for_url("http://[::1]:8080/"), None);
        assert_eq!(settings.proxy_for_url("http://[::1]:9090/"), proxy);
        assert_eq!(settings.proxy_for_url("http://[2001:db8::1]/"), None);
        assert_eq!(settings.proxy_for_url("http://[2001:db8::2]/"), proxy);
        assert_eq!(settings.proxy_for_url("http://[::2]:1234/"), None);
        assert_eq!(settings.proxy_for_url("http://example.com/"), proxy);
        assert_eq!(settings.proxy_for_url("http://host:1234/"), None);
    }

    #[cfg(windows)]
    #[test]
    fn isolated_proxy_registry_read() {
        let subkey = format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = registry::delete_key_tree(RegRoot::CurrentUser, &self.0);
            }
        }
        let _cleanup = Cleanup(subkey.clone());

        registry::set_u32(RegRoot::CurrentUser, &subkey, "ProxyEnable", 1).unwrap();
        registry::set_string(
            RegRoot::CurrentUser,
            &subkey,
            Some("ProxyServer"),
            "http=127.0.0.1:8888;https=127.0.0.1:8889;socks=127.0.0.1:1080",
        )
        .unwrap();
        registry::set_string(
            RegRoot::CurrentUser,
            &subkey,
            Some("ProxyOverride"),
            "*.local;<local>",
        )
        .unwrap();
        registry::set_string(
            RegRoot::CurrentUser,
            &subkey,
            Some("AutoConfigURL"),
            "http://wpad.local/proxy.pac",
        )
        .unwrap();

        let settings = read_system_proxy_from_key(&subkey).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.http.as_deref(), Some("http://127.0.0.1:8888"));
        assert_eq!(settings.https.as_deref(), Some("http://127.0.0.1:8889"));
        assert_eq!(settings.socks.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(
            settings.auto_config_url.as_deref(),
            Some("http://wpad.local/proxy.pac")
        );
        assert!(settings.should_bypass_host("printer.local"));
        assert!(settings.should_bypass_host("intranet"));
        assert!(!settings.should_bypass_host("example.com"));
    }

    #[cfg(windows)]
    #[test]
    fn real_system_proxy_key_reads_without_error() {
        let _ = read_system_proxy().unwrap();
    }
}
