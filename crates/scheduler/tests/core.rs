//! Behaviour of the deterministic `SchedulerCore`, driven by fixed local times.
//!
//! All times are on 2026-01-15/16, far from DST transitions in every time zone, so the tests do
//! not depend on the time zone of the machine they run on.

use std::time::Duration;

use afkit_scheduler::{
    MAX_DURATION_MS, MIN_DURATION_MS, SchedulerConfig, SchedulerCore, SchedulerError,
    SchedulerEvent, TaskId, TaskInfo, TaskState, Trigger,
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeDelta, TimeZone};

type Core = SchedulerCore<&'static str>;
type Event = SchedulerEvent<&'static str>;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;

/// Local time on January 2026.
fn local(day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 1, day, hour, minute, second)
        .single()
        .expect("unambiguous local time")
}

fn naive(day: u32, hour: u32, minute: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 1, day)
        .and_then(|date| date.and_hms_opt(hour, minute, 0))
        .expect("valid date and time")
}

/// 2026-01-15 10:00:00 local.
fn t0() -> DateTime<Local> {
    local(15, 10, 0, 0)
}

fn plus(base: DateTime<Local>, ms: u64) -> DateTime<Local> {
    base + TimeDelta::milliseconds(i64::try_from(ms).expect("small duration"))
}

fn minus(base: DateTime<Local>, ms: u64) -> DateTime<Local> {
    base - TimeDelta::milliseconds(i64::try_from(ms).expect("small duration"))
}

fn epoch_ms(time: DateTime<Local>) -> i64 {
    time.timestamp_millis()
}

fn local_of(epoch_ms: i64) -> NaiveDateTime {
    Local
        .timestamp_millis_opt(epoch_ms)
        .single()
        .expect("valid timestamp")
        .naive_local()
}

fn new_core() -> Core {
    SchedulerCore::new(SchedulerConfig::default())
}

fn arm_after(core: &mut Core, now: DateTime<Local>, ms: u64) -> TaskInfo<&'static str> {
    core.arm(now, Trigger::After { ms }, "action")
        .expect("valid trigger")
}

/// Compact view of an event for assertions.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Warning(TaskId, u64),
    Fire(TaskId),
    Missed(TaskId),
    Changed(Vec<TaskId>),
    Tick(Vec<TaskId>),
}

fn ids(tasks: &[TaskInfo<&'static str>]) -> Vec<TaskId> {
    tasks.iter().map(|task| task.id).collect()
}

fn seen(events: &[Event]) -> Vec<Seen> {
    events
        .iter()
        .map(|event| match event {
            SchedulerEvent::Warning { task, threshold_ms } => Seen::Warning(task.id, *threshold_ms),
            SchedulerEvent::Fire(task) => Seen::Fire(task.id),
            SchedulerEvent::Missed(task) => Seen::Missed(task.id),
            SchedulerEvent::Changed(tasks) => Seen::Changed(ids(tasks)),
            SchedulerEvent::Tick(tasks) => Seen::Tick(ids(tasks)),
        })
        .collect()
}

/// Advances once per second for `from_s ..= to_s` seconds after `origin` and returns what was
/// seen, tagged with the second.
fn run_seconds(
    core: &mut Core,
    origin: DateTime<Local>,
    from_s: u64,
    to_s: u64,
) -> Vec<(u64, Seen)> {
    let mut log = Vec::new();
    for second in from_s..=to_s {
        let events = core.advance(plus(origin, second * SEC));
        log.extend(seen(&events).into_iter().map(|item| (second, item)));
    }
    log
}

// ---------------------------------------------------------------------------------------------
// Arming
// ---------------------------------------------------------------------------------------------

#[test]
fn after_counts_from_the_moment_of_arming() {
    let mut core = new_core();
    let now = t0();
    let task = core
        .arm(now, Trigger::After { ms: 90 * SEC }, "shutdown")
        .unwrap();
    assert_eq!(
        task,
        TaskInfo {
            id: 1,
            action: "shutdown",
            trigger: Trigger::After { ms: 90_000 },
            state: TaskState::Armed,
            fire_at_ms: Some(epoch_ms(now) + 90_000),
            remaining_ms: 90_000,
            total_ms: 90_000,
            armed_at_ms: epoch_ms(now),
            error: None,
        }
    );
    assert_eq!(core.list(now), vec![task.clone()]);

    // Remaining time follows the wall clock; the snapshot is otherwise unchanged.
    let later = core.list(plus(now, 30 * SEC));
    assert_eq!(later[0].remaining_ms, 60_000);
    assert_eq!(later[0].fire_at_ms, task.fire_at_ms);
    assert_eq!(later[0].total_ms, 90_000);
}

#[test]
fn ids_are_unique_and_never_reused() {
    let mut core = new_core();
    let now = t0();
    let a = arm_after(&mut core, now, MIN);
    let b = arm_after(&mut core, now, MIN);
    let c = arm_after(&mut core, now, MIN);
    assert_eq!((a.id, b.id, c.id), (1, 2, 3));
    core.cancel(now, b.id).unwrap();
    assert_eq!(arm_after(&mut core, now, MIN).id, 4);
}

#[test]
fn at_later_today() {
    let mut core = new_core();
    let now = t0();
    let task = core
        .arm(
            now,
            Trigger::At {
                hour: 11,
                minute: 30,
            },
            "lock",
        )
        .unwrap();
    assert_eq!(
        task.trigger,
        Trigger::At {
            hour: 11,
            minute: 30
        }
    );
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(15, 11, 30));
    assert_eq!(task.total_ms, 90 * MIN);
    assert_eq!(task.remaining_ms, 90 * MIN);
    assert_eq!(task.armed_at_ms, epoch_ms(now));
}

