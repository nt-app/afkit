//! The deterministic scheduler state machine.

use std::cmp::{Ordering, Reverse};
use std::collections::VecDeque;
use std::time::Duration;

use chrono::{DateTime, Local};

use crate::resolve::next_local_occurrence;
use crate::types::validate_duration;
use crate::{
    SchedulerConfig, SchedulerError, SchedulerEvent, TaskId, TaskInfo, TaskState, Trigger,
};

/// How many finished tasks are remembered, so `fail` still works after `Fire` and commands on
/// finished tasks report [`SchedulerError::NotActive`] instead of `NotFound`.
const FINISHED_HISTORY: usize = 64;

/// Deterministic core: all time comes from the `now` argument.
///
/// The core never reads a clock and never sleeps. Commands (`arm`, `pause`, `resume`, `extend`,
/// `cancel`, `fail`) change the task list; [`advance`](Self::advance) turns elapsed time into
/// warnings, firing and missed deadlines. Call `advance` before a command whenever time may have
/// passed, so an overdue task fires (or is missed) before a command can change it; the threaded
/// [`Scheduler`](crate::Scheduler) does exactly that.
///
/// ```
/// use afkit_scheduler::{SchedulerConfig, SchedulerCore, SchedulerEvent, TaskState, Trigger};
/// use chrono::{Local, TimeDelta};
///
/// let mut core = SchedulerCore::new(SchedulerConfig::default());
/// let now = Local::now();
/// let task = core.arm(now, Trigger::After { ms: 90_000 }, "lock")?;
/// assert_eq!(task.state, TaskState::Armed);
///
/// let events = core.advance(now + TimeDelta::seconds(90));
/// assert!(matches!(&events[0], SchedulerEvent::Fire(fired) if fired.id == task.id));
/// assert!(core.list(now).is_empty());
/// # Ok::<(), afkit_scheduler::SchedulerError>(())
/// ```
#[derive(Debug)]
pub struct SchedulerCore<A> {
    /// Warning thresholds: non-zero, unique, largest first.
    warnings_ms: Vec<u64>,
    missed_grace_ms: u64,
    late_rewarn_ms: Option<u64>,
    next_id: TaskId,
    active: Vec<ActiveTask<A>>,
    /// The most recently finished tasks, oldest first.
    finished: VecDeque<TaskInfo<A>>,
}

#[derive(Debug)]
struct ActiveTask<A> {
    id: TaskId,
    action: A,
    trigger: Trigger,
    countdown: Countdown,
    total_ms: u64,
    armed_at_ms: i64,
    /// Thresholds not reported yet in the current countdown, largest first.
    pending_warnings: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Countdown {
    /// Armed: counting down to a wall-clock deadline (unix epoch ms).
    Running { deadline_ms: i64 },
    /// Paused with the remaining time frozen.
    Paused { remaining_ms: u64 },
}

impl<A: Clone> SchedulerCore<A> {
    /// Creates an empty core.
    ///
    /// Warning thresholds are normalised: zeros are dropped, duplicates merged, order ignored.
    pub fn new(config: SchedulerConfig) -> Self {
        let mut warnings_ms = config.warnings_ms;
        warnings_ms.retain(|&threshold| threshold > 0);
        warnings_ms.sort_unstable_by_key(|&threshold| Reverse(threshold));
        warnings_ms.dedup();
        Self {
            warnings_ms,
            missed_grace_ms: config.missed_grace_ms,
            late_rewarn_ms: config.late_rewarn_ms,
            next_id: 1,
            active: Vec::new(),
            finished: VecDeque::new(),
        }
    }

