//! Data types exchanged with the app and the UI (serialised in camelCase).

use serde::{Deserialize, Serialize};

/// One running process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    /// Process identifier.
    pub pid: u32,
    /// Identifier of the creating process. It may refer to a process that already exited (or to a newer one
    /// that reused the PID); tree operations verify it with creation times.
    pub parent_pid: u32,
    /// Executable file name, e.g. `chrome.exe`.
    pub name: String,
    /// Full image path when the process can be queried.
    pub path: Option<String>,
    /// Title of the process's main visible top-level window.
    pub title: Option<String>,
    /// Private working set in bytes (Task Manager's "Memory" column); 0 when it cannot be read.
    pub memory_bytes: u64,
    /// `false` when AFKit lacks the right to end the process (elevated, another user's, OS-protected).
    /// `path` and `memory_bytes` may still be known in that case.
    pub accessible: bool,
    /// When the process was started (Unix epoch ms); `None` when it cannot be read. Pass it as
    /// [`KillTarget::Pid`]'s `created_ms` so a PID reused by another process is never ended.
    pub created_ms: Option<u64>,
}

/// Why the UI should warn before ending a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProcessWarning {
    /// `explorer.exe`: the taskbar, desktop and folder windows disappear and the shell restarts.
    ShellRestarts,
}

/// All instances of one executable, grouped case-insensitively by file name ("chrome.exe ×24").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessGroup {
    /// Executable file name as reported by the largest instance.
    pub name: String,
    /// Image path of the largest instance whose path is known.
    pub path: Option<String>,
    /// `FileDescription` from the executable's version resource, e.g. "Google Chrome".
    pub description: Option<String>,
    /// Number of instances; always `instances.len()`.
    pub count: usize,
    /// Sum of the instances' `memory_bytes`.
    pub memory_bytes: u64,
    /// Representative window title: the topmost main window among the instances.
    pub title: Option<String>,
    /// Instances, largest memory first (ties: lower PID first).
    pub instances: Vec<ProcessInfo>,
    /// Set for groups that need a warning before they are ended.
    pub warning: Option<ProcessWarning>,
}

/// Result of [`snapshot`](crate::snapshot).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessSnapshot {
    /// Groups, largest total memory first (ties: by name).
    pub groups: Vec<ProcessGroup>,
    /// Number of protected system processes left out of `groups`.
    pub hidden_system_count: usize,
}

/// Which processes to end.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum KillTarget {
    /// One process by identifier.
    Pid {
        /// Process identifier.
        pid: u32,
        /// The process's start time (Unix epoch ms, as in [`ProcessInfo::created_ms`]). When set, a process
        /// with this PID but another start time is a different program that reused the PID: it is left
        /// alone and the target is reported as [`KillFailureReason::NotFound`]. Omitted from JSON when `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created_ms: Option<u64>,
    },
    /// Every process whose executable name matches, case-insensitively. Surrounding whitespace is ignored and a
    /// name given without `.exe` also matches `<name>.exe`.
    Name {
        /// Executable name, e.g. `chrome.exe`.
        name: String,
    },
}

impl KillTarget {
    /// [`KillTarget::Pid`] without a start time (whatever process holds the PID when it is used).
    pub const fn pid(pid: u32) -> Self {
        Self::Pid {
            pid,
            created_ms: None,
        }
    }
}

/// How to end processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum KillMode {
    /// Ask the visible top-level windows to close (`WM_CLOSE`), wait up to `timeout_ms`, then terminate what is
    /// still running. Processes without windows are terminated without waiting.
    Graceful {
        /// How long to wait for the windows to close (serialised as `timeoutMs`).
        timeout_ms: u64,
    },
    /// Terminate immediately (`TerminateProcess`).
    Force,
}

impl KillMode {
    /// Default wait of the graceful mode (SPEC §7: 5 s).
    pub const DEFAULT_GRACEFUL_TIMEOUT_MS: u64 = 5_000;
}