#[test]
fn at_already_passed_today_fires_tomorrow() {
    let mut core = new_core();
    let now = local(15, 23, 0, 0);
    let task = core
        .arm(
            now,
            Trigger::At {
                hour: 1,
                minute: 30,
            },
            "lock",
        )
        .unwrap();
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(16, 1, 30));
    assert_eq!(task.total_ms, 2 * HOUR + 30 * MIN);
}

#[test]
fn at_the_current_minute_means_tomorrow() {
    let mut core = new_core();
    let task = core
        .arm(
            t0(),
            Trigger::At {
                hour: 10,
                minute: 0,
            },
            "lock",
        )
        .unwrap();
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(16, 10, 0));
    assert_eq!(task.total_ms, 24 * HOUR);
}

#[test]
fn at_counts_seconds_and_milliseconds_of_now() {
    let mut core = new_core();
    let task = core
        .arm(
            local(15, 9, 59, 30),
            Trigger::At {
                hour: 10,
                minute: 0,
            },
            "lock",
        )
        .unwrap();
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(15, 10, 0));
    assert_eq!(task.total_ms, 30 * SEC);

    let almost = plus(local(15, 9, 59, 59), 990);
    let task = core
        .arm(
            almost,
            Trigger::At {
                hour: 10,
                minute: 0,
            },
            "lock",
        )
        .unwrap();
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(15, 10, 0));
    assert_eq!(task.total_ms, 10);
}

#[test]
fn at_midnight_from_late_evening() {
    let mut core = new_core();
    let task = core
        .arm(
            local(15, 23, 59, 30),
            Trigger::At { hour: 0, minute: 0 },
            "lock",
        )
        .unwrap();
    assert_eq!(local_of(task.fire_at_ms.unwrap()), naive(16, 0, 0));
    assert_eq!(task.total_ms, 30 * SEC);
}

#[test]
fn trigger_validation() {
    let mut core = new_core();
    let now = t0();
    for ms in [0, 1, MIN_DURATION_MS - 1, MAX_DURATION_MS + 1, u64::MAX] {
        let trigger = Trigger::After { ms };
        assert_eq!(
            trigger.validate(),
            Err(SchedulerError::InvalidDuration { ms })
        );
        assert_eq!(
            core.arm(now, trigger, "x"),
            Err(SchedulerError::InvalidDuration { ms })
        );
    }
    for (hour, minute) in [(24, 0), (0, 60), (255, 255), (23, 60)] {
        let trigger = Trigger::At { hour, minute };
        assert_eq!(
            trigger.validate(),
            Err(SchedulerError::InvalidTime { hour, minute })
        );
        assert_eq!(
            core.arm(now, trigger, "x"),
            Err(SchedulerError::InvalidTime { hour, minute })
        );
    }
    assert!(core.list(now).is_empty());

    // Rejected triggers do not use up ids; the bounds themselves are accepted.
    let shortest = core
        .arm(
            now,
            Trigger::After {
                ms: MIN_DURATION_MS,
            },
            "x",
        )
        .unwrap();
    assert_eq!(shortest.id, 1);
    let longest = core
        .arm(
            now,
            Trigger::After {
                ms: MAX_DURATION_MS,
            },
            "x",
        )
        .unwrap();
    assert_eq!(longest.total_ms, 7 * 24 * HOUR);
    for (hour, minute) in [(0, 0), (23, 59)] {
        assert_eq!(Trigger::At { hour, minute }.validate(), Ok(()));
        core.arm(now, Trigger::At { hour, minute }, "x").unwrap();
    }
}

