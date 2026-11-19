//! Checks the public API against docs/ARCHITECTURE.md ("afkit-power") and the IPC shapes.
//!
//! Functions with side effects (`execute`, `handoff_to_windows`, `abort_windows_shutdown`,
//! `relaunch_as_admin`) are only coerced to function pointers here, never called.

use afkit_power::{
    KeepAwake, PowerAction, PowerCapabilities, PowerError, abort_windows_shutdown, capabilities,
    elevation, execute, fast_startup_enabled, handoff_flags, handoff_to_windows,
};
use serde::{Deserialize, Serialize};

#[test]
fn signatures_match_the_contract() {
    let _: fn() -> PowerCapabilities = capabilities;
    let _: fn(PowerAction, bool) -> Result<(), PowerError> = execute;
    let _: fn(PowerAction, bool, bool) -> Option<u32> = handoff_flags;
    let _: fn(PowerAction, bool, u32) -> Result<(), PowerError> = handoff_to_windows;
    let _: fn() -> Result<(), PowerError> = abort_windows_shutdown;
    let _: fn() -> bool = fast_startup_enabled;
    let _: fn() -> KeepAwake = KeepAwake::new;
    let _: fn(&KeepAwake, bool) = KeepAwake::set;
    let _: fn(&KeepAwake) -> bool = KeepAwake::enabled;
    let _: fn() -> bool = elevation::is_elevated;
    let _: fn(&[String]) -> Result<(), PowerError> = elevation::relaunch_as_admin;
    let _: fn(u32, u32) -> bool = elevation::wait_for_pid_exit;
}

/// Mirror of the app's scheduler payload (`ScheduledAction::Power` in ARCHITECTURE.md).
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ScheduledAction {
    Power { action: PowerAction, force: bool },
}

#[test]
fn power_action_works_inside_an_internally_tagged_payload() {
    let payload = ScheduledAction::Power {
        action: PowerAction::LogOff,
        force: true,
    };
    let json = serde_json::to_value(&payload).expect("serialise");
    assert_eq!(
        json,
        serde_json::json!({ "kind": "power", "action": "logOff", "force": true })
    );
    let back: ScheduledAction = serde_json::from_value(json).expect("deserialise");
    assert_eq!(back, payload);
}

#[test]
fn errors_cross_ipc_as_kind_and_message() {
    let error = PowerError::NotSupported {
        action: PowerAction::Hibernate,
    };
    assert_eq!(
        serde_json::to_value(&error).expect("serialise"),
        serde_json::json!({
            "kind": "notSupported",
            "message": "hibernation is not supported on this system"
        })
    );
    assert_eq!(
        serde_json::to_value(PowerError::Cancelled).expect("serialise")["kind"],
        "cancelled"
    );
}

#[test]
fn capabilities_are_queryable() {
    let caps = capabilities();
    let json = serde_json::to_value(caps).expect("serialise");
    assert!(json["sleep"].is_boolean() && json["hibernate"].is_boolean());
}

#[test]
fn handoff_flags_cover_shutdown_and_restart_only() {
    // InitiateShutdownW: SHUTDOWN_POWEROFF 0x8, SHUTDOWN_HYBRID 0x200, SHUTDOWN_RESTART 0x4,
    // SHUTDOWN_FORCE_OTHERS 0x1 | SHUTDOWN_FORCE_SELF 0x2.
    assert_eq!(
        handoff_flags(PowerAction::Shutdown, false, true),
        Some(0x208)
    );
    assert_eq!(handoff_flags(PowerAction::Shutdown, false, false), Some(0x8));
    assert_eq!(handoff_flags(PowerAction::Restart, true, true), Some(0x7));
    assert_eq!(handoff_flags(PowerAction::Restart, false, true), Some(0x4));
    for action in [
        PowerAction::Sleep,
        PowerAction::Hibernate,
        PowerAction::Lock,
        PowerAction::LogOff,
    ] {
        assert_eq!(handoff_flags(action, true, true), None, "{action}");
    }
}

#[test]
fn keep_awake_can_be_shared_and_toggled() {
    let keep_awake = std::sync::Arc::new(KeepAwake::new());
    let other = std::sync::Arc::clone(&keep_awake);
    std::thread::spawn(move || other.set(true))
        .join()
        .expect("thread");
    assert!(keep_awake.enabled());
    keep_awake.set(false);
    assert!(!keep_awake.enabled());
}
