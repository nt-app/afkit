//! Handing a shutdown or restart over to Windows (`InitiateShutdownW` with a grace period), so it happens
//! without AFKit.

use windows::Win32::Foundation::ERROR_NO_SHUTDOWN_IN_PROGRESS;
use windows::Win32::System::Shutdown::{
    AbortSystemShutdownW, InitiateShutdownW, SHUTDOWN_FLAGS, SHUTDOWN_FORCE_OTHERS,
    SHUTDOWN_FORCE_SELF, SHUTDOWN_HYBRID, SHUTDOWN_POWEROFF, SHUTDOWN_RESTART,
};
use windows::core::{HRESULT, PCWSTR};

use crate::actions::{SHUTDOWN_REASON_PLANNED_OTHER, enable_shutdown_privilege, fast_startup_enabled};
use crate::{PowerAction, PowerError};

/// Longest grace period Windows accepts: 10 years (`MAX_SHUTDOWN_TIMEOUT`).
pub(crate) const MAX_HANDOFF_SECONDS: u32 = 315_360_000;

const INITIATE_SHUTDOWN: &str = "InitiateShutdownW";
const ABORT_SHUTDOWN: &str = "AbortSystemShutdownW";

/// Pure: the `InitiateShutdownW` flags that hand `action` over to Windows.
///
/// `Some` only for [`PowerAction::Shutdown`] (`SHUTDOWN_POWEROFF`, plus `SHUTDOWN_HYBRID` when `hybrid`) and
/// [`PowerAction::Restart`] (`SHUTDOWN_RESTART`; `hybrid` is ignored). `force` adds `SHUTDOWN_FORCE_OTHERS |
/// SHUTDOWN_FORCE_SELF` (applications are closed without asking to save); without it applications may ask to
/// save and hold the shutdown up, as with [`crate::execute`]. Unlike `shutdown.exe /t N`, a grace period does
/// not imply force.
///
/// Pass the result of [`crate::fast_startup_enabled`] as `hybrid` to get exactly what [`handoff_to_windows`]
/// uses.
#[must_use]
pub fn handoff_flags(action: PowerAction, force: bool, hybrid: bool) -> Option<u32> {
    let mut flags = match action {
        PowerAction::Shutdown if hybrid => SHUTDOWN_POWEROFF | SHUTDOWN_HYBRID,
        PowerAction::Shutdown => SHUTDOWN_POWEROFF,
        PowerAction::Restart => SHUTDOWN_RESTART,
        PowerAction::Sleep | PowerAction::Hibernate | PowerAction::Lock | PowerAction::LogOff => {
            return None;
        }
    };
    if force {
        flags |= SHUTDOWN_FORCE_OTHERS | SHUTDOWN_FORCE_SELF;
    }
    Some(flags.0)
}

/// Pure: the grace period passed to Windows, clamped to its maximum of 315 360 000 s (10 years).
pub(crate) fn grace_period(seconds: u32) -> u32 {
    seconds.min(MAX_HANDOFF_SECONDS)
}

/// Schedules `action` in Windows with `InitiateShutdownW` (after enabling `SE_SHUTDOWN_NAME`), so that it
/// happens in `seconds` seconds even after AFKit has exited. Windows keeps the countdown, shows its own
/// "you're about to be signed out" notice, and [`abort_windows_shutdown`] (or `shutdown /a`) cancels it.
///
/// The flags are those of [`handoff_flags`] with `hybrid` set from [`crate::fast_startup_enabled`], so the
/// shutdown matches [`crate::execute`]; in particular a non-forced hand-off stays non-forced. The reason is
/// "Other (Planned)".
///
/// # Errors
///
/// - [`PowerError::HandoffUnsupported`] for anything but Shutdown and Restart.
/// - [`PowerError::ShutdownInProgress`] when Windows already has a shutdown scheduled or in progress.
/// - [`PowerError::PrivilegeNotHeld`] when the account may not shut the system down.
/// - [`PowerError::Os`] for any other error of `InitiateShutdownW`.
pub fn handoff_to_windows(action: PowerAction, force: bool, seconds: u32) -> Result<(), PowerError> {
    let hybrid = action == PowerAction::Shutdown && fast_startup_enabled();
    let flags =
        handoff_flags(action, force, hybrid).ok_or(PowerError::HandoffUnsupported { action })?;
    let grace = grace_period(seconds);
    log::info!(
        "handing {action} off to Windows: InitiateShutdownW(grace {grace} s, flags {flags:#x})"
    );
    let result = enable_shutdown_privilege().and_then(|()| {
        // SAFETY: plain FFI call; a null machine name (this PC) and a null message are allowed.
        let code = unsafe {
            InitiateShutdownW(
                PCWSTR::null(),
                PCWSTR::null(),
                grace,
                SHUTDOWN_FLAGS(flags),
                SHUTDOWN_REASON_PLANNED_OTHER,
            )
        };
        initiate_outcome(code)
    });
    if let Err(error) = &result {
        log::error!("hand-off of {action} to Windows failed: {error}");
    }
    result
}

