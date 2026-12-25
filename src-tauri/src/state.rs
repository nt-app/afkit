//! [`AppState`]: everything the commands, events, tray and hotkeys share.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use afkit_clicker::{Clicker, ClickerConfig, ClickerStatus, HookService, SendInputBackend};
use afkit_power::KeepAwake;
use afkit_scheduler::{Scheduler, SchedulerConfig, SystemClock};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::action::{ScheduledAction, Task, active_power_task};
use crate::hotkeys::HotkeyRegistry;
use crate::i18n::Lang;
use crate::overlays::WarningState;
use crate::ui::UiWorker;
use crate::{events, tasks};

/// `keep_awake_set` mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeepAwakeMode {
    /// Windows may sleep as usual.
    #[default]
    Off,
    /// Keep the PC awake while a power task is armed or paused.
    WhileArmed,
    /// Keep the PC awake while AFKit runs.
    Always,
}

/// Settings the UI pushes to the backend (the UI persists them).
#[derive(Debug, Clone)]
pub struct Settings {
    /// Language of the tray menu, tooltip and notifications.
    pub lang: Lang,
    /// ✕ hides the main window to the tray instead of quitting.
    pub close_to_tray: bool,
    /// Keep-awake mode.
    pub keep_awake: KeepAwakeMode,
    /// Last configuration from `clicker_set_config` / `clicker_start`, used by the hotkey and the tray.
    pub clicker_config: Option<ClickerConfig>,
}

/// Why keep-awake is temporarily held off regardless of the mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeepAwakeHold {
    /// Not held.
    #[default]
    None,
    /// A sleep or hibernation is being executed.
    Executing,
    /// After a Modern Standby sleep, until this moment (keep-awake would hold the PC in the screen-off state).
    Until(Instant),
}

impl KeepAwakeHold {
    /// Whether keep-awake must stay off at `now`.
    pub fn is_active(self, now: Instant) -> bool {
        match self {
            Self::None => false,
            Self::Executing => true,
            Self::Until(until) => now < until,
        }
    }
}

/// Whether the system should be kept awake.
pub fn keep_awake_wanted(mode: KeepAwakeMode, power_task_active: bool, held: bool) -> bool {
    !held
        && match mode {
            KeepAwakeMode::Off => false,
            KeepAwakeMode::WhileArmed => power_task_active,
            KeepAwakeMode::Always => true,
        }
}

/// Upper bound of cached process icons; the cache is cleared when it is reached.
const ICON_CACHE_LIMIT: usize = 1_024;

/// Shared application state, managed by Tauri.
pub struct AppState {
    /// This process's id.
    pub own_pid: u32,
    /// Whether AFKit runs elevated.
    pub elevated: bool,
    /// Low-level hooks (user movement and typing detection, click capture).
    pub hooks: Arc<HookService>,
    /// The click engine.
    pub clicker: Clicker,
    /// Power and process timers.
    pub scheduler: Scheduler<ScheduledAction>,
    /// Holds the system awake on its own thread.
    pub keep_awake: KeepAwake,
    /// Settings pushed by the UI.
    pub settings: Mutex<Settings>,
    /// Serialises clicker start / stop / toggle (commands, hotkey, tray), which block briefly.
    pub clicker_control: Mutex<()>,
    /// Process kills that stop the clicker and are still running; the clicker does not start meanwhile.
    pub clicker_holds: tasks::ClickerHolds,
    /// Serialises `power_arm`, so two calls cannot both see "no power task" and arm two.
    pub power_arm: Mutex<()>,
    /// One point or window capture at a time.
    pub capture: Mutex<()>,
    /// Last list of active tasks from the scheduler.
    pub tasks: Mutex<Vec<Task>>,
    /// Last clicker status from the engine.
    pub clicker_status: Mutex<ClickerStatus>,
    /// Warning window state.
    pub warning: Mutex<WarningState>,
    /// Keep-awake hold around sleep and hibernation.
    pub keep_awake_hold: Mutex<KeepAwakeHold>,
    /// Registered global shortcuts.
    pub hotkeys: Mutex<HotkeyRegistry>,
    /// Process icons as PNG data URLs (`None`: no icon), by lower-case path.
    pub icons: Mutex<HashMap<String, Option<String>>>,
    /// Window and tray work off the main thread.
    pub ui: UiWorker,
}

impl AppState {
    /// Creates the state and starts the feature threads. Callbacks look the state up through `app`, so they
    /// do nothing until it is managed.
    pub fn new(app: &AppHandle, elevated: bool) -> Self {
        let own_pid = std::process::id();
        let hooks = HookService::new();
        let backend = Arc::new(SendInputBackend::new(own_pid));
        let clicker = {
            let app = app.clone();
            Clicker::new(
                backend,
                Arc::clone(&hooks),
                move |status: &ClickerStatus| {
                    on_clicker_status(&app, status);
                },
            )
        };
        let scheduler = {
            let app = app.clone();
            Scheduler::new(
                SchedulerConfig::default(),
                Arc::new(SystemClock),
                move |event| {
                    tasks::on_scheduler_event(&app, event);
                },
            )
        };
        Self {
            own_pid,
            elevated,
            hooks,
            clicker,
            scheduler,
            keep_awake: KeepAwake::new(),
            settings: Mutex::new(Settings {
                lang: Lang::system(),
                close_to_tray: true,
                keep_awake: KeepAwakeMode::Off,
                clicker_config: None,
            }),
            clicker_control: Mutex::new(()),
            clicker_holds: tasks::ClickerHolds::default(),
            power_arm: Mutex::new(()),
            capture: Mutex::new(()),
            tasks: Mutex::new(Vec::new()),
            clicker_status: Mutex::new(ClickerStatus::default()),
            warning: Mutex::new(WarningState::default()),
            keep_awake_hold: Mutex::new(KeepAwakeHold::None),
            hotkeys: Mutex::new(HotkeyRegistry::default()),
            icons: Mutex::new(HashMap::new()),
            ui: UiWorker::start(app.clone()),
        }
    }

