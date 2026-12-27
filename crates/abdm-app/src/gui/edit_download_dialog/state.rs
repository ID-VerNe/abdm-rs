use std::collections::HashMap;

use abdm_core::{
    extract_url_host, normalize_checksum_input, validate_http_url, DownloadCredentials, DownloadId,
    DownloadItem, HlsDownloadCredentials, HttpDownloadCredentials, PerHostSettingsItem,
};
use abdm_engine::is_hls_content_type;
use tokio::sync::mpsc;

use super::super::add_download_dialog::ProbeResult;
use super::super::per_host_rules_dialog::bytes_per_sec_to_kbps;
use super::non_empty_trimmed;
use crate::backend::AddDownloadPrefill;
use crate::cli::parse_header_arg;
use crate::i18n::Strings;
use crate::view_model::format_bytes;

fn is_hls_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains(".m3u8")
}

fn prefill_is_hls(prefill: &AddDownloadPrefill) -> bool {
    prefill.is_hls || is_hls_url(&prefill.url)
}

fn format_headers_text(headers: &HashMap<String, String>) -> String {
    let mut pairs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    pairs.sort_by(|a, b| {
        a.0.to_ascii_lowercase()
            .cmp(&b.0.to_ascii_lowercase())
            .then_with(|| a.0.cmp(b.0))
    });
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_headers_text(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = parse_header_arg(trimmed) {
            map.insert(k, v);
        }
    }
    map
}

pub(in crate::gui) struct EditDialogState {
    pub id: DownloadId,
    pub name: String,
    pub is_hls: bool,
    pub url: String,
    pub download_page: String,
    pub user_agent: String,
    pub username: String,
    pub password: String,
    pub show_password: bool,
    pub threads_text: String,
    pub speed_limit_kbps: u64,
    pub headers_text: String,
    pub file_checksum: String,
    pub capture_from_browser: bool,
    pub capture_notice: Option<String>,
    pub captured_protocol_mismatch: bool,
    pub submitted_once: bool,
    pub probing: bool,
    pub probe_result: Option<(bool, String)>,
    pub probe_rx: Option<mpsc::UnboundedReceiver<ProbeResult>>,
    pub probed_is_hls: Option<bool>,
    last_url: String,
}

impl EditDialogState {
    pub fn from_item(item: &DownloadItem) -> Self {
        let headers_text = item.headers().map(format_headers_text).unwrap_or_default();
        let url = item.link().to_string();
        Self {
            id: item.id(),
            name: item.name().to_string(),
            is_hls: matches!(item, DownloadItem::Hls(_)),
            last_url: url.clone(),
            url,
            download_page: item.download_page().unwrap_or_default().to_string(),
            user_agent: item.user_agent().unwrap_or_default().to_string(),
            username: item.username().unwrap_or_default().to_string(),
            password: item.password().unwrap_or_default().to_string(),
            show_password: false,
            threads_text: item
                .preferred_connection_count()
                .filter(|&c| c > 0)
                .map(|c| c.to_string())
                .unwrap_or_default(),
            speed_limit_kbps: bytes_per_sec_to_kbps(item.speed_limit()),
            headers_text,
            file_checksum: item.file_checksum().unwrap_or_default().to_string(),
            capture_from_browser: false,
            capture_notice: None,
            captured_protocol_mismatch: false,
            submitted_once: false,
            probing: false,
            probe_result: None,
            probe_rx: None,
            probed_is_hls: None,
        }
    }

    pub fn needs_fast_repaint(&self) -> bool {
        self.probing
    }

    pub fn on_url_changed(&mut self) {
        if self.url != self.last_url {
            self.last_url = self.url.clone();
            self.probe_result = None;
            self.probed_is_hls = None;
            self.captured_protocol_mismatch = false;
        }
    }

    pub fn validate(&self, s: &Strings) -> Vec<&'static str> {
        let mut errs = Vec::new();
        let url = self.url.trim();
        if url.is_empty() {
            errs.push(s.edit_dialog.err_url_empty);
        } else if validate_http_url(url).is_err() {
            errs.push(s.edit_dialog.err_url_invalid);
        } else if !self.is_hls
            && (is_hls_url(url)
                || self.probed_is_hls == Some(true)
                || self.captured_protocol_mismatch)
        {
            errs.push(s.edit_dialog.err_protocol_mismatch_http);
        } else if self.is_hls
            && (self.probed_is_hls == Some(false) || self.captured_protocol_mismatch)
        {
            errs.push(s.edit_dialog.err_protocol_mismatch_hls);
        }

        let trimmed_page = self.download_page.trim();
        if !trimmed_page.is_empty()
            && (trimmed_page.chars().any(char::is_control)
                || validate_http_url(trimmed_page).is_err())
            && !errs.contains(&s.edit_dialog.err_url_invalid)
        {
            errs.push(s.edit_dialog.err_url_invalid);
        }

        let trimmed_threads = self.threads_text.trim();
        if !trimmed_threads.is_empty() {
            match trimmed_threads.parse::<u32>() {
                Ok(1..=32) => {}
                _ => errs.push(s.edit_dialog.err_threads_invalid),
            }
        }

