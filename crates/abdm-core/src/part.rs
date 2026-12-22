use crate::error::{CoreError, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::Arc;

/// Status of an individual download part or segment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PartDownloadStatus {
    #[default]
    Idle,
    Canceled {
        reason: String,
        is_normal: bool,
    },
    Completed,
    Connecting,
    ReceivingData,
}

impl PartDownloadStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Connecting | Self::ReceivingData)
    }

    pub fn is_inactive(&self) -> bool {
        !self.is_active()
    }
}

/// A byte-range part of an HTTP download (inclusive `from..=to`, or blind when `to` is `None`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangedPart {
    pub from: i64,
    #[serde(default)]
    pub to: Option<i64>,
    pub current: i64,
}

impl RangedPart {
    pub fn new(from: i64, to: Option<i64>) -> Self {
        Self {
            from,
            to,
            current: from,
        }
    }

    pub fn with_current(from: i64, to: Option<i64>, current: i64) -> Self {
        Self { from, to, current }
    }

    pub fn how_much_proceed(&self) -> i64 {
        (self.current - self.from).max(0)
    }

    pub fn reset_current(&mut self) {
        self.current = self.from;
    }

    /// Remaining bytes (end-inclusive), or `None` for a blind part.
    pub fn remaining_length(&self) -> Option<i64> {
        self.to.map(|to| ((to - self.current) + 1).max(0))
    }

    /// Total byte length of this part (end-inclusive), or `None` for a blind part.
    pub fn part_length(&self) -> Option<i64> {
        self.to.map(|to| ((to - self.from) + 1).max(0))
    }

    pub fn percent(&self) -> Option<u8> {
        let len = self.part_length()?;
        if len <= 0 {
            return Some(100);
        }
        let pct = ((self.how_much_proceed() as f64 / len as f64) * 100.0).clamp(0.0, 100.0);
        Some(pct as u8)
    }

    /// End-inclusive completion check: `current == to + 1`.
    pub fn is_completed(&self) -> bool {
        self.to.is_some_and(|to| self.current > to)
    }

    pub fn set_blind_as_completed(&mut self) {
        self.to = Some(self.current - 1);
    }

    pub fn range(&self) -> Option<RangeInclusive<i64>> {
        self.to.map(|to| self.from..=to)
    }

    pub fn is_blind(&self) -> bool {
        self.to.is_none()
    }

    pub fn get_id(&self) -> i64 {
        self.from
    }
}

/// A single media segment of an HLS download.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaSegment {
    #[serde(rename = "segmentIndex")]
    pub segment_index: i64,
    pub link: String,
    pub duration: f64,
    #[serde(default, rename = "isCompleted")]
    pub is_completed: bool,
    #[serde(default)]
    pub length: Option<i64>,
    #[serde(skip)]
    pub current: i64,
}

impl MediaSegment {
    pub fn new(segment_index: i64, link: impl Into<String>, duration: f64) -> Self {
        Self {
            segment_index,
            link: link.into(),
            duration,
            is_completed: false,
            length: None,
            current: 0,
        }
    }

    pub fn how_much_proceed(&self) -> i64 {
        self.current
    }

    pub fn reset_current(&mut self) {
        self.current = 0;
        self.is_completed = false;
    }

    pub fn percent(&self) -> Option<u8> {
        let len = self.length?;
        if len <= 0 {
            return Some(if self.is_completed { 100 } else { 0 });
        }
        let pct = ((self.current as f64 / len as f64) * 100.0).clamp(0.0, 100.0);
        Some(pct as u8)
    }

    pub fn get_id(&self) -> i64 {
        self.segment_index
    }
}

/// Persisted part representation for all downloader types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Parts {
    #[serde(rename = "ranges")]
    Ranged { list: Vec<RangedPart> },
    #[serde(rename = "mediaSegments")]
    MediaSegments { list: Vec<MediaSegment> },
}

impl Parts {
    pub fn as_ranged(&self) -> Option<&[RangedPart]> {
        match self {
            Self::Ranged { list } => Some(list),
            Self::MediaSegments { .. } => None,
        }
    }

    pub fn as_media_segments(&self) -> Option<&[MediaSegment]> {
        match self {
            Self::MediaSegments { list } => Some(list),
            Self::Ranged { .. } => None,
        }
    }

    pub fn downloaded_bytes(&self) -> i64 {
        match self {
            Self::Ranged { list } => list.iter().map(RangedPart::how_much_proceed).sum(),
            Self::MediaSegments { list } => list
                .iter()
                .map(|s| {
                    if s.is_completed {
                        s.length.unwrap_or(s.current)
                    } else {
                        s.current
                    }
                })
                .sum(),
        }
    }
}

/// Provides the minimum part size (called in hot loops; must be fast & non-blocking).
pub trait MinPartSizeProvider: Send + Sync {
    fn get_min_part_size(&self) -> i64;
}