// ---------------------------------------------------------------------------------------------
// Unknown and finished tasks
// ---------------------------------------------------------------------------------------------

#[test]
fn unknown_ids_are_not_found() {
    let mut core = new_core();
    let now = t0();
    arm_after(&mut core, now, MIN);
    let missing = Err(SchedulerError::NotFound { id: 42 });
    assert_eq!(core.pause(now, 42), missing);
    assert_eq!(core.resume(now, 42), missing);
    assert_eq!(core.extend(now, 42, MIN), missing);
    assert_eq!(core.cancel(now, 42), missing);
    assert_eq!(core.fail(now, 42, "boom".into()), missing);
}

#[test]
fn finished_tasks_cannot_be_changed() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    core.cancel(now, task.id).unwrap();
    let finished = Err(SchedulerError::NotActive {
        id: task.id,
        state: TaskState::Cancelled,
    });
    assert_eq!(core.pause(now, task.id), finished);
    assert_eq!(core.resume(now, task.id), finished);
    assert_eq!(core.extend(now, task.id, MIN), finished);
    assert_eq!(core.cancel(now, task.id), finished);
    assert_eq!(core.fail(now, task.id, "boom".into()), finished);
}

#[test]
fn only_recent_finished_tasks_are_remembered() {
    let mut core = new_core();
    let now = t0();
    let first = arm_after(&mut core, now, MIN);
    core.cancel(now, first.id).unwrap();
    for _ in 0..64 {
        let task = arm_after(&mut core, now, MIN);
        core.cancel(now, task.id).unwrap();
    }
    assert_eq!(
        core.cancel(now, first.id),
        Err(SchedulerError::NotFound { id: first.id })
    );
    assert_eq!(
        core.cancel(now, first.id + 1),
        Err(SchedulerError::NotActive {
            id: first.id + 1,
            state: TaskState::Cancelled
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Pause and resume
// ---------------------------------------------------------------------------------------------

#[test]
fn pause_freezes_remaining_until_resume() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);

    let paused = core.pause(plus(now, 4 * MIN), task.id).unwrap();
    assert_eq!(paused.state, TaskState::Paused);
    assert_eq!(paused.fire_at_ms, None);
    assert_eq!(paused.remaining_ms, 6 * MIN);
    assert_eq!(paused.total_ms, 10 * MIN);

    // Time passes, even beyond the original deadline: nothing moves, nothing fires.
    let later = plus(now, 30 * MIN);
    assert_eq!(core.list(later), vec![paused.clone()]);
    assert!(core.advance(later).is_empty());
    assert_eq!(core.next_wakeup(later), None);

    let resumed = core.resume(later, task.id).unwrap();
    assert_eq!(resumed.state, TaskState::Armed);
    assert_eq!(resumed.fire_at_ms, Some(epoch_ms(later) + 6 * 60_000));
    assert_eq!(resumed.remaining_ms, 6 * MIN);
    assert_eq!(resumed.total_ms, 10 * MIN);
    assert_eq!(resumed.armed_at_ms, task.armed_at_ms);

    // The pending warnings survived the pause: 5 min, 1 min and 30 s before the new deadline.
    let log = run_seconds(&mut core, later, 1, 6 * 60);
    assert_eq!(
        log,
        vec![
            (60, Seen::Warning(task.id, 5 * MIN)),
            (300, Seen::Warning(task.id, MIN)),
            (330, Seen::Warning(task.id, 30 * SEC)),
            (360, Seen::Fire(task.id)),
            (360, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn pause_and_resume_are_idempotent() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);

    // Resuming an armed task keeps its deadline.
    let resumed = core.resume(plus(now, MIN), task.id).unwrap();
    assert_eq!(resumed.fire_at_ms, task.fire_at_ms);
    assert_eq!(resumed.state, TaskState::Armed);

    // Pausing twice keeps the remaining time of the first pause.
    let first = core.pause(plus(now, 2 * MIN), task.id).unwrap();
    let second = core.pause(plus(now, 5 * MIN), task.id).unwrap();
    assert_eq!(first, second);
    assert_eq!(second.remaining_ms, 8 * MIN);
}

#[test]
fn pausing_an_overdue_task_freezes_zero() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    let paused = core.pause(plus(now, 2 * MIN), task.id).unwrap();
    assert_eq!(paused.remaining_ms, 0);
    assert_eq!(paused.total_ms, MIN);
}

// ---------------------------------------------------------------------------------------------
// Extend
// ---------------------------------------------------------------------------------------------

#[test]
fn extend_armed_task_moves_the_deadline_and_rearms_thresholds() {
    let mut core = new_core();
    let now = t0();
    // A 2 min countdown arms only the 1 min and 30 s thresholds.
    let task = arm_after(&mut core, now, 2 * MIN);
    assert_eq!(
        run_seconds(&mut core, now, 1, 95),
        vec![
            (60, Seen::Warning(task.id, MIN)),
            (90, Seen::Warning(task.id, 30 * SEC)),
        ]
    );

    let extended = core.extend(plus(now, 95 * SEC), task.id, 10 * MIN).unwrap();
    assert_eq!(extended.state, TaskState::Armed);
    assert_eq!(
        extended.fire_at_ms,
        Some(task.fire_at_ms.unwrap() + 600_000)
    );
    assert_eq!(extended.remaining_ms, 625 * SEC);
    assert_eq!(extended.total_ms, 12 * MIN);
    assert_eq!(extended.armed_at_ms, task.armed_at_ms);

    // Every threshold below the new remaining time warns again, now including 5 min.
    assert_eq!(
        run_seconds(&mut core, now, 96, 720),
        vec![
            (420, Seen::Warning(task.id, 5 * MIN)),
            (660, Seen::Warning(task.id, MIN)),
            (690, Seen::Warning(task.id, 30 * SEC)),
            (720, Seen::Fire(task.id)),
            (720, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn extend_paused_task_adds_to_the_frozen_remaining_time() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 2 * MIN);
    assert_eq!(
        run_seconds(&mut core, now, 1, 70),
        vec![(60, Seen::Warning(task.id, MIN))]
    );
    core.pause(plus(now, 70 * SEC), task.id).unwrap();

    let extended = core.extend(plus(now, 80 * SEC), task.id, 10 * MIN).unwrap();
    assert_eq!(extended.state, TaskState::Paused);
    assert_eq!(extended.fire_at_ms, None);
    assert_eq!(extended.remaining_ms, 650 * SEC);
    assert_eq!(extended.total_ms, 12 * MIN);
    assert_eq!(core.list(plus(now, 5 * MIN))[0].remaining_ms, 650 * SEC);

    let resume_at = plus(now, 10 * MIN);
    let resumed = core.resume(resume_at, task.id).unwrap();
    assert_eq!(resumed.fire_at_ms, Some(epoch_ms(resume_at) + 650_000));
    assert_eq!(
        run_seconds(&mut core, resume_at, 1, 650),
        vec![
            (350, Seen::Warning(task.id, 5 * MIN)),
            (590, Seen::Warning(task.id, MIN)),
            (620, Seen::Warning(task.id, 30 * SEC)),
            (650, Seen::Fire(task.id)),
            (650, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn extend_keeps_reached_but_unreported_thresholds() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    // Nobody advanced the core until 40 s were left (the PC slept); then the user adds 10 s.
    let extended = core
        .extend(plus(now, 560 * SEC), task.id, 10 * SEC)
        .unwrap();
    assert_eq!(extended.remaining_ms, 50 * SEC);

    // 5 min and 1 min were reached but never reported: only the smallest one is.
    let events = core.advance(plus(now, 560 * SEC));
    assert_eq!(seen(&events), vec![Seen::Warning(task.id, MIN)]);
    assert_eq!(
        run_seconds(&mut core, now, 561, 610),
        vec![
            (580, Seen::Warning(task.id, 30 * SEC)),
            (610, Seen::Fire(task.id)),
            (610, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn extend_validates_the_duration() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    for ms in [0, MIN_DURATION_MS - 1, MAX_DURATION_MS + 1] {
        assert_eq!(
            core.extend(now, task.id, ms),
            Err(SchedulerError::InvalidDuration { ms })
        );
    }
    assert_eq!(core.list(now), vec![task]);
}

// ---------------------------------------------------------------------------------------------
// Cancel and fail
// ---------------------------------------------------------------------------------------------

#[test]
fn cancel_removes_the_task() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    let cancelled = core.cancel(plus(now, MIN), task.id).unwrap();
    assert_eq!(
        cancelled,
        TaskInfo {
            state: TaskState::Cancelled,
            fire_at_ms: None,
            remaining_ms: 0,
            ..task.clone()
        }
    );
    assert!(core.list(now).is_empty());
    assert_eq!(core.next_wakeup(now), None);
    assert!(core.advance(plus(now, 10 * MIN)).is_empty());
}

#[test]
fn cancel_a_paused_task() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    core.pause(plus(now, MIN), task.id).unwrap();
    let cancelled = core.cancel(plus(now, 2 * MIN), task.id).unwrap();
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert_eq!(cancelled.remaining_ms, 0);
    assert!(core.list(now).is_empty());
}

#[test]
fn fail_an_active_task() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    let failed = core
        .fail(plus(now, MIN), task.id, "hibernation is disabled".into())
        .unwrap();
    assert_eq!(
        failed,
        TaskInfo {
            state: TaskState::Failed,
            fire_at_ms: None,
            remaining_ms: 0,
            error: Some("hibernation is disabled".into()),
            ..task.clone()
        }
    );
    assert!(core.list(now).is_empty());
    assert!(core.advance(plus(now, 10 * MIN)).is_empty());
    assert_eq!(
        core.fail(now, task.id, "again".into()),
        Err(SchedulerError::NotActive {
            id: task.id,
            state: TaskState::Failed
        })
    );
}

#[test]
fn fail_after_fire_records_the_error() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    let events = core.advance(plus(now, MIN));
    assert_eq!(
        seen(&events),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );

    let later = plus(now, MIN + 200);
    let failed = core.fail(later, task.id, "access denied".into()).unwrap();
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.error.as_deref(), Some("access denied"));
    assert_eq!(failed.remaining_ms, 0);
    assert_eq!(failed.fire_at_ms, None);
    assert_eq!(failed.total_ms, MIN);
    assert_eq!(
        core.cancel(later, task.id),
        Err(SchedulerError::NotActive {
            id: task.id,
            state: TaskState::Failed
        })
    );
}

#[test]
fn a_missed_task_cannot_fail() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    core.advance(plus(now, HOUR));
    assert_eq!(
        core.fail(plus(now, HOUR), task.id, "late".into()),
        Err(SchedulerError::NotActive {
            id: task.id,
            state: TaskState::Missed
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Warnings
// ---------------------------------------------------------------------------------------------

#[test]
fn every_threshold_warns_once_then_the_task_fires() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    assert_eq!(
        run_seconds(&mut core, now, 1, 10 * 60 + 5),
        vec![
            (300, Seen::Warning(task.id, 5 * MIN)),
            (540, Seen::Warning(task.id, MIN)),
            (570, Seen::Warning(task.id, 30 * SEC)),
            (600, Seen::Fire(task.id)),
            (600, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn warning_carries_the_armed_task() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    let events = core.advance(plus(now, 5 * MIN));
    let [
        SchedulerEvent::Warning {
            task: warned,
            threshold_ms,
        },
    ] = events.as_slice()
    else {
        panic!("expected one warning, got {events:?}");
    };
    assert_eq!(*threshold_ms, 5 * MIN);
    assert_eq!(
        *warned,
        TaskInfo {
            remaining_ms: 5 * MIN,
            ..task
        }
    );
}

#[test]
fn only_thresholds_below_the_total_warn() {
    let now = t0();
    for (countdown, expected) in [
        (5 * MIN, vec![MIN, 30 * SEC]),
        (5 * MIN + 1, vec![5 * MIN, MIN, 30 * SEC]),
        (MIN, vec![30 * SEC]),
        (45 * SEC, vec![30 * SEC]),
        (30 * SEC, vec![]),
        (20 * SEC, vec![]),
    ] {
        let mut core = new_core();
        let task = arm_after(&mut core, now, countdown);
        let mut warned = Vec::new();
        let mut ms = 0;
        while ms < countdown {
            ms = (ms + 250).min(countdown);
            for event in core.advance(plus(now, ms)) {
                if let SchedulerEvent::Warning { threshold_ms, .. } = event {
                    warned.push(threshold_ms);
                }
            }
        }
        assert_eq!(warned, expected, "countdown of {countdown} ms");
        assert!(
            core.list(plus(now, ms)).is_empty(),
            "task {} fired",
            task.id
        );
    }
}

#[test]
fn a_jump_reports_only_the_smallest_threshold_reached() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    // The PC wakes up with 45 s left: 5 min and 1 min were both reached.
    let events = core.advance(plus(now, 555 * SEC));
    assert_eq!(seen(&events), vec![Seen::Warning(task.id, MIN)]);
    let SchedulerEvent::Warning { task: warned, .. } = &events[0] else {
        unreachable!();
    };
    assert_eq!(warned.remaining_ms, 45 * SEC);

    assert!(core.advance(plus(now, 556 * SEC)).is_empty());
    assert_eq!(
        seen(&core.advance(plus(now, 570 * SEC))),
        vec![Seen::Warning(task.id, 30 * SEC)]
    );
    assert!(core.advance(plus(now, 590 * SEC)).is_empty());
}

#[test]
fn a_jump_past_the_deadline_warns_before_firing() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    // The PC slept through the deadline and wakes 90 s after it: the last warning comes first.
    let woke = plus(now, 10 * MIN + 90 * SEC);
    let events = core.advance(woke);
    assert_eq!(
        seen(&events),
        vec![Seen::Warning(task.id, 30 * SEC), Seen::Changed(vec![task.id])]
    );
    let SchedulerEvent::Warning { task: warned, .. } = &events[0] else {
        unreachable!();
    };
    assert_eq!(warned.state, TaskState::Armed);
    assert_eq!(warned.remaining_ms, 30 * SEC);
    assert_eq!(warned.fire_at_ms, Some(epoch_ms(woke) + 30_000));
    assert_eq!(warned.total_ms, 10 * MIN);
    assert_eq!(core.next_wakeup(woke), Some(Duration::from_secs(30)));
    // No further warnings; it fires on the new deadline like any other task.
    assert!(core.advance(plus(woke, 29 * SEC)).is_empty());
    assert_eq!(
        seen(&core.advance(plus(woke, 30 * SEC))),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn a_slightly_late_deadline_fires_at_once() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    run_seconds(&mut core, now, 1, 599);
    // 5 s late is within the tolerance (a busy PC, not a sleeping one).
    assert_eq!(
        seen(&core.advance(plus(now, 10 * MIN + 5 * SEC))),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn a_late_task_without_thresholds_below_its_total_fires_at_once() {
    let mut core = new_core();
    let now = t0();
    // 20 s: no warning threshold below the total.
    let task = arm_after(&mut core, now, 20 * SEC);
    assert_eq!(
        seen(&core.advance(plus(now, 80 * SEC))),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn late_rewarn_can_be_turned_off() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        late_rewarn_ms: None,
        ..SchedulerConfig::default()
    });
    let now = t0();
    let task = core.arm(now, Trigger::After { ms: 10 * MIN }, "x").unwrap();
    assert_eq!(
        seen(&core.advance(plus(now, 10 * MIN + 90 * SEC))),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn a_task_late_beyond_the_grace_window_is_missed_not_postponed() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 10 * MIN);
    assert_eq!(
        seen(&core.advance(plus(now, 10 * MIN + 2 * MIN + 1))),
        vec![Seen::Missed(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn configured_thresholds_are_normalised() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        warnings_ms: vec![30 * SEC, 0, MIN, 30 * SEC],
        ..SchedulerConfig::default()
    });
    let now = t0();
    let task = core.arm(now, Trigger::After { ms: 10 * MIN }, "x").unwrap();
    assert_eq!(
        run_seconds(&mut core, now, 1, 600),
        vec![
            (540, Seen::Warning(task.id, MIN)),
            (570, Seen::Warning(task.id, 30 * SEC)),
            (600, Seen::Fire(task.id)),
            (600, Seen::Changed(vec![])),
        ]
    );
}

#[test]
fn no_thresholds_configured() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        warnings_ms: Vec::new(),
        ..SchedulerConfig::default()
    });
    let now = t0();
    let task = core.arm(now, Trigger::After { ms: 10 * MIN }, "x").unwrap();
    assert_eq!(core.next_wakeup(now), Some(Duration::from_secs(600)));
    assert_eq!(
        run_seconds(&mut core, now, 1, 600),
        vec![(600, Seen::Fire(task.id)), (600, Seen::Changed(vec![]))]
    );
}

// ---------------------------------------------------------------------------------------------
// Fire and Missed
// ---------------------------------------------------------------------------------------------

#[test]
fn fire_at_the_deadline() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, 20 * SEC);
    assert!(core.advance(plus(now, 20 * SEC - 1)).is_empty());
    let events = core.advance(plus(now, 20 * SEC));
    assert_eq!(
        events,
        vec![
            SchedulerEvent::Fire(TaskInfo {
                state: TaskState::Fired,
                fire_at_ms: None,
                remaining_ms: 0,
                ..task
            }),
            SchedulerEvent::Changed(vec![]),
        ]
    );
    assert!(core.advance(plus(now, 21 * SEC)).is_empty());
}

#[test]
fn fire_inside_the_grace_window() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        late_rewarn_ms: None,
        ..SchedulerConfig::default()
    });
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    // Exactly 2 min late still fires.
    let events = core.advance(plus(now, MIN + 2 * MIN));
    assert_eq!(
        seen(&events),
        vec![Seen::Fire(task.id), Seen::Changed(vec![])]
    );
}

#[test]
fn missed_after_the_grace_window() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    let events = core.advance(plus(now, MIN + 2 * MIN + 1));
    assert_eq!(
        events,
        vec![
            SchedulerEvent::Missed(TaskInfo {
                state: TaskState::Missed,
                fire_at_ms: None,
                remaining_ms: 0,
                ..task
            }),
            SchedulerEvent::Changed(vec![]),
        ]
    );
}

#[test]
fn custom_grace_window() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        missed_grace_ms: 0,
        ..SchedulerConfig::default()
    });
    let now = t0();
    let on_time = core.arm(now, Trigger::After { ms: MIN }, "a").unwrap();
    assert_eq!(
        seen(&core.advance(plus(now, MIN))),
        vec![Seen::Fire(on_time.id), Seen::Changed(vec![])]
    );
    let late = core.arm(now, Trigger::After { ms: MIN }, "b").unwrap();
    assert_eq!(
        seen(&core.advance(plus(now, MIN + 1))),
        vec![Seen::Missed(late.id), Seen::Changed(vec![])]
    );
}

