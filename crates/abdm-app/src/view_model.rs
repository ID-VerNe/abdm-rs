use chrono::{DateTime, Local, TimeZone};

use crate::i18n::Strings;

/// Sidebar selection filter for the main downloads table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Downloading,
    Finished,
    Paused,
    Error,
    Queue(i64),
    Category(i64),
}

/// Sortable columns in the main downloads table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Size,
    Progress,
    Speed,
    TimeLeft,
    Status,
    DateAdded,
    Category,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    pub fn toggle(self) -> Self {
        match self {
            SortOrder::Asc => SortOrder::Desc,
            SortOrder::Desc => SortOrder::Asc,
        }
    }
}

/// Simplified status bucket used for filtering, sorting, and badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowStatusKind {
    Downloading,
    Resuming,
    Preparing,
    Retrying,
    Waiting,
    Paused,
    Added,
    Error,
    Finished,
}

impl RowStatusKind {
    pub fn localized_label(self, s: &Strings) -> &'static str {
        match self {
            RowStatusKind::Downloading => s.table.status_downloading,
            RowStatusKind::Resuming => s.table.status_resuming,
            RowStatusKind::Preparing => s.table.status_preparing,
            RowStatusKind::Retrying => s.table.status_retrying,
            RowStatusKind::Waiting => s.table.status_waiting,
            RowStatusKind::Paused => s.table.status_paused,
            RowStatusKind::Added => s.table.status_added,
            RowStatusKind::Error => s.table.status_error,
            RowStatusKind::Finished => s.table.status_finished,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            RowStatusKind::Downloading
                | RowStatusKind::Resuming
                | RowStatusKind::Preparing
                | RowStatusKind::Retrying
        )
    }

    pub fn is_waiting(self) -> bool {
        matches!(self, RowStatusKind::Waiting)
    }

    pub fn can_be_paused(self) -> bool {
        self.is_active() || self.is_waiting()
    }

    pub fn can_be_resumed(self) -> bool {
        !self.is_finished() && !self.is_active() && !self.is_waiting()
    }

    pub fn is_finished(self) -> bool {
        matches!(self, RowStatusKind::Finished)
    }

    pub fn is_paused_or_idle(self) -> bool {
        matches!(
            self,
            RowStatusKind::Paused | RowStatusKind::Added | RowStatusKind::Waiting
        )
    }

    pub fn is_error(self) -> bool {
        matches!(self, RowStatusKind::Error)
    }
}

/// Format a byte count into a human-readable IEC/binary size string (e.g. `12.34 MB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if bytes == 0 {
        "0 B".to_string()
    } else if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.2} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

/// Format optional byte length using the active locale (`None` -> localized `"Unknown"`).
pub fn format_optional_bytes_localized(bytes: Option<u64>, s: &Strings) -> String {
    match bytes {
        Some(n) if n > 0 => format_bytes(n),
        Some(0) => "0 B".to_string(),
        _ => s.common.unknown.to_string(),
    }
}

/// Format transfer rate in bytes per second (e.g. `2.45 MB/s`).
pub fn format_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec == 0 {
        "-".to_string()
    } else {
        format!("{}/s", format_bytes(bytes_per_sec))
    }
}

/// Format a duration in seconds as a locale-independent clock string:
/// `MM:SS` under an hour, `HH:MM:SS` from an hour onward.
pub fn format_duration_secs(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Format remaining seconds using the same clock format as elapsed time in every locale.
pub fn format_eta(seconds: Option<u64>) -> String {
    match seconds {
        Some(secs) => format_duration_secs(secs),
        None => "-".to_string(),
    }
}

/// Format elapsed milliseconds into `HH:MM:SS` or `MM:SS`.
pub fn format_elapsed_ms(ms: u64) -> String {
    format_duration_secs(ms / 1000)
}

/// Format Unix epoch milliseconds into local `"YYYY-MM-DD HH:MM"`.
pub fn format_timestamp_ms(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "-".to_string();
    }
    match Local.timestamp_millis_opt(ts_ms).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => DateTime::from_timestamp_millis(ts_ms)
            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_else(|| "-".to_string()),
    }
}

/// Minimal filter/sort projection used both by the GUI and unit tests.
#[derive(Debug, Clone)]
pub struct RowSummary {
    pub id: i64,
    pub name: String,
    pub link: String,
    pub folder: String,
    pub size: Option<u64>,
    pub percent: Option<f32>,
    pub speed: u64,
    pub eta_secs: Option<u64>,
    pub status: RowStatusKind,
    pub date_added_ms: i64,
    pub category_id: Option<i64>,
    pub category_name: String,
    pub queue_id: Option<i64>,
    pub queue_position: Option<usize>,
    pub error_message: Option<String>,
}

#[cfg(test)]
pub fn filter_and_sort_rows<'a>(
    rows: &'a [RowSummary],
    filter: &SidebarFilter,
    search: &str,
    sort_col: SortColumn,
    sort_order: SortOrder,
) -> Vec<&'a RowSummary> {
    filter_and_sort_rows_with_order(rows, filter, search, sort_col, sort_order, true)
}

