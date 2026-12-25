use super::*;
use abdm_core::{DayOfWeek, QueueModel, ScheduleTimes};
use chrono::{Duration as ChronoDuration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use std::collections::{HashMap, HashSet};

fn fixed_tz() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

fn make_queue(
    id: i64,
    days: &[DayOfWeek],
    start: (u32, u32),
    end: (u32, u32),
    en_start: bool,
    en_end: bool,
) -> QueueModel {
    let mut q = QueueModel::new(id, format!("Q{id}"));
    q.scheduled_times = ScheduleTimes {
        days_of_week: days.iter().copied().collect(),
        start_time: NaiveTime::from_hms_opt(start.0, start.1, 0).unwrap(),
        end_time: NaiveTime::from_hms_opt(end.0, end.1, 0).unwrap(),
        enabled_start_time: en_start,
        enabled_end_time: en_end,
    };
    q
}

#[test]
fn daytime_window_auto_starts_and_auto_stops_and_pauses_queue() {
    let tz = fixed_tz();
    let q = make_queue(1, &[DayOfWeek::Monday], (9, 0), (17, 0), true, true);
    let mut eval = ScheduleEvaluator::new();

    // Launch at Monday 08:30 (outside window): stays stopped.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 8, 30, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert!(out.events.is_empty());

    // Reach Monday 09:00: auto-starts and emits OnQueueStartTimeReached.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );

    // Mid-window 12:00: remains running, no duplicate event.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 12, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert!(out.events.is_empty());

    // Reach Monday 17:00: auto-stops, queues download pause, emits QueueEndTimeReached.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 17, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert_eq!(out.queues_to_pause, vec![1]);
    assert_eq!(
        out.events,
        vec![QueueEvent::QueueEndTimeReached {
            queue_id: 1,
            was_active: true
        }]
    );
}

#[test]
fn overnight_window_starts_on_configured_day_and_stops_following_morning() {
    let tz = fixed_tz();
    // Monday only: 22:30 -> Tuesday 06:00.
    let q = make_queue(2, &[DayOfWeek::Monday], (22, 30), (6, 0), true, true);
    let mut eval = ScheduleEvaluator::new();

    // Launch Monday 21:00 -> outside.
    eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 21, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(2));

    // Monday 22:30 -> starts.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 22, 30, 0).unwrap(),
    );
    assert!(eval.is_queue_running(2));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 2,
            was_active: false
        }]
    );

    // Tuesday 02:00 -> still inside Monday's overnight window.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 6, 2, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(2));
    assert!(out.events.is_empty());

    // Tuesday 06:00 -> stops even though Tuesday is not in days_of_week!
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 6, 6, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(2));
    assert_eq!(out.queues_to_pause, vec![2]);
    assert_eq!(
        out.events,
        vec![QueueEvent::QueueEndTimeReached {
            queue_id: 2,
            was_active: true
        }]
    );
}

#[test]
fn launch_starts_only_when_both_enabled_and_within_window() {
    let tz = fixed_tz();
    let both = make_queue(1, &[DayOfWeek::Monday], (2, 30), (7, 30), true, true);
    let start_only = make_queue(2, &[DayOfWeek::Monday], (2, 30), (7, 30), true, false);
    let stop_only = make_queue(3, &[DayOfWeek::Monday], (2, 30), (7, 30), false, true);

    let mut eval = ScheduleEvaluator::new();
    // Launch at Monday 04:00 (after 02:30, before 07:30).
    let out = eval.evaluate(
        &[both, start_only, stop_only],
        &tz.with_ymd_and_hms(2026, 1, 5, 4, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1), "both-enabled inside window starts on launch");
    assert!(
        !eval.is_queue_running(2),
        "start-only must NOT start retroactively on launch"
    );
    assert!(!eval.is_queue_running(3), "stop-only must not auto-start");
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );
}