/// Cancels a shutdown or restart pending in Windows (`AbortSystemShutdownW`, after enabling
/// `SE_SHUTDOWN_NAME`), such as one scheduled by [`handoff_to_windows`].
///
/// Idempotent: when nothing is pending (`ERROR_NO_SHUTDOWN_IN_PROGRESS`) it returns `Ok(())`, because the
/// goal, no pending shutdown, holds.
///
/// # Errors
///
/// [`PowerError::PrivilegeNotHeld`] or [`PowerError::Os`] when it fails.
pub fn abort_windows_shutdown() -> Result<(), PowerError> {
    log::info!("aborting a shutdown pending in Windows");
    let result = enable_shutdown_privilege().and_then(|()| {
        // SAFETY: plain FFI call; a null machine name means this PC.
        let outcome = unsafe { AbortSystemShutdownW(PCWSTR::null()) };
        abort_outcome(outcome.map_err(|error| error.code()))
    });
    if let Err(error) = &result {
        log::error!("aborting the Windows shutdown failed: {error}");
    }
    result
}

/// Pure: maps the return value of `InitiateShutdownW` (a Win32 error code) to a result.
pub(crate) fn initiate_outcome(code: u32) -> Result<(), PowerError> {
    match code {
        0 => Ok(()),
        code => Err(PowerError::from_win32(INITIATE_SHUTDOWN, code)),
    }
}

