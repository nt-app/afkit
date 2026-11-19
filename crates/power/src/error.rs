//! [`PowerError`], the single error type of the crate.

use serde::ser::{Serialize, SerializeStruct, Serializer};
use windows::Win32::Foundation::{
    ERROR_PRIVILEGE_NOT_HELD, ERROR_SHUTDOWN_IN_PROGRESS, ERROR_SHUTDOWN_IS_SCHEDULED, WIN32_ERROR,
};
use windows::core::HRESULT;

use crate::PowerAction;

/// Errors returned by `afkit-power`.
///
/// Serialised for the UI as `{ "kind": "<variantInCamelCase>", "message": "<Display text>" }` (see
/// [`PowerError::kind`]); the UI localises by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PowerError {
    /// The user declined the UAC prompt (`ERROR_CANCELLED`).
    #[error("the request for administrator rights was cancelled")]
    Cancelled,

    /// The action is not available on this PC: no sleep state, hibernation turned off, or Windows rejected
    /// the request as unsupported.
    #[error("{action} is not supported on this system")]
    NotSupported {
        /// The action that cannot be performed.
        action: PowerAction,
    },

    /// Only shutdown and restart can be handed off to Windows.
    #[error("{action} cannot be handed off to Windows; only shutdown and restart can")]
    HandoffUnsupported {
        /// The action that was passed to [`crate::handoff_to_windows`].
        action: PowerAction,
    },

    /// The account does not hold the "Shut down the system" right (`SeShutdownPrivilege`), so the privilege
    /// cannot be enabled.
    #[error("this account is not allowed to shut down the system (SeShutdownPrivilege is not held)")]
    PrivilegeNotHeld,

    /// Windows already has a shutdown in progress or scheduled (for example by an earlier hand-off or
    /// another `shutdown /t`).
    #[error("a system shutdown is already in progress or scheduled")]
    ShutdownInProgress,

    /// An argument cannot be passed on a Windows command line (it contains a NUL character).
    #[error("invalid argument: {message}")]
    InvalidArgument {
        /// What is wrong with the argument.
        message: String,
    },

    /// A helper program could not be started. Not produced since the hand-off uses `InitiateShutdownW`
    /// instead of `shutdown.exe`; kept so the IPC error kinds stay stable.
    #[error("failed to start shutdown.exe: {message}")]
    Spawn {
        /// The I/O error text.
        message: String,
    },

    /// A Windows API call failed.
    #[error("{call} failed: {message} ({})", code_text(*.code))]
    Os {
        /// The function that failed, e.g. `"ExitWindowsEx"` or `"InitiateShutdownW"`.
        call: &'static str,
        /// The Win32 error code, or the raw `HRESULT` bits when the error is not a Win32 error.
        code: u32,
        /// The system description of the error (in the Windows display language).
        message: String,
    },
}

impl PowerError {
    /// The camelCase variant name used as `kind` in the serialised form, e.g. `"notSupported"`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::NotSupported { .. } => "notSupported",
            Self::HandoffUnsupported { .. } => "handoffUnsupported",
            Self::PrivilegeNotHeld => "privilegeNotHeld",
            Self::ShutdownInProgress => "shutdownInProgress",
            Self::InvalidArgument { .. } => "invalidArgument",
            Self::Spawn { .. } => "spawn",
            Self::Os { .. } => "os",
        }
    }

    /// Converts a failed Windows call into a [`PowerError`], recognising the Win32 codes that have a
    /// dedicated variant.
    pub(crate) fn os(call: &'static str, error: &windows::core::Error) -> Self {
        let hr = error.code();
        match win32_code(hr) {
            Some(code) => Self::from_win32(call, code),
            None => Self::Os {
                call,
                code: hr.0 as u32,
                message: describe(hr, error.message()),
            },
        }
    }

    /// Maps a Win32 error code to a [`PowerError`].
    pub(crate) fn from_win32(call: &'static str, code: u32) -> Self {
        match WIN32_ERROR(code) {
            ERROR_PRIVILEGE_NOT_HELD => Self::PrivilegeNotHeld,
            ERROR_SHUTDOWN_IN_PROGRESS | ERROR_SHUTDOWN_IS_SCHEDULED => Self::ShutdownInProgress,
            _ => {
                let hr = HRESULT::from_win32(code);
                Self::Os {
                    call,
                    code,
                    message: describe(hr, hr.message()),
                }
            }
        }
    }
}

impl Serialize for PowerError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("PowerError", 2)?;
        state.serialize_field("kind", self.kind())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

/// The Win32 error code wrapped in an `HRESULT` (`FACILITY_WIN32`, `0x8007xxxx`), or `None` for other
/// `HRESULT`s.
pub(crate) fn win32_code(hr: HRESULT) -> Option<u32> {
    let bits = hr.0 as u32;
    if bits == 0 {
        Some(0)
    } else if bits & 0xFFFF_0000 == 0x8007_0000 {
        Some(bits & 0xFFFF)
    } else {
        None
    }
}

/// A non-empty, single-line description for an error code.
fn describe(hr: HRESULT, message: String) -> String {
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let message = message.trim_end_matches('.').to_owned();
    if hr.0 == 0 {
        // GetLastError() was not set by the failing call.
        "the call failed without reporting an error code".to_owned()
    } else if message.is_empty() {
        "unknown error".to_owned()
    } else {
        message
    }
}

