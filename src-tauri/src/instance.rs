//! Single instance across integrity levels.
//!
//! `tauri-plugin-single-instance` detects a running AFKit through a named mutex and forwards the second
//! launch to it with `WM_COPYDATA` sent to a hidden window. Both break when the running instance is elevated
//! (after "Restart as administrator") and the new launch is not: the elevated instance's mutex denies the
//! normal process access (so the plugin takes it for the first instance and starts a second AFKit), and UIPI
//! drops `WM_COPYDATA` from a lower integrity level. This module closes both gaps:
//!
//! - [`forward_to_elevated_instance`] runs before the plugin: when the mutex exists but cannot be opened, an
//!   elevated instance owns it; the launch is forwarded to it with the plugin's own message format and this
//!   process exits instead of starting a second instance.
//! - [`accept_forwarding_from_lower_integrity`] lets `WM_COPYDATA` through to the plugin's window in an
//!   elevated instance.

use std::time::Duration;

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ChangeWindowMessageFilterEx, FindWindowW, GetWindowThreadProcessId,
    MSGFLT_ALLOW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{HSTRING, Owned};

/// `identifier` in `tauri.conf.json`; the plugin derives its object names from it.
pub const APP_IDENTIFIER: &str = "com.ntappw.afkit";

/// `dwData` of the plugin's current `WM_COPYDATA` format: cwd and arguments separated by NUL.
const COPYDATA_NUL_SEPARATED: usize = 1543;
/// How long to look for the running instance's window.
const FIND_WINDOW_ATTEMPTS: u32 = 40;
const FIND_WINDOW_PAUSE: Duration = Duration::from_millis(25);
/// How long the running instance may take to accept the forwarded launch.
const FORWARD_TIMEOUT_MS: u32 = 10_000;

fn mutex_name() -> String {
    format!("{APP_IDENTIFIER}-sim")
}

fn window_class() -> String {
    format!("{APP_IDENTIFIER}-sic")
}

fn window_title() -> String {
    format!("{APP_IDENTIFIER}-siw")
}

/// The plugin's hidden window, if one exists.
fn find_instance_window() -> Option<HWND> {
    let (class, title) = (HSTRING::from(window_class()), HSTRING::from(window_title()));
    // SAFETY: both strings are NUL-terminated HSTRINGs that outlive the call.
    unsafe { FindWindowW(&class, &title) }
        .ok()
        .filter(|hwnd| !hwnd.is_invalid())
}

/// The payload of the plugin's `WM_COPYDATA`: the working directory, then every argument, separated by NUL.
fn copydata_payload(cwd: &str, args: impl IntoIterator<Item = String>) -> Vec<u8> {
    let mut data = cwd.to_owned();
    for arg in args {
        data.push('\0');
        data.push_str(&arg);
    }
    data.into_bytes()
}

/// Called first thing in `run`, before the single-instance plugin. Returns `true` when an elevated AFKit is
/// already running (its mutex exists but this process may not open it); the launch has then been forwarded
/// to it (it shows its window) and the caller must exit.
pub fn forward_to_elevated_instance() -> bool {
    let name = HSTRING::from(mutex_name());
    // SAFETY: `name` is a NUL-terminated HSTRING that outlives the call.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
        Ok(handle) => {
            // SAFETY: OpenMutexW returned a new handle owned only here; `Owned` closes it once.
            drop(unsafe { Owned::new(handle) });
            false // a running instance we can reach: the plugin forwards to it
        }
        Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            forward();
            true
        }
        Err(_) => false, // no running instance
    }
}

/// Forwards this launch to the running instance's window, the way the plugin does.
fn forward() {
    let mut window = None;
    for _ in 0..FIND_WINDOW_ATTEMPTS {
        window = find_instance_window();
        if window.is_some() {
            break;
        }
        std::thread::sleep(FIND_WINDOW_PAUSE);
    }
    let Some(hwnd) = window else {
        eprintln!("AFKit is already running as administrator, but its window was not found");
        return;
    };
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer; a stale window only yields 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != 0 {
        // Lets the running instance bring its window to the front; failure only costs the focus.
        // SAFETY: plain FFI call.
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }
    let cwd = std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut payload = copydata_payload(&cwd, std::env::args_os().map(|a| a.to_string_lossy().into_owned()));
    let data = COPYDATASTRUCT {
        dwData: COPYDATA_NUL_SEPARATED,
        cbData: u32::try_from(payload.len()).unwrap_or(u32::MAX),
        lpData: payload.as_mut_ptr().cast(),
    };
    let mut result = 0usize;
    // SAFETY: `data` and the payload it points to outlive the synchronous call; WM_COPYDATA marshals them
    // into the receiving process.
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const data as isize),
            SMTO_ABORTIFHUNG,
            FORWARD_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    if sent.0 == 0 {
        eprintln!("AFKit is already running as administrator and did not answer");
    }
}

/// In an elevated instance (call in `setup`, after the plugin created its window): lets `WM_COPYDATA` from
/// lower integrity levels reach the plugin's window, so a normal launch can still show this instance.
pub fn accept_forwarding_from_lower_integrity() {
    let Some(hwnd) = find_instance_window() else {
        log::warn!("single-instance window not found; normal launches cannot reach this elevated instance");
        return;
    };
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != std::process::id() {
        log::warn!("the single-instance window belongs to PID {pid}, not to this instance");
        return;
    }
    // SAFETY: `hwnd` is a window of this process; only its message filter changes.
    match unsafe { ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None) } {
        Ok(()) => log::info!("normal launches may reach this elevated instance"),
        Err(error) => log::warn!("ChangeWindowMessageFilterEx failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_identifier_matches_the_tauri_config() {
        let config = include_str!("../tauri.conf.json");
        assert!(
            config.contains(&format!("\"identifier\": \"{APP_IDENTIFIER}\"")),
            "tauri.conf.json must use the identifier {APP_IDENTIFIER}"
        );
    }

    #[test]
    fn object_names_follow_the_plugin() {
        assert_eq!(mutex_name(), "com.ntappw.afkit-sim");
        assert_eq!(window_class(), "com.ntappw.afkit-sic");
        assert_eq!(window_title(), "com.ntappw.afkit-siw");
    }

    #[test]
    fn payload_is_nul_separated_without_terminator() {
        assert_eq!(
            copydata_payload(r"C:\Users", ["afkit.exe".to_owned(), "--x".to_owned()]),
            b"C:\\Users\0afkit.exe\0--x".to_vec()
        );
        assert_eq!(copydata_payload("", Vec::new()), Vec::<u8>::new());
    }
}
