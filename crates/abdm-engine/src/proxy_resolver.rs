//! Shared proxy resolution, validation, and PAC evaluation cache.
//!
//! `abdm-core` owns the persisted [`abdm_core::ProxyData`] model; this module turns the
//! active [`ProxyStrategy`] into a concrete proxy route for a target URL.

use std::collections::HashMap;

use abdm_core::ProxyStrategy;
use parking_lot::RwLock;
use reqwest::Proxy;
use url::Url;

use crate::error::{EngineError, EngineResult};

#[derive(Debug, Clone)]
pub struct ResolvedProxy {
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResolvedProxyRoute {
    pub cache_key: String,
    pub proxy: ResolvedProxy,
}

type ProxyResolution = Option<ResolvedProxyRoute>;

/// Caches PAC evaluation results per script + target URL until the HTTP config changes.
///
/// Windows system proxy settings (registry values and manual proxy fields) are
/// re-read on every resolution so new downloads follow live system changes.
#[derive(Default)]
pub struct ProxyResolver {
    cache: RwLock<HashMap<String, ProxyResolution>>,
}

impl ProxyResolver {
    pub fn validate(strategy: &ProxyStrategy) -> EngineResult<()> {
        match strategy {
            ProxyStrategy::Manual(manual) => {
                Proxy::all(manual.proxy.to_url_string())?;
            }
            ProxyStrategy::ByScript { script_path } => {
                if normalize_pac_url(script_path).is_none() {
                    return Err(EngineError::Other(
                        "invalid PAC script URL: expected an http:// or https:// URL without credentials"
                            .to_string(),
                    ));
                }
            }
            ProxyStrategy::Direct | ProxyStrategy::UseSystem => {}
        }
        Ok(())
    }

    pub fn resolve(
        &self,
        strategy: &ProxyStrategy,
        target_url: &str,
    ) -> Option<ResolvedProxyRoute> {
        match strategy {
            ProxyStrategy::UseSystem => {
                resolve_system_proxy_with_pac(target_url, |pac_url, url| {
                    self.resolve_pac_cached(pac_url, url)
                })
            }
            ProxyStrategy::ByScript { script_path } => {
                self.resolve_script_proxy(script_path, target_url)
            }
            ProxyStrategy::Direct | ProxyStrategy::Manual(_) => {
                resolve_proxy_for_url(strategy, target_url)
            }
        }
    }

    fn resolve_script_proxy(
        &self,
        script_path: &str,
        target_url: &str,
    ) -> Option<ResolvedProxyRoute> {
        let Some(pac_url) = normalize_pac_url(script_path) else {
            tracing::warn!("Ignoring invalid PAC script URL; connecting directly");
            return None;
        };
        match self.resolve_pac_cached(&pac_url, target_url) {
            Ok(route) => route,
            Err(err) => {
                tracing::warn!("PAC script evaluation failed ({err}); connecting directly");
                None
            }
        }
    }

    fn resolve_pac_cached(
        &self,
        pac_url: &str,
        target_url: &str,
    ) -> abdm_win::WinResult<Option<ResolvedProxyRoute>> {
        self.resolve_pac_cached_with(pac_url, target_url, || {
            evaluate_pac_proxy(pac_url, target_url)
        })
    }

    fn resolve_pac_cached_with<F>(
        &self,
        pac_url: &str,
        target_url: &str,
        evaluate: F,
    ) -> abdm_win::WinResult<Option<ResolvedProxyRoute>>
    where
        F: FnOnce() -> abdm_win::WinResult<Option<ResolvedProxyRoute>>,
    {
        let key = pac_cache_key(pac_url, target_url);
        if let Some(cached) = self.cache.read().get(&key).cloned() {
            return Ok(cached);
        }
        let entry = evaluate()?;
        self.cache.write().insert(key, entry.clone());
        Ok(entry)
    }

    pub fn clear(&self) {
        self.cache.write().clear();
    }

    #[cfg(test)]
    pub(crate) fn cache_len(&self) -> usize {
        self.cache.read().len()
    }
}

fn pac_cache_key(pac_url: &str, target_url: &str) -> String {
    let normalized = normalize_pac_url(pac_url).unwrap_or_else(|| pac_url.trim().to_string());
    format!("pac|{normalized}|{target_url}")
}

#[cfg(test)]
fn resolution_cache_key(strategy: &ProxyStrategy, target_url: &str) -> Option<String> {
    match strategy {
        ProxyStrategy::ByScript { script_path } => {
            normalize_pac_url(script_path).map(|pac_url| pac_cache_key(&pac_url, target_url))
        }
        ProxyStrategy::Direct | ProxyStrategy::UseSystem | ProxyStrategy::Manual(_) => None,
    }
}

fn normalize_pac_url(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.to_string())
}