/// Pure: maps the outcome of `AbortSystemShutdownW` to a result; nothing to abort counts as success.
pub(crate) fn abort_outcome(outcome: Result<(), HRESULT>) -> Result<(), PowerError> {
    match outcome {
        Ok(()) => Ok(()),
        Err(code) if code == HRESULT::from_win32(ERROR_NO_SHUTDOWN_IN_PROGRESS.0) => {
            log::info!("no shutdown was pending in Windows");
            Ok(())
        }
        Err(code) => Err(PowerError::os(
            ABORT_SHUTDOWN,
            &windows::core::Error::from_hresult(code),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_PRIVILEGE_NOT_HELD, ERROR_SHUTDOWN_IN_PROGRESS,
        ERROR_SHUTDOWN_IS_SCHEDULED,
    };

    const ALL: [PowerAction; 6] = [
        PowerAction::Shutdown,
        PowerAction::Restart,
        PowerAction::Sleep,
        PowerAction::Hibernate,
        PowerAction::Lock,
        PowerAction::LogOff,
    ];
    const FORCE: u32 = SHUTDOWN_FORCE_OTHERS.0 | SHUTDOWN_FORCE_SELF.0;

    fn flags(action: PowerAction, force: bool, hybrid: bool) -> u32 {
        handoff_flags(action, force, hybrid).expect("a hand-off action")
    }

    #[test]
    fn shutdown_with_fast_startup_is_hybrid() {
        assert_eq!(
            flags(PowerAction::Shutdown, false, true),
            SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0
        );
        assert_eq!(
            flags(PowerAction::Shutdown, true, true),
            SHUTDOWN_POWEROFF.0 | SHUTDOWN_HYBRID.0 | FORCE
        );
    }

    #[test]
    fn shutdown_without_fast_startup_is_a_full_shutdown() {
        assert_eq!(flags(PowerAction::Shutdown, false, false), SHUTDOWN_POWEROFF.0);
        assert_eq!(
            flags(PowerAction::Shutdown, true, false),
            SHUTDOWN_POWEROFF.0 | FORCE
        );
    }

    #[test]
    fn restart_ignores_hybrid() {
        for hybrid in [false, true] {
            assert_eq!(flags(PowerAction::Restart, false, hybrid), SHUTDOWN_RESTART.0);
            assert_eq!(
                flags(PowerAction::Restart, true, hybrid),
                SHUTDOWN_RESTART.0 | FORCE
            );
        }
    }

    #[test]
    fn a_non_forced_hand_off_never_forces() {
        // The point of InitiateShutdownW: a grace period does not imply force (shutdown.exe /t N does).
        for action in [PowerAction::Shutdown, PowerAction::Restart] {
            for hybrid in [false, true] {
                assert_eq!(flags(action, false, hybrid) & FORCE, 0, "{action}");
                assert_eq!(flags(action, true, hybrid) & FORCE, FORCE, "{action}");
            }
        }
    }

    #[test]
    fn only_shutdown_and_restart_can_be_handed_off() {
        for action in ALL {
            for force in [false, true] {
                for hybrid in [false, true] {
                    let some = handoff_flags(action, force, hybrid).is_some();
                    assert_eq!(
                        some,
                        matches!(action, PowerAction::Shutdown | PowerAction::Restart),
                        "{action}"
                    );
                }
            }
        }
    }

    #[test]
    fn exactly_one_operation_flag() {
        let operations = SHUTDOWN_POWEROFF.0 | SHUTDOWN_RESTART.0;
        for action in [PowerAction::Shutdown, PowerAction::Restart] {
            for force in [false, true] {
                for hybrid in [false, true] {
                    assert_eq!(
                        (flags(action, force, hybrid) & operations).count_ones(),
                        1,
                        "{action}"
                    );
                }
            }
        }
    }

    #[test]
    fn grace_is_clamped_to_the_windows_maximum() {
        assert_eq!(grace_period(0), 0);
        assert_eq!(grace_period(3_600), 3_600);
        for seconds in [MAX_HANDOFF_SECONDS, MAX_HANDOFF_SECONDS + 1, u32::MAX] {
            assert_eq!(grace_period(seconds), MAX_HANDOFF_SECONDS);
        }
        assert_eq!(MAX_HANDOFF_SECONDS, 10 * 365 * 24 * 60 * 60);
    }

    #[test]
    fn initiate_outcomes() {
        assert_eq!(initiate_outcome(0), Ok(()));
        for code in [ERROR_SHUTDOWN_IS_SCHEDULED.0, ERROR_SHUTDOWN_IN_PROGRESS.0] {
            assert_eq!(initiate_outcome(code), Err(PowerError::ShutdownInProgress));
        }
        assert_eq!(
            initiate_outcome(ERROR_PRIVILEGE_NOT_HELD.0),
            Err(PowerError::PrivilegeNotHeld)
        );
        match initiate_outcome(ERROR_ACCESS_DENIED.0) {
            Err(PowerError::Os {
                call,
                code,
                message,
            }) => {
                assert_eq!(call, "InitiateShutdownW");
                assert_eq!(code, 5);
                assert!(!message.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn nothing_to_abort_is_success() {
        assert_eq!(abort_outcome(Ok(())), Ok(()));
        assert_eq!(
            abort_outcome(Err(HRESULT::from_win32(ERROR_NO_SHUTDOWN_IN_PROGRESS.0))),
            Ok(())
        );
        assert_eq!(
            abort_outcome(Err(HRESULT::from_win32(ERROR_PRIVILEGE_NOT_HELD.0))),
            Err(PowerError::PrivilegeNotHeld)
        );
        assert!(matches!(
            abort_outcome(Err(HRESULT::from_win32(ERROR_ACCESS_DENIED.0))),
            Err(PowerError::Os {
                call: "AbortSystemShutdownW",
                code: 5,
                ..
            })
        ));
    }
}
