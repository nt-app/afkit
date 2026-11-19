//! The crate's error type.

use serde::ser::{Serialize, SerializeStruct, Serializer};

/// Errors returned by `afkit-process`.
///
/// Serialised for the UI as `{ "kind": "<variantInCamelCase>", "message": "<Display text>" }`
/// so the frontend can localise by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProcessError {
    /// A Windows API call failed.
    #[error("{context} failed: {message} ({code:#010x})")]
    Os {
        /// Name of the failing API, e.g. `CreateToolhelp32Snapshot`.
        context: &'static str,
        /// The `HRESULT` reported by Windows.
        code: i32,
        /// System message for `code`.
        message: String,
    },
    /// An argument is out of range, for example an icon size of 0 px.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// No icon could be read for the path (the file is missing or unreadable).
    #[error("no icon available for {path}")]
    NoIcon {
        /// The path that was asked for.
        path: String,
    },
    /// Encoding an icon as PNG failed.
    #[error("PNG encoding failed: {0}")]
    Encode(String),
    /// There is no foreground window, for example while the workstation is locked.
    #[error("there is no foreground window")]
    NoForegroundWindow,
    /// The process is protected (SPEC §7), is the Windows shell or is AFKit itself; AFKit never ends it here.
    #[error("{name} (PID {pid}) is protected and is not ended by AFKit")]
    Protected {
        /// Process identifier.
        pid: u32,
        /// Executable name, e.g. `explorer.exe`.
        name: String,
    },
}

impl ProcessError {
    /// The variant name in camelCase, as sent to the UI in the `kind` field.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Os { .. } => "os",
            Self::InvalidArgument(_) => "invalidArgument",
            Self::NoIcon { .. } => "noIcon",
            Self::Encode(_) => "encode",
            Self::NoForegroundWindow => "noForegroundWindow",
            Self::Protected { .. } => "protected",
        }
    }

    /// Wraps a failed Windows API call.
    pub(crate) fn os(context: &'static str, error: &windows::core::Error) -> Self {
        Self::Os {
            context,
            code: error.code().0,
            message: error.message(),
        }
    }
}

impl Serialize for ProcessError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("ProcessError", 2)?;
        state.serialize_field("kind", self.kind())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_kind_and_message() {
        let cases = [
            (
                ProcessError::Os {
                    context: "OpenProcess",
                    code: 0x8007_0005_u32 as i32,
                    message: "Access is denied.".into(),
                },
                "os",
                "OpenProcess failed: Access is denied. (0x80070005)",
            ),
            (
                ProcessError::InvalidArgument("size".into()),
                "invalidArgument",
                "invalid argument: size",
            ),
            (
                ProcessError::NoIcon {
                    path: "C:\\x.exe".into(),
                },
                "noIcon",
                "no icon available for C:\\x.exe",
            ),
            (
                ProcessError::Encode("boom".into()),
                "encode",
                "PNG encoding failed: boom",
            ),
            (
                ProcessError::NoForegroundWindow,
                "noForegroundWindow",
                "there is no foreground window",
            ),
            (
                ProcessError::Protected {
                    pid: 7,
                    name: "explorer.exe".into(),
                },
                "protected",
                "explorer.exe (PID 7) is protected and is not ended by AFKit",
            ),
        ];
        for (error, kind, message) in cases {
            assert_eq!(error.kind(), kind);
            let json = serde_json::to_value(&error).unwrap();
            assert_eq!(
                json,
                serde_json::json!({ "kind": kind, "message": message })
            );
        }
    }

    #[test]
    fn wraps_windows_errors() {
        let error =
            windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0057_u32 as i32));
        let wrapped = ProcessError::os("Test", &error);
        let ProcessError::Os {
            context,
            code,
            message,
        } = &wrapped
        else {
            panic!("expected Os, got {wrapped:?}");
        };
        assert_eq!(*context, "Test");
        assert_eq!(*code, 0x8007_0057_u32 as i32);
        assert!(!message.is_empty());
        assert!(wrapped.to_string().starts_with("Test failed: "));
    }
}