fn resolved_proxy_from_url(raw: &str) -> Option<ResolvedProxyRoute> {
    let normalized = normalize_proxy_url(raw)?;
    Some(ResolvedProxyRoute {
        cache_key: normalized.clone(),
        proxy: ResolvedProxy {
            url: normalized,
            username: None,
            password: None,
        },
    })
}

fn evaluate_pac_proxy(
    pac_url: &str,
    target_url: &str,
) -> abdm_win::WinResult<Option<ResolvedProxyRoute>> {
    Ok(
        match abdm_win::proxy::resolve_pac_proxy_for_url(target_url, pac_url)? {
            Some(raw) => {
                let route = resolved_proxy_from_url(&raw);
                if route.is_none() {
                    tracing::warn!("PAC script returned an invalid proxy URL; connecting directly");
                }
                route
            }
            None => None,
        },
    )
}

fn resolve_system_proxy_with_pac<F>(target_url: &str, resolve_pac: F) -> Option<ResolvedProxyRoute>
where
    F: Fn(&str, &str) -> abdm_win::WinResult<Option<ResolvedProxyRoute>>,
{
    // Always re-read the live Windows registry settings; never cache the
    // system proxy result itself. Only PAC evaluation results may be cached.
    let sys = match abdm_win::proxy::read_system_proxy() {
        Ok(sys) => sys,
        Err(err) => {
            tracing::warn!(
                "Failed to read Windows system proxy settings ({err}); connecting directly"
            );
            return None;
        }
    };
    if let Some(auto_config) = sys.auto_config_url.as_deref() {
        match resolve_pac(auto_config, target_url) {
            Ok(route) => return route,
            Err(err) => tracing::warn!(
                "Windows system PAC evaluation failed ({err}); falling back to manual system proxy settings"
            ),
        }
    }
    sys.proxy_for_url(target_url)
        .and_then(resolved_proxy_from_url)
}

pub fn resolve_proxy_for_url(
    strategy: &ProxyStrategy,
    target_url: &str,
) -> Option<ResolvedProxyRoute> {
    match strategy {
        ProxyStrategy::Direct => None,
        ProxyStrategy::Manual(manual) => {
            if manual.rules.is_excluded(target_url) {
                return None;
            }
            let cfg = &manual.proxy;
            let url = cfg.to_url_string();
            let key = format!(
                "{}|{}|{}",
                url,
                cfg.username.as_deref().unwrap_or(""),
                cfg.password.as_deref().unwrap_or("")
            );
            Some(ResolvedProxyRoute {
                cache_key: key,
                proxy: ResolvedProxy {
                    url,
                    username: cfg.username.clone(),
                    password: cfg.password.clone(),
                },
            })
        }
        ProxyStrategy::UseSystem => resolve_system_proxy_with_pac(target_url, evaluate_pac_proxy),
        ProxyStrategy::ByScript { script_path } => {
            let Some(pac_url) = normalize_pac_url(script_path) else {
                tracing::warn!("Ignoring invalid PAC script URL; connecting directly");
                return None;
            };
            match evaluate_pac_proxy(&pac_url, target_url) {
                Ok(route) => route,
                Err(err) => {
                    tracing::warn!("PAC script evaluation failed ({err}); connecting directly");
                    None
                }
            }
        }
    }
}

/// Applies a resolved proxy route (or explicit direct mode) to a reqwest builder.
///
/// `None` calls `.no_proxy()` so direct mode ignores system/env proxy variables.
/// Manual HTTP and SOCKS routes attach basic credentials when a username is set.
pub fn apply_proxy(
    builder: reqwest::ClientBuilder,
    proxy: Option<&ResolvedProxy>,
) -> EngineResult<reqwest::ClientBuilder> {
    match proxy {
        None => Ok(builder.no_proxy()),
        Some(p) => {
            let mut req_proxy = Proxy::all(&p.url)?;
            // reqwest forwards these credentials for both HTTP basic proxy auth
            // and SOCKS5 username/password authentication.
            if let Some(u) = p.username.as_deref().filter(|u| !u.is_empty()) {
                req_proxy = req_proxy.basic_auth(u, p.password.as_deref().unwrap_or(""));
            }
            Ok(builder.proxy(req_proxy))
        }
    }
}

/// Applies proxy settings for a single target URL using a fresh resolution.
pub fn apply_proxy_for_url(
    builder: reqwest::ClientBuilder,
    strategy: &ProxyStrategy,
    target_url: &str,
) -> EngineResult<reqwest::ClientBuilder> {
    let route = resolve_proxy_for_url(strategy, target_url);
    apply_proxy(builder, route.as_ref().map(|r| &r.proxy))
}

fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        Url::parse(trimmed).ok().map(|u| u.to_string())
    } else {
        let candidate = format!("http://{trimmed}");
        Url::parse(&candidate).ok().map(|u| u.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::{ProxyConfig, ProxyWithRules};
    use std::cell::Cell;

    #[test]
    fn validates_manual_proxy_and_pac_urls() {
        assert!(ProxyResolver::validate(&ProxyStrategy::Direct).is_ok());
        assert!(ProxyResolver::validate(&ProxyStrategy::UseSystem).is_ok());
        assert!(
            ProxyResolver::validate(&ProxyStrategy::Manual(ProxyWithRules {
                proxy: ProxyConfig {
                    host: "127.0.0.1".to_string(),
                    port: 8080,
                    ..Default::default()
                },
                ..Default::default()
            }))
            .is_ok()
        );
        assert!(
            ProxyResolver::validate(&ProxyStrategy::Manual(ProxyWithRules {
                proxy: ProxyConfig {
                    host: "bad host".to_string(),
                    port: 8080,
                    ..Default::default()
                },
                ..Default::default()
            }))
            .is_err()
        );
        assert!(ProxyResolver::validate(&ProxyStrategy::ByScript {
            script_path: "not-a-url".to_string(),
        })
        .is_err());
        assert!(ProxyResolver::validate(&ProxyStrategy::ByScript {
            script_path: "ftp://example.com/proxy.pac".to_string(),
        })
        .is_err());
        assert!(ProxyResolver::validate(&ProxyStrategy::ByScript {
            script_path: "http://user:pass@example.com/proxy.pac".to_string(),
        })
        .is_err());
        assert!(ProxyResolver::validate(&ProxyStrategy::ByScript {
            script_path: "http://localhost/proxy.pac".to_string(),
        })
        .is_ok());
    }

    #[test]
    fn cache_keys_and_clear_cover_pac_only_and_never_system() {
        assert_eq!(
            resolution_cache_key(
                &ProxyStrategy::ByScript {
                    script_path: " http://localhost/proxy.pac ".to_string()
                },
                "https://example.com/file"
            ),
            Some("pac|http://localhost/proxy.pac|https://example.com/file".to_string())
        );
        assert!(resolution_cache_key(
            &ProxyStrategy::ByScript {
                script_path: "not-a-url".to_string()
            },
            "https://example.com/file"
        )
        .is_none());
        assert!(
            resolution_cache_key(&ProxyStrategy::UseSystem, "https://example.com/file").is_none()
        );
        assert!(resolution_cache_key(&ProxyStrategy::Direct, "https://example.com/file").is_none());

        let resolver = ProxyResolver::default();
        resolver.cache.write().insert("stale".to_string(), None);
        assert_eq!(resolver.cache_len(), 1);
        resolver.clear();
        assert_eq!(resolver.cache_len(), 0);

        // Invalid PAC URLs are rejected without attempting WinHTTP evaluation.
        assert!(resolve_proxy_for_url(
            &ProxyStrategy::ByScript {
                script_path: "not-a-url".to_string(),
            },
            "https://example.com/file"
        )
        .is_none());
    }

    #[test]
    fn pac_cache_reuses_script_url_results_until_cleared() {
        let resolver = ProxyResolver::default();
        let calls = Cell::new(0);
        let evaluate = || {
            calls.set(calls.get() + 1);
            Ok(Some(ResolvedProxyRoute {
                cache_key: "http://127.0.0.1:7890".to_string(),
                proxy: ResolvedProxy {
                    url: "http://127.0.0.1:7890".to_string(),
                    username: None,
                    password: None,
                },
            }))
        };
        let target = "https://example.com/file";
        let pac = "http://localhost/proxy.pac";

        let first = resolver
            .resolve_pac_cached_with(pac, target, evaluate)
            .unwrap();
        assert!(first.is_some());
        assert_eq!(calls.get(), 1);
        assert_eq!(resolver.cache_len(), 1);

        let cached = resolver
            .resolve_pac_cached_with(pac, target, || {
                panic!("cached PAC result must not be re-evaluated")
            })
            .unwrap();
        assert!(cached.is_some());
        assert_eq!(calls.get(), 1);

        // A different target URL has its own PAC evaluation entry.
        let other_target = "https://other.example/file";
        resolver
            .resolve_pac_cached_with(pac, other_target, || {
                calls.set(calls.get() + 1);
                Ok(None)
            })
            .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(resolver.cache_len(), 2);

        resolver.clear();
        assert_eq!(resolver.cache_len(), 0);
        resolver
            .resolve_pac_cached_with(pac, target, || {
                calls.set(calls.get() + 1);
                Ok(None)
            })
            .unwrap();
        assert_eq!(calls.get(), 3);
        assert_eq!(resolver.cache_len(), 1);
    }
}