    /// Arms a new task and returns its snapshot.
    ///
    /// `After` counts from `now`; `At` resolves to the next local occurrence of `hour:minute`
    /// strictly after `now` (the current minute therefore means tomorrow). Thresholds below the
    /// countdown length are armed for warnings.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::InvalidDuration`] or [`SchedulerError::InvalidTime`] when the trigger is
    /// out of range (see [`Trigger::validate`]); nothing is armed and no id is used up.
    pub fn arm(
        &mut self,
        now: DateTime<Local>,
        trigger: Trigger,
        action: A,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        trigger.validate()?;
        let now_ms = now.timestamp_millis();
        let deadline_ms = match trigger {
            Trigger::After { ms } => add_ms(now_ms, ms),
            Trigger::At { hour, minute } => next_local_occurrence(&now, hour, minute)
                .ok_or(SchedulerError::InvalidTime { hour, minute })?
                .timestamp_millis(),
        };
        let total_ms = ms_until(now_ms, deadline_ms);
        let id = self.next_id;
        self.next_id += 1;
        let task = ActiveTask {
            id,
            action,
            trigger,
            countdown: Countdown::Running { deadline_ms },
            total_ms,
            armed_at_ms: now_ms,
            pending_warnings: self
                .warnings_ms
                .iter()
                .copied()
                .filter(|&threshold| threshold < total_ms)
                .collect(),
        };
        let info = task.info(now_ms);
        self.active.push(task);
        log::info!("scheduler: task {id} armed ({trigger:?}), fires in {total_ms} ms");
        Ok(info)
    }

    /// Pauses an armed task, freezing its remaining time. Pausing a paused task changes nothing.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] for an unknown id, [`SchedulerError::NotActive`] for a
    /// finished task.
    pub fn pause(
        &mut self,
        now: DateTime<Local>,
        id: TaskId,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        let now_ms = now.timestamp_millis();
        let index = self.index_of(id)?;
        let task = &mut self.active[index];
        if let Countdown::Running { deadline_ms } = task.countdown {
            let remaining_ms = ms_until(now_ms, deadline_ms);
            task.countdown = Countdown::Paused { remaining_ms };
            task.total_ms = task.total_ms.max(remaining_ms);
            log::info!("scheduler: task {id} paused with {remaining_ms} ms left");
        }
        Ok(task.info(now_ms))
    }

    /// Resumes a paused task: the new deadline is `now` plus the frozen remaining time. Resuming
    /// an armed task changes nothing.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] for an unknown id, [`SchedulerError::NotActive`] for a
    /// finished task.
    pub fn resume(
        &mut self,
        now: DateTime<Local>,
        id: TaskId,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        let now_ms = now.timestamp_millis();
        let index = self.index_of(id)?;
        let task = &mut self.active[index];
        if let Countdown::Paused { remaining_ms } = task.countdown {
            task.countdown = Countdown::Running {
                deadline_ms: add_ms(now_ms, remaining_ms),
            };
            log::info!("scheduler: task {id} resumed with {remaining_ms} ms left");
        }
        Ok(task.info(now_ms))
    }

    /// Adds `ms` to the deadline of an armed task (or to the frozen remaining time of a paused
    /// one) and to `total_ms`.
    ///
    /// Warning thresholds below the new remaining time re-arm. A threshold the countdown has
    /// already passed but that was not reported yet stays pending.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::InvalidDuration`] when `ms` is outside 1 s ..= 7 days,
    /// [`SchedulerError::NotFound`] for an unknown id, [`SchedulerError::NotActive`] for a
    /// finished task.
    pub fn extend(
        &mut self,
        now: DateTime<Local>,
        id: TaskId,
        ms: u64,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        validate_duration(ms)?;
        let now_ms = now.timestamp_millis();
        let index = self.index_of(id)?;
        let thresholds = &self.warnings_ms;
        let task = &mut self.active[index];
        let remaining_ms = match &mut task.countdown {
            Countdown::Running { deadline_ms } => {
                *deadline_ms = add_ms(*deadline_ms, ms);
                ms_until(now_ms, *deadline_ms)
            }
            Countdown::Paused { remaining_ms } => {
                *remaining_ms = remaining_ms.saturating_add(ms);
                *remaining_ms
            }
        };
        task.total_ms = task.total_ms.saturating_add(ms).max(remaining_ms);
        let pending = thresholds
            .iter()
            .copied()
            .filter(|&threshold| {
                threshold < remaining_ms || task.pending_warnings.contains(&threshold)
            })
            .collect();
        task.pending_warnings = pending;
        log::info!("scheduler: task {id} extended by {ms} ms, {remaining_ms} ms left");
        Ok(task.info(now_ms))
    }

