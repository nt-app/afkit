//! Global shortcuts (`tauri-plugin-global-shortcut`, Rust API), configured by `hotkeys_apply`.
//!
//! Nothing is registered until the UI applies its configuration. Handlers run on the main thread, so
//! anything that can block (starting the clicker, ending a process) moves to a worker thread.

use std::str::FromStr;
use std::thread;

use afkit_process::{KillFailure, KillFailureReason, KillReport, ProcessError};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

use crate::events::{self, ProcessKilled};
use crate::state::AppState;

/// Accelerators per action, e.g. `"F6"` or `"Ctrl+Alt+F4"`; `None` (or blank) disables the action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyConfig {
    /// Start / stop the clicker; default `F6`.
    pub clicker_toggle: Option<String>,
    /// Remember the cursor position as the click point; default `F7`.
    pub capture_point: Option<String>,
    /// Toggle mini mode; default `F8`.
    pub mini_toggle: Option<String>,
    /// Force-end the process of the foreground window; default `Ctrl+Alt+F4`.
    pub kill_foreground: Option<String>,
}

impl Default for HotkeyConfig {
    /// The SPEC defaults (the UI sends them on first start).
    fn default() -> Self {
        Self {
            clicker_toggle: Some("F6".into()),
            capture_point: Some("F7".into()),
            mini_toggle: Some("F8".into()),
            kill_foreground: Some("Ctrl+Alt+F4".into()),
        }
    }
}

/// A hotkey action (serialised as the `HotkeyConfig` field name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    ClickerToggle,
    CapturePoint,
    MiniToggle,
    KillForeground,
}

/// Why a hotkey is not active (serialised in camelCase as `HotkeyResult.error`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyError {
    /// The accelerator cannot be parsed.
    InvalidAccelerator,
    /// The same shortcut is already used by an earlier action of this configuration.
    Duplicate,
    /// Windows refused the shortcut: another program (or Windows itself) has registered it.
    Unavailable,
}

/// Outcome of one action of `hotkeys_apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyResult {
    /// The action.
    pub action: HotkeyAction,
    /// The accelerator as sent (trimmed); `None` when the action is disabled.
    pub accelerator: Option<String>,
    /// `true` when registered, and for a disabled action.
    pub ok: bool,
    /// Why it is not registered.
    pub error: Option<HotkeyError>,
}

/// The shortcuts AFKit registered and what they do.
#[derive(Debug, Default)]
pub struct HotkeyRegistry {
    bound: Vec<(Shortcut, HotkeyAction)>,
}

impl HotkeyRegistry {
    fn action_for(&self, id: u32) -> Option<HotkeyAction> {
        self.bound
            .iter()
            .find(|(shortcut, _)| shortcut.id() == id)
            .map(|&(_, action)| action)
    }
}

/// One action of a configuration, checked but not registered yet.
#[derive(Debug, Clone, PartialEq)]
struct Planned {
    action: HotkeyAction,
    accelerator: Option<String>,
    /// `Ok(None)`: disabled.
    shortcut: Result<Option<Shortcut>, HotkeyError>,
}

/// Parses `config` and finds duplicates; pure.
fn plan(config: &HotkeyConfig) -> Vec<Planned> {
    let entries = [
        (HotkeyAction::ClickerToggle, &config.clicker_toggle),
        (HotkeyAction::CapturePoint, &config.capture_point),
        (HotkeyAction::MiniToggle, &config.mini_toggle),
        (HotkeyAction::KillForeground, &config.kill_foreground),
    ];
    let mut taken: Vec<u32> = Vec::new();
    entries
        .into_iter()
        .map(|(action, accelerator)| {
            let accelerator = accelerator
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            let shortcut = match accelerator.as_deref() {
                None => Ok(None),
                Some(text) => match Shortcut::from_str(text) {
                    Err(_) => Err(HotkeyError::InvalidAccelerator),
                    Ok(shortcut) if taken.contains(&shortcut.id()) => Err(HotkeyError::Duplicate),
                    Ok(shortcut) => {
                        taken.push(shortcut.id());
                        Ok(Some(shortcut))
                    }
                },
            };
            Planned {
                action,
                accelerator,
                shortcut,
            }
        })
        .collect()
}

/// `hotkeys_apply`: replaces every AFKit shortcut with `config`; one result per action.
pub fn apply(app: &AppHandle, state: &AppState, config: &HotkeyConfig) -> Vec<HotkeyResult> {
    let manager = app.global_shortcut();
    // No lock is held while the plugin works: it runs on the main thread, where the handler takes the lock.
    let old = std::mem::take(&mut state.hotkeys.lock().bound);
    for (shortcut, action) in old {
        if let Err(error) = manager.unregister(shortcut) {
            log::warn!("cannot unregister {shortcut} ({action:?}): {error}");
        }
    }
    let mut bound = Vec::new();
    let results = plan(config)
        .into_iter()
        .map(|planned| {
            let error = match planned.shortcut {
                Ok(None) => None,
                Ok(Some(shortcut)) => match manager.register(shortcut) {
                    Ok(()) => {
                        bound.push((shortcut, planned.action));
                        None
                    }
                    Err(error) => {
                        log::warn!(
                            "cannot register {shortcut} for {:?}: {error}",
                            planned.action
                        );
                        Some(HotkeyError::Unavailable)
                    }
                },
                Err(error) => Some(error),
            };
            HotkeyResult {
                action: planned.action,
                accelerator: planned.accelerator,
                ok: error.is_none(),
                error,
            }
        })
        .collect();
    log::info!("hotkeys applied: {results:?}");
    state.hotkeys.lock().bound = bound;
    results
}

