use crate::error::{CoreError, Result};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDateTime, NaiveTime, TimeZone};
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
    pub fn next_occurrence_ms<Tz: TimeZone>(
        &self,
        now: &DateTime<Tz>,
        target_time: NaiveTime,
    ) -> Result<i64> {
        let day_offset = self.nearest_day_offset(now, target_time)?;
        let target_date = now.date_naive() + Duration::days(day_offset);
        let naive = NaiveDateTime::new(target_date, target_time);
        let dt = now
            .timezone()
            .from_local_datetime(&naive)
            .earliest()
            .or_else(|| now.timezone().from_local_datetime(&naive).latest())
            .ok_or_else(|| CoreError::Queue("Ambiguous or nonexistent local time".to_string()))?;
        Ok(dt.timestamp_millis())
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
        let today = DayOfWeek::from_chrono(now.weekday());
        let t = now.time();
        if self.start_time < self.end_time {
            self.contains_day(today) && t >= self.start_time && t < self.end_time
        } else if self.start_time > self.end_time {
            if t >= self.start_time {
                self.contains_day(today)
            } else if t < self.end_time {
                let yesterday = DayOfWeek::from_chrono(now.weekday().pred());
                self.contains_day(yesterday)
            } else {
                false
            }
        } else {
            self.contains_day(today)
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
}
