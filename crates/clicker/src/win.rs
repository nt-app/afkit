//! Small Win32 helpers shared by the modules: RAII handles, a DPI-awareness scope and thread
//! tuning for the time-critical threads.

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadInformation, SetThreadPriority, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY, ThreadPowerThrottling,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};

/// An owned kernel handle (event, waitable timer, …) that is closed on drop.
#[derive(Debug)]
pub(crate) struct OwnedHandle(HANDLE);

// SAFETY: a kernel object handle is a process-wide value; waiting on, signalling and closing it
// are thread-safe operations, so the wrapper may move to and be shared between threads.
unsafe impl Send for OwnedHandle {}
// SAFETY: see `Send`; the wrapper exposes no interior mutability of its own.
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    /// Takes ownership of `handle`, which must be valid and not owned elsewhere.
    pub(crate) fn new(handle: HANDLE) -> Self {
        Self(handle)
    }

    /// The raw handle, valid as long as `self` lives.
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: we own the handle and close it exactly once.
        if let Err(err) = unsafe { CloseHandle(self.0) } {
            log::warn!("CloseHandle failed: {err}");
        }
    }
}

/// Switches the calling thread to per-monitor-v2 DPI awareness for its lifetime, so cursor
/// positions, system metrics and window hit-testing use physical pixels whatever the process
/// manifest says. Restores the previous context on drop.
pub(crate) struct DpiScope {
    previous: DPI_AWARENESS_CONTEXT,
}

impl DpiScope {
    pub(crate) fn per_monitor_v2() -> Self {
        // SAFETY: plain call with a predefined context constant; it only changes a per-thread setting.
        let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self { previous }
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        // A null previous context means the switch failed (pre-1607 Windows): nothing to restore.
        // Note that `is_invalid` cannot be used: it treats DPI_AWARENESS_CONTEXT_UNAWARE (-1) as invalid.
        if !self.previous.0.is_null() {
            // SAFETY: restores the context returned by the matching SetThreadDpiAwarenessContext call.
            unsafe { SetThreadDpiAwarenessContext(self.previous) };
        }
    }
}

/// Raises the calling thread's priority (best effort).
pub(crate) fn set_current_thread_priority(priority: THREAD_PRIORITY) {
    // SAFETY: GetCurrentThread returns a pseudo handle that is always valid for the calling thread.
    if let Err(err) = unsafe { SetThreadPriority(GetCurrentThread(), priority) } {
        log::debug!("SetThreadPriority failed: {err}");
    }
}

/// Opts the calling thread out of EcoQoS execution-speed throttling, which would otherwise slow
/// timer wake-ups while AFKit sits in the background (best effort, Windows 10 1709+).
pub(crate) fn disable_power_throttling_for_current_thread() {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the pointer and size describe `state`, which outlives the call; the pseudo handle
    // from GetCurrentThread is always valid.
    let result = unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const state).cast::<c_void>(),
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if let Err(err) = result {
        log::debug!("SetThreadInformation(ThreadPowerThrottling) failed: {err}");
    }
}
