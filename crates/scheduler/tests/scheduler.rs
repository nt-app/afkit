//! Real-time behaviour of the threaded `Scheduler`. Each test finishes in well under 2 s.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use afkit_scheduler::{
    Clock, Scheduler, SchedulerConfig, SchedulerError, SchedulerEvent, SystemClock, TaskInfo,
    TaskState, Trigger,
};
use chrono::{DateTime, Local, TimeDelta, TimeZone};
use parking_lot::Mutex;

type Event = SchedulerEvent<&'static str>;
type Events = mpsc::Receiver<Event>;

const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;

/// How long a command may take to be reflected by an event (generous for loaded CI machines).
const PROMPT: Duration = Duration::from_millis(500);

/// A clock that only moves when the test says so.
struct ManualClock(Mutex<DateTime<Local>>);

impl ManualClock {
    fn new() -> Arc<Self> {
        let start = Local
            .with_ymd_and_hms(2026, 1, 15, 10, 0, 0)
            .single()
            .expect("unambiguous local time");
        Arc::new(Self(Mutex::new(start)))
    }

    fn advance(&self, ms: u64) {
        let mut now = self.0.lock();
        *now += TimeDelta::milliseconds(i64::try_from(ms).expect("small duration"));
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Local> {
        *self.0.lock()
    }
}

fn spawn(clock: Arc<dyn Clock>) -> (Scheduler<&'static str>, Events) {
    let (sender, events) = mpsc::channel();
    let scheduler = Scheduler::new(SchedulerConfig::default(), clock, move |event| {
        let _ = sender.send(event);
    });
    (scheduler, events)
}

/// Waits up to `timeout` for an event that `pick` accepts, skipping the others.
fn wait_for<T>(
    events: &Events,
    timeout: Duration,
    mut pick: impl FnMut(Event) -> Option<T>,
) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        match events.recv_timeout(left) {
            Ok(event) => {
                if let Some(found) = pick(event) {
                    return Some(found);
                }
            }
            Err(_) => return None,
        }
    }
}

/// The next `Changed` payload, skipping ticks; fails the test if it does not come promptly.
fn next_changed(events: &Events) -> Vec<TaskInfo<&'static str>> {
    wait_for(events, PROMPT, |event| match event {
        SchedulerEvent::Changed(tasks) => Some(tasks),
        _ => None,
    })
    .expect("Changed arrives promptly")
}

