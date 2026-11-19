//! The threaded [`Scheduler`]: a [`SchedulerCore`] driven by one worker thread.

use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;

use crate::{
    Clock, SchedulerConfig, SchedulerCore, SchedulerError, SchedulerEvent, TaskId, TaskInfo,
    Trigger,
};

/// Name of the worker thread.
const THREAD_NAME: &str = "afkit-scheduler";

/// Period of [`SchedulerEvent::Tick`] while a task is armed.
const TICK_INTERVAL_MS: u64 = 1_000;

/// Ticks land this long after the soonest countdown crosses a whole second, so the seconds the UI
/// derives from `remaining_ms` change once per tick instead of jittering around the boundary.
const TICK_MARGIN_MS: u64 = 20;

/// One worker thread; wakes for deadlines and thresholds and once per second for `Tick`.
///
/// All methods take `&self` and may be called from any thread. Every successful command is
/// followed by [`SchedulerEvent::Changed`]. Before a command (and in [`list`](Self::list)) the
/// core is advanced to the current time, so a task whose deadline has passed fires or is missed
/// before the command can change it.
///
/// `on_event` runs only on the `afkit-scheduler` thread, never while the scheduler is locked, so
/// it may call back into the scheduler (for example `fail` after a failed `Fire`). Keep it short:
/// slow actions belong on their own thread. A panic in `on_event` is logged and the scheduler
/// keeps running.
///
/// Dropping the scheduler stops the worker and waits for the event being delivered, unless the
/// last handle is dropped inside `on_event` itself; then the worker stops right after the
/// callback returns.
///
/// ```
/// use std::sync::Arc;
/// use afkit_scheduler::{Scheduler, SchedulerConfig, SchedulerEvent, SystemClock, Trigger};
///
/// let scheduler = Scheduler::new(SchedulerConfig::default(), Arc::new(SystemClock), |event| {
///     if let SchedulerEvent::Fire(task) = event {
///         // perform task.action
///         let _ = task;
///     }
/// });
/// let task = scheduler.arm(Trigger::After { ms: 60_000 }, "lock")?;
/// assert_eq!(scheduler.list().len(), 1);
/// scheduler.cancel(task.id)?;
/// assert!(scheduler.list().is_empty());
/// # Ok::<(), afkit_scheduler::SchedulerError>(())
/// ```
pub struct Scheduler<A> {
    shared: Arc<Shared<A>>,
    messages: Sender<Message<A>>,
    worker: Option<JoinHandle<()>>,
}

struct Shared<A> {
    core: Mutex<SchedulerCore<A>>,
    clock: Arc<dyn Clock>,
}

enum Message<A> {
    /// Events produced by a command, in the order they happened.
    Events(Vec<SchedulerEvent<A>>),
    /// The owning [`Scheduler`] was dropped.
    Stop,
}

/// Result of one pass of the worker loop.
struct Step<A> {
    events: Vec<SchedulerEvent<A>>,
    wake_at: Option<Instant>,
    stop: bool,
}

impl<A: Clone + Send + Sync + 'static> Scheduler<A> {
    /// Starts the `afkit-scheduler` worker thread with an empty task list.
    ///
    /// # Panics
    ///
    /// If the operating system cannot create the thread, like [`std::thread::spawn`].
    pub fn new(
        config: SchedulerConfig,
        clock: Arc<dyn Clock>,
        on_event: impl Fn(SchedulerEvent<A>) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            core: Mutex::new(SchedulerCore::new(config)),
            clock,
        });
        let (messages, inbox) = crossbeam_channel::unbounded();
        let worker = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name(THREAD_NAME.to_owned())
                .spawn(move || run(&shared, &inbox, &on_event))
                .expect("failed to spawn the afkit-scheduler thread")
        };
        Self {
            shared,
            messages,
            worker: Some(worker),
        }
    }

    /// Arms a new task; see [`SchedulerCore::arm`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::InvalidDuration`] or [`SchedulerError::InvalidTime`] for an out-of-range
    /// trigger.
    pub fn arm(&self, trigger: Trigger, action: A) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.arm(now, trigger, action))
    }

    /// Pauses an armed task; see [`SchedulerCore::pause`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] or [`SchedulerError::NotActive`].
    pub fn pause(&self, id: TaskId) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.pause(now, id))
    }

    /// Resumes a paused task; see [`SchedulerCore::resume`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] or [`SchedulerError::NotActive`].
    pub fn resume(&self, id: TaskId) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.resume(now, id))
    }

    /// Adds `ms` to a task's countdown; see [`SchedulerCore::extend`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::InvalidDuration`], [`SchedulerError::NotFound`] or
    /// [`SchedulerError::NotActive`].
    pub fn extend(&self, id: TaskId, ms: u64) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.extend(now, id, ms))
    }

    /// Cancels a task; see [`SchedulerCore::cancel`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] or [`SchedulerError::NotActive`].
    pub fn cancel(&self, id: TaskId) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.cancel(now, id))
    }

    /// Marks a task as failed, also after it fired; see [`SchedulerCore::fail`].
    ///
    /// # Errors
    ///
    /// [`SchedulerError::NotFound`] or [`SchedulerError::NotActive`].
    pub fn fail(&self, id: TaskId, message: String) -> Result<TaskInfo<A>, SchedulerError> {
        self.command(|core, now| core.fail(now, id, message))
    }

    /// Active tasks, soonest first; see [`SchedulerCore::list`].
    pub fn list(&self) -> Vec<TaskInfo<A>> {
        let mut core = self.shared.core.lock();
        let now = self.shared.clock.now();
        let events = core.advance(now);
        self.forward(events);
        core.list(now)
    }

    /// Runs `op` on the core at the current time, after advancing it, and queues the resulting
    /// events (plus `Changed` on success) for the worker.
    fn command<T>(
        &self,
        op: impl FnOnce(&mut SchedulerCore<A>, DateTime<Local>) -> Result<T, SchedulerError>,
    ) -> Result<T, SchedulerError> {
        let mut core = self.shared.core.lock();
        let now = self.shared.clock.now();
        let mut events = core.advance(now);
        let result = op(&mut core, now);
        if result.is_ok() {
            events.retain(|event| !matches!(event, SchedulerEvent::Changed(_)));
            events.push(SchedulerEvent::Changed(core.list(now)));
        }
        self.forward(events);
        result
    }

    /// Hands events to the worker. Called with the core locked: the worker drains its queue
    /// under the same lock before it advances, so events are delivered in the order they happened.
    fn forward(&self, events: Vec<SchedulerEvent<A>>) {
        if !events.is_empty() {
            // Fails only if the worker is gone, and then nobody is left to deliver to.
            let _ = self.messages.send(Message::Events(events));
        }
    }
}

