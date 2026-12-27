pub mod category;
pub mod checksum;
pub mod download_item;
pub mod error;
pub mod part;
pub mod path_vars;
pub mod per_host_settings;
pub mod proxy;
pub mod queue;
pub mod settings;
pub mod storage;
pub mod utils;

pub use category::{
    auto_categorize, default_categories, rebase_category_paths, rebase_legacy_category_paths,
    rebase_path_from_prefix, Category,
};
pub use checksum::{
    compare_checksum_expected, compute_file_checksum, normalize_checksum_input, ChecksumAlgorithm,
    ChecksumComparison, ChecksumError, ChecksumParseError, ChecksumProgress, FileChecksum,
    CHECKSUM_BUFFER_SIZE,
};
pub use download_item::{
    validate_http_url, DownloadCredentials, DownloadId, DownloadItem, DownloadItemContext,
    DownloadJobExtraConfig, DownloadJobStatus, DownloadSettings, DownloadStatus,
    HlsDownloadCredentials, HlsDownloadItem, HttpDownloadCredentials, HttpDownloadItem,
    NewDownloadItemProps, LENGTH_UNKNOWN,
};
pub use error::{CoreError, Result};
pub use part::{
    split_to_range, FixedMinPartSize, MediaSegment, MinPartSizeProvider, PartDownloadStatus,
    PartSplitSupport, Parts, RangedPart,
};
pub use path_vars::{
    contract_downloads_path, contract_home_path, expand_path_vars, normalize_portable_path,
    DOWNLOADS_PATH_TOKEN, HOME_PATH_TOKEN,
};
pub use per_host_settings::{
    apply_host_rule_to_download_item, extract_url_host, has_header_case_insensitive,
    host_wildcard_match, match_host_rule, normalize_host_pattern, validate_host_rule,
    validate_host_rules, PerHostRuleValidationError,
};
pub use proxy::{
    PacProxy, ProxyConfig, ProxyData, ProxyMode, ProxyRules, ProxyStrategy, ProxyType,
    ProxyWithRules,
};
pub use queue::{
    move_queue_items, DayOfWeek, PowerAction, QueueChange, QueueEvent, QueueManager, QueueModel,
    ScheduleTimes, DEFAULT_QUEUE_ID, DEFAULT_QUEUE_NAME, RESERVED_UNTIL_QUEUE_ID,
};
pub use settings::{
    default_app_data_dir, default_download_dir, AppSettings, PerHostSettingsItem, SpeedLimitMode,
    SupportedSizeUnits, APP_DATA_FOLDER_NAME, DEFAULT_API_PORT,
};
pub use storage::{
    AppSettingsStorage, CategoryStorage, DownloadListStorage, FileAppSettingsStorage,
    FileCategoryStorage, FileDownloadListStorage, FilePartListStorage, FilePerHostSettingsStorage,
    FileProxyStorage, FileQueueStorage, PartListStorage, PerHostSettingsStorage, ProxyStorage,
    QueueStorage, StoragePaths, TransactionalFileSaver,
};
pub use utils::{
    decode_rfc5987_percent_encoding, extract_file_name_from_content_disposition,
    extract_file_name_from_url, get_extension, is_valid_windows_filename, numbered_path,
    parse_content_range, replace_extension, resolve_duplicate_path, sanitize_windows_filename,
    truncate_utf16_units, wildcard_match, ContentRangeValue, DuplicateDownloadFilter,
    DuplicateFilterByPath, OnDuplicateStrategy, SpeedLimiter, ThrottleDecision,
};
