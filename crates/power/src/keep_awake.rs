//! [`KeepAwake`]: holds `ES_CONTINUOUS | ES_SYSTEM_REQUIRED` on a dedicated thread.

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState,
};

const THREAD_NAME: &str = "afkit-keep-awake";

/// Keeps Windows from idling to sleep while enabled, so armed timers can fire.
///
/// While enabled, a dedicated thread (`afkit-keep-awake`) holds `ES_CONTINUOUS | ES_SYSTEM_REQUIRED` through
/// `SetThreadExecutionState`; disabling clears it with `ES_CONTINUOUS`. A dedicated thread is needed because
/// the execution state belongs to the thread that set it: setting it from whatever thread happens to run an
/// IPC command would leak it or clear the wrong one. The display may still turn off, and an explicit sleep
/// (Start → Sleep, the power button, a lid, [`crate::execute`]) is not prevented. `powercfg /requests` lists
/// the request as `SYSTEM: [PROCESS] …\afkit.exe` while enabled.
///
/// [`set`](Self::set) is cheap and non-blocking; the thread applies changes asynchronously. Dropping the value
/// clears the state and joins the thread. The type is `Send + Sync`, so it can live in shared app state.
pub struct KeepAwake {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    /// What the owner asked for.
    requested: bool,
    /// What the worker thread last applied.
    applied: bool,
    /// The previous execution state returned by the worker's last `SetThreadExecutionState` call (0 = failed).
    previous: u32,
    /// Number of `SetThreadExecutionState` calls made by the worker.
    calls: u64,
    stop: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // The state is plain data and stays consistent even if a holder panicked.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeepAwake {
    /// Creates a disabled keep-awake and starts its thread.
    ///
    /// If the thread cannot be started (out of resources), the error is logged and [`set`](Self::set) only
    /// records the request.
    #[must_use]
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || run(&worker_shared))
            .map_err(|error| log::error!("failed to start the {THREAD_NAME} thread: {error}"))
            .ok();
        Self { shared, worker }
    }

    /// Enables or disables keep-awake. Repeating the current value does nothing.
    pub fn set(&self, enabled: bool) {
        let changed = {
            let mut state = self.shared.lock();
            let changed = state.requested != enabled;
            state.requested = enabled;
            changed
        };
        if changed {
            self.shared.changed.notify_all();
            log::info!("keep-awake {}", if enabled { "enabled" } else { "disabled" });
        }
    }

    /// Whether keep-awake is currently requested (the last value passed to [`set`](Self::set)).
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.shared.lock().requested
    }

    /// Test hook: waits until the worker has applied `enabled`; returns the previous execution state the OS
    /// reported for that change and the number of calls made so far, or `None` on timeout.
    #[cfg(test)]
    fn wait_applied(&self, enabled: bool, timeout: std::time::Duration) -> Option<(u32, u64)> {
        let state = self.shared.lock();
        let (state, result) = self
            .shared
            .changed
            .wait_timeout_while(state, timeout, |s| s.applied != enabled || s.requested != enabled)
            .unwrap_or_else(PoisonError::into_inner);
        (!result.timed_out()).then_some((state.previous, state.calls))
    }
}

impl Default for KeepAwake {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for KeepAwake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.shared.lock();
        f.debug_struct("KeepAwake")
            .field("requested", &state.requested)
            .field("applied", &state.applied)
            .field("running", &self.worker.is_some())
            .finish()
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                log::error!("the {THREAD_NAME} thread panicked");
            }
        }
    }
}

/// `ES_CONTINUOUS | ES_SYSTEM_REQUIRED` when enabled, plain `ES_CONTINUOUS` (clear) otherwise.
fn execution_state(enabled: bool) -> EXECUTION_STATE {
    if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    }
}