fn states(tasks: &[TaskInfo<&'static str>]) -> Vec<TaskState> {
    tasks.iter().map(|task| task.state).collect()
}

#[test]
fn fires_on_the_worker_thread_after_the_deadline() {
    let (sender, events) = mpsc::channel();
    let scheduler = Scheduler::new(
        SchedulerConfig::default(),
        Arc::new(SystemClock),
        move |event: Event| {
            let thread = thread::current().name().map(str::to_owned);
            let _ = sender.send((event, thread));
        },
    );
    let started = Instant::now();
    let task = scheduler.arm(Trigger::After { ms: 1_000 }, "lock").unwrap();

    let (event, thread) = events.recv_timeout(PROMPT).expect("Changed after arm");
    assert_eq!(thread.as_deref(), Some("afkit-scheduler"));
    assert_eq!(event, SchedulerEvent::Changed(vec![task.clone()]));

    let fired = loop {
        match events
            .recv_timeout(Duration::from_secs(2))
            .expect("Fire within 2 s")
            .0
        {
            SchedulerEvent::Fire(fired) => break fired,
            SchedulerEvent::Tick(_) => {}
            other => panic!("unexpected event before Fire: {other:?}"),
        }
    };
    let elapsed = started.elapsed();
    assert_eq!(fired.id, task.id);
    assert_eq!(fired.state, TaskState::Fired);
    assert!(
        elapsed >= Duration::from_millis(900),
        "fired too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_millis(1_800),
        "fired too late: {elapsed:?}"
    );

    let (event, _) = events.recv_timeout(PROMPT).expect("Changed after Fire");
    assert_eq!(event, SchedulerEvent::Changed(vec![]));
    assert!(scheduler.list().is_empty());
}

#[test]
fn commands_wake_the_worker_immediately() {
    let clock = ManualClock::new();
    let (scheduler, events) = spawn(clock.clone());

    let task = scheduler.arm(Trigger::After { ms: HOUR }, "kill").unwrap();
    assert_eq!(next_changed(&events), vec![task.clone()]);

    clock.advance(10 * MIN);
    let paused = scheduler.pause(task.id).unwrap();
    assert_eq!(paused.remaining_ms, 50 * MIN);
    assert_eq!(next_changed(&events), vec![paused.clone()]);

    let extended = scheduler.extend(task.id, 10 * MIN).unwrap();
    assert_eq!(extended.remaining_ms, 60 * MIN);
    assert_eq!(next_changed(&events), vec![extended]);

    let resumed = scheduler.resume(task.id).unwrap();
    assert_eq!(states(&next_changed(&events)), vec![TaskState::Armed]);
    assert_eq!(scheduler.list(), vec![resumed]);

    let cancelled = scheduler.cancel(task.id).unwrap();
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert_eq!(next_changed(&events), vec![]);

    // Failed commands report the error and emit nothing.
    assert_eq!(
        scheduler.cancel(task.id),
        Err(SchedulerError::NotActive {
            id: task.id,
            state: TaskState::Cancelled
        })
    );
    assert_eq!(
        scheduler.arm(Trigger::After { ms: 10 }, "x"),
        Err(SchedulerError::InvalidDuration { ms: 10 })
    );
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn ticks_about_once_per_second_while_armed() {
    let (scheduler, events) = spawn(Arc::new(SystemClock));
    let task = scheduler.arm(Trigger::After { ms: HOUR }, "x").unwrap();
    next_changed(&events);
    let listed_at = Instant::now();

    let ticked = wait_for(&events, Duration::from_millis(1_500), |event| match event {
        SchedulerEvent::Tick(tasks) => Some(tasks),
        other => panic!("unexpected event: {other:?}"),
    })
    .expect("a Tick within 1.5 s");
    let interval = listed_at.elapsed();
    assert!(
        interval >= Duration::from_millis(500),
        "tick too early: {interval:?}"
    );
    assert_eq!(ticked.len(), 1);
    assert_eq!(ticked[0].id, task.id);
    assert_eq!(ticked[0].state, TaskState::Armed);
    assert!(ticked[0].remaining_ms < HOUR);
}

#[test]
fn paused_tasks_do_not_tick() {
    let (scheduler, events) = spawn(Arc::new(SystemClock));
    let task = scheduler.arm(Trigger::After { ms: HOUR }, "x").unwrap();
    next_changed(&events);
    scheduler.pause(task.id).unwrap();
    assert_eq!(states(&next_changed(&events)), vec![TaskState::Paused]);
    match events.recv_timeout(Duration::from_millis(1_300)) {
        Err(RecvTimeoutError::Timeout) => {}
        other => panic!("expected silence while paused, got {other:?}"),
    }
}

#[test]
fn the_worker_follows_the_injected_clock() {
    let clock = ManualClock::new();
    let (scheduler, events) = spawn(clock.clone());
    let task = scheduler.arm(Trigger::After { ms: 5 * MIN }, "x").unwrap();
    next_changed(&events);

    // 45 s left: the worker notices on its own (it wakes at least once per second while armed)
    // and reports only the smallest threshold reached; 5 min is not below the total.
    clock.advance(4 * MIN + 15_000);
    let (warned, threshold_ms) =
        wait_for(&events, Duration::from_millis(1_500), |event| match event {
            SchedulerEvent::Warning { task, threshold_ms } => Some((task, threshold_ms)),
            SchedulerEvent::Tick(_) => None,
            other => panic!("unexpected event: {other:?}"),
        })
        .expect("a Warning within 1.5 s");
    assert_eq!(threshold_ms, MIN);
    assert_eq!(warned.id, task.id);
    assert_eq!(warned.remaining_ms, 45_000);

    // Just past the deadline (2 s late, within the late-rewarn tolerance): `list` advances the
    // core, so the task is already gone and the Fire is delivered right away.
    clock.advance(47_000);
    assert!(scheduler.list().is_empty());
    let fired = wait_for(&events, PROMPT, |event| match event {
        SchedulerEvent::Fire(task) => Some(task),
        SchedulerEvent::Tick(_) => None,
        other => panic!("unexpected event: {other:?}"),
    })
    .expect("Fire right after list");
    assert_eq!(fired.id, task.id);
    assert_eq!(next_changed(&events), vec![]);
}

#[test]
fn a_command_on_an_overdue_task_sees_it_finished_first() {
    let clock = ManualClock::new();
    let (scheduler, events) = spawn(clock.clone());
    let task = scheduler.arm(Trigger::After { ms: MIN }, "x").unwrap();
    next_changed(&events);

    // Hours later (the PC slept): the deadline is long past, so the task is missed, not paused.
    clock.advance(3 * HOUR);
    assert_eq!(
        scheduler.pause(task.id),
        Err(SchedulerError::NotActive {
            id: task.id,
            state: TaskState::Missed
        })
    );
    let missed = wait_for(&events, PROMPT, |event| match event {
        SchedulerEvent::Missed(task) => Some(task),
        SchedulerEvent::Tick(_) => None,
        other => panic!("unexpected event: {other:?}"),
    })
    .expect("Missed right after the command");
    assert_eq!(missed.id, task.id);
    assert_eq!(next_changed(&events), vec![]);
}

#[test]
fn the_fire_callback_can_report_failure_without_deadlock() {
    let clock = ManualClock::new();
    let handle: Arc<OnceLock<Weak<Scheduler<&'static str>>>> = Arc::new(OnceLock::new());
    let (sender, outcomes) = mpsc::channel();
    let scheduler = {
        let handle = Arc::clone(&handle);
        Arc::new(Scheduler::new(
            SchedulerConfig::default(),
            clock.clone(),
            move |event: Event| {
                if let SchedulerEvent::Fire(task) = &event {
                    if let Some(scheduler) = handle.get().and_then(Weak::upgrade) {
                        let result = scheduler.fail(task.id, "access denied".to_owned());
                        let _ = sender.send(Err(result));
                    }
                }
                let _ = sender.send(Ok(event));
            },
        ))
    };
    handle.set(Arc::downgrade(&scheduler)).expect("set once");

    let task = scheduler.arm(Trigger::After { ms: MIN }, "power").unwrap();
    clock.advance(MIN);
    assert!(scheduler.list().is_empty());

    let failed =
        wait_for_outcome(&outcomes, Result::err).expect("fail() returns inside the callback");
    let failed = failed.expect("fail after Fire succeeds");
    assert_eq!(failed.id, task.id);
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.error.as_deref(), Some("access denied"));

    // The Fire itself is delivered, then a Changed for the failure.
    let mut fired = false;
    let changed = wait_for_outcome(&outcomes, |outcome| match outcome {
        Ok(SchedulerEvent::Fire(task)) => {
            fired = task.id == failed.id;
            None
        }
        Ok(SchedulerEvent::Changed(tasks)) if fired => Some(tasks),
        _ => None,
    })
    .expect("Changed after the failure");
    assert!(changed.is_empty());
}

type Outcome = Result<Event, Result<TaskInfo<&'static str>, SchedulerError>>;

fn wait_for_outcome<T>(
    outcomes: &mpsc::Receiver<Outcome>,
    mut pick: impl FnMut(Outcome) -> Option<T>,
) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        if let Some(found) = pick(outcomes.recv_timeout(left).ok()?) {
            return Some(found);
        }
    }
}