#[test]
fn simultaneous_deadlines_are_reported_in_deadline_order_with_one_changed() {
    let mut core = SchedulerCore::new(SchedulerConfig {
        late_rewarn_ms: None,
        ..SchedulerConfig::default()
    });
    let now = t0();
    let late = arm_after(&mut core, now, 10 * MIN);
    let early = arm_after(&mut core, plus(now, MIN), 5 * MIN);
    let keeps = arm_after(&mut core, now, HOUR);
    let paused = arm_after(&mut core, now, MIN);
    core.pause(now, paused.id).unwrap();

    // The earlier task is 4.5 min late (missed), the later one 30 s (fired).
    let events = core.advance(plus(now, 10 * MIN + 30 * SEC));
    assert_eq!(
        seen(&events),
        vec![
            Seen::Missed(early.id),
            Seen::Fire(late.id),
            Seen::Changed(vec![keeps.id, paused.id]),
        ]
    );
}

#[test]
fn a_fired_task_reports_changed_with_the_remaining_tasks() {
    let mut core = new_core();
    let now = t0();
    let first = arm_after(&mut core, now, MIN);
    let second = arm_after(&mut core, now, 3 * MIN);
    let events = core.advance(plus(now, MIN));
    assert_eq!(events.len(), 2);
    let SchedulerEvent::Changed(tasks) = &events[1] else {
        panic!("expected Changed, got {:?}", events[1]);
    };
    assert_eq!(seen(&events[..1]), vec![Seen::Fire(first.id)]);
    assert_eq!(
        *tasks,
        vec![TaskInfo {
            remaining_ms: 2 * MIN,
            ..second
        }]
    );
}

