use crate::error::{CoreError, Result};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Days of the week serialized consistently with Kotlin `kotlinx.datetime.DayOfWeek`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum DayOfWeek {
    #[serde(alias = "Mon", alias = "Monday")]
    Monday,
    #[serde(alias = "Tue", alias = "Tuesday")]
    Tuesday,
    #[serde(alias = "Wed", alias = "Wednesday")]
    Wednesday,
    #[serde(alias = "Thu", alias = "Thursday")]
    Thursday,
    #[serde(alias = "Fri", alias = "Friday")]
    Friday,
    #[serde(alias = "Sat", alias = "Saturday")]
    Saturday,
    #[serde(alias = "Sun", alias = "Sunday")]
    Sunday,
}

impl DayOfWeek {
    pub const ALL: [DayOfWeek; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    pub fn from_chrono(w: chrono::Weekday) -> Self {
        match w {
            chrono::Weekday::Mon => Self::Monday,
            chrono::Weekday::Tue => Self::Tuesday,
            chrono::Weekday::Wed => Self::Wednesday,
            chrono::Weekday::Thu => Self::Thursday,
            chrono::Weekday::Fri => Self::Friday,
            chrono::Weekday::Sat => Self::Saturday,
            chrono::Weekday::Sun => Self::Sunday,
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|d| *d == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

/// Queue auto-start / auto-stop schedule matching Kotlin `ScheduleTimes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleTimes {
    #[serde(rename = "daysOfWeek")]
    pub days_of_week: BTreeSet<DayOfWeek>,
    #[serde(rename = "startTime")]
    pub start_time: NaiveTime,
    #[serde(rename = "endTime")]
    pub end_time: NaiveTime,
    #[serde(rename = "enabledStartTime")]
    pub enabled_start_time: bool,
    #[serde(rename = "enabledEndTime")]
    pub enabled_end_time: bool,
}

impl Default for ScheduleTimes {
    fn default() -> Self {
        Self {
            days_of_week: DayOfWeek::ALL.into_iter().collect(),
            start_time: NaiveTime::from_hms_opt(2, 30, 0).expect("valid default start time"),
            end_time: NaiveTime::from_hms_opt(7, 30, 0).expect("valid default end time"),
            enabled_start_time: false,
            enabled_end_time: false,
        }
    }
}

impl ScheduleTimes {
    pub fn validate(&self) -> Result<()> {
        if self.days_of_week.is_empty() {
            return Err(CoreError::InvalidArgument(
                "ScheduleTimes must contain at least one day of week".to_string(),
            ));
        }
        Ok(())
    }

    pub fn contains_day(&self, day: DayOfWeek) -> bool {
        self.days_of_week.contains(&day)
    }

    /// Returns the number of days from `now` until the next occurrence of `target_time`
    /// on an enabled day of week strictly after `now`.
    pub fn nearest_day_offset<Tz: TimeZone>(
        &self,
        now: &DateTime<Tz>,
        target_time: NaiveTime,
    ) -> Result<i64> {
        self.validate()?;
        let mut day = DayOfWeek::from_chrono(now.weekday());
        let current_time = now.time();
        for count in 0..=7 {
            if self.contains_day(day) && (count > 0 || current_time < target_time) {
                return Ok(count);
            }
            day = day.next();
        }
        Err(CoreError::Queue(
            "Unable to compute next scheduled day".to_string(),
        ))
    }

    /// Computes the next occurrence of `target_time` relative to `now`, returning epoch millis.
    ///
    /// Handles DST spring-forward gaps by advancing to the first representable local time
    /// after the gap, and DST fall-back ambiguities by selecting the earliest instant strictly
    /// after `now` (falling back to the next enabled day if both ambiguous instants have passed).
    pub fn next_occurrence_ms<Tz: TimeZone>(
        &self,
        now: &DateTime<Tz>,
        target_time: NaiveTime,
    ) -> Result<i64> {
        let day_offset = self.nearest_day_offset(now, target_time)?;
        let target_date = now.date_naive() + Duration::days(day_offset);
        let naive = NaiveDateTime::new(target_date, target_time);
        let dt = resolve_local_datetime(&now.timezone(), naive, Some(now))?;
        if dt > *now {
            return Ok(dt.timestamp_millis());
        }
        // When DST fall-back causes the resolved instant on `target_date` to still be <= `now`,
        // advance to the next enabled day.
        let mut day = DayOfWeek::from_chrono(now.weekday()).next();
        for count in 1..=7 {
            if self.contains_day(day) {
                let next_date = now.date_naive() + Duration::days(count);
                let next_naive = NaiveDateTime::new(next_date, target_time);
                let next_dt = resolve_local_datetime(&now.timezone(), next_naive, Some(now))?;
                if next_dt > *now {
                    return Ok(next_dt.timestamp_millis());
                }
            }
            day = day.next();
        }
        Err(CoreError::Queue(
            "Unable to compute next scheduled occurrence".to_string(),
        ))
    }

    pub fn get_nearest_time_to_start(&self) -> Result<i64> {
        self.next_occurrence_ms(&Local::now(), self.start_time)
    }

    pub fn get_nearest_time_to_stop(&self) -> Result<i64> {
        self.next_occurrence_ms(&Local::now(), self.end_time)
    }

    /// Checks whether `now` falls inside the configured `[start_time, end_time)` window
    /// on an enabled day (supports overnight windows where `end_time <= start_time`).
    pub fn is_within_window<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> bool {
        self.current_window_start_date(now).is_some()
    }

    /// Returns the local calendar date on which the current `[start_time, end_time)` window
    /// started, if `now` falls inside an active window on an enabled day.
    ///
    /// For overnight windows (`start_time > end_time`) in the post-midnight portion
    /// (`now.time() < end_time`), this returns `now.date_naive() - 1 day` so both halves
    /// of the overnight window share a single stable window key.
    pub fn current_window_start_date<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Option<NaiveDate> {
        let today = DayOfWeek::from_chrono(now.weekday());
        let t = now.time();
        if self.start_time < self.end_time {
            if self.contains_day(today) && t >= self.start_time && t < self.end_time {
                Some(now.date_naive())
            } else {
                None
            }
        } else if self.start_time > self.end_time {
            if t >= self.start_time && self.contains_day(today) {
                Some(now.date_naive())
            } else if t < self.end_time {
                let yesterday = DayOfWeek::from_chrono(now.weekday().pred());
                if self.contains_day(yesterday) {
                    Some(now.date_naive() - Duration::days(1))
                } else {
                    None
                }
            } else {
                None
            }
        } else if self.contains_day(today) {
            Some(now.date_naive())
        } else {
            None
        }
    }

    /// Computes the next auto-stop boundary strictly after `now`, accounting for overnight
    /// windows where the stop occurs on the morning following an enabled start day.
    ///
    /// Returns `Ok(None)` only when a full-day window (`start_time == end_time`) has all
    /// 7 days enabled and therefore never exits.
    pub fn next_stop_occurrence_ms<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> Result<Option<i64>> {
        self.validate()?;
        if self.enabled_start_time && self.enabled_end_time && self.start_time > self.end_time {
            // Overnight window: stop occurs at `end_time` on date `d` whenever `d - 1` is enabled.
            let base_date = now.date_naive();
            for offset in 0..=8 {
                let stop_date = base_date + Duration::days(offset);
                let start_day = DayOfWeek::from_chrono((stop_date - Duration::days(1)).weekday());
                if !self.contains_day(start_day) {
                    continue;
                }
                let naive = NaiveDateTime::new(stop_date, self.end_time);
                let dt = resolve_local_datetime(&now.timezone(), naive, Some(now))?;
                if dt > *now {
                    return Ok(Some(dt.timestamp_millis()));
                }
            }
            return Err(CoreError::Queue(
                "Unable to compute next overnight stop occurrence".to_string(),
            ));
        }

        if self.enabled_start_time && self.enabled_end_time && self.start_time == self.end_time {
            // Full-day window: ends at 00:00 of the first following disabled day.
            if self.days_of_week.len() == DayOfWeek::ALL.len() {
                return Ok(None);
            }
            let base_date = now.date_naive();
            for offset in 1..=7 {
                let candidate_date = base_date + Duration::days(offset);
                let candidate_day = DayOfWeek::from_chrono(candidate_date.weekday());
                if !self.contains_day(candidate_day) {
                    let naive = NaiveDateTime::new(candidate_date, NaiveTime::MIN);
                    let dt = resolve_local_datetime(&now.timezone(), naive, Some(now))?;
                    if dt > *now {
                        return Ok(Some(dt.timestamp_millis()));
                    }
                }
            }
            return Ok(None);
        }

        self.next_occurrence_ms(now, self.end_time).map(Some)
    }
}

/// Resolves a local `NaiveDateTime` in `tz`, handling DST spring-forward gaps and fall-back
/// ambiguities without panicking.
pub fn resolve_local_datetime<Tz: TimeZone>(
    tz: &Tz,
    naive: NaiveDateTime,
    min_after: Option<&DateTime<Tz>>,
) -> Result<DateTime<Tz>> {
    match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => Ok(dt),
        chrono::LocalResult::Ambiguous(earliest, latest) => {
            if let Some(after) = min_after {
                if earliest > *after {
                    Ok(earliest)
                } else {
                    Ok(latest)
                }
            } else {
                Ok(earliest)
            }
        }
        chrono::LocalResult::None => {
            // Spring-forward gap: advance minute-by-minute up to 4 hours to find the
            // first representable wall-clock instant after the gap.
            for mins in 1..=240 {
                let candidate = naive + Duration::minutes(mins);
                match tz.from_local_datetime(&candidate) {
                    chrono::LocalResult::Single(dt) => return Ok(dt),
                    chrono::LocalResult::Ambiguous(earliest, _) => return Ok(earliest),
                    chrono::LocalResult::None => continue,
                }
            }
            Err(CoreError::Queue(
                "Ambiguous or nonexistent local time".to_string(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone, Utc};

    fn fixed_tz() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).unwrap()
    }

    fn schedule(days: &[DayOfWeek], start: (u32, u32), end: (u32, u32)) -> ScheduleTimes {
        ScheduleTimes {
            days_of_week: days.iter().copied().collect(),
            start_time: NaiveTime::from_hms_opt(start.0, start.1, 0).unwrap(),
            end_time: NaiveTime::from_hms_opt(end.0, end.1, 0).unwrap(),
            enabled_start_time: true,
            enabled_end_time: true,
        }
    }

    #[test]
    fn day_of_week_helpers_and_serde_aliases() {
        assert_eq!(DayOfWeek::Monday.next(), DayOfWeek::Tuesday);
        assert_eq!(DayOfWeek::Sunday.next(), DayOfWeek::Monday);
        assert_eq!(
            DayOfWeek::from_chrono(chrono::Weekday::Wed),
            DayOfWeek::Wednesday
        );
        assert_eq!(DayOfWeek::ALL.len(), 7);

        let json = serde_json::to_string(&DayOfWeek::Friday).unwrap();
        assert_eq!(json, "\"FRIDAY\"");
        assert_eq!(
            serde_json::from_str::<DayOfWeek>("\"Fri\"").unwrap(),
            DayOfWeek::Friday
        );
    }

    #[test]
    fn validate_rejects_empty_days_and_default_is_valid() {
        let mut s = ScheduleTimes::default();
        assert!(s.validate().is_ok());
        assert!(s.contains_day(DayOfWeek::Monday));
        assert!(!s.enabled_start_time);
        s.days_of_week.clear();
        assert!(s.validate().is_err());
    }

    #[test]
    fn nearest_day_offset_same_day_future_and_next_enabled_day() {
        let tz = fixed_tz();
        // 2026-01-05 is Monday.
        let monday_10 = tz.with_ymd_and_hms(2026, 1, 5, 10, 0, 0).unwrap();
        let s = schedule(&[DayOfWeek::Monday, DayOfWeek::Wednesday], (0, 0), (0, 0));

        assert_eq!(
            s.nearest_day_offset(&monday_10, NaiveTime::from_hms_opt(11, 0, 0).unwrap())
                .unwrap(),
            0
        );
        // Target time already passed -> next enabled day (Wednesday = +2).
        assert_eq!(
            s.nearest_day_offset(&monday_10, NaiveTime::from_hms_opt(9, 0, 0).unwrap())
                .unwrap(),
            2
        );
        // Exact target time counts as passed (strictly after now).
        assert_eq!(
            s.nearest_day_offset(&monday_10, NaiveTime::from_hms_opt(10, 0, 0).unwrap())
                .unwrap(),
            2
        );

        let only_sunday = schedule(&[DayOfWeek::Sunday], (0, 0), (0, 0));
        assert_eq!(
            only_sunday
                .nearest_day_offset(&monday_10, NaiveTime::from_hms_opt(12, 0, 0).unwrap())
                .unwrap(),
            6
        );
    }

    #[test]
    fn next_occurrence_ms_returns_expected_instant_and_handles_sunday_wrap() {
        let tz = fixed_tz();
        let now = tz.with_ymd_and_hms(2026, 1, 5, 10, 0, 0).unwrap();
        let s = schedule(&[DayOfWeek::Monday, DayOfWeek::Wednesday], (2, 30), (7, 30));

        let same_day = s
            .next_occurrence_ms(&now, NaiveTime::from_hms_opt(11, 30, 0).unwrap())
            .unwrap();
        let expected_same = tz
            .with_ymd_and_hms(2026, 1, 5, 11, 30, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(same_day, expected_same);

        let next_enabled = s
            .next_occurrence_ms(&now, NaiveTime::from_hms_opt(8, 0, 0).unwrap())
            .unwrap();
        let expected_wed = tz
            .with_ymd_and_hms(2026, 1, 7, 8, 0, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(next_enabled, expected_wed);

        // Sunday 23:00 + only Monday -> next day (Monday 01:00).
        let sunday_late = tz.with_ymd_and_hms(2026, 1, 11, 23, 0, 0).unwrap();
        let monday_only = schedule(&[DayOfWeek::Monday], (0, 0), (0, 0));
        let next = monday_only
            .next_occurrence_ms(&sunday_late, NaiveTime::from_hms_opt(1, 0, 0).unwrap())
            .unwrap();
        assert_eq!(
            next,
            tz.with_ymd_and_hms(2026, 1, 12, 1, 0, 0)
                .unwrap()
                .timestamp_millis()
        );
    }

    #[test]
    fn next_occurrence_ms_works_with_utc_and_getters_are_finite() {
        let now = Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap();
        let s = schedule(&[DayOfWeek::Monday], (0, 0), (0, 0));
        let next = s
            .next_occurrence_ms(&now, NaiveTime::from_hms_opt(0, 30, 0).unwrap())
            .unwrap();
        assert_eq!(
            next,
            Utc.with_ymd_and_hms(2026, 2, 2, 0, 30, 0)
                .unwrap()
                .timestamp_millis()
        );

        assert!(s.get_nearest_time_to_start().unwrap() > 0);
        assert!(s.get_nearest_time_to_stop().unwrap() > 0);
    }

    #[test]
    fn is_within_window_handles_daytime_boundaries() {
        let tz = fixed_tz();
        // Monday 2026-01-05, window Mon 09:00-17:00.
        let s = schedule(&[DayOfWeek::Monday], (9, 0), (17, 0));

        let at = |h, m| tz.with_ymd_and_hms(2026, 1, 5, h, m, 0).unwrap();
        assert!(!s.is_within_window(&at(8, 59)));
        assert!(s.is_within_window(&at(9, 0)));
        assert!(s.is_within_window(&at(12, 0)));
        assert!(s.is_within_window(&at(16, 59)));
        assert!(!s.is_within_window(&at(17, 0)));

        // Tuesday is not an enabled day.
        let tuesday = tz.with_ymd_and_hms(2026, 1, 6, 12, 0, 0).unwrap();
        assert!(!s.is_within_window(&tuesday));
    }

    #[test]
    fn is_within_window_handles_overnight_and_full_day_windows() {
        let tz = fixed_tz();
        // Monday + Tuesday enabled, overnight 22:00-06:00.
        let s = schedule(&[DayOfWeek::Monday, DayOfWeek::Tuesday], (22, 0), (6, 0));

        // Monday 23:00 -> inside (Monday enabled).
        assert!(s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 5, 23, 0, 0).unwrap()));
        // Tuesday 02:00 -> inside because yesterday (Monday) enabled.
        assert!(s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 6, 2, 0, 0).unwrap()));
        // Tuesday 06:00 -> end exclusive.
        assert!(!s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 6, 6, 0, 0).unwrap()));
        // Tuesday 12:00 -> gap between windows.
        assert!(!s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 6, 12, 0, 0).unwrap()));
        // Wednesday 02:00 -> yesterday (Tuesday) is enabled -> inside.
        assert!(s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 7, 2, 0, 0).unwrap()));
        // Thursday 02:00 -> yesterday (Wednesday) not enabled -> outside.
        assert!(!s.is_within_window(&tz.with_ymd_and_hms(2026, 1, 8, 2, 0, 0).unwrap()));

        // start == end: whole enabled day counts as inside.
        let full = schedule(&[DayOfWeek::Monday], (0, 0), (0, 0));
        assert!(full.is_within_window(&tz.with_ymd_and_hms(2026, 1, 5, 23, 59, 0).unwrap()));
        assert!(!full.is_within_window(&tz.with_ymd_and_hms(2026, 1, 6, 0, 1, 0).unwrap()));
    }

    #[test]
    fn current_window_start_date_is_stable_across_midnight_and_next_stop_handles_overnight() {
        let tz = fixed_tz();
        // Monday-only overnight 22:30 -> 06:00.
        let s = schedule(&[DayOfWeek::Monday], (22, 30), (6, 0));
        let mon_date = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();

        let mon_late = tz.with_ymd_and_hms(2026, 1, 5, 23, 15, 0).unwrap();
        let tue_early = tz.with_ymd_and_hms(2026, 1, 6, 3, 0, 0).unwrap();
        let tue_stop = tz.with_ymd_and_hms(2026, 1, 6, 6, 0, 0).unwrap();

        assert_eq!(s.current_window_start_date(&mon_late), Some(mon_date));
        assert_eq!(s.current_window_start_date(&tue_early), Some(mon_date));
        assert_eq!(s.current_window_start_date(&tue_stop), None);

        // Next stop from Monday 23:15 MUST be Tuesday 06:00 (not next Monday).
        assert_eq!(
            s.next_stop_occurrence_ms(&mon_late).unwrap(),
            Some(tue_stop.timestamp_millis())
        );
        // Next stop from Tuesday 03:00 is Tuesday 06:00.
        assert_eq!(
            s.next_stop_occurrence_ms(&tue_early).unwrap(),
            Some(tue_stop.timestamp_millis())
        );
        // Next stop at Tuesday 06:00 advances to next Tuesday 06:00.
        let next_tue_stop = tz.with_ymd_and_hms(2026, 1, 13, 6, 0, 0).unwrap();
        assert_eq!(
            s.next_stop_occurrence_ms(&tue_stop).unwrap(),
            Some(next_tue_stop.timestamp_millis())
        );
    }

    /// Synthetic DST timezone:
    /// - Standard offset: UTC-8
    /// - DST offset: UTC-7
    /// - Spring-forward on 2026-03-08: 02:00..03:00 does not exist.
    /// - Fall-back on 2026-11-01: 01:00..02:00 occurs twice (UTC-7 then UTC-8).
    #[derive(Clone, Copy, Debug)]
    struct SyntheticDstTz;

    impl SyntheticDstTz {
        fn std_offset() -> FixedOffset {
            FixedOffset::west_opt(8 * 3600).unwrap()
        }
        fn dst_offset() -> FixedOffset {
            FixedOffset::west_opt(7 * 3600).unwrap()
        }
        fn spring_start_utc() -> NaiveDateTime {
            // 2026-03-08 02:00 PST (UTC-8) == 2026-03-08 10:00 UTC
            NaiveDate::from_ymd_opt(2026, 3, 8)
                .unwrap()
                .and_hms_opt(10, 0, 0)
                .unwrap()
        }
        fn fall_start_utc() -> NaiveDateTime {
            // 2026-11-01 02:00 PDT (UTC-7) == 2026-11-01 09:00 UTC
            NaiveDate::from_ymd_opt(2026, 11, 1)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        }
    }

    impl TimeZone for SyntheticDstTz {
        type Offset = FixedOffset;

        fn from_offset(_offset: &Self::Offset) -> Self {
            Self
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> chrono::LocalResult<Self::Offset> {
            let noon = local.and_hms_opt(12, 0, 0).unwrap();
            self.offset_from_local_datetime(&noon)
        }

        fn offset_from_local_datetime(
            &self,
            local: &NaiveDateTime,
        ) -> chrono::LocalResult<Self::Offset> {
            let spring_date = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
            let fall_date = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
            let h2 = NaiveTime::from_hms_opt(2, 0, 0).unwrap();
            let h3 = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
            let h1 = NaiveTime::from_hms_opt(1, 0, 0).unwrap();

            if local.date() == spring_date && local.time() >= h2 && local.time() < h3 {
                return chrono::LocalResult::None;
            }
            if local.date() == fall_date && local.time() >= h1 && local.time() < h2 {
                return chrono::LocalResult::Ambiguous(Self::dst_offset(), Self::std_offset());
            }
            let in_dst = (local.date() > spring_date
                || (local.date() == spring_date && local.time() >= h3))
                && (local.date() < fall_date || (local.date() == fall_date && local.time() < h1));
            chrono::LocalResult::Single(if in_dst {
                Self::dst_offset()
            } else {
                Self::std_offset()
            })
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
            self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).unwrap())
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
            if *utc >= Self::spring_start_utc() && *utc < Self::fall_start_utc() {
                Self::dst_offset()
            } else {
                Self::std_offset()
            }
        }
    }

    #[test]
    fn next_occurrence_handles_dst_spring_forward_gap_without_error() {
        let tz = SyntheticDstTz;
        // Sunday 2026-03-08 01:30 PST (before 02:00->03:00 spring-forward gap).
        let before_gap = tz.with_ymd_and_hms(2026, 3, 8, 1, 30, 0).unwrap();
        let s = schedule(&[DayOfWeek::Sunday], (2, 30), (5, 0));

        // 02:30 doesn't exist; resolves to 03:00 PDT (2026-03-08 10:00 UTC).
        let next_ms = s.next_occurrence_ms(&before_gap, s.start_time).unwrap();
        let expected = tz
            .with_ymd_and_hms(2026, 3, 8, 3, 0, 0)
            .unwrap()
            .timestamp_millis();
        assert_eq!(next_ms, expected);
    }

    #[test]
    fn next_occurrence_handles_dst_fall_back_without_double_firing() {
        let tz = SyntheticDstTz;
        let s = schedule(&DayOfWeek::ALL, (1, 30), (4, 0));

        // 1) Before first 01:30 (01:00 PDT / earliest) -> picks first 01:30 PDT.
        let before_first = tz
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 11, 1)
                    .unwrap()
                    .and_hms_opt(1, 0, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap();
        let first_130 = tz
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 11, 1)
                    .unwrap()
                    .and_hms_opt(1, 30, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap();
        assert_eq!(
            s.next_occurrence_ms(&before_first, s.start_time).unwrap(),
            first_130.timestamp_millis()
        );

        // 2) Right after first 01:30 (01:30:01 PDT) -> advances to Monday 01:30 PST (no double fire).
        let after_first = first_130 + Duration::seconds(1);
        let mon_130 = tz.with_ymd_and_hms(2026, 11, 2, 1, 30, 0).unwrap();
        assert_eq!(
            s.next_occurrence_ms(&after_first, s.start_time).unwrap(),
            mon_130.timestamp_millis()
        );

        // 3) Booting at 01:15 PST (second pass, after first 01:30 PDT) -> picks second 01:30 PST.
        let second_115 = tz
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 11, 1)
                    .unwrap()
                    .and_hms_opt(1, 15, 0)
                    .unwrap(),
            )
            .latest()
            .unwrap();
        let second_130 = tz
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 11, 1)
                    .unwrap()
                    .and_hms_opt(1, 30, 0)
                    .unwrap(),
            )
            .latest()
            .unwrap();
        assert_eq!(
            s.next_occurrence_ms(&second_115, s.start_time).unwrap(),
            second_130.timestamp_millis()
        );
    }
}
