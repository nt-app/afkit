//! [`execute`]: performing power actions now, plus the pure flag mapping behind it.

use windows::Win32::Foundation::{
    ERROR_NOT_ALL_ASSIGNED, ERROR_NOT_SUPPORTED, GetLastError, LPARAM, LRESULT, LUID, WPARAM,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    EWX_FORCE, EWX_FORCEIFHUNG, EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT,
    EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx, LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
    SHTDN_REASON_MAJOR_OTHER, SHTDN_REASON_MINOR_OTHER, SHUTDOWN_REASON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SC_MONITORPOWER, SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_SYSCOMMAND,
};
use windows::core::{HRESULT, PCWSTR, w};

use crate::caps::{RawCaps, SleepMethod};
use crate::sys::{open_process_token, read_hklm_dword};
use crate::{PowerAction, PowerError};

/// Shutdown reason "Other (Planned)": a planned shutdown is not logged as unexpected and does not make
/// Windows collect system state information on the next boot.
pub(crate) const SHUTDOWN_REASON_PLANNED_OTHER: SHUTDOWN_REASON = SHUTDOWN_REASON(
    SHTDN_REASON_FLAG_PLANNED.0 | SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_MINOR_OTHER.0,
);

/// `lParam` of `SC_MONITORPOWER` that switches the display off.
const MONITOR_OFF: isize = 2;

const POWER_KEY: PCWSTR = w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power");
/// Group Policy "Require use of fast startup" (Computer Configuration → Administrative Templates → System →
/// Shutdown).
const POLICY_KEY: PCWSTR = w!(r"SOFTWARE\Policies\Microsoft\Windows\System");
const HIBERBOOT_VALUE: PCWSTR = w!("HiberbootEnabled");

/// Performs `action` now.
///
/// - **Shutdown, Restart, LogOff** go through `ExitWindowsEx` with the reason "Other (Planned)". Shutdown and
///   Restart first enable `SE_SHUTDOWN_NAME` in the process token (log off needs no privilege). `force` maps
///   to `EWX_FORCE` (applications are closed without saving), otherwise to `EWX_FORCEIFHUNG` (applications may
///   ask to save; only hung ones are terminated). Shutdown adds `EWX_HYBRID_SHUTDOWN` when
///   [`fast_startup_enabled`], like Start → Shut down. The call only *initiates* the operation: it returns
///   `Ok` immediately and Windows proceeds asynchronously (this process receives `WM_QUERYENDSESSION` like
///   every other).
/// - **Sleep** uses `SetSuspendState(FALSE, FALSE, FALSE)` on S1–S3 PCs, which returns only after the PC
///   wakes up again. On Modern Standby PCs it turns the display off and returns at once; Windows enters
///   standby a few seconds later (see the crate documentation for why `SetSuspendState` is not used there).
///   The app should switch [`crate::KeepAwake`] off before sleeping.
/// - **Hibernate** uses `SetSuspendState(TRUE, FALSE, FALSE)` and returns after resume.
///   `SetSuspendState` requires `SE_SHUTDOWN_NAME`, which is enabled first for both.
/// - **Lock** uses `LockWorkStation`.
///
/// Because Sleep (S1–S3) and Hibernate block until resume, call this from a worker thread, not from a thread
/// that must keep pumping messages.
///
/// `force` is ignored by Sleep, Hibernate and Lock.
///
/// # Errors
///
/// - [`PowerError::NotSupported`]: the PC has no sleep state, hibernation is disabled (see
///   [`crate::capabilities`]), or Windows rejected the request as unsupported.
/// - [`PowerError::PrivilegeNotHeld`]: the account lacks the "Shut down the system" right.
/// - [`PowerError::ShutdownInProgress`]: Windows is already shutting down.
/// - [`PowerError::Os`]: any other failure of the Windows call.
pub fn execute(action: PowerAction, force: bool) -> Result<(), PowerError> {
    log::info!("executing power action: {action} (force: {force})");
    let result = match action {
        PowerAction::Shutdown | PowerAction::Restart | PowerAction::LogOff => {
            exit_windows(action, force)
        }
        PowerAction::Sleep => sleep(),
        PowerAction::Hibernate => hibernate(),
        PowerAction::Lock => lock(),
    };
    match &result {
        Ok(()) => log::info!("power action {action} initiated"),
        Err(error) => log::error!("power action {action} failed: {error}"),
    }
    result
}

