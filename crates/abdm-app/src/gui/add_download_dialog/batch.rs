use std::collections::HashSet;

use crate::i18n::Strings;
use abdm_core::validate_http_url;

/// Maximum number of URLs a wildcard range may expand to in a single batch.
pub const MAX_WILDCARD_BATCH_SIZE: usize = 1_000;

/// Extract all valid HTTP(S) URLs contained in free-form clipboard text,
/// preserving order and removing exact duplicates.
pub(super) fn extract_urls_from_text(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    let lower = text.to_ascii_lowercase();
    let mut cursor = 0usize;

    while cursor < lower.len() {
        let slice = &lower[cursor..];
        let next_rel = [slice.find("https://"), slice.find("http://")]
            .into_iter()
            .flatten()
            .min();
        let Some(rel) = next_rel else {
            break;
        };
        let start = cursor + rel;
        let rest = &text[start..];
        let end = rest
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\''
                            | '<'
                            | '>'
                            | ')'
                            | ']'
                            | '}'
                            | '）'
                            | '】'
                            | '」'
                            | '。'
                            | '，'
                            | '；'
                            | '！'
                            | '？'
                    )
            })
            .unwrap_or(rest.len());
        let candidate = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if validate_http_url(candidate).is_ok() && seen.insert(candidate.to_string()) {
            urls.push(candidate.to_string());
        }
        cursor = start + end.max(1);
    }

    urls
}

/// Extract the first HTTP(S) URL contained in free-form clipboard text.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn clipboard_url_from_text(text: &str) -> Option<String> {
    extract_urls_from_text(text).into_iter().next()
}

/// Result of parsing a UTF-8 text file containing one URL per line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UrlListImportResult {
    pub urls: Vec<String>,
    pub skipped_invalid: usize,
    pub skipped_duplicates: usize,
}

