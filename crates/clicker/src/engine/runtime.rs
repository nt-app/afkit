//! Time and waiting for the engine thread.
//!
//! The engine never sleeps directly: it asks a [`Runtime`] for the time and to wait until a
//! deadline or a notification. Production uses [`WinRuntime`] (high-resolution waitable timer
//! plus a short spin for ±1 ms accuracy); tests use a virtual clock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE, SetEvent,
    SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::PCWSTR;

use crate::win::OwnedHandle;

/// Time source and blocking primitive of the engine thread.
pub(crate) trait Runtime: Send + Sync + 'static {
    /// The current instant.
    fn now(&self) -> Instant;
    /// Blocks until `deadline` (forever when `None`) or until [`notify`](Self::notify) is called.
    /// `precise` asks for ±1 ms wake-up accuracy (click timing); otherwise a late wake-up of a
    /// few milliseconds is fine (status ticks). Spurious early returns are allowed.
    fn wait(&self, deadline: Option<Instant>, precise: bool);
    /// Wakes the waiting thread (or makes its next wait return immediately).
    fn notify(&self);
}

/// Smallest and largest spin margin with a high-resolution timer.
const MIN_MARGIN: Duration = Duration::from_micros(300);
const MAX_MARGIN_HIGH_RES: Duration = Duration::from_millis(2);
/// A classic waitable timer wakes on the system tick (up to ~15.6 ms late).
const MAX_MARGIN_LOW_RES: Duration = Duration::from_millis(16);
/// Extra spin time on top of the observed timer lateness.
const MARGIN_HEADROOM: Duration = Duration::from_micros(200);

/// Production runtime: an auto-reset event for notifications and a waitable timer for deadlines.
///
/// Precise waits sleep on the timer until shortly before the deadline and spin the rest. The
/// spin margin adapts to the lateness the timer actually shows (it grows at once when the timer
/// is late and decays slowly), so on a typical machine the engine spins well under a millisecond
/// per click and the CPU stays near zero for intervals of 50 ms and more.
pub(crate) struct WinRuntime {
    wake: Option<OwnedHandle>,
    timer: Option<OwnedHandle>,
    max_margin: Duration,
    notified: AtomicBool,
    margin_ns: AtomicU64,
}

impl WinRuntime {
    pub(crate) fn new() -> Self {
        // SAFETY: unnamed auto-reset event without security attributes; the result is checked.
        let wake = match unsafe { CreateEventW(None, false, false, PCWSTR::null()) } {
            Ok(handle) => Some(OwnedHandle::new(handle)),
            Err(err) => {
                log::error!("CreateEventW failed, the engine falls back to polling: {err}");
                None
            }
        };
        let create_timer = |flags: u32| {
            // SAFETY: unnamed timer without security attributes; the result is checked.
            unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), flags, TIMER_ALL_ACCESS.0) }.map(OwnedHandle::new)
        };
        let (timer, max_margin) = match create_timer(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION) {
            Ok(timer) => (Some(timer), MAX_MARGIN_HIGH_RES),
            Err(err) => {
                // Windows 10 before 1803.
                log::warn!("high-resolution timer unavailable ({err}); click timing will be coarser");
                match create_timer(0) {
                    Ok(timer) => (Some(timer), MAX_MARGIN_LOW_RES),
                    Err(err) => {
                        log::error!("CreateWaitableTimerExW failed: {err}");
                        (None, MAX_MARGIN_LOW_RES)
                    }
                }
            }
        };
        let initial = Duration::from_millis(1).min(max_margin);
        Self {
            wake,
            timer,
            max_margin,
            notified: AtomicBool::new(false),
            margin_ns: AtomicU64::new(initial.as_nanos() as u64),
        }
    }

    fn margin(&self) -> Duration {
        Duration::from_nanos(self.margin_ns.load(Ordering::Relaxed))
    }

    /// Adapts the spin margin to how late the timer fired.
    fn learn(&self, lateness: Duration) {
        let decayed = self.margin().mul_f64(15.0 / 16.0);
        let next = (lateness + MARGIN_HEADROOM).max(decayed).clamp(MIN_MARGIN, self.max_margin);
        self.margin_ns.store(next.as_nanos() as u64, Ordering::Relaxed);
    }

    fn spin_until(&self, deadline: Instant) {
        while Instant::now() < deadline {
            if self.notified.load(Ordering::Acquire) {
                return;
            }
            std::hint::spin_loop();
        }
    }

    /// Sleeps for about `duration` or until notified.
    fn sleep(&self, duration: Duration, precise: bool) {
        let Some(wake) = &self.wake else {
            std::thread::sleep(duration.min(Duration::from_millis(1)));
            return;
        };
        let Some(timer) = &self.timer else {
            let ms = duration.as_nanos().div_ceil(1_000_000).clamp(1, u128::from(INFINITE - 1)) as u32;
            // SAFETY: valid event handle owned by `self`.
            unsafe { WaitForSingleObject(wake.raw(), ms) };
            return;
        };
        // Relative due times are negative, in 100 ns units.
        let due = -(i64::try_from(duration.as_nanos() / 100).unwrap_or(i64::MAX).max(1));
        // SAFETY: valid timer handle; `due` outlives the call; no completion routine.
        if let Err(err) = unsafe { SetWaitableTimer(timer.raw(), &due, 0, None, None, false) } {
            log::warn!("SetWaitableTimer failed: {err}");
            std::thread::sleep(duration.min(Duration::from_millis(1)));
            return;
        }
        let started = Instant::now();
        let handles = [wake.raw(), timer.raw()];
        // SAFETY: both handles stay valid for the duration of the wait.
        let result = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if result == WAIT_FAILED {
            log::warn!("WaitForMultipleObjects failed");
            std::thread::sleep(Duration::from_millis(1));
        } else if precise && result.0 == WAIT_OBJECT_0.0 + 1 {
            self.learn(started.elapsed().saturating_sub(duration));
        }
    }
}