impl Default for KillMode {
    /// `Graceful` with [`KillMode::DEFAULT_GRACEFUL_TIMEOUT_MS`], the SPEC default.
    fn default() -> Self {
        Self::Graceful {
            timeout_ms: Self::DEFAULT_GRACEFUL_TIMEOUT_MS,
        }
    }
}

/// Outcome of [`kill`](crate::kill).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillReport {
    /// Processes that are no longer running, in the order they ended (children before their parents).
    pub ended: Vec<u32>,
    /// Processes that were left running, or a target that matched nothing (`NotFound`, PID 0 for a name).
    pub failed: Vec<KillFailure>,
}

impl KillReport {
    /// `true` when nothing failed and at least one process ended.
    pub fn is_success(&self) -> bool {
        self.failed.is_empty() && !self.ended.is_empty()
    }
}

/// A process that could not be ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillFailure {
    /// Process identifier (0 when a name matched nothing).
    pub pid: u32,
    /// Executable name (empty when a PID matched nothing).
    pub name: String,
    /// Why it was not ended.
    pub reason: KillFailureReason,
}

/// Why a process was not ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum KillFailureReason {
    /// Windows denied the termination (elevated or another user's process); relaunching AFKit as administrator
    /// may help.
    AccessDenied,
    /// Protected system process, AFKit itself or one of AFKit's own child processes: never touched.
    Protected,
    /// No such process (it may have exited already).
    NotFound,
    /// Termination was requested but the process had not exited within a few seconds.
    StillRunning,
    /// Any other Windows error.
    Other {
        /// System message.
        message: String,
    },
}

