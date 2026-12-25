//! Run statistics behind [`Clicker::status`](crate::Clicker::status) and the delivery of status
//! callbacks on their own thread.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};

use super::rate::RateMeter;
use crate::types::{ClickerState, ClickerStatus, PauseReason, StopCondition, StopReason};

/// What the status reports as state; the countdown keeps its deadline so the remaining time is
/// always computed fresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Countdown { until: Instant },
    Running,
    Paused(PauseReason),
}

/// Counters of the current (or last) run.
#[derive(Debug)]
pub(crate) struct Stats {
    active: bool,
    phase: Phase,
    clicks: u64,
    /// When the run started: the end of its countdown (the first running or paused phase).
    started_at: Option<Instant>,
    /// When the run ended; the elapsed time stays frozen after it.
    stopped_at: Option<Instant>,
    stop: StopCondition,
    meter: RateMeter,
    last_stop: Option<StopReason>,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            active: false,
            phase: Phase::Idle,
            clicks: 0,
            started_at: None,
            stopped_at: None,
            stop: StopCondition::Never,
            meter: RateMeter::default(),
            last_stop: None,
        }
    }
}

impl Stats {
    /// Resets everything for a new run.
    pub(crate) fn begin(&mut self, stop: StopCondition, phase: Phase, now: Instant) {
        self.active = true;
        self.phase = Phase::Idle;
        self.clicks = 0;
        self.started_at = None;
        self.stopped_at = None;
        self.stop = stop;
        self.meter.clear();
        self.last_stop = None;
        self.set_phase(phase, now);
    }

    /// Changes the phase. The run's clock starts when its countdown ends (the first running or paused
    /// phase) and keeps going through every pause.
    pub(crate) fn set_phase(&mut self, phase: Phase, now: Instant) {
        if self.active && self.started_at.is_none() && matches!(phase, Phase::Running | Phase::Paused(_)) {
            self.started_at = Some(now);
        }
        self.phase = phase;
    }

    pub(crate) fn record_click(&mut self, at: Instant) {
        self.clicks += 1;
        self.meter.record(at);
    }

    pub(crate) fn finish(&mut self, reason: StopReason, now: Instant) {
        if self.started_at.is_some() && self.stopped_at.is_none() {
            self.stopped_at = Some(now);
        }
        self.set_phase(Phase::Idle, now);
        self.active = false;
        self.last_stop = Some(reason);
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn clicks(&self) -> u64 {
        self.clicks
    }

    /// Time since the run started (the end of its countdown), pauses included; frozen once it ended.
    pub(crate) fn elapsed(&self, now: Instant) -> Duration {
        self.started_at
            .map_or(Duration::ZERO, |start| self.stopped_at.unwrap_or(now).saturating_duration_since(start))
    }

    pub(crate) fn snapshot(&self, now: Instant) -> ClickerStatus {
        let elapsed_ms = millis(self.elapsed(now));
        let state = match self.phase {
            Phase::Idle => ClickerState::Idle,
            Phase::Countdown { until } => {
                let left = until.saturating_duration_since(now);
                ClickerState::Countdown { remaining_ms: u64::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX) }
            }
            Phase::Running => ClickerState::Running,
            Phase::Paused(reason) => ClickerState::Paused { reason },
        };
        let (remaining_ms, remaining_clicks) = match self.stop {
            StopCondition::Never => (None, None),
            StopCondition::AfterMs { ms } => (Some(ms.saturating_sub(elapsed_ms)), None),
            StopCondition::AfterClicks { clicks } => (None, Some(clicks.saturating_sub(self.clicks))),
        };
        ClickerStatus {
            state,
            clicks: self.clicks,
            elapsed_ms,
            cps: if self.active { self.meter.cps(now) } else { 0.0 },
            remaining_ms,
            remaining_clicks,
            last_stop: self.last_stop.clone(),
        }
    }
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Upper bound of undelivered statuses kept for a slow callback.
const MAX_QUEUED: usize = 32;

pub(crate) type StatusCallback = Arc<dyn Fn(&ClickerStatus) + Send + Sync>;

struct SinkShared {
    callback: StatusCallback,
    queue: Mutex<SinkQueue>,
    cv: Condvar,
}

#[derive(Default)]
struct SinkQueue {
    items: VecDeque<ClickerStatus>,
    shutdown: bool,
}

/// Delivers statuses to the user callback.
///
/// Normally on a dedicated `afkit-clicker-status` thread, so a slow or blocking callback (UI
/// IPC, tray updates) can never delay a click or a stop. Consecutive statuses with the same
/// state are coalesced while the callback is busy, so every state transition is delivered and
/// the queue stays small. Tests may deliver inline on the engine thread for determinism.
pub(crate) struct StatusSink {
    shared: Arc<SinkShared>,
    thread: Option<JoinHandle<()>>,
}

impl StatusSink {
    pub(crate) fn new(callback: StatusCallback, inline: bool) -> Self {
        let shared = Arc::new(SinkShared { callback, queue: Mutex::new(SinkQueue::default()), cv: Condvar::new() });
        let thread = if inline {
            None
        } else {
            let worker = Arc::clone(&shared);
            match thread::Builder::new().name("afkit-clicker-status".into()).spawn(move || dispatch_loop(&worker)) {
                Ok(handle) => Some(handle),
                Err(err) => {
                    log::error!("cannot start the status thread, statuses are delivered inline: {err}");
                    None
                }
            }
        };
        Self { shared, thread }
    }