/// Whether a shutdown should be a hybrid (fast startup) shutdown, as Start → Shut down would do.
///
/// True when fast startup is turned on (Control Panel → Power Options → "Turn on fast startup", stored as
/// `HiberbootEnabled` under `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power`, or forced by the
/// "Require use of fast startup" policy) and possible (S4 supported and a hiberfile present, which
/// `powercfg /h off` removes). A missing setting counts as on, the Windows default. Used by [`execute`] and
/// [`crate::handoff_to_windows`]; pass it as `hybrid` to [`crate::handoff_flags`] to get the same flags.
#[must_use]
pub fn fast_startup_enabled() -> bool {
    let hiberboot_possible = RawCaps::query().is_none_or(|caps| caps.hiberboot_possible());
    hybrid_shutdown_wanted(
        read_hklm_dword(POLICY_KEY, HIBERBOOT_VALUE),
        read_hklm_dword(POWER_KEY, HIBERBOOT_VALUE),
        hiberboot_possible,
    )
}

/// Pure decision behind [`fast_startup_enabled`]: `policy` is the Group Policy value (1 forces fast startup,
/// anything else defers to the local setting), `setting` the local `HiberbootEnabled` value.
pub(crate) fn hybrid_shutdown_wanted(
    policy: Option<u32>,
    setting: Option<u32>,
    hiberboot_possible: bool,
) -> bool {
    hiberboot_possible && (policy == Some(1) || setting.is_none_or(|value| value != 0))
}

/// `ExitWindowsEx` flags for `action`; `None` for actions that do not use `ExitWindowsEx`.
///
/// Exactly one of `EWX_FORCE` (when `force`) and `EWX_FORCEIFHUNG` is always included. `hybrid` only affects
/// Shutdown (a restart or log off is never hybrid).
pub(crate) fn exit_windows_flags(
    action: PowerAction,
    force: bool,
    hybrid: bool,
) -> Option<EXIT_WINDOWS_FLAGS> {
    let base = match action {
        PowerAction::Shutdown if hybrid => EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN,
        PowerAction::Shutdown => EWX_SHUTDOWN | EWX_POWEROFF,
        PowerAction::Restart => EWX_REBOOT,
        PowerAction::LogOff => EWX_LOGOFF,
        PowerAction::Sleep | PowerAction::Hibernate | PowerAction::Lock => return None,
    };
    Some(base | if force { EWX_FORCE } else { EWX_FORCEIFHUNG })
}

/// Whether the action's system call (`ExitWindowsEx` for Shutdown and Restart, `SetSuspendState` for Sleep and
/// Hibernate) needs `SE_SHUTDOWN_NAME` enabled first. Log off and lock do not, so they keep working for
/// accounts without the "Shut down the system" right; neither does the Modern Standby display-off path.
pub(crate) fn needs_shutdown_privilege(action: PowerAction) -> bool {
    matches!(
        action,
        PowerAction::Shutdown | PowerAction::Restart | PowerAction::Sleep | PowerAction::Hibernate
    )
}

fn exit_windows(action: PowerAction, force: bool) -> Result<(), PowerError> {
    let hybrid = action == PowerAction::Shutdown && fast_startup_enabled();
    let Some(flags) = exit_windows_flags(action, force, hybrid) else {
        return Err(PowerError::NotSupported { action });
    };
    if needs_shutdown_privilege(action) {
        enable_shutdown_privilege()?;
    }
    log::debug!("ExitWindowsEx({:#x}, {:#x})", flags.0, SHUTDOWN_REASON_PLANNED_OTHER.0);
    // SAFETY: plain FFI call with by-value flag arguments.
    unsafe { ExitWindowsEx(flags, SHUTDOWN_REASON_PLANNED_OTHER) }
        .map_err(|e| PowerError::os("ExitWindowsEx", &e))
}

fn sleep() -> Result<(), PowerError> {
    let method = match RawCaps::query() {
        Some(caps) => caps.sleep_method(),
        // Capabilities unknown: let SetSuspendState decide and report.
        None => Some(SleepMethod::Suspend),
    };
    match method {
        Some(SleepMethod::Suspend) => suspend(PowerAction::Sleep),
        Some(SleepMethod::DisplayOff) => {
            log::info!("Modern Standby PC: turning the display off to enter standby");
            turn_display_off()
        }
        None => Err(PowerError::NotSupported {
            action: PowerAction::Sleep,
        }),
    }
}

fn hibernate() -> Result<(), PowerError> {
    if RawCaps::query().is_some_and(|caps| !caps.hibernate_supported()) {
        return Err(PowerError::NotSupported {
            action: PowerAction::Hibernate,
        });
    }
    suspend(PowerAction::Hibernate)
}

