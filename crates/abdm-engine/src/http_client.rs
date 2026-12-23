//! HTTP client builder, proxy resolution, response metadata, and probe helper.
//!
//! Mirrors Kotlin `HttpDownloaderClient.kt`, `OkHttpHttpDownloaderClient.kt`,
//! `HttpResponseInfo.kt`, and `UserAgent.kt`.

use crate::error::{EngineError, EngineResult};
use abdm_core::{
    extract_file_name_from_content_disposition, extract_file_name_from_url, parse_content_range,
    replace_extension, ContentRangeValue, ProxyConfig, ProxyStrategy,
};
use base64::Engine as _;
use parking_lot::RwLock;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, AUTHORIZATION, RANGE, USER_AGENT};
use reqwest::{Client, Method, Proxy, Response};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// Default User-Agent matching Kotlin `UserAgent.DEFAULT_USER_AGENT`.
pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// Credentials accepted by [`HttpDownloaderClient`].
#[derive(Debug, Clone, Default)]
pub struct RequestCredentials {
    pub link: String,
    pub headers: Option<HashMap<String, String>>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub download_page: Option<String>,
    pub user_agent: Option<String>,
}

impl RequestCredentials {
    pub fn new(link: impl Into<String>) -> Self {
        Self {
            link: link.into(),
            ..Default::default()
        }
    }

    pub fn from_http_creds(c: &abdm_core::HttpDownloadCredentials) -> Self {
        Self {
            link: c.link.clone(),
            headers: c.headers.clone(),
            username: c.username.clone(),
            password: c.password.clone(),
            download_page: c.download_page.clone(),
            user_agent: c.user_agent.clone(),
        }
    }

    pub fn from_hls_creds(c: &abdm_core::HlsDownloadCredentials) -> Self {
        Self {
            link: c.link.clone(),
            headers: c.headers.clone(),
            username: c.username.clone(),
            password: c.password.clone(),
            download_page: c.download_page.clone(),
            user_agent: c.user_agent.clone(),
        }
    }

    pub fn from_download_item(item: &abdm_core::DownloadItem) -> Self {
        Self {
            link: item.link().to_string(),
            headers: item.headers().cloned(),
            username: item.username().map(ToString::to_string),
            password: item.password().map(ToString::to_string),
            download_page: item.download_page().map(ToString::to_string),
            user_agent: item.user_agent().map(ToString::to_string),
        }
    }
}

/// Configuration for building [`HttpDownloaderClient`].
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub user_agent: Option<String>,
    pub proxy_strategy: ProxyStrategy,
    pub enable_cookies: bool,
    pub max_redirects: usize,
    pub danger_accept_invalid_certs: bool,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(30),
            read_timeout: Duration::from_secs(60),
            user_agent: None,
            proxy_strategy: ProxyStrategy::Direct,
            enable_cookies: true,
            max_redirects: 10,
            danger_accept_invalid_certs: false,
        }
    }
}

/// Rich metadata extracted from an HTTP response.
#[derive(Debug, Clone)]
pub struct HttpResponseInfo {
    pub status_code: u16,
    pub message: String,
    /// Final URL after any redirects.
    pub final_url: String,
    pub response_headers: HashMap<String, String>,
    pub content_length: Option<i64>,
    pub content_range: Option<ContentRangeValue>,
    /// Total file size in bytes (derived from `Content-Range` when partial, else `Content-Length`).
    pub total_length: Option<i64>,
    pub is_partial: bool,
    /// Whether the server demonstrably supports byte-range resume requests.
    pub resume_support: bool,
    pub is_web_page: bool,
    pub mime_type: Option<String>,
    pub file_name: Option<String>,
    pub last_modified: Option<String>,
    pub etag: Option<String>,
    pub requires_auth: bool,
    pub require_basic_auth: bool,
}

impl HttpResponseInfo {
    pub fn is_successful(&self) -> bool {
        (200..300).contains(&self.status_code)
    }

    pub fn expect_success(&self) -> EngineResult<&Self> {
        if self.is_successful() {
            Ok(self)
        } else {
            Err(EngineError::HttpStatus {
                status_code: self.status_code,
                message: self.message.clone(),
            })
        }
    }