// ---------------------------------------------------------------------------------------------
// List and next_wakeup
// ---------------------------------------------------------------------------------------------

#[test]
fn list_orders_armed_by_deadline_then_paused_by_remaining() {
    let mut core = new_core();
    let now = t0();
    let a = arm_after(&mut core, now, 30 * MIN);
    let b = arm_after(&mut core, now, 5 * MIN);
    let c = core
        .arm(
            now,
            Trigger::At {
                hour: 12,
                minute: 0,
            },
            "at noon",
        )
        .unwrap();
    let d = arm_after(&mut core, now, HOUR);
    let e = arm_after(&mut core, now, 10 * MIN);
    let f = arm_after(&mut core, now, 5 * MIN);
    core.pause(now, d.id).unwrap();
    core.pause(now, e.id).unwrap();

    let list = core.list(plus(now, MIN));
    assert_eq!(ids(&list), vec![b.id, f.id, a.id, c.id, e.id, d.id]);
    let states: Vec<TaskState> = list.iter().map(|task| task.state).collect();
    use TaskState::{Armed, Paused};
    assert_eq!(states, vec![Armed, Armed, Armed, Armed, Paused, Paused]);
    assert_eq!(list[0].remaining_ms, 4 * MIN);
    assert_eq!(list[4].remaining_ms, 10 * MIN);
}