#[test]
fn start_only_and_stop_only_fire_at_boundaries() {
    let tz = fixed_tz();
    let start_only = make_queue(10, &DayOfWeek::ALL, (2, 30), (7, 30), true, false);
    let stop_only = make_queue(11, &DayOfWeek::ALL, (2, 30), (8, 0), false, true);
    let queues = [start_only.clone(), stop_only.clone()];
    let mut eval = ScheduleEvaluator::new();

    // Launch at Monday 02:00.
    let t_boot = tz.with_ymd_and_hms(2026, 1, 5, 2, 0, 0).unwrap();
    eval.evaluate(&queues, &t_boot);
    assert!(!eval.is_queue_running(10));
    assert!(!eval.is_queue_running(11));

    // Manually start stop-only queue at 07:00.
    eval.manual_start(11, Some(&stop_only), &tz.with_ymd_and_hms(2026, 1, 5, 7, 0, 0).unwrap());
    assert!(eval.is_queue_running(11));

    // At 02:30 -> start-only fires!
    let out = eval.evaluate(&queues, &tz.with_ymd_and_hms(2026, 1, 5, 2, 30, 0).unwrap());
    assert!(eval.is_queue_running(10));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 10,
            was_active: false
        }]
    );

    // At 08:00 -> stop-only stops and pauses; start-only keeps running!
    let out = eval.evaluate(&queues, &tz.with_ymd_and_hms(2026, 1, 5, 8, 0, 0).unwrap());
    assert!(eval.is_queue_running(10));
    assert!(!eval.is_queue_running(11));
    assert_eq!(out.queues_to_pause, vec![11]);
    assert_eq!(
        out.events,
        vec![QueueEvent::QueueEndTimeReached {
            queue_id: 11,
            was_active: true
        }]
    );
}

#[test]
fn manual_stop_suppresses_auto_start_for_remainder_of_window_then_resumes_next_window() {
    let tz = fixed_tz();
    let q = make_queue(1, &DayOfWeek::ALL, (2, 30), (7, 30), true, true);
    let mut eval = ScheduleEvaluator::new();

    // Launch at Monday 02:30 -> auto-starts.
    eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 2, 30, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));

    // User clicks Stop at Monday 03:00.
    eval.manual_stop(1, Some(&q), &tz.with_ymd_and_hms(2026, 1, 5, 3, 0, 0).unwrap());
    assert!(!eval.is_queue_running(1));

    // Subsequent ticks inside the same window must NOT restart it, and should pause downloads.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 3, 1, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert_eq!(out.queues_to_pause, vec![1]);
    assert!(out.events.is_empty());

    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 7, 29, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert!(out.events.is_empty());

    // Window ends at 07:30 -> clears override, emits QueueEndTimeReached { was_active: false }.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 7, 30, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::QueueEndTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );

    // Next day Tuesday 02:30 -> resumes normal scheduled auto-start!
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 6, 2, 30, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );
}

#[test]
fn manual_start_outside_window_runs_until_next_stop_boundary() {
    let tz = fixed_tz();
    let q = make_queue(1, &DayOfWeek::ALL, (22, 30), (6, 0), true, true);
    let mut eval = ScheduleEvaluator::new();

    // Launch at Monday 10:00 (outside window).
    let mon_10 = tz.with_ymd_and_hms(2026, 1, 5, 10, 0, 0).unwrap();
    eval.evaluate(std::slice::from_ref(&q), &mon_10);
    assert!(!eval.is_queue_running(1));

    // User manually starts queue at Monday 10:05.
    eval.manual_start(1, Some(&q), &tz.with_ymd_and_hms(2026, 1, 5, 10, 5, 0).unwrap());
    assert!(eval.is_queue_running(1));

    // Remains running outside window at 15:00.
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 15, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert!(out.events.is_empty());

    // Enters scheduled window at 22:30 -> already active (was_active = true).
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 22, 30, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: true
        }]
    );

    // Stops at Tuesday 06:00!
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 6, 6, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert_eq!(out.queues_to_pause, vec![1]);
    assert_eq!(
        out.events,
        vec![QueueEvent::QueueEndTimeReached {
            queue_id: 1,
            was_active: true
        }]
    );
}

