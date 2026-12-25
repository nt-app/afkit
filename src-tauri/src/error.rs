//! [`AppError`]: the error every command returns.

use afkit_clicker::ClickerError;
use afkit_power::PowerError;
use afkit_process::ProcessError;
use afkit_scheduler::SchedulerError;
use serde::ser::{Serialize, SerializeStruct, Serializer};

/// Error of an IPC command.
///
/// Serialised like the feature crates' errors, `{ "kind": "<camelCase>", "message": "<English text>" }`;
/// errors of a feature crate keep that crate's `kind` (`captureBusy`, `cancelled`, `notFound`, …), so the UI
/// can localise by `kind` alone.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// From `afkit-clicker`.
    #[error(transparent)]
    Clicker(#[from] ClickerError),
    /// From `afkit-power`.
    #[error(transparent)]
    Power(#[from] PowerError),
    /// From `afkit-process`.
    #[error(transparent)]
    Process(#[from] ProcessError),
    /// From `afkit-scheduler`.
    #[error(transparent)]
    Scheduler(#[from] SchedulerError),
    /// An argument the app itself rejects (kind `invalidInput`), e.g. an empty process name.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// A window, thread or runtime failure inside the app (kind `internal`).
    #[error("{0}")]
    Internal(String),
    /// The clicker cannot start while a process kill that stops it is still running (kind
    /// `processEnding`), so no click lands on the closing program.
    #[error("a process is being ended together with the clicker; start the clicker once it is done")]
    ProcessEnding,
}

impl AppError {
    /// The `kind` sent to the UI.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Clicker(error) => error.kind(),
            Self::Power(error) => error.kind(),
            Self::Process(error) => error.kind(),
            Self::Scheduler(error) => error.kind(),
            Self::InvalidInput(_) => "invalidInput",
            Self::Internal(_) => "internal",
            Self::ProcessEnding => "processEnding",
        }
    }
}

impl From<tauri::Error> for AppError {
    fn from(error: tauri::Error) -> Self {
        Self::Internal(error.to_string())
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut error = serializer.serialize_struct("AppError", 2)?;
        error.serialize_field("kind", self.kind())?;
        error.serialize_field("message", &self.to_string())?;
        error.end()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn crate_errors_keep_their_kind() {
        let cases = [
            (AppError::from(ClickerError::CaptureBusy), "captureBusy"),
            (AppError::from(PowerError::Cancelled), "cancelled"),
            (
                AppError::from(ProcessError::NoForegroundWindow),
                "noForegroundWindow",
            ),
            (
                AppError::from(SchedulerError::NotFound { id: 4 }),
                "notFound",
            ),
            (AppError::InvalidInput("empty".into()), "invalidInput"),
            (AppError::Internal("x".into()), "internal"),
            (AppError::ProcessEnding, "processEnding"),
        ];
        for (error, kind) in cases {
            let value = serde_json::to_value(&error).unwrap();
            assert_eq!(value["kind"], json!(kind));
            assert_eq!(value["message"], json!(error.to_string()));
        }
        assert_eq!(
            serde_json::to_value(AppError::from(SchedulerError::NotFound { id: 4 })).unwrap(),
            json!({ "kind": "notFound", "message": "task 4 not found" })
        );
    }
}