#[test]
fn next_wakeup_tracks_deadlines_and_thresholds() {
    let mut core = new_core();
    let now = t0();
    assert_eq!(core.next_wakeup(now), None);

    let task = arm_after(&mut core, now, 10 * MIN);
    // First the 5 min threshold, then 1 min, 30 s and the deadline.
    assert_eq!(core.next_wakeup(now), Some(Duration::from_secs(300)));
    assert_eq!(
        core.next_wakeup(plus(now, 100 * SEC)),
        Some(Duration::from_secs(200))
    );
    // Reached but not yet reported: due now.
    assert_eq!(core.next_wakeup(plus(now, 6 * MIN)), Some(Duration::ZERO));

    core.advance(plus(now, 5 * MIN));
    assert_eq!(
        core.next_wakeup(plus(now, 5 * MIN)),
        Some(Duration::from_secs(240))
    );
    core.advance(plus(now, 9 * MIN));
    assert_eq!(
        core.next_wakeup(plus(now, 9 * MIN)),
        Some(Duration::from_secs(30))
    );
    core.advance(plus(now, 9 * MIN + 30 * SEC));
    assert_eq!(
        core.next_wakeup(plus(now, 9 * MIN + 30 * SEC)),
        Some(Duration::from_secs(30))
    );
    assert_eq!(
        core.next_wakeup(plus(now, 9 * MIN + 45 * SEC + 500)),
        Some(Duration::from_millis(14_500))
    );
    // Overdue but not advanced yet: due now.
    assert_eq!(core.next_wakeup(plus(now, 11 * MIN)), Some(Duration::ZERO));

    // Paused tasks never need a wake-up; other armed tasks still do.
    core.pause(plus(now, 9 * MIN + 30 * SEC), task.id).unwrap();
    assert_eq!(core.next_wakeup(plus(now, 9 * MIN + 30 * SEC)), None);
    let other = arm_after(&mut core, now, 20 * SEC);
    assert_eq!(core.next_wakeup(now), Some(Duration::from_secs(20)));
    core.cancel(now, other.id).unwrap();
    assert_eq!(core.next_wakeup(now), None);
}