pub fn filter_and_sort_rows_with_order<'a>(
    rows: &'a [RowSummary],
    filter: &SidebarFilter,
    search: &str,
    sort_col: SortColumn,
    sort_order: SortOrder,
    explicit_sort: bool,
) -> Vec<&'a RowSummary> {
    let needle = search.trim().to_ascii_lowercase();
    let mut out: Vec<&'a RowSummary> = rows
        .iter()
        .filter(|row| match filter {
            SidebarFilter::All => true,
            SidebarFilter::Downloading => !row.status.is_finished(),
            SidebarFilter::Finished => row.status.is_finished(),
            SidebarFilter::Paused => row.status.is_paused_or_idle(),
            SidebarFilter::Error => row.status.is_error(),
            SidebarFilter::Queue(qid) => row.queue_id == Some(*qid),
            SidebarFilter::Category(cid) => row.category_id == Some(*cid),
        })
        .filter(|row| {
            if needle.is_empty() {
                true
            } else {
                row.name.to_ascii_lowercase().contains(&needle)
                    || row.link.to_ascii_lowercase().contains(&needle)
                    || row.category_name.to_ascii_lowercase().contains(&needle)
            }
        })
        .collect();

    if matches!(filter, SidebarFilter::Queue(_)) && !explicit_sort {
        out.sort_by(|a, b| {
            a.queue_position
                .unwrap_or(usize::MAX)
                .cmp(&b.queue_position.unwrap_or(usize::MAX))
                .then_with(|| a.id.cmp(&b.id))
        });
        return out;
    }

    out.sort_by(|a, b| {
        let ord = match sort_col {
            SortColumn::Name => a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase()),
            SortColumn::Size => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            SortColumn::Progress => a
                .percent
                .unwrap_or(-1.0)
                .partial_cmp(&b.percent.unwrap_or(-1.0))
                .unwrap_or(std::cmp::Ordering::Equal),
            SortColumn::Speed => a.speed.cmp(&b.speed),
            SortColumn::TimeLeft => a
                .eta_secs
                .unwrap_or(u64::MAX)
                .cmp(&b.eta_secs.unwrap_or(u64::MAX)),
            SortColumn::Status => a.status.cmp(&b.status),
            SortColumn::DateAdded => a.date_added_ms.cmp(&b.date_added_ms),
            SortColumn::Category => a
                .category_name
                .to_ascii_lowercase()
                .cmp(&b.category_name.to_ascii_lowercase()),
        };
        match sort_order {
            SortOrder::Asc => ord.then_with(|| a.id.cmp(&b.id)),
            SortOrder::Desc => ord.reverse().then_with(|| b.id.cmp(&a.id)),
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{get as get_strings, Locale};

    fn sample_rows() -> Vec<RowSummary> {
        vec![
            RowSummary {
                id: 1,
                name: "alpha.zip".into(),
                link: "https://example.com/alpha.zip".into(),
                folder: "C:\\Downloads".into(),
                size: Some(1024 * 1024 * 50),
                percent: Some(50.0),
                speed: 2_000_000,
                eta_secs: Some(13),
                status: RowStatusKind::Downloading,
                date_added_ms: 1000,
                category_id: Some(10),
                category_name: "Compressed".into(),
                queue_id: Some(100),
                queue_position: Some(1),
                error_message: None,
            },
            RowSummary {
                id: 2,
                name: "beta.mp4".into(),
                link: "https://example.com/beta.mp4".into(),
                folder: "C:\\Downloads".into(),
                size: Some(1024 * 1024 * 200),
                percent: Some(100.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Finished,
                date_added_ms: 2000,
                category_id: Some(20),
                category_name: "Video".into(),
                queue_id: None,
                queue_position: None,
                error_message: None,
            },
            RowSummary {
                id: 3,
                name: "gamma-notes.pdf".into(),
                link: "https://docs.example.org/gamma.pdf".into(),
                folder: "C:\\Downloads".into(),
                size: Some(512 * 1024),
                percent: Some(0.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Paused,
                date_added_ms: 3000,
                category_id: Some(30),
                category_name: "Documents".into(),
                queue_id: Some(100),
                queue_position: Some(0),
                error_message: None,
            },
            RowSummary {
                id: 4,
                name: "broken.iso".into(),
                link: "https://mirror.example.org/broken.iso".into(),
                folder: "C:\\Downloads".into(),
                size: None,
                percent: Some(12.0),
                speed: 0,
                eta_secs: None,
                status: RowStatusKind::Error,
                date_added_ms: 4000,
                category_id: Some(10),
                category_name: "Compressed".into(),
                queue_id: None,
                queue_position: None,
                error_message: Some("HTTP 404 Not Found".into()),
            },
        ]
    }

    #[test]
    fn formatting_helpers_en_and_zh() {
        let en = get_strings(Locale::En);
        let zh = get_strings(Locale::ZhCn);

        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.00 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");

        assert_eq!(format_optional_bytes_localized(None, en), "Unknown");
        assert_eq!(format_optional_bytes_localized(None, zh), "未知");
        assert_eq!(format_optional_bytes_localized(Some(0), en), "0 B");

        assert_eq!(format_speed(0), "-");
        assert_eq!(format_speed(1024 * 1024), "1.00 MB/s");

        assert_eq!(format_eta(None), "-");
        assert_eq!(format_eta(Some(0)), "00:00");
        assert_eq!(format_eta(Some(45)), "00:45");
        assert_eq!(format_eta(Some(135)), "02:15");
        assert_eq!(format_eta(Some(3900)), "01:05:00");

        assert_eq!(RowStatusKind::Paused.localized_label(en), "Paused");
        assert_eq!(RowStatusKind::Paused.localized_label(zh), "已暂停");
        assert_eq!(RowStatusKind::Error.localized_label(en), "Error");
        assert_eq!(RowStatusKind::Error.localized_label(zh), "出错");

        assert_eq!(format_elapsed_ms(0), "00:00");
        assert_eq!(format_elapsed_ms(65_000), "01:05");
        assert_eq!(format_elapsed_ms(3_661_000), "01:01:01");
        assert_eq!(format_timestamp_ms(0), "-");
    }

    #[test]
    fn filter_by_sidebar_including_paused_error_and_search() {
        let rows = sample_rows();

        let all = filter_and_sort_rows(
            &rows,
            &SidebarFilter::All,
            "",
            SortColumn::DateAdded,
            SortOrder::Desc,
        );
        assert_eq!(
            all.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![4, 3, 2, 1]
        );

        let paused = filter_and_sort_rows(
            &rows,
            &SidebarFilter::Paused,
            "",
            SortColumn::Name,
            SortOrder::Asc,
        );
        assert_eq!(paused.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3]);

        let errors = filter_and_sort_rows(
            &rows,
            &SidebarFilter::Error,
            "",
            SortColumn::Name,
            SortOrder::Asc,
        );
        assert_eq!(errors.iter().map(|r| r.id).collect::<Vec<_>>(), vec![4]);

        let finished = filter_and_sort_rows(
            &rows,
            &SidebarFilter::Finished,
            "",
            SortColumn::Name,
            SortOrder::Asc,
        );
        assert_eq!(finished.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2]);

        let queued = filter_and_sort_rows(
            &rows,
            &SidebarFilter::Queue(100),
            "",
            SortColumn::Name,
            SortOrder::Asc,
        );
        assert_eq!(queued.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 3]);

        let searched = filter_and_sort_rows(
            &rows,
            &SidebarFilter::All,
            "docs.example",
            SortColumn::Name,
            SortOrder::Asc,
        );
        assert_eq!(searched.iter().map(|r| r.id).collect::<Vec<_>>(), vec![3]);
    }

    #[test]
    fn sort_by_size_and_speed() {
        let rows = sample_rows();
        let by_size_desc = filter_and_sort_rows(
            &rows,
            &SidebarFilter::All,
            "",
            SortColumn::Size,
            SortOrder::Desc,
        );
        assert_eq!(
            by_size_desc.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![2, 1, 3, 4]
        );

        let by_speed_desc = filter_and_sort_rows(
            &rows,
            &SidebarFilter::All,
            "",
            SortColumn::Speed,
            SortOrder::Desc,
        );
        assert_eq!(by_speed_desc[0].id, 1);
    }

    #[test]
    fn waiting_row_can_be_paused_and_not_resumed() {
        assert!(RowStatusKind::Waiting.is_waiting());
        assert!(!RowStatusKind::Waiting.is_active());
        assert!(RowStatusKind::Waiting.can_be_paused());
        assert!(!RowStatusKind::Waiting.can_be_resumed());
        assert!(RowStatusKind::Downloading.can_be_paused());
        assert!(!RowStatusKind::Downloading.can_be_resumed());
        assert!(!RowStatusKind::Paused.can_be_paused());
        assert!(RowStatusKind::Paused.can_be_resumed());
        assert!(!RowStatusKind::Finished.can_be_paused());
        assert!(!RowStatusKind::Finished.can_be_resumed());
    }

    #[test]
    fn queue_filter_sorts_by_queue_position_unless_explicit_sort_is_active() {
        let rows = sample_rows();
        let natural = filter_and_sort_rows_with_order(
            &rows,
            &SidebarFilter::Queue(100),
            "",
            SortColumn::Name,
            SortOrder::Asc,
            false,
        );
        assert_eq!(
            natural.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![3, 1],
            "queue_position 0 (id=3) must precede queue_position 1 (id=1)"
        );

        let overridden = filter_and_sort_rows_with_order(
            &rows,
            &SidebarFilter::Queue(100),
            "",
            SortColumn::Name,
            SortOrder::Asc,
            true,
        );
        assert_eq!(
            overridden.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![1, 3],
            "explicit column sort must override queue_position order"
        );
    }
}