impl Runtime for WinRuntime {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wait(&self, deadline: Option<Instant>, precise: bool) {
        loop {
            if self.notified.swap(false, Ordering::AcqRel) {
                return;
            }
            let Some(deadline) = deadline else {
                match &self.wake {
                    // SAFETY: valid event handle owned by `self`.
                    Some(wake) => unsafe {
                        WaitForSingleObject(wake.raw(), INFINITE);
                    },
                    None => std::thread::sleep(Duration::from_millis(1)),
                }
                continue;
            };
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            let remaining = deadline - now;
            let margin = if precise { self.margin() } else { Duration::ZERO };
            if remaining <= margin {
                self.spin_until(deadline);
                return;
            }
            self.sleep(remaining - margin, precise);
        }
    }

    fn notify(&self) {
        self.notified.store(true, Ordering::Release);
        if let Some(wake) = &self.wake {
            // SAFETY: valid event handle owned by `self`.
            if let Err(err) = unsafe { SetEvent(wake.raw()) } {
                log::warn!("SetEvent failed: {err}");
            }
        }
    }
}

#[cfg(test)]
pub(crate) use virtual_clock::VirtualRuntime;

#[cfg(test)]
mod virtual_clock {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use parking_lot::{Condvar, Mutex};

    use super::Runtime;

    struct State {
        offset: Duration,
        auto: bool,
        notified: bool,
        parked: bool,
        parked_deadline: Option<Instant>,
    }

    /// Deterministic clock for engine tests.
    ///
    /// In auto mode a wait for a deadline jumps the clock to that deadline at once, so a whole
    /// run happens instantly in virtual time. In manual mode the waiting thread parks until the
    /// test advances the clock.
    pub(crate) struct VirtualRuntime {
        base: Instant,
        state: Mutex<State>,
        cv: Condvar,
    }

    impl VirtualRuntime {
        fn with_mode(auto: bool) -> Arc<Self> {
            Arc::new(Self {
                base: Instant::now(),
                state: Mutex::new(State {
                    offset: Duration::ZERO,
                    auto,
                    notified: false,
                    parked: false,
                    parked_deadline: None,
                }),
                cv: Condvar::new(),
            })
        }

        pub(crate) fn auto() -> Arc<Self> {
            Self::with_mode(true)
        }

        pub(crate) fn manual() -> Arc<Self> {
            Self::with_mode(false)
        }

        /// The instant the clock started at.
        pub(crate) fn base(&self) -> Instant {
            self.base
        }

        /// Waits (in real time) until the engine blocks in `wait`; returns its deadline.
        pub(crate) fn wait_parked(&self) -> Option<Instant> {
            let limit = Instant::now() + Duration::from_secs(10);
            let mut state = self.state.lock();
            while !state.parked || state.notified {
                assert!(!self.cv.wait_until(&mut state, limit).timed_out(), "the engine never parked");
            }
            state.parked_deadline
        }

        /// Moves the clock forward and wakes the engine.
        pub(crate) fn advance(&self, by: Duration) {
            let mut state = self.state.lock();
            state.offset += by;
            state.parked = false;
            self.cv.notify_all();
        }