    /// Cancels an armed or paused task and removes it from the active list.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] for an unknown id, [`SchedulerError::NotActive`] for a
    /// finished task (including one that is already cancelled).
    pub fn cancel(
        &mut self,
        now: DateTime<Local>,
        id: TaskId,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        let index = self.index_of(id)?;
        let task = self.active.remove(index);
        log::info!(
            "scheduler: task {id} cancelled with {} ms left",
            task.remaining_ms(now.timestamp_millis())
        );
        Ok(self.retire(task.finish(TaskState::Cancelled, None)))
    }

    /// Marks a task as failed with `message`.
    ///
    /// Works on armed and paused tasks (they leave the active list) and on a task that has
    /// already fired, for when performing its action failed. Only the last 64 finished tasks are
    /// remembered.
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] for an unknown id, [`SchedulerError::NotActive`] for a task
    /// that was cancelled, missed or has already failed.
    pub fn fail(
        &mut self,
        now: DateTime<Local>,
        id: TaskId,
        message: String,
    ) -> Result<TaskInfo<A>, SchedulerError> {
        if let Some(index) = self.active.iter().position(|task| task.id == id) {
            let task = self.active.remove(index);
            log::warn!(
                "scheduler: task {id} failed with {} ms left: {message}",
                task.remaining_ms(now.timestamp_millis())
            );
            return Ok(self.retire(task.finish(TaskState::Failed, Some(message))));
        }
        match self.finished.iter_mut().find(|info| info.id == id) {
            Some(info) if info.state == TaskState::Fired => {
                log::warn!("scheduler: task {id} failed after firing: {message}");
                info.state = TaskState::Failed;
                info.error = Some(message);
                Ok(info.clone())
            }
            Some(info) => Err(SchedulerError::NotActive {
                id,
                state: info.state,
            }),
            None => Err(SchedulerError::NotFound { id }),
        }
    }

    /// Active (armed and paused) tasks: armed ones by deadline, then paused ones by remaining
    /// time; ties by id.
    pub fn list(&self, now: DateTime<Local>) -> Vec<TaskInfo<A>> {
        let now_ms = now.timestamp_millis();
        let mut tasks: Vec<&ActiveTask<A>> = self.active.iter().collect();
        tasks.sort_by(|a, b| by_schedule(a, b));
        tasks.into_iter().map(|task| task.info(now_ms)).collect()
    }