#[test]
fn sleep_jump_past_entire_window_does_not_spuriously_start_queue() {
    let tz = fixed_tz();
    let q = make_queue(1, &DayOfWeek::ALL, (2, 30), (7, 30), true, true);
    let mut eval = ScheduleEvaluator::new();

    // Before sleep: Monday 01:00.
    eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 1, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));

    // Machine wakes up at Monday 09:00 (after the entire 02:30-07:30 window).
    let out = eval.evaluate(
        std::slice::from_ref(&q),
        &tz.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, QueueEvent::OnQueueStartTimeReached { .. })),
        "missed window must not fire start after waking past end_time"
    );
}

#[test]
fn schedule_edit_re_evaluates_immediately_and_unrelated_edit_preserves_override() {
    let tz = fixed_tz();
    let mut q = make_queue(1, &DayOfWeek::ALL, (2, 30), (7, 30), false, false);
    let mut eval = ScheduleEvaluator::new();

    let t = tz.with_ymd_and_hms(2026, 1, 5, 4, 0, 0).unwrap();
    eval.evaluate(std::slice::from_ref(&q), &t);
    assert!(!eval.is_queue_running(1));

    // User enables both start & stop covering current time 04:00 and saves.
    q.scheduled_times.enabled_start_time = true;
    q.scheduled_times.enabled_end_time = true;
    eval.on_schedule_changed(1, Some(&q.scheduled_times));
    let out = eval.evaluate(std::slice::from_ref(&q), &t);
    assert!(eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );

    // User manually stops, then renames the queue without changing scheduled_times.
    eval.manual_stop(1, Some(&q), &t);
    q.name = "Renamed".to_string();
    eval.on_schedule_changed(1, Some(&q.scheduled_times));
    eval.evaluate(std::slice::from_ref(&q), &(t + ChronoDuration::minutes(1)));
    assert!(
        !eval.is_queue_running(1),
        "unrelated edit must preserve StoppedInWindow override"
    );

    // Deleting the queue cleans up state cleanly.
    eval.on_queue_deleted(1);
    assert!(!eval.is_queue_running(1));
}

/// Synthetic DST timezone:
/// - Spring-forward on 2026-03-08: 02:00..03:00 skipped (PST -8 -> PDT -7).
/// - Fall-back on 2026-11-01: 01:00..02:00 repeated (PDT -7 -> PST -8).
#[derive(Clone, Copy, Debug)]
struct TestDstTz;

impl TestDstTz {
    fn std_offset() -> FixedOffset {
        FixedOffset::west_opt(8 * 3600).unwrap()
    }
    fn dst_offset() -> FixedOffset {
        FixedOffset::west_opt(7 * 3600).unwrap()
    }
    fn spring_start_utc() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 3, 8)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap()
    }
    fn fall_start_utc() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, 1)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }
}