/// The process that owns a window, as picked with the crosshair or the foreground window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowOwner {
    /// Process identifier.
    pub pid: u32,
    /// Executable name, e.g. `notepad.exe`.
    pub name: String,
    /// Title of the top-level window.
    pub title: Option<String>,
    /// When the process was started (Unix epoch ms); see [`ProcessInfo::created_ms`].
    pub created_ms: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kill_target_is_internally_tagged() {
        let pid = KillTarget::pid(42);
        assert_eq!(
            serde_json::to_value(&pid).unwrap(),
            json!({ "kind": "pid", "pid": 42 })
        );
        let pinned = KillTarget::Pid {
            pid: 42,
            created_ms: Some(1_795_046_400_123),
        };
        assert_eq!(
            serde_json::to_value(&pinned).unwrap(),
            json!({ "kind": "pid", "pid": 42, "createdMs": 1_795_046_400_123_u64 })
        );
        let back: KillTarget = serde_json::from_value(json!({ "kind": "pid", "pid": 42 })).unwrap();
        assert_eq!(back, pid);
        let back: KillTarget =
            serde_json::from_value(json!({ "kind": "pid", "pid": 42, "createdMs": null })).unwrap();
        assert_eq!(back, pid);
        let back: KillTarget = serde_json::from_value(
            json!({ "kind": "pid", "pid": 42, "createdMs": 1_795_046_400_123_u64 }),
        )
        .unwrap();
        assert_eq!(back, pinned);
        let name = KillTarget::Name {
            name: "chrome.exe".into(),
        };
        assert_eq!(
            serde_json::to_value(&name).unwrap(),
            json!({ "kind": "name", "name": "chrome.exe" })
        );
        let back: KillTarget =
            serde_json::from_value(json!({ "kind": "name", "name": "a.exe" })).unwrap();
        assert_eq!(
            back,
            KillTarget::Name {
                name: "a.exe".into()
            }
        );
    }

    #[test]
    fn kill_mode_uses_camel_case_fields() {
        let graceful = KillMode::Graceful { timeout_ms: 5000 };
        assert_eq!(
            serde_json::to_value(graceful).unwrap(),
            json!({ "kind": "graceful", "timeoutMs": 5000 })
        );
        assert_eq!(
            serde_json::to_value(KillMode::Force).unwrap(),
            json!({ "kind": "force" })
        );
        let back: KillMode =
            serde_json::from_value(json!({ "kind": "graceful", "timeoutMs": 7 })).unwrap();
        assert_eq!(back, KillMode::Graceful { timeout_ms: 7 });
        assert!(
            serde_json::from_value::<KillMode>(json!({ "kind": "graceful", "timeout_ms": 7 }))
                .is_err()
        );
        assert_eq!(
            KillMode::default(),
            KillMode::Graceful { timeout_ms: 5_000 }
        );
    }

    #[test]
    fn kill_report_shape() {
        let report = KillReport {
            ended: vec![1, 2],
            failed: vec![
                KillFailure {
                    pid: 3,
                    name: "a.exe".into(),
                    reason: KillFailureReason::AccessDenied,
                },
                KillFailure {
                    pid: 4,
                    name: "b.exe".into(),
                    reason: KillFailureReason::StillRunning,
                },
                KillFailure {
                    pid: 5,
                    name: "c.exe".into(),
                    reason: KillFailureReason::Other {
                        message: "x".into(),
                    },
                },
                KillFailure {
                    pid: 0,
                    name: "d.exe".into(),
                    reason: KillFailureReason::NotFound,
                },
                KillFailure {
                    pid: 6,
                    name: "dwm.exe".into(),
                    reason: KillFailureReason::Protected,
                },
            ],
        };
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(
            value,
            json!({
                "ended": [1, 2],
                "failed": [
                    { "pid": 3, "name": "a.exe", "reason": { "kind": "accessDenied" } },
                    { "pid": 4, "name": "b.exe", "reason": { "kind": "stillRunning" } },
                    { "pid": 5, "name": "c.exe", "reason": { "kind": "other", "message": "x" } },
                    { "pid": 0, "name": "d.exe", "reason": { "kind": "notFound" } },
                    { "pid": 6, "name": "dwm.exe", "reason": { "kind": "protected" } }
                ]
            })
        );
        let back: KillReport = serde_json::from_value(value).unwrap();
        assert_eq!(back, report);
        assert!(!report.is_success());
        assert!(
            KillReport {
                ended: vec![1],
                failed: vec![]
            }
            .is_success()
        );
        assert!(!KillReport::default().is_success());
    }

    #[test]
    fn snapshot_shape_is_camel_case() {
        let snapshot = ProcessSnapshot {
            groups: vec![ProcessGroup {
                name: "explorer.exe".into(),
                path: Some("C:\\Windows\\explorer.exe".into()),
                description: Some("Windows Explorer".into()),
                count: 1,
                memory_bytes: 10,
                title: None,
                instances: vec![ProcessInfo {
                    pid: 9,
                    parent_pid: 8,
                    name: "explorer.exe".into(),
                    path: None,
                    title: Some("Desktop".into()),
                    memory_bytes: 10,
                    accessible: true,
                    created_ms: Some(5),
                }],
                warning: Some(ProcessWarning::ShellRestarts),
            }],
            hidden_system_count: 3,
        };
        let value = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(value["hiddenSystemCount"], 3);
        let group = &value["groups"][0];
        assert_eq!(group["memoryBytes"], 10);
        assert_eq!(group["warning"], "shellRestarts");
        assert_eq!(group["description"], "Windows Explorer");
        assert_eq!(group["instances"][0]["parentPid"], 8);
        assert_eq!(group["instances"][0]["memoryBytes"], 10);
        assert_eq!(group["instances"][0]["accessible"], true);
        assert_eq!(group["instances"][0]["createdMs"], 5);
        let back: ProcessSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(back, snapshot);
    }

    #[test]
    fn window_owner_shape() {
        let owner = WindowOwner {
            pid: 1,
            name: "a.exe".into(),
            title: None,
            created_ms: None,
        };
        assert_eq!(
            serde_json::to_value(&owner).unwrap(),
            json!({ "pid": 1, "name": "a.exe", "title": null, "createdMs": null })
        );
    }
}