    /// Turns elapsed time into events, in deadline order.
    ///
    /// - `Warning` when an armed countdown reaches a pending threshold; when several are reached
    ///   at once only the smallest one is reported (all of them are consumed).
    /// - `Fire` when `now >= deadline` and `now - deadline <= missed_grace_ms`, `Missed` when
    ///   later; both remove the task from the active list and are followed by one `Changed`
    ///   with the remaining active tasks.
    /// - A deadline reached more than `late_rewarn_ms` late but inside the grace window is
    ///   postponed instead of fired when a warning threshold lies below the task's `total_ms`:
    ///   the new deadline is `now` plus the smallest such threshold, and that `Warning` is
    ///   reported (followed by one `Changed`, since the deadline moved).
    ///
    /// Paused tasks never produce events. Returns an empty list when nothing happened.
    pub fn advance(&mut self, now: DateTime<Local>) -> Vec<SchedulerEvent<A>> {
        let now_ms = now.timestamp_millis();
        let mut events = Vec::new();
        let mut finished_any = false;
        let mut tasks = std::mem::take(&mut self.active);
        tasks.sort_by(by_schedule);
        for mut task in tasks {
            let Countdown::Running { deadline_ms } = task.countdown else {
                self.active.push(task);
                continue;
            };
            if now_ms >= deadline_ms {
                finished_any = true;
                let late_ms = ms_until(deadline_ms, now_ms);
                let rewarn_ms = self
                    .late_rewarn_ms
                    .filter(|&tolerance| late_ms > tolerance && late_ms <= self.missed_grace_ms)
                    .and_then(|_| {
                        self.warnings_ms
                            .iter()
                            .copied()
                            .filter(|&threshold| threshold < task.total_ms)
                            .min()
                    });
                if let Some(threshold_ms) = rewarn_ms {
                    log::warn!(
                        "scheduler: task {} reached its deadline {late_ms} ms late; postponed by \
                         {threshold_ms} ms to warn first",
                        task.id
                    );
                    task.countdown = Countdown::Running {
                        deadline_ms: add_ms(now_ms, threshold_ms),
                    };
                    task.pending_warnings.clear();
                    events.push(SchedulerEvent::Warning {
                        task: task.info(now_ms),
                        threshold_ms,
                    });
                    self.active.push(task);
                    continue;
                }
                if late_ms <= self.missed_grace_ms {
                    log::info!("scheduler: task {} fired ({late_ms} ms late)", task.id);
                    let info = self.retire(task.finish(TaskState::Fired, None));
                    events.push(SchedulerEvent::Fire(info));
                } else {
                    log::warn!(
                        "scheduler: task {} missed its deadline by {late_ms} ms, not performed",
                        task.id
                    );
                    let info = self.retire(task.finish(TaskState::Missed, None));
                    events.push(SchedulerEvent::Missed(info));
                }
                continue;
            }
            let remaining_ms = ms_until(now_ms, deadline_ms);
            task.total_ms = task.total_ms.max(remaining_ms);
            if let Some(threshold_ms) = take_crossed(&mut task.pending_warnings, remaining_ms) {
                log::info!(
                    "scheduler: task {} warning at {threshold_ms} ms ({remaining_ms} ms left)",
                    task.id
                );
                events.push(SchedulerEvent::Warning {
                    task: task.info(now_ms),
                    threshold_ms,
                });
            }
            self.active.push(task);
        }
        if finished_any {
            events.push(SchedulerEvent::Changed(self.list(now)));
        }
        events
    }

    /// Time until `advance` has something to do: the nearest deadline or pending warning
    /// threshold of an armed task; zero when one is already due. `None` when no task is armed.
    ///
    /// The 1 s tick of the threaded scheduler is not included.
    pub fn next_wakeup(&self, now: DateTime<Local>) -> Option<Duration> {
        let now_ms = now.timestamp_millis();
        self.active
            .iter()
            .filter_map(|task| match task.countdown {
                Countdown::Running { deadline_ms } => {
                    let remaining_ms = ms_until(now_ms, deadline_ms);
                    let next_warning = task
                        .pending_warnings
                        .iter()
                        .map(|&threshold| remaining_ms.saturating_sub(threshold))
                        .min();
                    Some(next_warning.map_or(remaining_ms, |wait| wait.min(remaining_ms)))
                }
                Countdown::Paused { .. } => None,
            })
            .min()
            .map(Duration::from_millis)
    }

    /// Remaining time of the armed task with the nearest deadline.
    pub(crate) fn soonest_armed_remaining_ms(&self, now: DateTime<Local>) -> Option<u64> {
        let now_ms = now.timestamp_millis();
        self.active
            .iter()
            .filter_map(|task| match task.countdown {
                Countdown::Running { deadline_ms } => Some(ms_until(now_ms, deadline_ms)),
                Countdown::Paused { .. } => None,
            })
            .min()
    }