    pub(crate) fn emitter(&self) -> StatusEmitter {
        StatusEmitter { shared: Arc::clone(&self.shared), threaded: self.thread.is_some() }
    }
}

impl Drop for StatusSink {
    fn drop(&mut self) {
        self.shared.queue.lock().shutdown = true;
        self.shared.cv.notify_all();
        if let Some(handle) = self.thread.take() {
            // Never join ourselves (the clicker dropped from its own status callback).
            if handle.thread().id() != thread::current().id() && handle.join().is_err() {
                log::error!("the status thread panicked");
            }
        }
    }
}

/// Publishing side of a [`StatusSink`], owned by the engine thread.
pub(crate) struct StatusEmitter {
    shared: Arc<SinkShared>,
    threaded: bool,
}

impl StatusEmitter {
    pub(crate) fn publish(&self, status: ClickerStatus) {
        if !self.threaded {
            call_guarded(&self.shared.callback, &status);
            return;
        }
        let mut queue = self.shared.queue.lock();
        match queue.items.back_mut() {
            Some(last) if last.state == status.state => *last = status,
            _ => {
                queue.items.push_back(status);
                if queue.items.len() > MAX_QUEUED {
                    queue.items.pop_front();
                }
            }
        }
        drop(queue);
        self.shared.cv.notify_one();
    }
}

fn dispatch_loop(shared: &SinkShared) {
    loop {
        let status = {
            let mut queue = shared.queue.lock();
            loop {
                if let Some(status) = queue.items.pop_front() {
                    break status;
                }
                if queue.shutdown {
                    return;
                }
                shared.cv.wait(&mut queue);
            }
        };
        call_guarded(&shared.callback, &status);
    }
}

fn call_guarded(callback: &StatusCallback, status: &ClickerStatus) {
    if catch_unwind(AssertUnwindSafe(|| callback(status))).is_err() {
        log::error!("the clicker status callback panicked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn elapsed_time_starts_after_the_countdown_and_runs_through_pauses() {
        let t0 = Instant::now();
        let mut stats = Stats::default();
        stats.begin(StopCondition::AfterMs { ms: 1_000 }, Phase::Countdown { until: t0 + 300 * MS }, t0);
        let s = stats.snapshot(t0 + 100 * MS);
        assert_eq!(s.state, ClickerState::Countdown { remaining_ms: 200 });
        assert_eq!((s.elapsed_ms, s.remaining_ms, s.remaining_clicks), (0, Some(1_000), None));
        stats.set_phase(Phase::Running, t0 + 300 * MS);
        stats.set_phase(Phase::Paused(PauseReason::UserMoving), t0 + 500 * MS);
        assert_eq!(stats.elapsed(t0 + 900 * MS), 600 * MS, "a pause does not stop the clock");
        stats.set_phase(Phase::Running, t0 + 900 * MS);
        let s = stats.snapshot(t0 + 1_000 * MS);
        assert_eq!(s.state, ClickerState::Running);
        assert_eq!((s.elapsed_ms, s.remaining_ms), (700, Some(300)));
        stats.finish(StopReason::Stopped, t0 + 1_100 * MS);
        let s = stats.snapshot(t0 + 5_000 * MS);
        assert_eq!(s.state, ClickerState::Idle);
        assert_eq!(s.elapsed_ms, 800, "time stops counting when the run ends");
        assert_eq!(s.last_stop, Some(StopReason::Stopped));
        assert_eq!(s.cps, 0.0);
        assert!(!stats.is_active());
    }

    #[test]
    fn countdown_remaining_rounds_up() {
        let t0 = Instant::now();
        let mut stats = Stats::default();
        stats.begin(StopCondition::Never, Phase::Countdown { until: t0 + 3_000 * MS }, t0);
        assert_eq!(stats.snapshot(t0 + Duration::from_micros(1)).state, ClickerState::Countdown { remaining_ms: 3_000 });
        assert_eq!(stats.snapshot(t0 + 2_999 * MS).state, ClickerState::Countdown { remaining_ms: 1 });
        assert_eq!(stats.snapshot(t0 + 4_000 * MS).state, ClickerState::Countdown { remaining_ms: 0 });
    }

    #[test]
    fn click_counters_and_restart_reset() {
        let t0 = Instant::now();
        let mut stats = Stats::default();
        stats.begin(StopCondition::AfterClicks { clicks: 5 }, Phase::Running, t0);
        for i in 0..3 {
            stats.record_click(t0 + 100 * MS * i);
        }
        let s = stats.snapshot(t0 + 250 * MS);
        assert_eq!((s.clicks, s.remaining_clicks, s.remaining_ms), (3, Some(2), None));
        assert!((s.cps - 10.0).abs() < 1e-9);
        stats.finish(StopReason::Finished, t0 + 300 * MS);
        stats.begin(StopCondition::Never, Phase::Running, t0 + 400 * MS);
        let s = stats.snapshot(t0 + 400 * MS);
        assert_eq!((s.clicks, s.elapsed_ms, s.last_stop), (0, 0, None));
        assert!(stats.is_active());
    }

    #[test]
    fn threaded_sink_delivers_in_order_and_coalesces_equal_states() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let gate = Arc::new(AtomicBool::new(false));
        let (log, open) = (Arc::clone(&seen), Arc::clone(&gate));
        let sink = StatusSink::new(
            Arc::new(move |s: &ClickerStatus| {
                while !open.load(Ordering::SeqCst) {
                    thread::sleep(MS);
                }
                log.lock().push((s.state, s.clicks));
            }),
            false,
        );
        let emitter = sink.emitter();
        let status = |state, clicks| ClickerStatus { state, clicks, ..Default::default() };
        // The first status is picked up at once and blocks in the gated callback.
        emitter.publish(status(ClickerState::Countdown { remaining_ms: 5 }, 0));
        thread::sleep(20 * MS);
        for clicks in 1..=50 {
            emitter.publish(status(ClickerState::Running, clicks));
        }
        emitter.publish(status(ClickerState::Paused { reason: PauseReason::OverOwnWindow }, 50));
        emitter.publish(status(ClickerState::Running, 51));
        emitter.publish(status(ClickerState::Idle, 51));
        gate.store(true, Ordering::SeqCst);
        drop(sink); // drains the queue before joining
        let seen = seen.lock().clone();
        assert_eq!(
            seen,
            vec![
                (ClickerState::Countdown { remaining_ms: 5 }, 0),
                (ClickerState::Running, 50),
                (ClickerState::Paused { reason: PauseReason::OverOwnWindow }, 50),
                (ClickerState::Running, 51),
                (ClickerState::Idle, 51),
            ]
        );
    }

    #[test]
    fn panicking_callback_is_contained() {
        let calls = Arc::new(Mutex::new(0));
        let counter = Arc::clone(&calls);
        let sink = StatusSink::new(
            Arc::new(move |_: &ClickerStatus| {
                *counter.lock() += 1;
                panic!("ui bug");
            }),
            false,
        );
        let emitter = sink.emitter();
        emitter.publish(ClickerStatus::default());
        emitter.publish(ClickerStatus { state: ClickerState::Running, ..Default::default() });
        drop(sink);
        assert_eq!(*calls.lock(), 2);
    }
}