    /// The configuration the hotkey and the tray start the clicker with.
    pub fn clicker_config(&self) -> ClickerConfig {
        self.settings
            .lock()
            .clicker_config
            .clone()
            .unwrap_or_default()
    }

    /// Applies the keep-awake mode to the current tasks and hold.
    pub fn apply_keep_awake(&self) {
        let mode = self.settings.lock().keep_awake;
        let power_task_active = active_power_task(&self.tasks.lock()).is_some();
        let held = self.keep_awake_hold.lock().is_active(Instant::now());
        self.keep_awake
            .set(keep_awake_wanted(mode, power_task_active, held));
    }

    /// A cached icon lookup: `Some(entry)` when the path was resolved before.
    pub fn cached_icon(&self, key: &str) -> Option<Option<String>> {
        self.icons.lock().get(key).cloned()
    }

    /// Caches an icon lookup.
    pub fn cache_icon(&self, key: String, icon: Option<String>) {
        let mut icons = self.icons.lock();
        if icons.len() >= ICON_CACHE_LIMIT {
            icons.clear();
        }
        icons.insert(key, icon);
    }
}

/// Clicker status callback (on the `afkit-clicker-status` thread): forwards the status to the UI and
/// refreshes the tray when the state (or the countdown second) changes.
fn on_clicker_status(app: &AppHandle, status: &ClickerStatus) {
    events::emit(app, events::CLICKER_STATUS, status);
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let changed = {
        let mut last = state.clicker_status.lock();
        let changed = tray_key(&last.state) != tray_key(&status.state);
        *last = status.clone();
        changed
    };
    if changed {
        state.ui.tray_dirty();
    }
}

/// What the tray shows of a clicker state: its variant and, in the countdown, the whole second.
fn tray_key(state: &afkit_clicker::ClickerState) -> (u8, u64) {
    use afkit_clicker::{ClickerState, PauseReason};
    match state {
        ClickerState::Idle => (0, 0),
        ClickerState::Countdown { remaining_ms } => (1, remaining_ms.div_ceil(1_000)),
        ClickerState::Running => (2, 0),
        ClickerState::Paused {
            reason: PauseReason::UserMoving,
        } => (3, 0),
        ClickerState::Paused {
            reason: PauseReason::OverOwnWindow,
        } => (4, 0),
        ClickerState::Paused {
            reason: PauseReason::ElevatedWindow,
        } => (5, 0),
        ClickerState::Paused {
            reason: PauseReason::UserTyping,
        } => (6, 0),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    #[test]
    fn keep_awake_modes() {
        assert!(!keep_awake_wanted(KeepAwakeMode::Off, true, false));
        assert!(!keep_awake_wanted(KeepAwakeMode::WhileArmed, false, false));
        assert!(keep_awake_wanted(KeepAwakeMode::WhileArmed, true, false));
        assert!(keep_awake_wanted(KeepAwakeMode::Always, false, false));
        assert!(!keep_awake_wanted(KeepAwakeMode::Always, true, true));
    }

    #[test]
    fn keep_awake_hold_expires() {
        let now = Instant::now();
        assert!(!KeepAwakeHold::None.is_active(now));
        assert!(KeepAwakeHold::Executing.is_active(now));
        let until = now + Duration::from_secs(1);
        assert!(KeepAwakeHold::Until(until).is_active(now));
        assert!(!KeepAwakeHold::Until(until).is_active(until));
    }

    #[test]
    fn keep_awake_mode_json() {
        for (mode, text) in [
            (KeepAwakeMode::Off, "off"),
            (KeepAwakeMode::WhileArmed, "whileArmed"),
            (KeepAwakeMode::Always, "always"),
        ] {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(text));
            assert_eq!(
                serde_json::from_value::<KeepAwakeMode>(json!(text)).unwrap(),
                mode
            );
        }
    }

    #[test]
    fn tray_key_tracks_countdown_seconds() {
        use afkit_clicker::ClickerState;
        assert_eq!(
            tray_key(&ClickerState::Countdown {
                remaining_ms: 2_500
            }),
            tray_key(&ClickerState::Countdown {
                remaining_ms: 2_001
            })
        );
        assert_ne!(
            tray_key(&ClickerState::Countdown {
                remaining_ms: 2_000
            }),
            tray_key(&ClickerState::Countdown {
                remaining_ms: 2_001
            })
        );
        assert_ne!(
            tray_key(&ClickerState::Idle),
            tray_key(&ClickerState::Running)
        );
    }
}
