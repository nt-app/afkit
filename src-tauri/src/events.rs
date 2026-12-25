//! Event names and payloads sent from Rust to the UI (`docs/ARCHITECTURE.md`, "Events").

use afkit_process::KillReport;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::action::Task;

/// `ClickerStatus`, on every state change and at ≤ 10 Hz while the clicker is active.
pub const CLICKER_STATUS: &str = "clicker:status";
/// `Task[]`: the active tasks after every change and about once per second while one is armed.
pub const TASKS_CHANGED: &str = "tasks:changed";
/// [`TaskWarning`].
pub const TASKS_WARNING: &str = "tasks:warning";
/// `Task`: the deadline was reached and the action is being performed.
pub const TASKS_FIRED: &str = "tasks:fired";
/// `Task`: the deadline passed while the PC was asleep; the action was not performed.
pub const TASKS_MISSED: &str = "tasks:missed";
/// [`TaskFailed`].
pub const TASKS_FAILED: &str = "tasks:failed";
/// [`ProcessKilled`]: a scheduled kill or the kill-foreground hotkey finished.
pub const PROCESS_KILLED: &str = "process:killed";
/// `Point`: the capture-point hotkey was pressed; the payload is the cursor position.
pub const HOTKEY_CAPTURE_POINT: &str = "hotkey:capture-point";
/// No payload: the mini-mode hotkey was pressed.
pub const HOTKEY_MINI_TOGGLE: &str = "hotkey:mini-toggle";
/// [`LoupeFrame`], ≤ 30 Hz, sent to the `loupe` window only.
pub const LOUPE_FRAME: &str = "loupe:frame";
/// No payload: the user asked to quit while a power task is active; the UI asks and calls `app_quit`.
pub const APP_QUIT_REQUESTED: &str = "app:quit-requested";

/// Payload of [`TASKS_WARNING`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWarning<'a> {
    /// The task, still armed.
    pub task: &'a Task,
    /// The threshold that was reached, in ms before the deadline.
    pub threshold_ms: u64,
}

/// Payload of [`TASKS_FAILED`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFailed {
    /// The task in state `failed`.
    pub task: Task,
    /// What went wrong (English, from the feature crate).
    pub message: String,
}

/// Payload of [`PROCESS_KILLED`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessKilled {
    /// The scheduled task; `None` for the kill-foreground hotkey.
    pub task: Option<Task>,
    /// What was ended and what was not.
    pub report: KillReport,
    /// The task asked to stop the clicker too and a running clicker was stopped (before the kill).
    pub clicker_stopped: bool,
}

/// Payload of [`LOUPE_FRAME`]: the pixels around the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoupeFrame {
    /// Cursor position (centre pixel) in physical virtual-screen pixels.
    pub x: i32,
    /// Cursor position (centre pixel) in physical virtual-screen pixels.
    pub y: i32,
    /// Width of the pixel block.
    pub width: u32,
    /// Height of the pixel block.
    pub height: u32,
    /// Row-major RGBA bytes, top row first, base64 (standard alphabet, padded).
    pub rgba: String,
}

/// Emits `event` to every webview; a failure is only logged.
pub fn emit<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    if let Err(error) = app.emit(event, payload) {
        log::warn!("failed to emit {event}: {error}");
    }
}

/// Emits `event` to the webviews with `label` only; a failure is only logged.
pub fn emit_to<S: Serialize + Clone>(app: &AppHandle, label: &str, event: &str, payload: S) {
    if let Err(error) = app.emit_to(label, event, payload) {
        log::warn!("failed to emit {event} to {label}: {error}");
    }
}

#[cfg(test)]
mod tests {
    use afkit_power::PowerAction;
    use afkit_process::{KillFailure, KillFailureReason};
    use afkit_scheduler::{TaskState, Trigger};
    use serde_json::json;

    use super::*;
    use crate::action::ScheduledAction;

    fn task() -> Task {
        Task {
            id: 3,
            action: ScheduledAction::Power {
                action: PowerAction::Restart,
                force: false,
            },
            trigger: Trigger::After { ms: 600_000 },
            state: TaskState::Armed,
            fire_at_ms: Some(1_000),
            remaining_ms: 30_000,
            total_ms: 600_000,
            armed_at_ms: 0,
            error: None,
        }
    }

    #[test]
    fn warning_payload_shape() {
        let task = task();
        let value = serde_json::to_value(TaskWarning {
            task: &task,
            threshold_ms: 30_000,
        })
        .unwrap();
        assert_eq!(value["thresholdMs"], json!(30_000));
        assert_eq!(value["task"]["id"], json!(3));
    }

    #[test]
    fn killed_payload_shape() {
        let value = serde_json::to_value(ProcessKilled {
            task: None,
            clicker_stopped: false,
            report: KillReport {
                ended: vec![10, 11],
                failed: vec![KillFailure {
                    pid: 12,
                    name: "a.exe".into(),
                    reason: KillFailureReason::AccessDenied,
                }],
            },
        })
        .unwrap();
        assert_eq!(
            value,
            json!({
                "task": null,
                "report": {
                    "ended": [10, 11],
                    "failed": [{ "pid": 12, "name": "a.exe", "reason": { "kind": "accessDenied" } }]
                },
                "clickerStopped": false
            })
        );
    }

    #[test]
    fn failed_and_loupe_payload_shapes() {
        let value = serde_json::to_value(TaskFailed {
            task: task(),
            message: "boom".into(),
        })
        .unwrap();
        assert_eq!(value["message"], json!("boom"));
        let frame = LoupeFrame {
            x: -5,
            y: 7,
            width: 1,
            height: 1,
            rgba: "AAAA/w==".into(),
        };
        assert_eq!(
            serde_json::to_value(frame).unwrap(),
            json!({ "x": -5, "y": 7, "width": 1, "height": 1, "rgba": "AAAA/w==" })
        );
    }
}