        for line in self.headers_text.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && parse_header_arg(trimmed).is_none() {
                errs.push(s.edit_dialog.err_header_invalid);
                break;
            }
        }
        if normalize_checksum_input(&self.file_checksum).is_err() {
            errs.push(s.edit_dialog.err_checksum_invalid);
        }
        errs
    }

    pub fn normalized_file_checksum(&self) -> Option<String> {
        normalize_checksum_input(&self.file_checksum).ok().flatten()
    }

    pub fn parsed_threads(&self) -> Option<u32> {
        let trimmed = self.threads_text.trim();
        if trimmed.is_empty() {
            None
        } else {
            trimmed
                .parse::<u32>()
                .ok()
                .filter(|&n| (1..=32).contains(&n))
        }
    }

    pub fn speed_limit_bytes(&self) -> u64 {
        self.speed_limit_kbps.saturating_mul(1024)
    }

    pub fn to_per_host_rule(&self) -> Option<PerHostSettingsItem> {
        let host = extract_url_host(self.url.trim())?;
        let headers = self.parsed_headers();
        let user_agent = non_empty_trimmed(&self.user_agent).or_else(|| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                .map(|(_, v)| v.clone())
        });
        Some(PerHostSettingsItem {
            host,
            username: non_empty_trimmed(&self.username),
            password: non_empty_trimmed(&self.password),
            user_agent,
            thread_count: self.parsed_threads(),
            speed_limit: (self.speed_limit_kbps > 0).then(|| self.speed_limit_bytes()),
        })
    }

    pub fn parsed_headers(&self) -> HashMap<String, String> {
        parse_headers_text(&self.headers_text)
    }

    pub fn to_credentials(&self) -> DownloadCredentials {
        let headers = self.parsed_headers();
        let user_agent = non_empty_trimmed(&self.user_agent).or_else(|| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                .map(|(_, v)| v.clone())
        });
        let headers_opt = (!headers.is_empty()).then_some(headers);
        let username = non_empty_trimmed(&self.username);
        let password = non_empty_trimmed(&self.password);
        let download_page = non_empty_trimmed(&self.download_page)
            .filter(|p| !p.chars().any(char::is_control) && validate_http_url(p).is_ok());
        let link = self.url.trim().to_string();

        if self.is_hls {
            DownloadCredentials::Hls(HlsDownloadCredentials {
                link,
                headers: headers_opt,
                username,
                password,
                download_page,
                user_agent,
            })
        } else {
            DownloadCredentials::Http(HttpDownloadCredentials {
                link,
                headers: headers_opt,
                username,
                password,
                download_page,
                user_agent,
            })
        }
    }

    /// Applies the first protocol-matching prefill from a browser capture event.
    /// Returns `Err` with a localized protocol mismatch message if none match.
    pub fn apply_browser_prefills(
        &mut self,
        prefills: &[AddDownloadPrefill],
        s: &Strings,
    ) -> Result<(), &'static str> {
        let Some(first) = prefills.first() else {
            return Ok(());
        };
        if let Some(matching) = prefills.iter().find(|p| prefill_is_hls(p) == self.is_hls) {
            self.apply_browser_prefill(matching, s)
        } else {
            self.apply_browser_prefill(first, s)
        }
    }

    pub fn apply_browser_prefill(
        &mut self,
        prefill: &AddDownloadPrefill,
        s: &Strings,
    ) -> Result<(), &'static str> {
        if prefill_is_hls(prefill) != self.is_hls {
            self.captured_protocol_mismatch = true;
            self.capture_notice = None;
            return Err(if self.is_hls {
                s.edit_dialog.err_protocol_mismatch_hls
            } else {
                s.edit_dialog.err_protocol_mismatch_http
            });
        }

        self.url = prefill.url.clone();
        self.last_url = prefill.url.clone();
        let valid_page = prefill
            .download_page
            .as_deref()
            .and_then(non_empty_trimmed)
            .filter(|p| !p.chars().any(char::is_control) && validate_http_url(p).is_ok());
        let has_valid_page = valid_page.is_some();
        if let Some(page) = valid_page {
            self.download_page = page;
        }

        let mut remaining_headers = HashMap::new();
        let mut captured_ua: Option<String> = None;
        for (k, v) in &prefill.headers {
            if k.eq_ignore_ascii_case("user-agent") {
                captured_ua = Some(v.clone());
            } else {
                remaining_headers.insert(k.clone(), v.clone());
            }
        }
        if let Some(ua) = captured_ua {
            self.user_agent = ua;
        }
        self.headers_text = format_headers_text(&remaining_headers);

        self.captured_protocol_mismatch = false;
        self.probed_is_hls = None;
        self.probe_result = None;
        self.capture_from_browser = false;
        self.capture_notice = Some(s.fmt_edit_captured_note(prefill.headers.len(), has_valid_page));
        Ok(())
    }

    pub(super) fn poll_probe(&mut self, s: &Strings) {
        let Some(rx) = &mut self.probe_rx else {
            return;
        };
        if let Ok(res) = rx.try_recv() {
            self.probing = false;
            self.probe_rx = None;
            match res {
                ProbeResult::Ok(info) => {
                    if let Some(mime) = info.mime_type.as_deref() {
                        if is_hls_content_type(mime) {
                            self.probed_is_hls = Some(true);
                        }
                    }
                    let size_str = info
                        .total_length
                        .or(info.content_length)
                        .filter(|&n| n > 0)
                        .map(|n| format_bytes(n as u64))
                        .unwrap_or_else(|| s.common.unknown.to_string());
                    self.probe_result =
                        Some((true, s.fmt_probe_result(&size_str, info.resume_support)));
                }
                ProbeResult::Err(err) => {
                    self.probe_result = Some((false, s.fmt_probe_failed(&err)));
                }
            }
        }
    }
}
