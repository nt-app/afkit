//! The crate's error type.

use serde::ser::{Serialize, SerializeStruct, Serializer};

use crate::{TaskId, TaskState};

/// Errors returned by scheduler operations.
///
/// Serializes as `{ "kind": "<variantInCamelCase>", "message": "<Display text>" }` so the UI can
/// localise by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchedulerError {
    /// No task with this id is known: never armed, or finished long ago.
    #[error("task {id} not found")]
    NotFound {
        /// The unknown id.
        id: TaskId,
    },
    /// The task already finished (fired, cancelled, missed or failed) and cannot be changed.
    #[error("task {id} is no longer active: {state}")]
    NotActive {
        /// The task id.
        id: TaskId,
        /// The final state the task is in.
        state: TaskState,
    },
    /// A countdown or extension length is outside 1 s ..= 7 days.
    #[error("duration of {ms} ms is out of range (1 s to 7 days)")]
    InvalidDuration {
        /// The rejected length in milliseconds.
        ms: u64,
    },
    /// An `At` time is out of range (hour 0..=23, minute 0..=59) or has no local occurrence.
    #[error("invalid time {hour:02}:{minute:02}")]
    InvalidTime {
        /// The rejected hour.
        hour: u8,
        /// The rejected minute.
        minute: u8,
    },
}

impl SchedulerError {
    /// Stable camelCase name of the variant, as serialized in `kind`.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "notFound",
            Self::NotActive { .. } => "notActive",
            Self::InvalidDuration { .. } => "invalidDuration",
            Self::InvalidTime { .. } => "invalidTime",
        }
    }
}

impl Serialize for SchedulerError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut error = serializer.serialize_struct("SchedulerError", 2)?;
        error.serialize_field("kind", self.kind())?;
        error.serialize_field("message", &self.to_string())?;
        error.end()
    }
}
