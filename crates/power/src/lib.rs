//! AFKit power actions (shutdown, restart, sleep, hibernate, lock, log off), keep-awake,
//! hand-off to Windows (`InitiateShutdownW`) and elevation helpers.
//!
//! Contract: `docs/ARCHITECTURE.md`, section "afkit-power"; product behaviour: `docs/SPEC.md` §6.
//!
//! # Overview
//!
//! - [`execute`] performs a [`PowerAction`] now.
//! - [`capabilities`] tells the UI whether sleep and hibernation are available on this PC.
//! - [`handoff_to_windows`] schedules a shutdown or restart in Windows itself (`InitiateShutdownW` with a
//!   grace period), so it still happens after AFKit exits; [`abort_windows_shutdown`] cancels it.
//!   [`handoff_flags`] is the pure flag builder behind it. A non-forced hand-off stays non-forced (unlike
//!   `shutdown.exe /t N`, which implies `/f`).
//! - [`KeepAwake`] keeps the system from idling to sleep while enabled.
//! - [`elevation`] checks for and requests administrator rights.
//!
//! # How each action is performed
//!
//! | Action | Mechanism |
//! |---|---|
//! | Shutdown | `ExitWindowsEx(EWX_SHUTDOWN \| EWX_POWEROFF [\| EWX_HYBRID_SHUTDOWN])` after enabling `SE_SHUTDOWN_NAME` |
//! | Restart | `ExitWindowsEx(EWX_REBOOT)` after enabling `SE_SHUTDOWN_NAME` |
//! | Log off | `ExitWindowsEx(EWX_LOGOFF)` (needs no privilege) |
//! | Sleep | `SetSuspendState(FALSE, …)` on S1–S3 machines; display off on Modern Standby machines (below) |
//! | Hibernate | `SetSuspendState(TRUE, …)` after enabling `SE_SHUTDOWN_NAME` |
//! | Lock | `LockWorkStation` |
//!
//! `force` maps to `EWX_FORCE` (otherwise `EWX_FORCEIFHUNG`) and is ignored by sleep, hibernate and lock. The
//! shutdown reason is "Other (Planned)". Shutdown behaves like Start → Shut down: it is a hybrid (fast
//! startup) shutdown exactly when fast startup is turned on and usable ([`fast_startup_enabled`]), so a PC
//! whose owner turned fast startup off (for example for dual boot) is fully shut down.
//!
//! # Sleep on Modern Standby machines
//!
//! Windows has two sleep models, and a PC has one or the other:
//!
//! - **Classic ACPI sleep (S1–S3).** `SetSuspendState(FALSE, …)` puts the PC to sleep (or into hybrid sleep
//!   when the power plan enables it), exactly like Start → Sleep. The call returns after the PC resumes.
//! - **Modern Standby (S0 low-power idle, `AoAc` in `SYSTEM_POWER_CAPABILITIES`).** The PC never leaves S0;
//!   "sleep" is the screen-off state that quiesces into low-power idle. S1–S3 are not available, and
//!   `SetSuspendState(FALSE, …)` does not do what its name says: it *hibernates* the PC when hibernation is
//!   enabled and fails with `ERROR_NOT_SUPPORTED` ("the local system does not support suspend") when it is not.
//!   This is reported for Sysinternals PsShutdown `-d` (which calls it) on S0 laptops, on Surface devices and
//!   in Microsoft Q&A, where Microsoft staff knew of no Win32 API that enters Modern Standby directly.
//!
//! Windows enters Modern Standby when the display is turned off by the power button, the lid, Start → Sleep or
//! the idle timers. Turning the display off with `WM_SYSCOMMAND` / `SC_MONITORPOWER` (2) takes the same path;
//! it is the workaround Microsoft staff suggested and what PsShutdown `-x` does, and the standby transition
//! follows within seconds. (The only other known route, a virtual HID sleep button as used by PwrTest, needs
//! a driver.)
//!
//! AFKit therefore decides from `GetPwrCapabilities`:
//!
//! 1. S1, S2 or S3 available → `SetSuspendState(FALSE, FALSE, FALSE)`.
//! 2. Otherwise `AoAc` → send `SC_MONITORPOWER` (off) to a private, invisible window. Windows turns the
//!    display off and enters Modern Standby a few seconds later; [`execute`] returns at once. The message is
//!    deliberately *not* broadcast with `HWND_BROADCAST`: a broadcast is queued in every top-level window, and
//!    an app that is busy or suspended at that moment would process it after resume, turning the display off
//!    (and, on Modern Standby, the PC back into standby) a second time.
//! 3. Neither → [`PowerError::NotSupported`].
//!
//! `SetSuspendState(FALSE, …)` is never called on a Modern Standby PC, so "Sleep" can never turn into
//! hibernation. Caveats of the Modern Standby path: any input wakes the display again, and an active
//! system-required request (including AFKit's own [`KeepAwake`]) can hold the PC in the screen-off state
//! instead of low-power idle, so the app should switch [`KeepAwake`] off before executing [`PowerAction::Sleep`].
//!
//! # Testing
//!
//! The test suite never performs a power action, never schedules or aborts a Windows shutdown and never shows a UAC prompt: it
//! tests the pure flag and argument builders, the capability decoding, keep-awake toggling, privilege
//! enabling on the test's own token and [`elevation::wait_for_pid_exit`] on processes the tests spawn.