/// The plugin's handler for every shortcut (main thread for presses).
pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, event: ShortcutEvent) {
    if !matches!(event.state, ShortcutState::Pressed) {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(action) = state.hotkeys.lock().action_for(shortcut.id()) else {
        return;
    };
    log::info!("hotkey {shortcut}: {action:?}");
    match action {
        HotkeyAction::ClickerToggle => crate::commands::toggle_clicker_in_background(app, 0),
        HotkeyAction::CapturePoint => {
            events::emit(
                app,
                events::HOTKEY_CAPTURE_POINT,
                afkit_clicker::cursor_position(),
            );
        }
        HotkeyAction::MiniToggle => events::emit(app, events::HOTKEY_MINI_TOGGLE, ()),
        HotkeyAction::KillForeground => kill_foreground_in_background(app),
    }
}

/// Force-ends the foreground window's process on an `afkit-kill` thread and reports it as
/// `process:killed`. A refused target (protected, the shell, AFKit itself) is reported as a `protected`
/// failure; no foreground window is only logged.
fn kill_foreground_in_background(app: &AppHandle) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("afkit-kill".into())
        .spawn(move || {
            let own_pid = app.state::<AppState>().own_pid;
            let report = match afkit_process::kill_foreground(own_pid) {
                Ok(report) => report,
                Err(ProcessError::Protected { pid, name }) => {
                    log::info!("kill-foreground refused {name} (PID {pid})");
                    KillReport {
                        ended: Vec::new(),
                        failed: vec![KillFailure {
                            pid,
                            name,
                            reason: KillFailureReason::Protected,
                        }],
                    }
                }
                Err(error) => {
                    log::info!("kill-foreground: {error}");
                    return;
                }
            };
            events::emit(
                &app,
                events::PROCESS_KILLED,
                ProcessKilled { task: None, report },
            );
        });
    if let Err(error) = spawned {
        log::error!("cannot start the kill thread: {error}");
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn config_json() {
        let config = HotkeyConfig::default();
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            json!({
                "clickerToggle": "F6",
                "capturePoint": "F7",
                "miniToggle": "F8",
                "killForeground": "Ctrl+Alt+F4"
            })
        );
        // Missing fields are disabled actions.
        let partial: HotkeyConfig =
            serde_json::from_value(json!({ "clickerToggle": null })).unwrap();
        assert_eq!(partial.clicker_toggle, None);
        assert_eq!(partial.kill_foreground, None);
    }

    #[test]
    fn result_json() {
        let result = HotkeyResult {
            action: HotkeyAction::KillForeground,
            accelerator: Some("Ctrl+Alt+F4".into()),
            ok: false,
            error: Some(HotkeyError::Unavailable),
        };
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "action": "killForeground",
                "accelerator": "Ctrl+Alt+F4",
                "ok": false,
                "error": "unavailable"
            })
        );
    }

    #[test]
    fn plan_parses_the_defaults() {
        let planned = plan(&HotkeyConfig::default());
        assert_eq!(planned.len(), 4);
        assert!(planned.iter().all(|p| matches!(p.shortcut, Ok(Some(_)))));
        assert_eq!(planned[3].accelerator.as_deref(), Some("Ctrl+Alt+F4"));
    }

    #[test]
    fn plan_reports_disabled_invalid_and_duplicate_actions() {
        let planned = plan(&HotkeyConfig {
            clicker_toggle: Some(" F6 ".into()),
            capture_point: Some("   ".into()),
            mini_toggle: Some("Ctrl+Shift+Nope".into()),
            kill_foreground: Some("f6".into()),
        });
        assert_eq!(planned[0].accelerator.as_deref(), Some("F6"));
        assert!(matches!(planned[0].shortcut, Ok(Some(_))));
        assert_eq!(planned[1].accelerator, None);
        assert_eq!(planned[1].shortcut, Ok(None));
        assert_eq!(planned[2].shortcut, Err(HotkeyError::InvalidAccelerator));
        assert_eq!(planned[3].shortcut, Err(HotkeyError::Duplicate));
    }

    #[test]
    fn modifier_order_and_case_do_not_matter_for_duplicates() {
        let planned = plan(&HotkeyConfig {
            clicker_toggle: Some("Ctrl+Alt+K".into()),
            capture_point: Some("alt+control+k".into()),
            mini_toggle: None,
            kill_foreground: None,
        });
        assert_eq!(planned[1].shortcut, Err(HotkeyError::Duplicate));
    }
}