    pub fn from_response(resp: &Response) -> Self {
        let status = resp.status();
        let status_code = status.as_u16();
        let message = status
            .canonical_reason()
            .unwrap_or("Unknown")
            .to_string();
        let final_url = resp.url().to_string();

        let mut response_headers = HashMap::new();
        for (name, val) in resp.headers() {
            if let Ok(s) = val.to_str() {
                response_headers.insert(name.as_str().to_ascii_lowercase(), s.to_string());
            } else {
                // Keep lossy UTF-8 for servers emitting raw non-ASCII Content-Disposition
                response_headers.insert(
                    name.as_str().to_ascii_lowercase(),
                    String::from_utf8_lossy(val.as_bytes()).into_owned(),
                );
            }
        }

        let content_length = response_headers
            .get("content-length")
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&v| v >= 0);

        let content_range = response_headers
            .get("content-range")
            .and_then(|v| parse_content_range(v));

        let is_partial = status_code == 206;

        let total_length = if is_partial {
            content_range
                .and_then(|cr| cr.full_size)
                .or(content_length)
        } else {
            content_length
        };

        let accept_ranges_bytes = response_headers
            .get("accept-ranges")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("bytes"));

        let resume_support = (is_partial && content_range.and_then(|cr| cr.full_size).is_some())
            || (status_code == 200 && accept_ranges_bytes && content_length.is_some());

        let mime_type = response_headers
            .get("content-type")
            .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty());

        let is_web_page = response_headers
            .get("content-type")
            .is_some_and(|v| v.to_ascii_lowercase().contains("text/html"));

        let raw_name = response_headers
            .get("content-disposition")
            .and_then(|v| extract_file_name_from_content_disposition(v))
            .or_else(|| extract_file_name_from_url(&final_url));

        let file_name = raw_name
            .map(|n| {
                if is_web_page {
                    replace_extension(&n, "html", true)
                } else {
                    n
                }
            })
            .filter(|n| !n.is_empty());

        let last_modified = response_headers.get("last-modified").cloned();
        let etag = response_headers.get("etag").cloned();

        let requires_auth = status_code == 401;
        let require_basic_auth = requires_auth
            && response_headers
                .get("www-authenticate")
                .is_some_and(|v| v.to_ascii_lowercase().contains("basic"));

        Self {
            status_code,
            message,
            final_url,
            response_headers,
            content_length,
            content_range,
            total_length,
            is_partial,
            resume_support,
            is_web_page,
            mime_type,
            file_name,
            last_modified,
            etag,
            requires_auth,
            require_basic_auth,
        }
    }
}

type ProxyResolution = Option<(String, ResolvedProxy)>;

/// Reusable async HTTP client supporting proxies, custom headers, cookies, redirects, and range probes.
#[derive(Clone)]
pub struct HttpDownloaderClient {
    config: Arc<RwLock<HttpClientConfig>>,
    direct_client: Arc<RwLock<Client>>,
    proxy_cache: Arc<RwLock<HashMap<String, Client>>>,
    resolution_cache: Arc<RwLock<HashMap<String, ProxyResolution>>>,
}

