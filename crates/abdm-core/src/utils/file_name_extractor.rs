use crate::error::{CoreError, Result};
use base64::Engine;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use url::Url;

static UTF8_FILENAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)filename\*=(?:UTF-8|utf-8)''(?P<fileName>[^;\s]+)(?:;\s*|$)"#)
        .expect("valid UTF-8 Content-Disposition regex")
});

static ASCII_FILENAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)filename=(?:"(?P<quoted>(?:[^"\\]|\\.)*)"|'(?P<squoted>(?:[^'\\]|\\.)*)'|(?P<unquoted>[^;\s]+))"#)
        .expect("valid ASCII Content-Disposition regex")
});

static MIME_WORD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)=\?(?P<charset>[^?]+)\?(?P<encoding>[BQ])\?(?P<text>[^?]+)\?="#)
        .expect("valid RFC 2047 regex")
});

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Decodes percent-encoding per RFC 5987 (does NOT convert `+` to space).
pub fn decode_rfc5987_percent_encoding(encoded: &str) -> Result<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(CoreError::Encoding(format!(
                    "Incomplete percent-encoding at position {i} in '{encoded}'"
                )));
            }
            let hi = hex_val(bytes[i + 1]).ok_or_else(|| {
                CoreError::Encoding(format!("Invalid hex digit at position {}", i + 1))
            })?;
            let lo = hex_val(bytes[i + 2]).ok_or_else(|| {
                CoreError::Encoding(format!("Invalid hex digit at position {}", i + 2))
            })?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|e| CoreError::Encoding(format!("Invalid UTF-8 in percent-decoded string: {e}")))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodes RFC 2047 MIME encoded-words (`=?UTF-8?B?...?=` / `=?UTF-8?Q?...?=`).
fn decode_mime_words(input: &str) -> String {
    MIME_WORD_RE
        .replace_all(input, |caps: &regex::Captures| {
            let charset = caps["charset"].to_ascii_lowercase();
            let encoding = caps["encoding"].to_ascii_uppercase();
            let text = &caps["text"];
            let raw_bytes = match encoding.as_str() {
                "B" => base64::engine::general_purpose::STANDARD
                    .decode(text)
                    .ok(),
                "Q" => Some(decode_quoted_printable_q(text)),
                _ => None,
            };
            let Some(bytes) = raw_bytes else {
                return caps[0].to_string();
            };
            match charset.as_str() {
                "utf-8" | "utf8" | "us-ascii" | "ascii" => {
                    String::from_utf8(bytes).unwrap_or_else(|_| caps[0].to_string())
                }
                "iso-8859-1" | "latin1" => bytes.into_iter().map(|b| b as char).collect(),
                _ => String::from_utf8(bytes).unwrap_or_else(|_| caps[0].to_string()),
            }
        })
        .into_owned()
}