/// The worker loop: applies every change of `requested`, clears the state before exiting.
fn run(shared: &Shared) {
    let mut applied = false;
    loop {
        let wanted = {
            let mut state = shared.lock();
            while state.requested == applied && !state.stop {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.stop {
                break;
            }
            state.requested
        };
        let previous = apply(wanted);
        applied = wanted;
        let mut state = shared.lock();
        state.applied = applied;
        state.previous = previous;
        state.calls += 1;
        shared.changed.notify_all();
    }
    if applied {
        apply(false);
    }
}

/// Sets this thread's execution state; returns the previous one (0 when the call failed, which only happens
/// for invalid flags).
fn apply(enabled: bool) -> u32 {
    // SAFETY: plain FFI call with valid flags; it only affects the calling (worker) thread's execution state.
    let previous = unsafe { SetThreadExecutionState(execution_state(enabled)) };
    if previous.0 == 0 {
        log::error!("SetThreadExecutionState({enabled}) failed");
    }
    previous.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const WAIT: Duration = Duration::from_secs(10);
    const HELD: u32 = ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0;

    #[test]
    fn flags_are_continuous_system_required() {
        assert_eq!(execution_state(true).0, 0x8000_0001);
        assert_eq!(execution_state(false).0, 0x8000_0000);
        // Never the display or away-mode flags.
        for enabled in [false, true] {
            assert_eq!(execution_state(enabled).0 & !HELD, 0);
        }
    }

    #[test]
    fn starts_disabled() {
        let keep_awake = KeepAwake::new();
        assert!(!keep_awake.enabled());
        assert!(KeepAwake::default().worker.is_some());
    }

    #[test]
    fn toggling_reaches_the_os() {
        let keep_awake = KeepAwake::new();
        keep_awake.set(true);
        assert!(keep_awake.enabled());
        let (_, calls_on) = keep_awake.wait_applied(true, WAIT).expect("enabled in time");
        assert_eq!(calls_on, 1);

        keep_awake.set(false);
        assert!(!keep_awake.enabled());
        let (previous, calls_off) = keep_awake.wait_applied(false, WAIT).expect("disabled in time");
        assert_eq!(calls_off, 2);
        // The OS confirms that ES_CONTINUOUS | ES_SYSTEM_REQUIRED was in effect on the worker thread.
        assert_eq!(previous, HELD);

        keep_awake.set(true);
        let (previous, _) = keep_awake.wait_applied(true, WAIT).expect("re-enabled in time");
        assert_eq!(previous, ES_CONTINUOUS.0, "cleared state before re-enabling");
    }

    #[test]
    fn repeating_a_value_is_a_no_op() {
        let keep_awake = KeepAwake::new();
        keep_awake.set(false);
        keep_awake.set(false);
        keep_awake.set(true);
        keep_awake.set(true);
        let (_, calls) = keep_awake.wait_applied(true, WAIT).expect("enabled in time");
        assert_eq!(calls, 1);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(keep_awake.shared.lock().calls, 1);
    }

    #[test]
    fn rapid_toggles_settle_on_the_last_value() {
        let keep_awake = KeepAwake::new();
        for i in 0..1000 {
            keep_awake.set(i % 2 == 0);
        }
        // Last call was set(false) (i = 999).
        assert!(!keep_awake.enabled());
        keep_awake.set(true);
        keep_awake.wait_applied(true, WAIT).expect("settled on enabled");
        keep_awake.set(false);
        keep_awake.wait_applied(false, WAIT).expect("settled on disabled");
    }

    #[test]
    fn concurrent_setters_are_safe() {
        let keep_awake = Arc::new(KeepAwake::new());
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let keep_awake = Arc::clone(&keep_awake);
                thread::spawn(move || {
                    for i in 0..200 {
                        keep_awake.set((i + n) % 3 == 0);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("setter thread");
        }
        keep_awake.set(true);
        keep_awake.wait_applied(true, WAIT).expect("enabled after contention");
    }

    #[test]
    fn drop_joins_the_thread_promptly_while_enabled() {
        let keep_awake = KeepAwake::new();
        keep_awake.set(true);
        keep_awake.wait_applied(true, WAIT).expect("enabled in time");
        let started = Instant::now();
        drop(keep_awake);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn drop_without_ever_enabling_is_prompt() {
        let started = Instant::now();
        drop(KeepAwake::new());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn worker_thread_is_named() {
        let keep_awake = KeepAwake::new();
        let name = keep_awake
            .worker
            .as_ref()
            .and_then(|w| w.thread().name().map(str::to_owned));
        assert_eq!(name.as_deref(), Some("afkit-keep-awake"));
    }

    #[test]
    fn debug_shows_the_state() {
        let keep_awake = KeepAwake::new();
        keep_awake.set(true);
        let text = format!("{keep_awake:?}");
        assert!(text.contains("requested: true"), "{text}");
    }
}
