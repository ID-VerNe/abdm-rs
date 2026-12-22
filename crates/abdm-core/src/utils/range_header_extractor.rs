/// Parsed HTTP `Content-Range` header value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRangeValue {
    /// Inclusive byte range `(start, end)`, or `None` for `*`.
    pub range: Option<(i64, i64)>,
    /// Total resource length in bytes, or `None` for `*`.
    pub full_size: Option<i64>,
}

impl ContentRangeValue {
    pub fn start(&self) -> Option<i64> {
        self.range.map(|(s, _)| s)
    }

    pub fn end(&self) -> Option<i64> {
        self.range.map(|(_, e)| e)
    }

    pub fn range_length(&self) -> Option<i64> {
        self.range.map(|(s, e)| (e - s) + 1)
    }
}

/// Parses an HTTP `Content-Range` header value such as:
/// - `bytes 0-99/1000`
/// - `bytes 0-99/*`
/// - `bytes */1000`
/// - `0-99/1000` (some servers omit the `bytes ` prefix)
pub fn parse_content_range(value: &str) -> Option<ContentRangeValue> {
    let trimmed = value.trim();
    let without_unit = if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("bytes ") {
        trimmed[6..].trim()
    } else {
        trimmed
    };
    if without_unit.is_empty() {
        return None;
    }

    let (range_str, size_str) = without_unit.split_once('/')?;
    let range_str = range_str.trim();
    let size_str = size_str.trim();

    let range = if range_str == "*" {
        None
    } else {
        let (start_s, end_s) = range_str.split_once('-')?;
        let start = start_s.trim().parse::<i64>().ok()?;
        let end = end_s.trim().parse::<i64>().ok()?;
        if start < 0 || end < start {
            return None;
        }
        Some((start, end))
    };

    let full_size = if size_str == "*" {
        None
    } else {
        let sz = size_str.parse::<i64>().ok()?;
        if sz < 0 {
            return None;
        }
        Some(sz)
    };

    Some(ContentRangeValue { range, full_size })
}