impl HttpDownloaderClient {
    pub fn new(config: HttpClientConfig) -> EngineResult<Self> {
        let direct_client = build_reqwest_client(&config, None)?;
        Ok(Self {
            config: Arc::new(RwLock::new(config)),
            direct_client: Arc::new(RwLock::new(direct_client)),
            proxy_cache: Arc::new(RwLock::new(HashMap::new())),
            resolution_cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    pub fn default_client() -> EngineResult<Self> {
        Self::new(HttpClientConfig::default())
    }

    pub fn config(&self) -> HttpClientConfig {
        self.config.read().clone()
    }

    /// Validate a config without touching the live client state.
    ///
    /// Proxy URLs are parsed eagerly so a malformed manual proxy is reported
    /// while applying settings instead of failing later on the first download.
    pub fn validate_config(config: &HttpClientConfig) -> EngineResult<()> {
        validate_proxy_strategy(&config.proxy_strategy)?;
        let _ = build_reqwest_client(config, None)?;
        Ok(())
    }

    /// Update client configuration (e.g. proxy or user agent or timeout).
    pub fn update_config(&self, config: HttpClientConfig) -> EngineResult<()> {
        validate_proxy_strategy(&config.proxy_strategy)?;
        let new_direct = build_reqwest_client(&config, None)?;
        *self.config.write() = config;
        *self.direct_client.write() = new_direct;
        self.proxy_cache.write().clear();
        self.resolution_cache.write().clear();
        Ok(())
    }

    /// Select the `reqwest::Client` appropriate for `target_url` based on the configured proxy strategy.
    fn client_for_url(&self, target_url: &str) -> EngineResult<Client> {
        let config = self.config.read().clone();
        let resolved_proxy = match resolution_cache_key(&config.proxy_strategy, target_url) {
            Some(key) => {
                let cached = self.resolution_cache.read().get(&key).cloned();
                match cached {
                    Some(entry) => entry,
                    None => {
                        let entry = resolve_proxy_for_url(&config.proxy_strategy, target_url);
                        self.resolution_cache.write().insert(key, entry.clone());
                        entry
                    }
                }
            }
            None => resolve_proxy_for_url(&config.proxy_strategy, target_url),
        };
        let Some((cache_key, proxy_spec)) = resolved_proxy else {
            return Ok(self.direct_client.read().clone());
        };

        if let Some(existing) = self.proxy_cache.read().get(&cache_key) {
            return Ok(existing.clone());
        }

        let built = build_reqwest_client(&config, Some(&proxy_spec))?;
        self.proxy_cache.write().insert(cache_key, built.clone());
        Ok(built)
    }

    /// Build headers matching Kotlin `OkHttpHttpDownloaderClient.newCall`.
    fn build_headers(
        &self,
        creds: &RequestCredentials,
        range: Option<(i64, Option<i64>)>,
    ) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let default_ua = self
            .config
            .read()
            .user_agent
            .clone()
            .unwrap_or_else(|| DEFAULT_USER_AGENT.to_string());

        let ua_value = creds
            .user_agent
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&default_ua);
        if let Ok(v) = HeaderValue::from_str(ua_value) {
            headers.insert(USER_AGENT, v);
        }

        if let Some(custom) = &creds.headers {
            for (k, v) in custom {
                // Skip Host so redirects compute the correct destination Host header.
                if k.eq_ignore_ascii_case("host") {
                    continue;
                }
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    headers.insert(name, val);
                }
            }
        }

        // Disable transparent compression so Content-Length and byte ranges match raw bytes.
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

        if let (Some(u), Some(p)) = (&creds.username, &creds.password) {
            if !u.is_empty() && !p.is_empty() {
                let encoded =
                    base64::engine::general_purpose::STANDARD.encode(format!("{u}:{p}"));
                if let Ok(v) = HeaderValue::from_str(&format!("Basic {encoded}")) {
                    headers.insert(AUTHORIZATION, v);
                }
            }
        }

        if let Some(ua) = &creds.user_agent {
            if !ua.is_empty() {
                if let Ok(v) = HeaderValue::from_str(ua) {
                    headers.insert(USER_AGENT, v);
                }
            }
        }

        if let Some((start, end)) = range {
            let range_str = match end {
                Some(e) => format!("bytes={start}-{e}"),
                None => format!("bytes={start}-"),
            };
            if let Ok(v) = HeaderValue::from_str(&range_str) {
                headers.insert(RANGE, v);
            }
        }

        headers
    }

    /// Perform an HTTP request returning `(Response, HttpResponseInfo)`.
    pub async fn send(
        &self,
        method: Method,
        creds: &RequestCredentials,
        range: Option<(i64, Option<i64>)>,
    ) -> EngineResult<(Response, HttpResponseInfo)> {
        let client = self.client_for_url(&creds.link)?;
        let headers = self.build_headers(creds, range);
        let resp = client.request(method, &creds.link).headers(headers).send().await?;
        let info = HttpResponseInfo::from_response(&resp);
        Ok((resp, info))
    }

    /// Open a GET stream (optionally ranged) and return `(Response, HttpResponseInfo)`.
    pub async fn connect(
        &self,
        creds: &RequestCredentials,
        start: Option<i64>,
        end: Option<i64>,
    ) -> EngineResult<(Response, HttpResponseInfo)> {
        let range = start.map(|s| (s, end));
        self.send(Method::GET, creds, range).await
    }