    /// Index of an active task, or the error that explains why there is none.
    fn index_of(&self, id: TaskId) -> Result<usize, SchedulerError> {
        self.active
            .iter()
            .position(|task| task.id == id)
            .ok_or_else(|| match self.finished.iter().find(|info| info.id == id) {
                Some(info) => SchedulerError::NotActive {
                    id,
                    state: info.state,
                },
                None => SchedulerError::NotFound { id },
            })
    }

    /// Remembers a finished task and returns its snapshot.
    fn retire(&mut self, info: TaskInfo<A>) -> TaskInfo<A> {
        if self.finished.len() >= FINISHED_HISTORY {
            self.finished.pop_front();
        }
        self.finished.push_back(info.clone());
        info
    }
}

impl<A> ActiveTask<A> {
    fn remaining_ms(&self, now_ms: i64) -> u64 {
        match self.countdown {
            Countdown::Running { deadline_ms } => ms_until(now_ms, deadline_ms),
            Countdown::Paused { remaining_ms } => remaining_ms,
        }
    }

    /// Final snapshot of a task leaving the active list.
    fn finish(self, state: TaskState, error: Option<String>) -> TaskInfo<A> {
        TaskInfo {
            id: self.id,
            action: self.action,
            trigger: self.trigger,
            state,
            fire_at_ms: None,
            remaining_ms: 0,
            total_ms: self.total_ms,
            armed_at_ms: self.armed_at_ms,
            error,
        }
    }
}

impl<A: Clone> ActiveTask<A> {
    fn info(&self, now_ms: i64) -> TaskInfo<A> {
        let remaining_ms = self.remaining_ms(now_ms);
        let (state, fire_at_ms) = match self.countdown {
            Countdown::Running { deadline_ms } => (TaskState::Armed, Some(deadline_ms)),
            Countdown::Paused { .. } => (TaskState::Paused, None),
        };
        TaskInfo {
            id: self.id,
            action: self.action.clone(),
            trigger: self.trigger,
            state,
            fire_at_ms,
            remaining_ms,
            // The wall clock may have been set back since the countdown started.
            total_ms: self.total_ms.max(remaining_ms),
            armed_at_ms: self.armed_at_ms,
            error: None,
        }
    }
}

/// Soonest first: armed tasks by deadline, then paused tasks by remaining time, then by id.
fn by_schedule<A>(a: &ActiveTask<A>, b: &ActiveTask<A>) -> Ordering {
    let rank = match (a.countdown, b.countdown) {
        (Countdown::Running { deadline_ms: x }, Countdown::Running { deadline_ms: y }) => x.cmp(&y),
        (Countdown::Running { .. }, Countdown::Paused { .. }) => Ordering::Less,
        (Countdown::Paused { .. }, Countdown::Running { .. }) => Ordering::Greater,
        (Countdown::Paused { remaining_ms: x }, Countdown::Paused { remaining_ms: y }) => x.cmp(&y),
    };
    rank.then(a.id.cmp(&b.id))
}

/// Removes every pending threshold the countdown has reached and returns the smallest of them.
fn take_crossed(pending: &mut Vec<u64>, remaining_ms: u64) -> Option<u64> {
    let smallest = pending
        .iter()
        .copied()
        .filter(|&threshold| threshold >= remaining_ms)
        .min()?;
    pending.retain(|&threshold| threshold < remaining_ms);
    Some(smallest)
}

/// Milliseconds from `from_ms` until `to_ms`; 0 when `to_ms` is not later.
fn ms_until(from_ms: i64, to_ms: i64) -> u64 {
    u64::try_from(to_ms.saturating_sub(from_ms)).unwrap_or(0)
}

/// `at_ms + ms`, saturating.
fn add_ms(at_ms: i64, ms: u64) -> i64 {
    at_ms.saturating_add(i64::try_from(ms).unwrap_or(i64::MAX))
}
