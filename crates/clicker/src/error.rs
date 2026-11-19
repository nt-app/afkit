//! The crate's error type.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

/// Everything that can go wrong in `afkit-clicker`.
///
/// Serialises as `{ "kind": "<variantInCamelCase>", "message": "<Display text>" }` so the UI can
/// localise by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClickerError {
    /// A [`ClickerConfig`](crate::ClickerConfig) field is out of range.
    /// `field` is the camelCase IPC name of the field (for example `intervalMs` or `stop.ms`).
    #[error("invalid {field}: {message}")]
    InvalidConfig {
        /// camelCase name of the offending field.
        field: String,
        /// Human readable description of the allowed range.
        message: String,
    },
    /// The configured target point does not lie on any connected monitor.
    #[error("target point ({x}, {y}) is not on any monitor")]
    PointOffScreen {
        /// Horizontal virtual-screen coordinate.
        x: i32,
        /// Vertical virtual-screen coordinate.
        y: i32,
    },
    /// A low-level input hook could not be installed or its thread is not running.
    #[error("low-level input hook unavailable: {0}")]
    Hook(String),
    /// [`HookService::capture_click`](crate::HookService::capture_click) is already running.
    #[error("a click capture is already in progress")]
    CaptureBusy,
    /// Reading screen pixels failed (GDI error, secure desktop, …).
    #[error("screen capture failed: {0}")]
    Screen(String),
    /// A function argument is out of range.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// The click engine thread is not running or did not answer in time.
    #[error("the click engine is not responding")]
    EngineUnavailable,
}

impl ClickerError {
    /// The camelCase variant name used as `kind` in the serialised form.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidConfig { .. } => "invalidConfig",
            Self::PointOffScreen { .. } => "pointOffScreen",
            Self::Hook(_) => "hook",
            Self::CaptureBusy => "captureBusy",
            Self::Screen(_) => "screen",
            Self::InvalidArgument(_) => "invalidArgument",
            Self::EngineUnavailable => "engineUnavailable",
        }
    }

    pub(crate) fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::InvalidConfig { field: field.to_owned(), message: message.into() }
    }
}

impl Serialize for ClickerError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("ClickerError", 2)?;
        s.serialize_field("kind", self.kind())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serializes_as_kind_and_message() {
        let cases = [
            (ClickerError::invalid("intervalMs", "must be at least 1"), "invalidConfig", "invalid intervalMs: must be at least 1"),
            (ClickerError::PointOffScreen { x: -5, y: 7 }, "pointOffScreen", "target point (-5, 7) is not on any monitor"),
            (ClickerError::Hook("denied".into()), "hook", "low-level input hook unavailable: denied"),
            (ClickerError::CaptureBusy, "captureBusy", "a click capture is already in progress"),
            (ClickerError::Screen("BitBlt".into()), "screen", "screen capture failed: BitBlt"),
            (ClickerError::InvalidArgument("half".into()), "invalidArgument", "invalid argument: half"),
            (ClickerError::EngineUnavailable, "engineUnavailable", "the click engine is not responding"),
        ];
        for (err, kind, message) in cases {
            assert_eq!(err.kind(), kind);
            assert_eq!(serde_json::to_value(&err).unwrap(), json!({ "kind": kind, "message": message }));
        }
    }
}