impl TimeZone for TestDstTz {
    type Offset = FixedOffset;
    fn from_offset(_: &Self::Offset) -> Self {
        Self
    }
    fn offset_from_local_date(&self, local: &NaiveDate) -> chrono::LocalResult<Self::Offset> {
        self.offset_from_local_datetime(&local.and_hms_opt(12, 0, 0).unwrap())
    }
    fn offset_from_local_datetime(
        &self,
        local: &NaiveDateTime,
    ) -> chrono::LocalResult<Self::Offset> {
        let spring = NaiveDate::from_ymd_opt(2026, 3, 8).unwrap();
        let fall = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let h1 = NaiveTime::from_hms_opt(1, 0, 0).unwrap();
        let h2 = NaiveTime::from_hms_opt(2, 0, 0).unwrap();
        let h3 = NaiveTime::from_hms_opt(3, 0, 0).unwrap();

        if local.date() == spring && local.time() >= h2 && local.time() < h3 {
            return chrono::LocalResult::None;
        }
        if local.date() == fall && local.time() >= h1 && local.time() < h2 {
            return chrono::LocalResult::Ambiguous(Self::dst_offset(), Self::std_offset());
        }
        let in_dst = (local.date() > spring || (local.date() == spring && local.time() >= h3))
            && (local.date() < fall || (local.date() == fall && local.time() < h1));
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
fn evaluator_handles_dst_spring_forward_and_fall_back_without_panic_or_double_fire() {
    let tz = TestDstTz;
    // Spring-forward: 02:30 is skipped (02:00 -> 03:00).
    let q_spring = make_queue(1, &[DayOfWeek::Sunday], (2, 30), (5, 0), true, true);
    let mut eval = ScheduleEvaluator::new();

    eval.evaluate(
        std::slice::from_ref(&q_spring),
        &tz.with_ymd_and_hms(2026, 3, 8, 1, 45, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));

    // At 03:00 PDT (immediately after skipped 02:30), queue starts cleanly.
    let out = eval.evaluate(
        std::slice::from_ref(&q_spring),
        &tz.with_ymd_and_hms(2026, 3, 8, 3, 0, 0).unwrap(),
    );
    assert!(eval.is_queue_running(1));
    assert_eq!(
        out.events,
        vec![QueueEvent::OnQueueStartTimeReached {
            queue_id: 1,
            was_active: false
        }]
    );

    // Stops at 05:00 PDT.
    let out = eval.evaluate(
        std::slice::from_ref(&q_spring),
        &tz.with_ymd_and_hms(2026, 3, 8, 5, 0, 0).unwrap(),
    );
    assert!(!eval.is_queue_running(1));
    assert_eq!(out.queues_to_pause, vec![1]);

    // Fall-back: 01:30 occurs twice (PDT then PST).
    let q_fall = make_queue(2, &DayOfWeek::ALL, (1, 30), (4, 0), true, true);
    let mut eval2 = ScheduleEvaluator::new();

    let first_100 = tz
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
    let second_130 = tz
        .from_local_datetime(
            &NaiveDate::from_ymd_opt(2026, 11, 1)
                .unwrap()
                .and_hms_opt(1, 30, 0)
                .unwrap(),
        )
        .latest()
        .unwrap();

    eval2.evaluate(std::slice::from_ref(&q_fall), &first_100);
    assert!(!eval2.is_queue_running(2));

    // Fires on first 01:30 PDT.
    let out = eval2.evaluate(std::slice::from_ref(&q_fall), &first_130);
    assert!(eval2.is_queue_running(2));
    assert_eq!(out.events.len(), 1);

    // Even if manually stopped before the clock falls back, second 01:30 PST must NOT double-fire!
    eval2.manual_stop(2, Some(&q_fall), &(first_130 + ChronoDuration::minutes(10)));
    let out = eval2.evaluate(std::slice::from_ref(&q_fall), &second_130);
    assert!(!eval2.is_queue_running(2));
    assert!(out.events.is_empty());
}

#[test]
fn plan_queue_tick_and_sleep_duration_bounds() {
    let mut q = QueueModel::new(1, "Q");
    q.queue_items = vec![1, 2, 3];
    q.max_concurrent = 2;
    q.stop_queue_on_empty = true;

    let active = HashSet::from([1]);
    let unfinished = HashMap::from([(1, false), (2, true), (3, true)]);
    let plan = plan_queue_tick(&q, &active, &unfinished);
    assert_eq!(plan.spawn_item, Some(2));
    assert!(!plan.stop_queue);

    // Sleep duration clamps between MIN_SLEEP_FLOOR and MAX_POLL_INTERVAL.
    assert_eq!(compute_sleep_duration(None, 1000), MAX_POLL_INTERVAL);
    assert_eq!(compute_sleep_duration(Some(900), 1000), MIN_SLEEP_FLOOR);
    assert_eq!(
        compute_sleep_duration(Some(3500), 1000),
        Duration::from_millis(2500)
    );
    assert_eq!(
        compute_sleep_duration(Some(100_000), 1000),
        MAX_POLL_INTERVAL
    );
}