impl<A> Drop for Scheduler<A> {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Stop);
        if let Some(worker) = self.worker.take() {
            if worker.thread().id() == thread::current().id() {
                // Dropped from inside `on_event`: joining would wait for ourselves. The worker
                // sees `Stop` as soon as the callback returns.
                return;
            }
            if worker.join().is_err() {
                log::error!("scheduler: the {THREAD_NAME} thread panicked");
            }
        }
    }
}

impl<A> fmt::Debug for Scheduler<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scheduler")
            .field("running", &self.worker.is_some())
            .finish_non_exhaustive()
    }
}

/// The worker loop: deliver events, then sleep until the next deadline, threshold, tick or
/// message.
fn run<A: Clone>(
    shared: &Shared<A>,
    inbox: &Receiver<Message<A>>,
    on_event: &impl Fn(SchedulerEvent<A>),
) {
    log::debug!("scheduler: worker started");
    let mut next_tick = None;
    let mut woken_by = None;
    loop {
        let step = step(shared, inbox, woken_by.take(), &mut next_tick);
        for event in step.events {
            dispatch(on_event, event);
        }
        if step.stop {
            break;
        }
        let received = match step.wake_at {
            Some(deadline) => inbox.recv_deadline(deadline),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        woken_by = match received {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
    log::debug!("scheduler: worker stopped");
}

/// One pass under the lock: collect queued command events, advance the core, add a `Tick` when
/// one is due and work out when to wake up next.
fn step<A: Clone>(
    shared: &Shared<A>,
    inbox: &Receiver<Message<A>>,
    woken_by: Option<Message<A>>,
    next_tick: &mut Option<Instant>,
) -> Step<A> {
    let mut core = shared.core.lock();
    let mut events = Vec::new();
    let mut stop = false;
    // Commands queue their events while holding the lock, so everything queued now happened
    // before the `advance` below.
    for message in woken_by.into_iter().chain(inbox.try_iter()) {
        match message {
            Message::Events(queued) => events.extend(queued),
            Message::Stop => stop = true,
        }
    }
    if stop {
        return Step {
            events,
            wake_at: None,
            stop,
        };
    }

    let now = shared.clock.now();
    let instant = Instant::now();
    events.extend(core.advance(now));
    let mut listed = events
        .iter()
        .any(|event| matches!(event, SchedulerEvent::Changed(_)));
    match core.soonest_armed_remaining_ms(now) {
        Some(remaining_ms) => {
            if !listed && next_tick.is_none_or(|at| instant >= at) {
                events.push(SchedulerEvent::Tick(core.list(now)));
                listed = true;
            }
            // A `Changed` carries the same list, so it restarts the tick period too.
            if listed {
                *next_tick = instant.checked_add(tick_delay(remaining_ms));
            }
        }
        None => *next_tick = None,
    }
    let wake_for_core = core
        .next_wakeup(now)
        .and_then(|wait| instant.checked_add(wait));
    let wake_at = match (wake_for_core, *next_tick) {
        (Some(core_at), Some(tick_at)) => Some(core_at.min(tick_at)),
        (core_at, tick_at) => core_at.or(tick_at),
    };
    Step {
        events,
        wake_at,
        stop: false,
    }
}

/// Delay until the next tick: just after the soonest countdown crosses its next whole second.
fn tick_delay(soonest_remaining_ms: u64) -> Duration {
    let to_boundary = match soonest_remaining_ms % TICK_INTERVAL_MS {
        0 => TICK_INTERVAL_MS,
        rest => rest,
    };
    Duration::from_millis(to_boundary + TICK_MARGIN_MS)
}

/// Delivers one event; a panicking callback is logged instead of killing the worker.
fn dispatch<A>(on_event: &impl Fn(SchedulerEvent<A>), event: SchedulerEvent<A>) {
    if panic::catch_unwind(AssertUnwindSafe(|| on_event(event))).is_err() {
        log::error!("scheduler: the event callback panicked; the scheduler keeps running");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_align_just_after_whole_seconds_of_the_soonest_countdown() {
        assert_eq!(tick_delay(60_000), Duration::from_millis(1_020));
        assert_eq!(tick_delay(59_999), Duration::from_millis(1_019));
        assert_eq!(tick_delay(59_980), Duration::from_millis(1_000));
        assert_eq!(tick_delay(59_500), Duration::from_millis(520));
        assert_eq!(tick_delay(1), Duration::from_millis(21));
    }

    #[test]
    fn scheduler_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Scheduler<String>>();
    }
}