/// Parse a line-delimited URL list (e.g. from a `.txt` file).
/// Blank lines are ignored; non-empty lines that are not valid HTTP(S) URLs are
/// counted in `skipped_invalid`; duplicate valid URLs are deduplicated in order.
pub(super) fn parse_url_list_text(text: &str) -> UrlListImportResult {
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    let mut skipped_invalid = 0usize;
    let mut skipped_duplicates = 0usize;

    for (idx, raw_line) in text.lines().enumerate() {
        let line = if idx == 0 {
            raw_line.trim_start_matches('\u{feff}').trim()
        } else {
            raw_line.trim()
        };
        if line.is_empty() {
            continue;
        }
        if validate_http_url(line).is_ok() {
            if seen.insert(line.to_string()) {
                urls.push(line.to_string());
            } else {
                skipped_duplicates += 1;
            }
        } else {
            skipped_invalid += 1;
        }
    }

    UrlListImportResult {
        urls,
        skipped_invalid,
        skipped_duplicates,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WildcardRangeKind {
    Numeric,
    Alphabetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WildcardPadding {
    Auto,
    None,
    Fixed(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WildcardSpec {
    pub pattern: String,
    pub kind: WildcardRangeKind,
    pub start: String,
    pub end: String,
    pub padding: WildcardPadding,
}

impl Default for WildcardSpec {
    fn default() -> Self {
        Self {
            pattern: String::new(),
            kind: WildcardRangeKind::Numeric,
            start: "01".to_string(),
            end: "10".to_string(),
            padding: WildcardPadding::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WildcardError {
    PatternEmpty,
    MissingWildcard,
    InvalidStart,
    InvalidEnd,
    ReversedRange,
    CaseMismatch,
    LimitExceeded { count: usize, max: usize },
    InvalidResultUrl,
}

impl WildcardError {
    pub fn message(&self, s: &Strings) -> String {
        match self {
            Self::PatternEmpty => s.add_dialog.err_wildcard_pattern_empty.to_string(),
            Self::MissingWildcard => s.add_dialog.err_wildcard_missing_token.to_string(),
            Self::InvalidStart => s.add_dialog.err_wildcard_invalid_start.to_string(),
            Self::InvalidEnd => s.add_dialog.err_wildcard_invalid_end.to_string(),
            Self::ReversedRange => s.add_dialog.err_wildcard_reversed_range.to_string(),
            Self::CaseMismatch => s.add_dialog.err_wildcard_case_mismatch.to_string(),
            Self::LimitExceeded { count, max } => s.fmt_wildcard_limit_exceeded(*count, *max),
            Self::InvalidResultUrl => s.add_dialog.err_wildcard_invalid_url.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WildcardPreview {
    pub count: usize,
    pub sample_urls: Vec<String>,
    pub truncated: bool,
}

enum ResolvedRange {
    Numeric {
        start: u64,
        end: u64,
        pad_width: usize,
    },
    Alphabetic {
        start: u8,
        end: u8,
    },
}

impl ResolvedRange {
    fn count(&self) -> usize {
        match *self {
            Self::Numeric { start, end, .. } => {
                usize::try_from(end.saturating_sub(start).saturating_add(1)).unwrap_or(usize::MAX)
            }
            Self::Alphabetic { start, end } => usize::from(end - start) + 1,
        }
    }

    fn format_index(&self, offset: usize) -> String {
        match *self {
            Self::Numeric {
                start, pad_width, ..
            } => {
                let value = start + offset as u64;
                if pad_width > 0 {
                    format!("{value:0pad_width$}")
                } else {
                    value.to_string()
                }
            }
            Self::Alphabetic { start, .. } => {
                let ch = (start + offset as u8) as char;
                ch.to_string()
            }
        }
    }
}

fn resolve_wildcard_range(spec: &WildcardSpec) -> Result<(&str, ResolvedRange), WildcardError> {
    let pattern = spec.pattern.trim();
    if pattern.is_empty() {
        return Err(WildcardError::PatternEmpty);
    }
    if !pattern.contains('*') {
        return Err(WildcardError::MissingWildcard);
    }

    let range = match spec.kind {
        WildcardRangeKind::Numeric => {
            let start_s = spec.start.trim();
            let end_s = spec.end.trim();
            if start_s.is_empty() || !start_s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(WildcardError::InvalidStart);
            }
            if end_s.is_empty() || !end_s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(WildcardError::InvalidEnd);
            }
            let start = start_s
                .parse::<u64>()
                .map_err(|_| WildcardError::InvalidStart)?;
            let end = end_s
                .parse::<u64>()
                .map_err(|_| WildcardError::InvalidEnd)?;
            if start > end {
                return Err(WildcardError::ReversedRange);
            }
            let pad_width = match spec.padding {
                WildcardPadding::Auto => {
                    let has_leading_zero = (start_s.len() > 1 && start_s.starts_with('0'))
                        || (end_s.len() > 1 && end_s.starts_with('0'));
                    if has_leading_zero {
                        start_s.len().max(end_s.len())
                    } else {
                        0
                    }
                }
                WildcardPadding::None => 0,
                WildcardPadding::Fixed(w) => w.clamp(1, 16),
            };
            ResolvedRange::Numeric {
                start,
                end,
                pad_width,
            }
        }
        WildcardRangeKind::Alphabetic => {
            let start_s = spec.start.trim();
            let end_s = spec.end.trim();
            let start_ch = single_ascii_letter(start_s).ok_or(WildcardError::InvalidStart)?;
            let end_ch = single_ascii_letter(end_s).ok_or(WildcardError::InvalidEnd)?;
            if start_ch.is_ascii_lowercase() != end_ch.is_ascii_lowercase() {
                return Err(WildcardError::CaseMismatch);
            }
            if start_ch > end_ch {
                return Err(WildcardError::ReversedRange);
            }
            ResolvedRange::Alphabetic {
                start: start_ch as u8,
                end: end_ch as u8,
            }
        }
    };

    let count = range.count();
    if count > MAX_WILDCARD_BATCH_SIZE {
        return Err(WildcardError::LimitExceeded {
            count,
            max: MAX_WILDCARD_BATCH_SIZE,
        });
    }

    let first_url = pattern.replace('*', &range.format_index(0));
    validate_http_url(&first_url).map_err(|_| WildcardError::InvalidResultUrl)?;
    if count > 1 {
        let last_url = pattern.replace('*', &range.format_index(count - 1));
        validate_http_url(&last_url).map_err(|_| WildcardError::InvalidResultUrl)?;
    }

    Ok((pattern, range))
}

fn single_ascii_letter(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && ch.is_ascii_alphabetic() {
        Some(ch)
    } else {
        None
    }
}

/// Expand a validated wildcard specification into concrete HTTP(S) URLs.
pub(super) fn expand_wildcard(spec: &WildcardSpec) -> Result<Vec<String>, WildcardError> {
    let (pattern, range) = resolve_wildcard_range(spec)?;
    let count = range.count();
    let mut urls = Vec::with_capacity(count);
    for i in 0..count {
        let token = range.format_index(i);
        let url = pattern.replace('*', &token);
        validate_http_url(&url).map_err(|_| WildcardError::InvalidResultUrl)?;
        urls.push(url);
    }
    Ok(urls)
}

/// Compute a lightweight preview (exact count + up to 5 sample URLs) without
/// allocating the full list until the user confirms.
pub(super) fn preview_wildcard(spec: &WildcardSpec) -> Result<WildcardPreview, WildcardError> {
    let (pattern, range) = resolve_wildcard_range(spec)?;
    let count = range.count();
    let mut sample_urls = Vec::new();
    let truncated = count > 5;
    if truncated {
        for i in 0..4 {
            sample_urls.push(pattern.replace('*', &range.format_index(i)));
        }
        sample_urls.push(pattern.replace('*', &range.format_index(count - 1)));
    } else {
        for i in 0..count {
            sample_urls.push(pattern.replace('*', &range.format_index(i)));
        }
    }
    Ok(WildcardPreview {
        count,
        sample_urls,
        truncated,
    })
}
