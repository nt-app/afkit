//! Data types shared by [`SchedulerCore`](crate::SchedulerCore) and
//! [`Scheduler`](crate::Scheduler).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::SchedulerError;

/// Identifier of a scheduled task.
///
/// Ids start at 1, grow by one for every armed task and are never reused by the same scheduler.
pub type TaskId = u64;

/// Shortest accepted countdown for [`Trigger::After`] and for an extension: 1 s.
pub const MIN_DURATION_MS: u64 = 1_000;

/// Longest accepted countdown for [`Trigger::After`] and for an extension: 7 days.
pub const MAX_DURATION_MS: u64 = 7 * 24 * 60 * 60 * 1_000;

/// When a task fires.
///
/// Serialized internally tagged: `{ "kind": "after", "ms": 60000 }` or
/// `{ "kind": "at", "hour": 23, "minute": 41 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Trigger {
    /// Fire `ms` milliseconds after arming.
    ///
    /// The deadline is wall-clock time (`armed_at + ms`), so the UI can show the exact moment and
    /// a sleeping PC does not stretch the countdown.
    After {
        /// Countdown length in milliseconds, [`MIN_DURATION_MS`] ..= [`MAX_DURATION_MS`].
        ms: u64,
    },
    /// Fire at the next local `hour:minute`: today, or tomorrow if that moment has already come.
    ///
    /// The time is resolved to an absolute deadline when the task is armed. A time inside a DST
    /// gap resolves to the earliest valid instant after the gap; a time that occurs twice (clocks
    /// turned back) resolves to its next occurrence.
    At {
        /// Hour of the day, 0 ..= 23.
        hour: u8,
        /// Minute of the hour, 0 ..= 59.
        minute: u8,
    },
}

impl Trigger {
    /// Checks the trigger against the accepted ranges without arming anything.
    ///
    /// Useful before replacing an existing task, so an invalid trigger does not cancel it.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::InvalidDuration`] when `After.ms` is outside 1 s ..= 7 days,
    /// [`SchedulerError::InvalidTime`] when `At` has `hour >= 24` or `minute >= 60`.
    pub fn validate(&self) -> Result<(), SchedulerError> {
        match *self {
            Self::After { ms } => validate_duration(ms),
            Self::At { hour, minute } if hour < 24 && minute < 60 => Ok(()),
            Self::At { hour, minute } => Err(SchedulerError::InvalidTime { hour, minute }),
        }
    }
}

/// Checks a countdown or extension length against 1 s ..= 7 days.
pub(crate) fn validate_duration(ms: u64) -> Result<(), SchedulerError> {
    if (MIN_DURATION_MS..=MAX_DURATION_MS).contains(&ms) {
        Ok(())
    } else {
        Err(SchedulerError::InvalidDuration { ms })
    }
}

/// Lifecycle state of a task.
///
/// `Armed` and `Paused` are active; the other states are final.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskState {
    /// Counting down to its deadline.
    Armed,
    /// Countdown frozen; resuming continues with the same remaining time.
    Paused,
    /// The deadline was reached and [`SchedulerEvent::Fire`] was emitted.
    Fired,
    /// Cancelled before it fired.
    Cancelled,
    /// The deadline passed more than the grace period ago (for example while the PC slept); the
    /// action was not performed.
    Missed,
    /// The task or its action failed; see [`TaskInfo::error`].
    Failed,
}

impl TaskState {
    /// `true` for [`Armed`](Self::Armed) and [`Paused`](Self::Paused), the states that `list`
    /// reports.
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Armed | Self::Paused)
    }

    /// The serialized camelCase name, for example `"armed"`.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Armed => "armed",
            Self::Paused => "paused",
            Self::Fired => "fired",
            Self::Cancelled => "cancelled",
            Self::Missed => "missed",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Snapshot of one task as reported to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInfo<A> {
    /// Task identifier.
    pub id: TaskId,
    /// Payload to perform when the task fires.
    pub action: A,
    /// Trigger the task was armed with.
    pub trigger: Trigger,
    /// Current state.
    pub state: TaskState,
    /// Deadline as unix epoch milliseconds; `None` while paused or finished.
    pub fire_at_ms: Option<i64>,
    /// Time left in milliseconds: frozen while paused, 0 when finished.
    pub remaining_ms: u64,
    /// Length of the current countdown in milliseconds, for progress rings.
    ///
    /// Grows with extend and is never less than `remaining_ms`.
    pub total_ms: u64,
    /// Moment the task was armed, as unix epoch milliseconds.
    pub armed_at_ms: i64,
    /// Failure message; set only in [`TaskState::Failed`].
    pub error: Option<String>,
}

/// Notification produced by the scheduler.
///
/// [`SchedulerCore::advance`](crate::SchedulerCore::advance) produces `Warning`, `Fire`, `Missed`
/// and `Changed`; the threaded [`Scheduler`](crate::Scheduler) reports all of them, including a
/// `Changed` after every successful command and the periodic `Tick`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchedulerEvent<A> {
    /// The task list changed; the payload is the list of active tasks, soonest first.
    Changed(Vec<TaskInfo<A>>),
    /// Periodic refresh, about once per second while at least one task is armed; same payload as
    /// `Changed`.
    Tick(Vec<TaskInfo<A>>),
    /// The countdown of `task` reached a warning threshold.
    Warning {
        /// The task, still armed.
        task: TaskInfo<A>,
        /// The threshold that was reached, in milliseconds before the deadline.
        threshold_ms: u64,
    },
    /// The deadline was reached: perform the action now.
    Fire(TaskInfo<A>),
    /// The deadline passed more than the grace period ago (for example while the PC slept): the
    /// action must NOT be performed.
    Missed(TaskInfo<A>),
}

/// Scheduler tuning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerConfig {
    /// Warning thresholds in milliseconds before the deadline; default 5 min, 1 min and 30 s.
    ///
    /// Order and duplicates do not matter; 0 is ignored.
    pub warnings_ms: Vec<u64>,
    /// How late a deadline may be noticed and still fire; later it is missed. Default 2 min.
    pub missed_grace_ms: u64,
    /// A deadline noticed more than this late (the PC slept or the process was suspended through
    /// it, but within `missed_grace_ms`) does not fire at once when the countdown has a warning
    /// threshold below its `total_ms`: the deadline moves to `now` plus the smallest such threshold
    /// and that threshold's [`SchedulerEvent::Warning`] is reported, so the user still gets the
    /// last warning (and its chance to cancel) right before the action. `None` fires such tasks at
    /// once. Default 5 s.
    pub late_rewarn_ms: Option<u64>,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            warnings_ms: vec![300_000, 60_000, 30_000],
            missed_grace_ms: 120_000,
            late_rewarn_ms: Some(5_000),
        }
    }
}