        /// Moves the clock to `to` (if it is in the future) and wakes the engine.
        pub(crate) fn advance_to(&self, to: Instant) {
            let mut state = self.state.lock();
            let target = to.saturating_duration_since(self.base);
            if target > state.offset {
                state.offset = target;
            }
            state.parked = false;
            self.cv.notify_all();
        }
    }

    impl Runtime for VirtualRuntime {
        fn now(&self) -> Instant {
            self.base + self.state.lock().offset
        }

        fn wait(&self, deadline: Option<Instant>, _precise: bool) {
            let mut state = self.state.lock();
            loop {
                if state.notified {
                    state.notified = false;
                    break;
                }
                if let Some(deadline) = deadline {
                    let now = self.base + state.offset;
                    if now >= deadline {
                        break;
                    }
                    if state.auto {
                        state.offset = deadline - self.base;
                        break;
                    }
                }
                state.parked = true;
                state.parked_deadline = deadline;
                self.cv.notify_all();
                self.cv.wait(&mut state);
            }
            state.parked = false;
        }

        fn notify(&self) {
            let mut state = self.state.lock();
            state.notified = true;
            state.parked = false;
            self.cv.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn precise_waits_hit_the_deadline() {
        // Same conditions as the engine thread (libtest runs every test on its own thread).
        crate::win::set_current_thread_priority(windows::Win32::System::Threading::THREAD_PRIORITY_HIGHEST);
        let rt = WinRuntime::new();
        let mut late = Vec::new();
        for _ in 0..40 {
            let deadline = Instant::now() + Duration::from_millis(3);
            rt.wait(Some(deadline), true);
            let now = Instant::now();
            assert!(now >= deadline, "woke {:?} early", deadline - now);
            late.push(now - deadline);
        }
        late.sort();
        let median = late[late.len() / 2];
        assert!(median < Duration::from_millis(1), "median lateness {median:?} ({late:?})");
    }

    #[test]
    fn coarse_waits_never_wake_early() {
        let rt = WinRuntime::new();
        for _ in 0..5 {
            let deadline = Instant::now() + Duration::from_millis(7);
            rt.wait(Some(deadline), false);
            assert!(Instant::now() >= deadline);
        }
    }

    #[test]
    fn notify_interrupts_a_long_wait_and_is_not_lost_when_early() {
        let rt = Arc::new(WinRuntime::new());
        let waiter = Arc::clone(&rt);
        let started = Instant::now();
        let handle = thread::spawn(move || waiter.wait(Some(Instant::now() + Duration::from_secs(30)), true));
        thread::sleep(Duration::from_millis(20));
        rt.notify();
        handle.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        // A notification before the wait makes the next wait return at once, even without deadline.
        rt.notify();
        let started = Instant::now();
        rt.wait(None, false);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn margin_adapts_within_bounds() {
        let rt = WinRuntime::new();
        rt.learn(Duration::from_millis(50));
        assert_eq!(rt.margin(), rt.max_margin);
        for _ in 0..500 {
            rt.learn(Duration::ZERO);
        }
        assert_eq!(rt.margin(), MIN_MARGIN);
        rt.learn(Duration::from_micros(400));
        assert_eq!(rt.margin(), Duration::from_micros(600));
    }

    #[test]
    fn virtual_clock_auto_mode_jumps_to_deadlines() {
        let rt = VirtualRuntime::auto();
        let start = rt.now();
        rt.wait(Some(start + Duration::from_secs(3600)), true);
        assert_eq!(rt.now() - start, Duration::from_secs(3600));
        rt.notify();
        rt.wait(Some(start + Duration::from_secs(7200)), false);
        assert_eq!(rt.now() - start, Duration::from_secs(3600), "a notification returns without advancing");
    }

    #[test]
    fn virtual_clock_manual_mode_parks_until_advanced() {
        let rt = VirtualRuntime::manual();
        let start = rt.now();
        let waiter = Arc::clone(&rt);
        let handle = thread::spawn(move || {
            waiter.wait(Some(start + Duration::from_millis(100)), true);
            waiter.now()
        });
        assert_eq!(rt.wait_parked(), Some(start + Duration::from_millis(100)));
        rt.advance(Duration::from_millis(40));
        assert_eq!(rt.wait_parked(), Some(start + Duration::from_millis(100)));
        rt.advance_to(start + Duration::from_millis(100));
        assert_eq!(handle.join().unwrap() - start, Duration::from_millis(100));
    }
}