fn decode_quoted_printable_q(encoded: &str) -> Vec<u8> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'=' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'=');
                    i += 1;
                }
            }
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// Extracts a filename from an HTTP `Content-Disposition` header value.
/// Prefers RFC 5987 `filename*=UTF-8''...`, then falls back to `filename=...` (with RFC 2047 support).
pub fn extract_file_name_from_content_disposition(header_value: &str) -> Option<String> {
    if let Some(caps) = UTF8_FILENAME_RE.captures(header_value) {
        let raw = caps["fileName"].trim_matches('"').trim_matches('\'');
        if let Ok(decoded) = decode_rfc5987_percent_encoding(raw) {
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    if let Some(caps) = ASCII_FILENAME_RE.captures(header_value) {
        let raw = caps
            .name("quoted")
            .or_else(|| caps.name("squoted"))
            .or_else(|| caps.name("unquoted"))
            .map(|m| m.as_str())?;
        let unescaped = raw.replace(r#"\""#, "\"").replace(r"\\", "\\");
        let final_name = decode_mime_words(&unescaped);
        if !final_name.is_empty() {
            return Some(final_name);
        }
    }
    None
}

/// Extracts a candidate filename from the final path segment of an HTTP/HTTPS URL.
pub fn extract_file_name_from_url(url_str: &str) -> Option<String> {
    let url = Url::parse(url_str).ok()?;
    let segment = url.path_segments()?.next_back()?;
    if segment.is_empty() || segment == "/" {
        return None;
    }
    let decoded = decode_rfc5987_percent_encoding(segment).unwrap_or_else(|_| segment.to_string());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Sanitizes an arbitrary filename so it is safe on Windows NTFS/FAT filesystems.
///
/// - Strips directory traversal path components (`/` or `\`), keeping the basename.
/// - Replaces `<>:"/\|?*`, ASCII/C1 control characters (`0x00..=0x1F`, `0x7F`, `0x80..=0x9F`),
///   and Unicode bidi control characters (`U+200E`, `U+200F`, `U+202A..=U+202E`, `U+2066..=U+2069`) with `_`.
/// - Trims leading/trailing whitespace and trailing dots.
/// - Prefixes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
/// - Truncates long names to 255 UTF-16 code units while preserving the extension.
/// - Falls back to `"download"` if nothing usable remains.
pub fn sanitize_windows_filename(name: &str) -> String {
    // Strip any path prefix before sanitizing individual chars.
    let basename = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name);

    let mut sanitized: String = basename
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) <= 0x1F || (c as u32) == 0x7F || (0x80..=0x9F).contains(&(c as u32)) => {
                '_'
            }
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '_',
            c => c,
        })
        .collect();

    sanitized = sanitized.trim().trim_end_matches(['.', ' ']).to_string();

    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        return "download".to_string();
    }

    // Handle reserved Windows device names (e.g. `CON`, `nul.txt`, `COM1.tar.gz`).
    let stem = sanitized
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
        sanitized.insert(0, '_');
    }

    // Enforce 255-character limit (UTF-16 units for NTFS).
    const MAX_LEN: usize = 255;
    if sanitized.encode_utf16().count() > MAX_LEN {
        if let Some((base, ext)) = sanitized.rsplit_once('.') {
            let ext_with_dot = format!(".{ext}");
            let ext_units = ext_with_dot.encode_utf16().count();
            if ext_units < MAX_LEN {
                let budget = MAX_LEN - ext_units;
                let truncated_base = truncate_utf16_units(base, budget);
                sanitized = format!("{truncated_base}{ext_with_dot}");
            } else {
                sanitized = truncate_utf16_units(&sanitized, MAX_LEN);
            }
        } else {
            sanitized = truncate_utf16_units(&sanitized, MAX_LEN);
        }
        sanitized = sanitized.trim_end_matches(['.', ' ']).to_string();
        if sanitized.is_empty() {
            return "download".to_string();
        }
    }

    sanitized
}

/// Truncates `s` to at most `max_units` UTF-16 code units without splitting Unicode scalar values.
pub fn truncate_utf16_units(s: &str, max_units: usize) -> String {
    let mut units = 0usize;
    let mut out = String::new();
    for ch in s.chars() {
        let ch_units = ch.len_utf16();
        if units + ch_units > max_units {
            break;
        }
        units += ch_units;
        out.push(ch);
    }
    out
}

/// Checks whether a filename is already valid on Windows without modification.
pub fn is_valid_windows_filename(name: &str) -> bool {
    !name.is_empty() && sanitize_windows_filename(name) == name
}

/// Returns the extension without leading dot, if present and non-empty.
pub fn get_extension(filename: &str) -> Option<&str> {
    let (_, ext) = filename.rsplit_once('.')?;
    if ext.is_empty() {
        None
    } else {
        Some(ext)
    }
}

/// Replaces (or appends) the extension of `filename`.
pub fn replace_extension(filename: &str, new_ext: &str, append_if_not_exists: bool) -> String {
    let clean_ext = new_ext.trim_start_matches('.');
    match get_extension(filename) {
        None => {
            if append_if_not_exists {
                format!("{filename}.{clean_ext}")
            } else {
                filename.to_string()
            }
        }
        Some(ext) => {
            let without_ext = &filename[..filename.len() - ext.len()];
            format!("{without_ext}{clean_ext}")
        }
    }
}

/// Returns `path` if it doesn't exist, otherwise `<stem>_1.<ext>`, `<stem>_2.<ext>`, etc.
pub fn numbered_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());

    let mut counter = 1u64;
    loop {
        let candidate_name = match ext {
            Some(e) => format!("{stem}_{counter}.{e}"),
            None => format!("{stem}_{counter}"),
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}