    /// Perform a HEAD request returning response metadata.
    pub async fn head(
        &self,
        creds: &RequestCredentials,
        range: Option<(i64, Option<i64>)>,
    ) -> EngineResult<HttpResponseInfo> {
        let (_resp, info) = self.send(Method::HEAD, creds, range).await?;
        Ok(info)
    }

    /// Probe a URL to determine content length, resume support, ETag, Last-Modified,
    /// filename (`Content-Disposition` / final redirected URL), and MIME type.
    ///
    /// Strategy:
    /// 1. Try `GET` with `Range: bytes=0-0` first? Wait — try `HEAD` first to avoid
    ///    unnecessary body transfer on large/non-range servers, then:
    ///    - If `HEAD` returns 2xx with `accept-ranges: bytes` and `content-length`, trust it.
    ///    - If `HEAD` returns 2xx with `accept-ranges: none`, trust non-resumable metadata.
    ///    - If `HEAD` returns 2xx without `accept-ranges`, confirm range support with
    ///      `GET Range: bytes=0-0` (falling back to HEAD metadata if that fails).
    ///    - If `HEAD` fails (405/403/501/network error), try `GET Range: bytes=0-0`,
    ///      and if that returns 416 (e.g. 0-byte file) or fails, try plain `GET`.
    pub async fn probe(&self, creds: &RequestCredentials) -> EngineResult<HttpResponseInfo> {
        // Attempt HEAD first.
        if let Ok(head_info) = self.head(creds, None).await {
            if head_info.is_successful() {
                let accept_ranges = head_info
                    .response_headers
                    .get("accept-ranges")
                    .map(|s| s.trim().to_ascii_lowercase());

                match accept_ranges.as_deref() {
                    Some("bytes") if head_info.content_length.is_some() => {
                        return Ok(head_info);
                    }
                    Some("none") => {
                        return Ok(head_info);
                    }
                    _ => {
                        // Server did not explicitly declare Accept-Ranges; verify with a 1-byte Range GET.
                        if head_info.content_length == Some(0) {
                            return Ok(head_info);
                        }
                        if let Ok((resp, mut range_info)) =
                            self.connect(creds, Some(0), Some(0)).await
                        {
                            drop(resp);
                            if range_info.is_partial || range_info.is_successful() {
                                if range_info.file_name.is_none() {
                                    range_info.file_name = head_info.file_name.clone();
                                }
                                if range_info.etag.is_none() {
                                    range_info.etag = head_info.etag.clone();
                                }
                                if range_info.last_modified.is_none() {
                                    range_info.last_modified = head_info.last_modified.clone();
                                }
                                if range_info.mime_type.is_none() {
                                    range_info.mime_type = head_info.mime_type.clone();
                                }
                                if range_info.total_length.is_none() {
                                    range_info.total_length = head_info.total_length;
                                }
                                return Ok(range_info);
                            }
                        }
                        return Ok(head_info);
                    }
                }
            }
            // Non-405/501/403 HTTP error from HEAD (e.g. 404): return directly unless method rejected.
            if !matches!(head_info.status_code, 400 | 403 | 405 | 501) {
                return Ok(head_info);
            }
        }

        // HEAD failed or unsupported: try GET with Range: bytes=0-0.
        if let Ok((resp, range_info)) = self.connect(creds, Some(0), Some(0)).await {
            drop(resp);
            if range_info.is_successful() {
                return Ok(range_info);
            }
            // 416 Range Not Satisfiable on bytes=0-0 often indicates a 0-byte resource.
            if range_info.status_code == 416 {
                if let Some(cr) = range_info.content_range {
                    if cr.full_size == Some(0) {
                        let mut empty = range_info;
                        empty.status_code = 200;
                        empty.message = "OK".to_string();
                        empty.total_length = Some(0);
                        empty.content_length = Some(0);
                        empty.resume_support = false;
                        return Ok(empty);
                    }
                }
            }
        }

        // Final fallback: plain GET (body dropped immediately after headers).
        let (resp, info) = self.connect(creds, None, None).await?;
        drop(resp);
        Ok(info)
    }

    /// Check HTTP status and map to `EngineResult`, mirroring `expectSuccess()`.
    pub async fn probe_expect_success(
        &self,
        creds: &RequestCredentials,
    ) -> EngineResult<HttpResponseInfo> {
        let info = self.probe(creds).await?;
        info.expect_success()?;
        Ok(info)
    }
}

