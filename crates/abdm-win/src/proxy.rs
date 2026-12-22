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
        if self.should_bypass_host_and_port(&host, port) {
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
        let host_with_port = port.map(|p| format!("{host_lower}:{p}"));

        for pattern in &self.bypass_patterns {
            let pat = pattern.to_ascii_lowercase();
            if pat == "<local>" {
                if is_local_host(&host_lower) {
                    return true;
                }
                continue;
            }
            if pat.contains(':') && !pat.starts_with('[') {
                if let Some(ref hp) = host_with_port {
                    if wildcard_match(&pat, hp) {
                        return true;
                    }
                }
            } else if wildcard_match(&pat, &host_lower) {
                return true;
            }
        }
        false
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
