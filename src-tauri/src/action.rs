//! The scheduler payload: what a task does when it fires.

use afkit_power::PowerAction;
use afkit_process::{KillMode, KillTarget};
use afkit_scheduler::TaskInfo;
use serde::{Deserialize, Serialize};

/// Action of a scheduled task.
///
/// JSON: `{ "kind": "power", "action": "shutdown", "force": false }` or
/// `{ "kind": "kill", "target": { "kind": "name", "name": "chrome.exe" }, "mode": { "kind": "force" },
/// "tree": false, "label": "chrome.exe", "stopClicker": true }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ScheduledAction {
    /// A power action; at most one such task is active at a time (`power_arm` replaces it).
    Power {
        /// What to do.
        action: PowerAction,
        /// Close applications without saving (shutdown, restart, sign-out).
        force: bool,
    },
    /// End processes; several such tasks may be active.
    Kill {
        /// Which processes.
        target: KillTarget,
        /// Graceful or forced.
        mode: KillMode,
        /// Also end all descendants.
        tree: bool,
        /// Text the UI shows for the target, e.g. "chrome.exe".
        label: String,
        /// Stop the clicker too, before the processes are ended. Absent in older payloads, where it
        /// means `false`.
        #[serde(default)]
        stop_clicker: bool,
    },
}

impl ScheduledAction {
    /// Whether this is a power task.
    pub fn is_power(&self) -> bool {
        matches!(self, Self::Power { .. })
    }
}

/// A task as reported over IPC.
pub type Task = TaskInfo<ScheduledAction>;

/// The active (armed or paused) power task in `tasks`, if any.
pub fn active_power_task(tasks: &[Task]) -> Option<&Task> {
    tasks
        .iter()
        .find(|task| task.action.is_power() && task.state.is_active())
}

#[cfg(test)]
mod tests {
    use afkit_scheduler::{TaskState, Trigger};
    use serde_json::json;

    use super::*;

    #[test]
    fn power_action_json() {
        let action = ScheduledAction::Power {
            action: PowerAction::LogOff,
            force: true,
        };
        let value = serde_json::to_value(&action).unwrap();
        assert_eq!(
            value,
            json!({ "kind": "power", "action": "logOff", "force": true })
        );
        assert_eq!(
            serde_json::from_value::<ScheduledAction>(value).unwrap(),
            action
        );
    }

    #[test]
    fn kill_action_json() {
        let action = ScheduledAction::Kill {
            target: KillTarget::Pid {
                pid: 42,
                created_ms: Some(1_795_046_400_123),
            },
            mode: KillMode::Graceful { timeout_ms: 5_000 },
            tree: true,
            label: "notepad.exe".into(),
            stop_clicker: true,
        };
        let value = serde_json::to_value(&action).unwrap();
        assert_eq!(
            value,
            json!({
                "kind": "kill",
                "target": { "kind": "pid", "pid": 42, "createdMs": 1_795_046_400_123_u64 },
                "mode": { "kind": "graceful", "timeoutMs": 5000 },
                "tree": true,
                "label": "notepad.exe",
                "stopClicker": true
            })
        );
        assert_eq!(
            serde_json::from_value::<ScheduledAction>(value).unwrap(),
            action
        );
    }

    #[test]
    fn kill_action_without_stop_clicker_keeps_the_clicker() {
        // Tasks carried over by an older AFKit (relaunch as administrator) have no "stopClicker".
        let action: ScheduledAction = serde_json::from_value(json!({
            "kind": "kill",
            "target": { "kind": "name", "name": "game.exe" },
            "mode": { "kind": "force" },
            "tree": false,
            "label": "game.exe"
        }))
        .unwrap();
        assert!(matches!(
            action,
            ScheduledAction::Kill {
                stop_clicker: false,
                ..
            }
        ));
    }

    #[test]
    fn task_json_is_camel_case() {
        let task = Task {
            id: 7,
            action: ScheduledAction::Power {
                action: PowerAction::Shutdown,
                force: false,
            },
            trigger: Trigger::At {
                hour: 23,
                minute: 41,
            },
            state: TaskState::Armed,
            fire_at_ms: Some(1_800_000_000_000),
            remaining_ms: 60_000,
            total_ms: 120_000,
            armed_at_ms: 1_799_999_880_000,
            error: None,
        };
        assert_eq!(
            serde_json::to_value(&task).unwrap(),
            json!({
                "id": 7,
                "action": { "kind": "power", "action": "shutdown", "force": false },
                "trigger": { "kind": "at", "hour": 23, "minute": 41 },
                "state": "armed",
                "fireAtMs": 1_800_000_000_000_i64,
                "remainingMs": 60000,
                "totalMs": 120000,
                "armedAtMs": 1_799_999_880_000_i64,
                "error": null
            })
        );
        assert_eq!(active_power_task(std::slice::from_ref(&task)), Some(&task));
    }
}
