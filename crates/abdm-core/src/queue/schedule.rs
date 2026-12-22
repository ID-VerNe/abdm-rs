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