#[test]
fn next_wakeup_is_the_minimum_over_tasks() {
    let mut core = new_core();
    let now = t0();
    arm_after(&mut core, now, HOUR); // 5 min threshold in 55 min
    arm_after(&mut core, now, 7 * MIN); // 5 min threshold in 2 min
    arm_after(&mut core, now, 50 * SEC); // 30 s threshold in 20 s
    assert_eq!(core.next_wakeup(now), Some(Duration::from_secs(20)));
}

#[test]
fn after_advance_nothing_is_due_immediately() {
    let mut core = new_core();
    let now = t0();
    for countdown in [SEC, 31 * SEC, 61 * SEC, 10 * MIN] {
        arm_after(&mut core, now, countdown);
    }
    let mut at = now;
    for _ in 0..10_000 {
        core.advance(at);
        let Some(wait) = core.next_wakeup(at) else {
            break;
        };
        assert!(wait > Duration::ZERO, "busy loop at {at}");
        at += TimeDelta::from_std(wait).expect("small duration");
    }
    assert!(core.list(at).is_empty());
}

#[test]
fn reported_total_never_drops_below_remaining_when_the_clock_goes_back() {
    let mut core = new_core();
    let now = t0();
    let task = arm_after(&mut core, now, MIN);
    let listed = core.list(minus(now, HOUR));
    assert_eq!(listed[0].remaining_ms, HOUR + MIN);
    assert_eq!(listed[0].total_ms, HOUR + MIN);
    assert_eq!(listed[0].fire_at_ms, task.fire_at_ms);
    // Nothing is due while the clock is behind.
    assert!(core.advance(minus(now, HOUR)).is_empty());
}