#[test]
fn drop_stops_the_worker() {
    let (scheduler, events) = spawn(Arc::new(SystemClock));
    scheduler.arm(Trigger::After { ms: HOUR }, "x").unwrap();
    let started = Instant::now();
    drop(scheduler);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "drop took {:?}",
        started.elapsed()
    );
    // The worker has exited, so the callback and its sender are gone.
    loop {
        match events.recv_timeout(Duration::from_secs(1)) {
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("the worker is still running"),
        }
    }
}

#[test]
fn dropping_the_last_handle_inside_the_callback_does_not_deadlock() {
    let slot: Arc<Mutex<Option<Arc<Scheduler<&'static str>>>>> = Arc::new(Mutex::new(None));
    let (gate, gate_opened) = mpsc::channel::<()>();
    let (sender, events) = mpsc::channel();
    let scheduler = {
        let slot = Arc::clone(&slot);
        Arc::new(Scheduler::new(
            SchedulerConfig::default(),
            Arc::new(SystemClock),
            move |event: Event| {
                if matches!(event, SchedulerEvent::Changed(_)) {
                    // Wait until the test let go of its handle, then drop the last one here.
                    let _ = gate_opened.recv_timeout(Duration::from_secs(2));
                    let last = slot.lock().take();
                    drop(last);
                }
                let _ = sender.send(event);
            },
        ))
    };
    *slot.lock() = Some(Arc::clone(&scheduler));
    scheduler.arm(Trigger::After { ms: HOUR }, "x").unwrap();
    drop(scheduler);
    gate.send(()).unwrap();

    let started = Instant::now();
    loop {
        match events.recv_timeout(Duration::from_secs(2)) {
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("the worker did not stop"),
        }
    }
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_panicking_callback_does_not_stop_the_scheduler() {
    let panicked = Arc::new(AtomicBool::new(false));
    let (sender, events) = mpsc::channel();
    let scheduler = {
        let panicked = Arc::clone(&panicked);
        Scheduler::new(
            SchedulerConfig::default(),
            ManualClock::new(),
            move |event: Event| {
                if !panicked.swap(true, Ordering::SeqCst) {
                    panic!("callback failure provoked by the test");
                }
                let _ = sender.send(event);
            },
        )
    };
    scheduler.arm(Trigger::After { ms: HOUR }, "first").unwrap();
    scheduler
        .arm(Trigger::After { ms: HOUR }, "second")
        .unwrap();
    let tasks = next_changed(&events);
    assert!(panicked.load(Ordering::SeqCst));
    assert_eq!(tasks.len(), 2);
}
