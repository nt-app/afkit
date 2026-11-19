//! AFKit "condition -> action" scheduler: armed tasks with wall-clock deadlines,
//! pause / resume / extend / cancel, warning thresholds and firing.
//!
//! The crate is platform independent and has two layers:
//!
//! - [`SchedulerCore`] is deterministic: every method takes the current time as an argument, so
//!   the whole state machine is unit-testable with fixed [`chrono`] times.
//! - [`Scheduler`] runs a core on one named worker thread (`afkit-scheduler`) that sleeps until
//!   the next deadline, warning threshold or 1 s tick, wakes immediately on commands, reports
//!   everything through a single callback and stops on `Drop`.
//!
//! Rules (contract: `docs/ARCHITECTURE.md`, section "afkit-scheduler"):
//!
//! - [`Trigger::After`] deadlines are wall-clock (`armed_at + ms`); [`Trigger::At`] resolves to
//!   the next local `hour:minute`, and a time inside a DST gap resolves to the earliest valid
//!   instant after the gap.
//! - Pause freezes the remaining time; resume sets the deadline to `now + remaining`. Extend adds
//!   to the deadline (or to the frozen remaining time) and to `total_ms`; warning thresholds below
//!   the new remaining time re-arm.
//! - A warning fires once per threshold and countdown, only for thresholds below `total_ms`; when
//!   several are crossed at once (wake-up from sleep) only the smallest one is reported.
//! - A task fires when `now >= deadline` and `now - deadline <= missed_grace_ms`, otherwise it is
//!   missed and its action must not be performed.
//! - A deadline noticed more than `late_rewarn_ms` late (the PC slept through it) does not fire at
//!   once when the countdown has a warning threshold below its total: the deadline moves to `now`
//!   plus the smallest such threshold and that `Warning` is reported, so the last warning is never
//!   skipped.

#![forbid(unsafe_code)]
#![warn(missing_docs, missing_debug_implementations)]

mod clock;
mod engine;
mod error;
mod resolve;
mod types;
mod worker;

pub use clock::{Clock, SystemClock};
pub use engine::SchedulerCore;
pub use error::SchedulerError;
pub use types::{
    MAX_DURATION_MS, MIN_DURATION_MS, SchedulerConfig, SchedulerEvent, TaskId, TaskInfo, TaskState,
    Trigger,
};
pub use worker::Scheduler;