impl<F> MinPartSizeProvider for F
where
    F: Fn() -> i64 + Send + Sync,
{
    fn get_min_part_size(&self) -> i64 {
        self()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FixedMinPartSize(pub i64);

impl MinPartSizeProvider for FixedMinPartSize {
    fn get_min_part_size(&self) -> i64 {
        self.0
    }
}

/// Coordinates safe-zone advancement and dynamic range splitting for an active `RangedPart`.
///
/// Mirrors Kotlin `PartSplitSupport` semantics:
/// - `safe_zone` tracks the highest byte offset reserved for the current reader.
/// - `split_part()` carves off the upper half of `(safe_zone..=part.to)` when that
///   new half is at least `min_part_size`.
pub struct PartSplitSupport {
    inner: Mutex<PartSplitState>,
    min_part_size_provider: Arc<dyn MinPartSizeProvider>,
}

#[derive(Debug, Clone)]
struct PartSplitState {
    part: RangedPart,
    safe_zone: i64,
}

impl PartSplitSupport {
    pub const SAFE_ZONE_SIZE: i64 = 128 * 8192; // 1 MiB

    pub fn new(part: RangedPart, min_part_size_provider: Arc<dyn MinPartSizeProvider>) -> Self {
        let safe_zone = part.current - 1;
        Self {
            inner: Mutex::new(PartSplitState { part, safe_zone }),
            min_part_size_provider,
        }
    }

    pub fn part(&self) -> RangedPart {
        self.inner.lock().part.clone()
    }

    pub fn safe_zone(&self) -> i64 {
        self.inner.lock().safe_zone
    }

    pub fn set_current(&self, current: i64) {
        self.inner.lock().part.current = current;
    }

    pub fn advance_current(&self, delta: i64) -> i64 {
        let mut st = self.inner.lock();
        st.part.current += delta;
        st.part.current
    }

    pub fn set_safe_zone(&self, safe_zone: i64) {
        self.inner.lock().safe_zone = safe_zone;
    }

    pub fn set_blind_as_completed(&self) {
        self.inner.lock().part.set_blind_as_completed();
    }

    pub fn remaining_safe(&self) -> i64 {
        let st = self.inner.lock();
        (st.safe_zone + 1 - st.part.current).max(0)
    }

    pub fn how_much_can_read(
        &self,
        expand_to_buffer_size: Option<i64>,
        try_to_extend_safe_zone: bool,
    ) -> i64 {
        let mut st = self.inner.lock();
        let default_remaining = (st.safe_zone + 1 - st.part.current).max(0);
        if try_to_extend_safe_zone {
            let needs_extend = match expand_to_buffer_size {
                Some(buf) => default_remaining < buf,
                None => default_remaining == 0,
            };
            if needs_extend && Self::extend_safe_zone_locked(&mut st) {
                return (st.safe_zone + 1 - st.part.current).max(0);
            }
        }
        default_remaining
    }

    pub fn extend_safe_zone(&self) -> bool {
        let mut st = self.inner.lock();
        Self::extend_safe_zone_locked(&mut st)
    }

    fn extend_safe_zone_locked(st: &mut PartSplitState) -> bool {
        let remaining = st.part.remaining_length().unwrap_or(i64::MAX);
        if remaining <= 0 {
            return false;
        }
        let old_safe_zone = st.safe_zone;
        let step = remaining.min(Self::SAFE_ZONE_SIZE);
        let max_end = st.part.to.unwrap_or(i64::MAX);
        let new_safe_zone = old_safe_zone.saturating_add(step).min(max_end);
        if old_safe_zone == new_safe_zone {
            return false;
        }
        st.safe_zone = new_safe_zone;
        true
    }

    fn divide_delta(delta: i64) -> i64 {
        (delta / 2) + (delta % 2)
    }

    pub fn can_split(&self) -> bool {
        let st = self.inner.lock();
        self.can_split_locked(&st)
    }

    fn can_split_locked(&self, st: &PartSplitState) -> bool {
        let Some(to) = st.part.to else {
            return false;
        };
        let delta = to - st.safe_zone;
        if delta <= 0 {
            return false;
        }
        let possible_new_part_size = Self::divide_delta(delta);
        possible_new_part_size >= self.min_part_size_provider.get_min_part_size()
    }

    pub fn split_part(&self) -> Option<RangedPart> {
        let mut st = self.inner.lock();
        if !self.can_split_locked(&st) {
            return None;
        }
        let to = st.part.to?;
        let delta = to - st.safe_zone;
        let safe_zone_to_end = st.safe_zone + Self::divide_delta(delta);
        if safe_zone_to_end + 1 > to {
            return None;
        }
        let new_part = RangedPart::new(safe_zone_to_end + 1, Some(to));
        st.part.to = Some(safe_zone_to_end);
        Some(new_part)
    }
}

/// Splits a total byte length `size` into at most `max_part_count` contiguous inclusive ranges,
/// each aiming for at least `min_part_size` bytes.
pub fn split_to_range(
    size: i64,
    min_part_size: i64,
    max_part_count: i64,
) -> Result<Vec<RangeInclusive<i64>>> {
    if size < 1 {
        return Err(CoreError::InvalidArgument(format!(
            "size must be >= 1, passed: {size}"
        )));
    }
    if min_part_size < 1 {
        return Err(CoreError::InvalidArgument(format!(
            "min_part_size must be >= 1, passed: {min_part_size}"
        )));
    }
    if max_part_count < 1 {
        return Err(CoreError::InvalidArgument(format!(
            "max_part_count must be >= 1, passed: {max_part_count}"
        )));
    }

    let min_parts = (size + min_part_size - 1) / min_part_size;
    let actual_part_count = max_part_count.min(min_parts);
    let ideal_part_size = size / actual_part_count;
    let remainder = size % actual_part_count;

    let mut ranges = Vec::with_capacity(actual_part_count as usize);
    let mut start = 0i64;
    for i in 1..=actual_part_count {
        let mut end = start + ideal_part_size - 1;
        if i <= remainder {
            end += 1;
        }
        ranges.push(start..=end);
        start = end + 1;
    }
    Ok(ranges)
}
