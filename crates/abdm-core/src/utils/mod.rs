pub mod duplicate_filter;
pub mod file_name_extractor;
pub mod on_duplicate_strategy;
pub mod range_header_extractor;
pub mod speed_limiter;
pub mod wildcard;

pub use duplicate_filter::{DuplicateDownloadFilter, DuplicateFilterByPath};
pub use file_name_extractor::{
    decode_rfc5987_percent_encoding, extract_file_name_from_content_disposition,
    extract_file_name_from_url, get_extension, is_valid_windows_filename, numbered_path,
    replace_extension, sanitize_windows_filename, truncate_utf16_units,
};
pub use on_duplicate_strategy::{resolve_duplicate_path, OnDuplicateStrategy};
pub use range_header_extractor::{parse_content_range, ContentRangeValue};
pub use speed_limiter::{SpeedLimiter, ThrottleDecision};
pub use wildcard::wildcard_match;