#![warn(missing_docs)]
#![warn(clippy::undocumented_unsafe_blocks)]

mod actions;
mod caps;
pub mod elevation;
mod error;
mod handoff;
mod keep_awake;
mod sys;

use std::fmt;

use serde::{Deserialize, Serialize};

pub use actions::{execute, fast_startup_enabled};
pub use caps::capabilities;
pub use error::PowerError;
pub use handoff::{abort_windows_shutdown, handoff_flags, handoff_to_windows};
pub use keep_awake::KeepAwake;

/// A power action AFKit can perform now ([`execute`]) or hand off to Windows ([`handoff_to_windows`]).
///
/// Serialised in camelCase: `"shutdown"`, `"restart"`, `"sleep"`, `"hibernate"`, `"lock"`, `"logOff"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerAction {
    /// Shut down and power off, like Start → Shut down (fast startup when it is turned on).
    Shutdown,
    /// Restart the PC (always a full restart).
    Restart,
    /// Sleep: S1–S3 sleep on classic PCs, Modern Standby on S0 low-power idle PCs.
    Sleep,
    /// Hibernate (S4). Requires hibernation to be enabled.
    Hibernate,
    /// Lock the workstation.
    Lock,
    /// Sign the current user out.
    LogOff,
}

impl fmt::Display for PowerAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shutdown => "shutdown",
            Self::Restart => "restart",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernation",
            Self::Lock => "lock",
            Self::LogOff => "log off",
        })
    }
}

/// Which optional power actions this PC supports, for enabling the matching choices in the UI.
///
/// Shutdown, restart, lock and log off are always available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerCapabilities {
    /// Some sleep state is available: S1, S2 or S3, or Modern Standby (S0 low-power idle).
    pub sleep: bool,
    /// Hibernation is available: S4 is supported and hibernation is enabled with a full hiberfile.
    pub hibernate: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [PowerAction; 6] = [
        PowerAction::Shutdown,
        PowerAction::Restart,
        PowerAction::Sleep,
        PowerAction::Hibernate,
        PowerAction::Lock,
        PowerAction::LogOff,
    ];

    #[test]
    fn power_action_serialises_in_camel_case() {
        let names: Vec<String> = ALL
            .iter()
            .map(|action| serde_json::to_string(action).expect("serialise"))
            .collect();
        assert_eq!(
            names,
            [
                "\"shutdown\"",
                "\"restart\"",
                "\"sleep\"",
                "\"hibernate\"",
                "\"lock\"",
                "\"logOff\""
            ]
        );
    }

    #[test]
    fn power_action_round_trips_through_json() {
        for action in ALL {
            let json = serde_json::to_string(&action).expect("serialise");
            let back: PowerAction = serde_json::from_str(&json).expect("deserialise");
            assert_eq!(back, action);
        }
    }

    #[test]
    fn power_action_rejects_unknown_and_wrongly_cased_names() {
        for bad in ["\"Shutdown\"", "\"log_off\"", "\"logoff\"", "\"suspend\"", "\"\"", "0"] {
            assert!(
                serde_json::from_str::<PowerAction>(bad).is_err(),
                "{bad} must not deserialise"
            );
        }
    }

    #[test]
    fn power_action_display_is_lowercase_text() {
        for action in ALL {
            let text = action.to_string();
            assert!(!text.is_empty());
            assert_eq!(text, text.to_lowercase());
        }
        assert_eq!(PowerAction::LogOff.to_string(), "log off");
        assert_eq!(PowerAction::Hibernate.to_string(), "hibernation");
    }

    #[test]
    fn capabilities_serialise_in_camel_case() {
        let caps = PowerCapabilities {
            sleep: true,
            hibernate: false,
        };
        let json = serde_json::to_value(caps).expect("serialise");
        assert_eq!(json, serde_json::json!({ "sleep": true, "hibernate": false }));
        let back: PowerCapabilities = serde_json::from_value(json).expect("deserialise");
        assert_eq!(back, caps);
    }

    #[test]
    fn public_types_are_thread_safe() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<PowerAction>();
        assert_send_sync::<PowerCapabilities>();
        assert_send_sync::<PowerError>();
        assert_send_sync::<KeepAwake>();
    }
}
