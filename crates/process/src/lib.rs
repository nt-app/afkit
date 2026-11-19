//! AFKit process listing (grouped, with icons, titles and memory), protection rules and termination
//! (graceful, forced, whole tree). Contract: `docs/ARCHITECTURE.md`, section "afkit-process"; product rules:
//! `docs/SPEC.md` §7.
//!
//! # Overview
//!
//! * [`snapshot`] lists running processes grouped by executable name, largest memory first, without protected
//!   system processes ([`is_protected`]) and without AFKit's own processes.
//! * [`icon_png`] renders an executable's icon as PNG (the app caches the results).
//! * [`kill`] ends a PID or every instance of a name, gracefully or by force, optionally with all descendants.
//! * [`owner_at_point`] and [`foreground_owner`] find the process behind a window; [`kill_foreground`] backs the
//!   Ctrl+Alt+F4 hotkey.
//!
//! # Safety rules
//!
//! Protected processes (SPEC §7, plus PIDs 0 and 4), `own_pid` and the processes AFKit itself started (such as
//! its WebView2 helpers) are never opened for termination, never sent `WM_CLOSE` and never terminated.
//! Parent-child links are verified with process creation times, so a PID that Windows handed to an unrelated
//! process is never mistaken for a child. When a listed process is opened, its image name must still match the
//! listing (a PID reused in that instant would run another executable); from then on the open handle pins the
//! process until it is ended, so its PID cannot be reused in between. A [`KillTarget::Pid`] can also carry the
//! process's start time ([`ProcessInfo::created_ms`], [`WindowOwner::created_ms`], [`process_created_ms`]); then
//! a process that merely reuses the PID, even hours later, is never ended. Creation times are compared as
//! recorded by Windows; no check depends on the current wall clock.
//!
//! # Threads
//!
//! All functions are synchronous and may be called from any thread. [`kill`] in graceful mode blocks for up to
//! its timeout; call it off the UI thread. Window titles are read without sending messages, so a hung
//! application (or AFKit's own busy UI thread) never blocks a snapshot.

#![warn(missing_docs)]

mod error;
mod icon;
mod kill;
mod model;
mod protect;
mod snapshot;
mod sys;
mod toplevel;
mod tree;
mod version;

pub use error::ProcessError;
pub use icon::icon_png;
pub use kill::{kill, kill_foreground};
pub use model::{
    KillFailure, KillFailureReason, KillMode, KillReport, KillTarget, ProcessGroup, ProcessInfo,
    ProcessSnapshot, ProcessWarning, WindowOwner,
};
pub use protect::is_protected;
pub use snapshot::snapshot;
pub use sys::process_created_ms;
pub use toplevel::{foreground_owner, owner_at_point};
