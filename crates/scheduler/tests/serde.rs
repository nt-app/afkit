//! IPC shapes: camelCase fields, internally tagged triggers and `{ kind, message }` errors.

use afkit_scheduler::{SchedulerConfig, SchedulerError, TaskInfo, TaskState, Trigger};
use serde_json::json;

#[test]
fn trigger_is_internally_tagged() {
    let after = Trigger::After { ms: 60_000 };
    let at = Trigger::At {
        hour: 23,
        minute: 41,
    };
    assert_eq!(
        serde_json::to_value(after).unwrap(),
        json!({ "kind": "after", "ms": 60_000 })
    );
    assert_eq!(
        serde_json::to_value(at).unwrap(),
        json!({ "kind": "at", "hour": 23, "minute": 41 })
    );
    assert_eq!(
        serde_json::from_str::<Trigger>(r#"{"kind":"after","ms":900000}"#).unwrap(),
        Trigger::After { ms: 900_000 }
    );
    assert_eq!(
        serde_json::from_str::<Trigger>(r#"{"minute":30,"kind":"at","hour":1}"#).unwrap(),
        Trigger::At {
            hour: 1,
            minute: 30
        }
    );
    assert!(serde_json::from_str::<Trigger>(r#"{"kind":"at","hour":300,"minute":0}"#).is_err());
    assert!(serde_json::from_str::<Trigger>(r#"{"kind":"soon"}"#).is_err());
}

#[test]
fn task_state_is_camel_case() {
    for (state, name) in [
        (TaskState::Armed, "armed"),
        (TaskState::Paused, "paused"),
        (TaskState::Fired, "fired"),
        (TaskState::Cancelled, "cancelled"),
        (TaskState::Missed, "missed"),
        (TaskState::Failed, "failed"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), json!(name));
        assert_eq!(
            serde_json::from_value::<TaskState>(json!(name)).unwrap(),
            state
        );
        assert_eq!(state.to_string(), name);
        assert_eq!(state.as_str(), name);
        assert_eq!(
            state.is_active(),
            matches!(state, TaskState::Armed | TaskState::Paused)
        );
    }
}

#[test]
fn task_info_uses_camel_case_fields() {
    let info = TaskInfo {
        id: 3,
        action: "lock".to_owned(),
        trigger: Trigger::At {
            hour: 1,
            minute: 30,
        },
        state: TaskState::Failed,
        fire_at_ms: None,
        remaining_ms: 0,
        total_ms: 5_400_000,
        armed_at_ms: 1_768_464_000_000,
        error: Some("access denied".to_owned()),
    };
    let value = serde_json::to_value(&info).unwrap();
    assert_eq!(
        value,
        json!({
            "id": 3,
            "action": "lock",
            "trigger": { "kind": "at", "hour": 1, "minute": 30 },
            "state": "failed",
            "fireAtMs": null,
            "remainingMs": 0,
            "totalMs": 5_400_000,
            "armedAtMs": 1_768_464_000_000_i64,
            "error": "access denied",
        })
    );
    assert_eq!(
        serde_json::from_value::<TaskInfo<String>>(value).unwrap(),
        info
    );

    let armed = TaskInfo {
        state: TaskState::Armed,
        fire_at_ms: Some(1_768_469_400_000),
        remaining_ms: 5_400_000,
        error: None,
        ..info
    };
    let value = serde_json::to_value(&armed).unwrap();
    assert_eq!(value["fireAtMs"], json!(1_768_469_400_000_i64));
    assert_eq!(value["error"], json!(null));
}

#[test]
fn errors_serialize_as_kind_and_message() {
    for (error, kind, message) in [
        (
            SchedulerError::NotFound { id: 7 },
            "notFound",
            "task 7 not found",
        ),
        (
            SchedulerError::NotActive {
                id: 7,
                state: TaskState::Fired,
            },
            "notActive",
            "task 7 is no longer active: fired",
        ),
        (
            SchedulerError::InvalidDuration { ms: 500 },
            "invalidDuration",
            "duration of 500 ms is out of range (1 s to 7 days)",
        ),
        (
            SchedulerError::InvalidTime {
                hour: 24,
                minute: 5,
            },
            "invalidTime",
            "invalid time 24:05",
        ),
    ] {
        assert_eq!(error.kind(), kind);
        assert_eq!(error.to_string(), message);
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({ "kind": kind, "message": message })
        );
    }
}

#[test]
fn default_config_matches_the_contract() {
    assert_eq!(
        SchedulerConfig::default(),
        SchedulerConfig {
            warnings_ms: vec![300_000, 60_000, 30_000],
            missed_grace_ms: 120_000,
            late_rewarn_ms: Some(5_000),
        }
    );
}