#[derive(Debug, Clone)]
struct ResolvedProxy {
    url: String,
    username: Option<String>,
    password: Option<String>,
}

fn validate_proxy_strategy(strategy: &ProxyStrategy) -> EngineResult<()> {
    match strategy {
        ProxyStrategy::Manual(manual) => {
            Proxy::all(manual.proxy.to_url_string())?;
        }
        ProxyStrategy::ByScript { script_path } => {
            if normalize_pac_url(script_path).is_none() {
                return Err(EngineError::Other(
                    "invalid PAC script URL: expected an http:// or https:// URL".to_string(),
                ));
            }
        }
        ProxyStrategy::Direct | ProxyStrategy::UseSystem => {}
    }
    Ok(())
}

fn resolution_cache_key(strategy: &ProxyStrategy, target_url: &str) -> Option<String> {
    match strategy {
        ProxyStrategy::UseSystem => Some(format!("system|{target_url}")),
        ProxyStrategy::ByScript { script_path } => {
            Some(format!("pac|{}|{target_url}", script_path.trim()))
        }
        ProxyStrategy::Direct | ProxyStrategy::Manual(_) => None,
    }
}

fn normalize_pac_url(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(parsed.to_string())
}

fn resolved_proxy_from_url(raw: &str) -> Option<(String, ResolvedProxy)> {
    let normalized = normalize_proxy_url(raw)?;
    Some((
        normalized.clone(),
        ResolvedProxy {
            url: normalized,
            username: None,
            password: None,
        },
    ))
}

fn resolve_proxy_for_url(
    strategy: &ProxyStrategy,
    target_url: &str,
) -> Option<(String, ResolvedProxy)> {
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
            Some((
                key,
                ResolvedProxy {
                    url,
                    username: cfg.username.clone(),
                    password: cfg.password.clone(),
                },
            ))
        }
        ProxyStrategy::UseSystem => {
            let sys = abdm_win::proxy::read_system_proxy().ok()?;
            if let Some(auto_config) = sys.auto_config_url.as_deref() {
                match abdm_win::proxy::resolve_pac_proxy_for_url(target_url, auto_config) {
                    Ok(Some(raw)) => return resolved_proxy_from_url(&raw),
                    Ok(None) => return None,
                    Err(err) => tracing::warn!(
                        "Windows system PAC evaluation failed ({err}); falling back to manual system proxy settings"
                    ),
                }
            }
            sys.proxy_for_url(target_url)
                .and_then(resolved_proxy_from_url)
        }
        ProxyStrategy::ByScript { script_path } => {
            let Some(pac_url) = normalize_pac_url(script_path) else {
                tracing::warn!("Ignoring invalid PAC script URL; connecting directly");
                return None;
            };
            match abdm_win::proxy::resolve_pac_proxy_for_url(target_url, &pac_url) {
                Ok(Some(raw)) => resolved_proxy_from_url(&raw),
                Ok(None) => None,
                Err(err) => {
                    tracing::warn!("PAC script evaluation failed ({err}); connecting directly");
                    None
                }
            }
        }
    }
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

fn build_reqwest_client(
    config: &HttpClientConfig,
    proxy: Option<&ResolvedProxy>,
) -> EngineResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(config.connect_timeout)
        .read_timeout(config.read_timeout)
        .redirect(reqwest::redirect::Policy::limited(config.max_redirects))
        .cookie_store(config.enable_cookies)
        .danger_accept_invalid_certs(config.danger_accept_invalid_certs)
        .no_gzip()
        .no_deflate()
        .no_brotli();

    match proxy {
        None => {
            builder = builder.no_proxy();
        }
        Some(p) => {
            let mut req_proxy = Proxy::all(&p.url)?;
            // reqwest forwards these credentials for both HTTP basic proxy auth
            // and SOCKS5 username/password authentication.
            if let Some(u) = p.username.as_deref().filter(|u| !u.is_empty()) {
                req_proxy = req_proxy.basic_auth(u, p.password.as_deref().unwrap_or(""));
            }
            builder = builder.proxy(req_proxy);
        }
    }

    Ok(builder.build()?)
}

