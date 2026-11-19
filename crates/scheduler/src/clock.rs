//! Time source of the threaded [`Scheduler`](crate::Scheduler).

use chrono::{DateTime, Local};

/// Source of the current wall-clock time, injected so tests can control time.
pub trait Clock: Send + Sync {
    /// The current local time.
    fn now(&self) -> DateTime<Local>;
}

/// The real system clock ([`Local::now`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Local> {
        Local::now()
    }
}