/// `SetSuspendState` for Sleep (S1–S3) or Hibernate. Blocks until the PC resumes.
fn suspend(action: PowerAction) -> Result<(), PowerError> {
    enable_shutdown_privilege()?;
    let hibernate = action == PowerAction::Hibernate;
    // SAFETY: plain FFI call with by-value arguments (bForce has no effect; wake events stay enabled).
    if unsafe { SetSuspendState(hibernate, false, false) } {
        return Ok(());
    }
    let error = windows::core::Error::from_thread();
    if error.code() == HRESULT::from_win32(ERROR_NOT_SUPPORTED.0) {
        Err(PowerError::NotSupported { action })
    } else {
        Err(PowerError::os("SetSuspendState", &error))
    }
}

fn lock() -> Result<(), PowerError> {
    // SAFETY: plain FFI call without arguments.
    unsafe { LockWorkStation() }.map_err(|e| PowerError::os("LockWorkStation", &e))
}

/// Turns the display off with `SC_MONITORPOWER`, which on Modern Standby PCs enters standby.
///
/// The command goes to a private invisible window (its default window procedure performs it) instead of
/// `HWND_BROADCAST`, so no other application can replay it later.
fn turn_display_off() -> Result<(), PowerError> {
    let (msg, wparam, lparam) = display_off_message();
    send_to_private_window(msg, wparam, lparam).map(|_| ())
}

/// The `WM_SYSCOMMAND` / `SC_MONITORPOWER` / off message.
fn display_off_message() -> (u32, WPARAM, LPARAM) {
    (
        WM_SYSCOMMAND,
        WPARAM(SC_MONITORPOWER as usize),
        LPARAM(MONITOR_OFF),
    )
}