/// Helper to build a [`ProxyConfig`] URL check without exposing internals.
#[allow(dead_code)]
pub fn proxy_config_to_url(cfg: &ProxyConfig) -> String {
    cfg.to_url_string()
}

/// Parse an HTTP `Last-Modified` header into Unix epoch milliseconds.
pub fn parse_last_modified_ms(header: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc2822(header.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use abdm_core::{ProxyRules, ProxyType, ProxyWithRules};
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    fn manual_config(host: &str, port: u16) -> HttpClientConfig {
        HttpClientConfig {
            proxy_strategy: ProxyStrategy::Manual(ProxyWithRules {
                proxy: ProxyConfig {
                    proxy_type: ProxyType::Http,
                    host: host.to_string(),
                    port,
                    username: None,
                    password: None,
                },
                rules: ProxyRules::default(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn validate_config_rejects_malformed_manual_proxy_without_touching_live_state() {
        let client = HttpDownloaderClient::new(HttpClientConfig::default()).unwrap();
        let before = client.config().proxy_strategy;

        let bad = manual_config("", 8080);
        assert!(HttpDownloaderClient::validate_config(&bad).is_err());
        assert!(client.update_config(bad).is_err());
        assert_eq!(client.config().proxy_strategy, before);

        let good = manual_config("127.0.0.1", 8080);
        assert!(HttpDownloaderClient::validate_config(&good).is_ok());
        assert!(client.update_config(good).is_ok());
    }

    #[test]
    fn pac_strategy_validation_and_resolution_cache_are_wired() {
        assert!(validate_proxy_strategy(&ProxyStrategy::ByScript {
            script_path: "not-a-url".to_string(),
        })
        .is_err());
        let cfg = HttpClientConfig {
            proxy_strategy: ProxyStrategy::ByScript {
                script_path: " http://localhost/proxy.pac ".to_string(),
            },
            ..Default::default()
        };
        assert!(HttpDownloaderClient::validate_config(&cfg).is_ok());
        assert_eq!(
            resolution_cache_key(&cfg.proxy_strategy, "https://example.com/file"),
            Some("pac|http://localhost/proxy.pac|https://example.com/file".to_string())
        );
        assert_eq!(
            resolution_cache_key(&ProxyStrategy::UseSystem, "https://example.com/file"),
            Some("system|https://example.com/file".to_string())
        );
        assert!(resolution_cache_key(&ProxyStrategy::Direct, "https://example.com/file").is_none());

        let client = HttpDownloaderClient::new(cfg).unwrap();
        client
            .resolution_cache
            .write()
            .insert("stale".to_string(), None);
        client.update_config(HttpClientConfig::default()).unwrap();
        assert!(client.resolution_cache.read().is_empty());
    }

    #[test]
    fn manual_rules_bypass_matching_urls_and_keep_proxy_for_others() {
        let strategy = ProxyStrategy::Manual(ProxyWithRules {
            proxy: ProxyConfig {
                proxy_type: ProxyType::Http,
                host: "127.0.0.1".to_string(),
                port: 8080,
                username: Some("alice".to_string()),
                password: Some("secret".to_string()),
            },
            rules: ProxyRules {
                exclude_url_patterns: vec!["*.local*".to_string(), "example.com".to_string()],
            },
        });

        assert!(resolve_proxy_for_url(&strategy, "http://printer.local/file").is_none());
        assert!(resolve_proxy_for_url(&strategy, "https://EXAMPLE.COM/file").is_none());
        let (key, resolved) = resolve_proxy_for_url(&strategy, "https://other.test/file").unwrap();
        assert_eq!(key, "http://127.0.0.1:8080|alice|secret");
        assert_eq!(resolved.url, "http://127.0.0.1:8080");
        assert_eq!(resolved.username.as_deref(), Some("alice"));
        assert_eq!(resolved.password.as_deref(), Some("secret"));
    }

    #[test]
    fn manual_socks_credentials_are_forwarded_to_reqwest_proxy() {
        let strategy = ProxyStrategy::Manual(ProxyWithRules {
            proxy: ProxyConfig {
                proxy_type: ProxyType::Socks,
                host: "127.0.0.1".to_string(),
                port: 1080,
                username: Some("alice".to_string()),
                password: Some("secret".to_string()),
            },
            rules: ProxyRules::default(),
        });
        let config = HttpClientConfig {
            proxy_strategy: strategy,
            ..Default::default()
        };
        assert!(HttpDownloaderClient::validate_config(&config).is_ok());
        let client = HttpDownloaderClient::new(config).unwrap();
        let (_, resolved) =
            resolve_proxy_for_url(&client.config().proxy_strategy, "https://example.test/")
                .unwrap();
        assert_eq!(resolved.url, "socks5h://127.0.0.1:1080");
        assert_eq!(resolved.username.as_deref(), Some("alice"));
    }

    async fn spawn_one_shot_http_server(
        body: &'static str,
        seen: Arc<std::sync::Mutex<Vec<String>>>,
    ) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (addr, handle)
    }

    async fn spawn_pac_server(body: String) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (addr, handle)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn by_script_pac_selects_proxy_for_non_direct_urls() {
        let proxy_seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (proxy_addr, proxy_task) =
            spawn_one_shot_http_server("via-pac", proxy_seen.clone()).await;
        let pac_body = format!(
            "function FindProxyForURL(url, host) {{ return \"PROXY 127.0.0.1:{}\"; }}",
            proxy_addr.port()
        );
        let (pac_addr, pac_task) = spawn_pac_server(pac_body).await;
        let strategy = ProxyStrategy::ByScript {
            script_path: format!("http://127.0.0.1:{}/proxy.pac", pac_addr.port()),
        };
        let client = HttpDownloaderClient::new(HttpClientConfig {
            proxy_strategy: strategy,
            enable_cookies: false,
            ..Default::default()
        })
        .unwrap();

        let (resp, _) = client
            .connect(
                &RequestCredentials::new("http://pac-target.test/file.bin"),
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(resp.text().await.unwrap(), "via-pac");
        let requests = proxy_seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("GET http://pac-target.test/file.bin HTTP/1.1"));

        pac_task.abort();
        proxy_task.abort();
    }

    #[tokio::test]
    async fn manual_proxy_exclusions_bypass_proxy_and_auth_header_is_sent() {
        let target_seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (target_addr, target_task) =
            spawn_one_shot_http_server("direct-body", target_seen.clone()).await;
        let proxy_seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (proxy_addr, proxy_task) =
            spawn_one_shot_http_server("proxy-body", proxy_seen.clone()).await;

        let strategy = ProxyStrategy::Manual(ProxyWithRules {
            proxy: ProxyConfig {
                proxy_type: ProxyType::Http,
                host: "127.0.0.1".to_string(),
                port: proxy_addr.port(),
                username: Some("alice".to_string()),
                password: Some("secret".to_string()),
            },
            rules: ProxyRules {
                exclude_url_patterns: vec![format!("127.0.0.1:{}", target_addr.port())],
            },
        });
        let client = HttpDownloaderClient::new(HttpClientConfig {
            proxy_strategy: strategy,
            enable_cookies: false,
            ..Default::default()
        })
        .unwrap();

        let direct_url = format!("http://127.0.0.1:{}/excluded.bin", target_addr.port());
        let (resp, _) = client
            .connect(&RequestCredentials::new(direct_url), None, None)
            .await
            .unwrap();
        assert_eq!(resp.text().await.unwrap(), "direct-body");
        assert!(
            proxy_seen.lock().unwrap().is_empty(),
            "excluded URL must not hit the proxy"
        );
        assert_eq!(target_seen.lock().unwrap().len(), 1);

        let (resp, _) = client
            .connect(&RequestCredentials::new("http://example.test/file.bin"), None, None)
            .await
            .unwrap();
        assert_eq!(resp.text().await.unwrap(), "proxy-body");
        let requests = proxy_seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("GET http://example.test/file.bin HTTP/1.1"));
        let expected = base64::engine::general_purpose::STANDARD.encode("alice:secret");
        assert!(
            requests[0].contains(&format!("Basic {expected}"))
                || requests[0]
                    .to_ascii_lowercase()
                    .contains(&format!("basic {}", expected.to_ascii_lowercase())),
            "proxy request missing expected Basic auth header: {}",
            requests[0]
        );

        target_task.abort();
        proxy_task.abort();
    }
}