/// `"error 1190"` for Win32 codes, `"HRESULT 0x80004005"` for anything larger.
fn code_text(code: u32) -> String {
    if code <= 0xFFFF {
        format!("error {code}")
    } else {
        format!("HRESULT {code:#010X}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_NOT_SUPPORTED, E_FAIL,
    };

    fn every_variant() -> Vec<PowerError> {
        vec![
            PowerError::Cancelled,
            PowerError::NotSupported {
                action: PowerAction::Sleep,
            },
            PowerError::HandoffUnsupported {
                action: PowerAction::Lock,
            },
            PowerError::PrivilegeNotHeld,
            PowerError::ShutdownInProgress,
            PowerError::InvalidArgument {
                message: "argument 0 contains a NUL character".to_owned(),
            },
            PowerError::Spawn {
                message: "file not found".to_owned(),
            },
            PowerError::Os {
                call: "ExitWindowsEx",
                code: 5,
                message: "Access is denied".to_owned(),
            },
        ]
    }

    #[test]
    fn serialises_as_kind_and_message() {
        for error in every_variant() {
            let json = serde_json::to_value(&error).expect("serialise");
            let object = json.as_object().expect("an object");
            assert_eq!(object.len(), 2, "{json}");
            assert_eq!(object["kind"], error.kind());
            assert_eq!(object["message"], error.to_string());
        }
    }

    #[test]
    fn kinds_are_unique_camel_case_variant_names() {
        let kinds: Vec<&str> = every_variant().iter().map(PowerError::kind).collect();
        assert_eq!(
            kinds,
            [
                "cancelled",
                "notSupported",
                "handoffUnsupported",
                "privilegeNotHeld",
                "shutdownInProgress",
                "invalidArgument",
                "spawn",
                "os"
            ]
        );
    }

    #[test]
    fn display_texts_are_single_line() {
        for error in every_variant() {
            let text = error.to_string();
            assert!(!text.is_empty());
            assert!(!text.contains('\n') && !text.contains('\r'), "{text:?}");
        }
        assert_eq!(
            PowerError::NotSupported {
                action: PowerAction::Hibernate
            }
            .to_string(),
            "hibernation is not supported on this system"
        );
        assert_eq!(
            PowerError::Os {
                call: "ExitWindowsEx",
                code: 5,
                message: "Access is denied".to_owned()
            }
            .to_string(),
            "ExitWindowsEx failed: Access is denied (error 5)"
        );
        assert_eq!(
            PowerError::Os {
                call: "X",
                code: 0x8000_4005,
                message: "Unspecified error".to_owned()
            }
            .to_string(),
            "X failed: Unspecified error (HRESULT 0x80004005)"
        );
    }

    #[test]
    fn win32_code_unwraps_only_facility_win32() {
        assert_eq!(win32_code(HRESULT::from_win32(5)), Some(5));
        assert_eq!(win32_code(HRESULT::from_win32(1223)), Some(1223));
        assert_eq!(win32_code(HRESULT(0)), Some(0));
        assert_eq!(win32_code(E_FAIL), None);
    }

    #[test]
    fn from_win32_maps_dedicated_codes() {
        assert_eq!(
            PowerError::from_win32("X", ERROR_PRIVILEGE_NOT_HELD.0),
            PowerError::PrivilegeNotHeld
        );
        assert_eq!(
            PowerError::from_win32("X", ERROR_SHUTDOWN_IN_PROGRESS.0),
            PowerError::ShutdownInProgress
        );
        assert_eq!(
            PowerError::from_win32("X", ERROR_SHUTDOWN_IS_SCHEDULED.0),
            PowerError::ShutdownInProgress
        );
        match PowerError::from_win32("X", ERROR_ACCESS_DENIED.0) {
            PowerError::Os {
                call,
                code,
                message,
            } => {
                assert_eq!(call, "X");
                assert_eq!(code, 5);
                assert!(!message.is_empty());
                assert!(!message.ends_with('.') && !message.ends_with('\n'), "{message:?}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn os_error_from_windows_error_keeps_the_win32_code() {
        let error = windows::core::Error::from_hresult(HRESULT::from_win32(ERROR_NOT_SUPPORTED.0));
        match PowerError::os("SetSuspendState", &error) {
            PowerError::Os { call, code, .. } => {
                assert_eq!(call, "SetSuspendState");
                assert_eq!(code, ERROR_NOT_SUPPORTED.0);
            }
            other => panic!("unexpected {other:?}"),
        }
        let cancelled = windows::core::Error::from_hresult(HRESULT::from_win32(ERROR_CANCELLED.0));
        assert!(matches!(
            PowerError::os("ShellExecuteExW", &cancelled),
            PowerError::Os { code: 1223, .. }
        ));
        let generic = windows::core::Error::from_hresult(E_FAIL);
        assert!(matches!(
            PowerError::os("CoCreateInstance", &generic),
            PowerError::Os { code: 0x8000_4005, .. }
        ));
    }

    #[test]
    fn unknown_codes_still_have_a_message() {
        match PowerError::from_win32("shutdown.exe", 0xBEEF) {
            PowerError::Os { message, .. } => assert!(!message.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            describe(HRESULT(0), String::new()),
            "the call failed without reporting an error code"
        );
        assert_eq!(describe(E_FAIL, "  \r\n".to_owned()), "unknown error");
        assert_eq!(
            describe(E_FAIL, "Line one.\r\nLine two.\r\n".to_owned()),
            "Line one. Line two"
        );
    }
}