/// Sends one message to an invisible top-level window of the system `STATIC` class that exists only for this
/// call on the calling thread, so the default window procedure handles it.
fn send_to_private_window(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Result<LRESULT, PowerError> {
    // SAFETY: creates an invisible window (no WS_VISIBLE) owned by this thread. The class name is a static
    // NUL-terminated string; the other arguments are plain values or null.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .map_err(|e| PowerError::os("CreateWindowExW", &e))?;
    // SAFETY: `hwnd` was created on this thread, so SendMessageW runs its window procedure synchronously; the
    // parameters are plain values, not pointers.
    let result = unsafe { SendMessageW(hwnd, msg, Some(wparam), Some(lparam)) };
    // SAFETY: `hwnd` is our own window and is destroyed on the thread that created it, exactly once.
    if let Err(error) = unsafe { DestroyWindow(hwnd) } {
        log::warn!("DestroyWindow failed: {error}");
    }
    Ok(result)
}

/// Enables `SE_SHUTDOWN_NAME` in the process token (required for shutdown, restart and `SetSuspendState`).
///
/// Enabling a privilege the token holds is harmless and idempotent; the privilege stays enabled.
pub(crate) fn enable_shutdown_privilege() -> Result<(), PowerError> {
    let token = open_process_token(TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?;
    let mut luid = LUID::default();
    // SAFETY: SE_SHUTDOWN_NAME is a static NUL-terminated string and `luid` a valid out-pointer.
    unsafe { LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid) }
        .map_err(|e| PowerError::os("LookupPrivilegeValueW", &e))?;
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: the token is open with TOKEN_ADJUST_PRIVILEGES; `privileges` is a fully initialised
    // TOKEN_PRIVILEGES with one entry that outlives the call; no previous state is requested.
    unsafe { AdjustTokenPrivileges(*token, false, Some(&privileges), 0, None, None) }
        .map_err(|e| PowerError::os("AdjustTokenPrivileges", &e))?;
    // AdjustTokenPrivileges also succeeds when the token does not hold the privilege; it reports that through
    // the last error, which nothing has overwritten since the call returned.
    // SAFETY: reads the calling thread's last-error value.
    if unsafe { GetLastError() } == ERROR_NOT_ALL_ASSIGNED {
        return Err(PowerError::PrivilegeNotHeld);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::{GetTokenInformation, TokenPrivileges};

    const ALL: [PowerAction; 6] = [
        PowerAction::Shutdown,
        PowerAction::Restart,
        PowerAction::Sleep,
        PowerAction::Hibernate,
        PowerAction::Lock,
        PowerAction::LogOff,
    ];

    fn flags(action: PowerAction, force: bool, hybrid: bool) -> u32 {
        exit_windows_flags(action, force, hybrid)
            .expect("an ExitWindowsEx action")
            .0
    }

    #[test]
    fn shutdown_powers_off_and_is_hybrid_only_when_asked() {
        assert_eq!(
            flags(PowerAction::Shutdown, false, true),
            (EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN | EWX_FORCEIFHUNG).0
        );
        assert_eq!(flags(PowerAction::Shutdown, false, true), 0x0040_0019);
        assert_eq!(
            flags(PowerAction::Shutdown, false, false),
            (EWX_SHUTDOWN | EWX_POWEROFF | EWX_FORCEIFHUNG).0
        );
        assert_eq!(
            flags(PowerAction::Shutdown, true, true),
            (EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN | EWX_FORCE).0
        );
        assert_eq!(
            flags(PowerAction::Shutdown, true, false),
            (EWX_SHUTDOWN | EWX_POWEROFF | EWX_FORCE).0
        );
    }

    #[test]
    fn restart_is_a_plain_reboot_even_when_hybrid_is_requested() {
        for hybrid in [false, true] {
            assert_eq!(
                flags(PowerAction::Restart, false, hybrid),
                (EWX_REBOOT | EWX_FORCEIFHUNG).0
            );
            assert_eq!(
                flags(PowerAction::Restart, true, hybrid),
                (EWX_REBOOT | EWX_FORCE).0
            );
        }
    }

    #[test]
    fn log_off_never_shuts_down_or_reboots() {
        for hybrid in [false, true] {
            assert_eq!(
                flags(PowerAction::LogOff, false, hybrid),
                EWX_FORCEIFHUNG.0,
                "EWX_LOGOFF is 0"
            );
            assert_eq!(flags(PowerAction::LogOff, true, hybrid), EWX_FORCE.0);
        }
        assert_eq!(EWX_LOGOFF.0, 0);
    }

    #[test]
    fn force_maps_to_exactly_one_force_flag() {
        for action in ALL {
            for hybrid in [false, true] {
                for force in [false, true] {
                    let Some(f) = exit_windows_flags(action, force, hybrid) else {
                        continue;
                    };
                    assert_eq!(f.contains(EWX_FORCE), force, "{action} force={force}");
                    assert_eq!(f.contains(EWX_FORCEIFHUNG), !force, "{action} force={force}");
                }
            }
        }
    }

    #[test]
    fn only_shutdown_restart_and_log_off_use_exit_windows() {
        for action in ALL {
            let uses = exit_windows_flags(action, false, false).is_some();
            assert_eq!(
                uses,
                matches!(
                    action,
                    PowerAction::Shutdown | PowerAction::Restart | PowerAction::LogOff
                ),
                "{action}"
            );
        }
    }

    #[test]
    fn exactly_one_operation_bit_per_action() {
        let operations = EWX_SHUTDOWN.0 | EWX_REBOOT.0 | EWX_POWEROFF.0;
        assert_eq!(
            flags(PowerAction::Shutdown, false, false) & operations,
            EWX_SHUTDOWN.0 | EWX_POWEROFF.0
        );
        assert_eq!(flags(PowerAction::Restart, false, false) & operations, EWX_REBOOT.0);
        assert_eq!(flags(PowerAction::LogOff, false, false) & operations, 0);
        for action in ALL {
            for force in [false, true] {
                if let Some(f) = exit_windows_flags(action, force, true) {
                    assert_eq!(
                        f.contains(EWX_HYBRID_SHUTDOWN),
                        action == PowerAction::Shutdown,
                        "{action}"
                    );
                }
            }
        }
    }

    #[test]
    fn shutdown_reason_is_planned_other() {
        assert_eq!(SHUTDOWN_REASON_PLANNED_OTHER.0, 0x8000_0000);
        assert_ne!(SHUTDOWN_REASON_PLANNED_OTHER.0, 0, "zero means an unplanned shutdown");
    }

    #[test]
    fn privilege_is_needed_for_system_wide_actions_only() {
        assert!(needs_shutdown_privilege(PowerAction::Shutdown));
        assert!(needs_shutdown_privilege(PowerAction::Restart));
        assert!(needs_shutdown_privilege(PowerAction::Sleep));
        assert!(needs_shutdown_privilege(PowerAction::Hibernate));
        assert!(!needs_shutdown_privilege(PowerAction::LogOff));
        assert!(!needs_shutdown_privilege(PowerAction::Lock));
    }

    #[test]
    fn hybrid_follows_the_fast_startup_setting() {
        // Default installation: setting on, hiberfile present.
        assert!(hybrid_shutdown_wanted(None, Some(1), true));
        // User turned fast startup off.
        assert!(!hybrid_shutdown_wanted(None, Some(0), true));
        // Missing value: Windows default (on).
        assert!(hybrid_shutdown_wanted(None, None, true));
        // Any non-zero value counts as on.
        assert!(hybrid_shutdown_wanted(None, Some(2), true));
    }

    #[test]
    fn hybrid_policy_can_force_but_not_forbid() {
        assert!(hybrid_shutdown_wanted(Some(1), Some(0), true), "policy requires fast startup");
        assert!(!hybrid_shutdown_wanted(Some(0), Some(0), true), "disabled policy defers to setting");
        assert!(hybrid_shutdown_wanted(Some(0), Some(1), true), "disabled policy defers to setting");
        assert!(!hybrid_shutdown_wanted(Some(7), Some(0), true), "unknown policy defers to setting");
    }

    #[test]
    fn hybrid_is_never_requested_without_a_hiberfile() {
        for policy in [None, Some(0), Some(1)] {
            for setting in [None, Some(0), Some(1)] {
                assert!(!hybrid_shutdown_wanted(policy, setting, false));
            }
        }
    }

    #[test]
    fn display_off_message_is_sc_monitorpower_off() {
        // Only the message is checked; it is never sent by the tests (it would switch the display off).
        let (msg, wparam, lparam) = display_off_message();
        assert_eq!(msg, 0x0112, "WM_SYSCOMMAND");
        assert_eq!(wparam.0, 0xF170, "SC_MONITORPOWER");
        assert_eq!(lparam.0, 2, "2 = off (1 = low power, -1 = on)");
    }

    #[test]
    fn private_window_round_trip_with_harmless_messages() {
        use windows::Win32::UI::WindowsAndMessaging::{WM_GETTEXTLENGTH, WM_NULL};
        // WM_NULL does nothing; WM_GETTEXTLENGTH proves the STATIC window procedure answered (no title).
        let result = send_to_private_window(WM_NULL, WPARAM(0), LPARAM(0)).expect("window");
        assert_eq!(result.0, 0);
        let length =
            send_to_private_window(WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).expect("window");
        assert_eq!(length.0, 0);
        // Works from any thread, including ones without a message loop.
        let handles: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(|| {
                    send_to_private_window(WM_NULL, WPARAM(0), LPARAM(0)).map(|r| r.0)
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().expect("thread"), Ok(0));
        }
    }

    #[test]
    fn fast_startup_query_is_stable() {
        // Reads the registry and GetPwrCapabilities only.
        let first = fast_startup_enabled();
        eprintln!("fast startup enabled on this machine: {first}");
        assert_eq!(first, fast_startup_enabled());
    }

    /// Whether SeShutdownPrivilege is currently enabled in this process's token.
    fn shutdown_privilege_enabled() -> bool {
        let token = open_process_token(TOKEN_QUERY).expect("token");
        let mut needed = 0u32;
        // SAFETY: size query with a null buffer; `needed` is a valid out-pointer.
        let _ = unsafe { GetTokenInformation(*token, TokenPrivileges, None, 0, &mut needed) };
        assert!(needed as usize >= size_of::<TOKEN_PRIVILEGES>());
        // u64 storage keeps the buffer aligned for TOKEN_PRIVILEGES.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: `buffer` is valid for writes of at least `needed` bytes.
        unsafe {
            GetTokenInformation(
                *token,
                TokenPrivileges,
                Some(buffer.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
        }
        .expect("TokenPrivileges");
        let header = buffer.as_ptr().cast::<TOKEN_PRIVILEGES>();
        // SAFETY: the buffer holds a TOKEN_PRIVILEGES header followed by `PrivilegeCount` entries, all written
        // by GetTokenInformation within `needed` bytes.
        let entries = unsafe {
            let count = (*header).PrivilegeCount as usize;
            std::slice::from_raw_parts(
                (&raw const (*header).Privileges).cast::<LUID_AND_ATTRIBUTES>(),
                count,
            )
        };
        let mut luid = LUID::default();
        // SAFETY: static privilege name and valid out-pointer.
        unsafe { LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid) }
            .expect("lookup");
        entries
            .iter()
            .any(|e| e.Luid == luid && e.Attributes.contains(SE_PRIVILEGE_ENABLED))
    }

    #[test]
    fn enabling_the_shutdown_privilege_on_our_own_token_works() {
        // Only changes this test process's token; nothing is shut down.
        match enable_shutdown_privilege() {
            Ok(()) => {
                assert!(shutdown_privilege_enabled());
                // Idempotent.
                enable_shutdown_privilege().expect("second enable");
                assert!(shutdown_privilege_enabled());
            }
            // An account without the "Shut down the system" right (rare on workstations).
            Err(PowerError::PrivilegeNotHeld) => assert!(!shutdown_privilege_enabled()),
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
}
