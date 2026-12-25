//! Window and application lifecycle: close to tray, quitting (with the power-task hand-off), the
//! elevated relaunch and clean-up on exit.

use afkit_power::elevation;
use afkit_scheduler::{MAX_DURATION_MS, MIN_DURATION_MS, TaskState, Trigger};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Window, WindowEvent};

use crate::action::{ScheduledAction, Task, active_power_task};
use crate::error::AppError;
use crate::events;
use crate::overlays::{self, LOUPE_LABEL, WARNING_LABEL};
use crate::state::AppState;

/// Label of the main window.
pub const MAIN_LABEL: &str = "main";

/// Argument that makes a new instance wait for the old one: `--wait-pid=<pid>`.
const WAIT_PID_ARG: &str = "--wait-pid";

/// How long a relaunched instance waits for the previous one to exit.
pub const WAIT_PID_TIMEOUT_MS: u32 = 5_000;

/// Argument that carries the active tasks into the elevated instance: `--restore-tasks=<base64url JSON>`.
const RESTORE_TASKS_ARG: &str = "--restore-tasks";

/// An active task handed from one instance to the next by `app_relaunch_as_admin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CarriedTask {
    pub action: ScheduledAction,
    /// Deadline (Unix epoch ms) of an armed task; `None` for a paused one.
    pub fire_at_ms: Option<i64>,
    /// Remaining time of a paused task.
    pub remaining_ms: u64,
}

/// The active tasks as the value of [`RESTORE_TASKS_ARG`]; `None` when there are none.
pub fn encode_tasks(tasks: &[Task]) -> Option<String> {
    let carried: Vec<CarriedTask> = tasks
        .iter()
        .filter(|task| task.state.is_active())
        .map(|task| CarriedTask {
            action: task.action.clone(),
            fire_at_ms: if task.state == TaskState::Armed {
                task.fire_at_ms
            } else {
                None
            },
            remaining_ms: task.remaining_ms,
        })
        .collect();
    if carried.is_empty() {
        return None;
    }
    let json = serde_json::to_vec(&carried).ok()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json))
}

/// The tasks carried in `--restore-tasks=<value>` among the command-line arguments (program name first).
pub fn restore_tasks_arg(args: impl IntoIterator<Item = String>) -> Vec<CarriedTask> {
    let prefix = format!("{RESTORE_TASKS_ARG}=");
    let Some(value) = args
        .into_iter()
        .skip(1)
        .find_map(|arg| arg.strip_prefix(&prefix).map(str::to_owned))
    else {
        return Vec::new();
    };
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_else(|| {
            log::warn!("cannot read the tasks handed over by the previous instance");
            Vec::new()
        })
}

/// How a carried task is re-armed: the countdown and whether it starts paused. `None` when the previous
/// instance already performed it: its deadline passed before this process started, while that instance was
/// still running.
pub fn restored_countdown(task: &CarriedTask, now_ms: i64, started_ms: i64) -> Option<(u64, bool)> {
    let clamp = |ms: u64| ms.clamp(MIN_DURATION_MS, MAX_DURATION_MS);
    match task.fire_at_ms {
        Some(deadline) if deadline < started_ms => None,
        Some(deadline) => Some((
            clamp(u64::try_from(deadline.saturating_sub(now_ms)).unwrap_or(0)),
            false,
        )),
        None => Some((clamp(task.remaining_ms), true)),
    }
}

/// In a relaunched instance: re-arms the tasks the previous instance handed over (see
/// [`relaunch_as_admin`]). Armed tasks keep their deadline; paused ones their remaining time.
pub fn restore_tasks(state: &AppState, carried: &[CarriedTask]) {
    if carried.is_empty() {
        return;
    }
    let now_ms = chrono_now_ms();
    let started_ms = afkit_process::process_created_ms(std::process::id())
        .and_then(|ms| i64::try_from(ms).ok())
        .unwrap_or(now_ms);
    for task in carried {
        let Some((ms, paused)) = restored_countdown(task, now_ms, started_ms) else {
            log::info!("carried task already performed by the previous instance: {:?}", task.action);
            continue;
        };
        match state.scheduler.arm(Trigger::After { ms }, task.action.clone()) {
            Ok(armed) => {
                if paused && let Err(error) = state.scheduler.pause(armed.id) {
                    log::warn!("restored task {} cannot be paused: {error}", armed.id);
                }
                log::info!("task restored as {} ({ms} ms, paused: {paused}): {:?}", armed.id, task.action);
            }
            Err(error) => log::warn!("cannot restore task {:?}: {error}", task.action),
        }
    }
}

fn chrono_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// The pid of `--wait-pid=<pid>` (or `--wait-pid <pid>`) among the command-line arguments (program name
/// first).
pub fn wait_pid_arg(args: impl IntoIterator<Item = String>) -> Option<u32> {
    let mut args = args.into_iter().skip(1);
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix(WAIT_PID_ARG) {
            return match value.strip_prefix('=') {
                Some(pid) => pid.parse().ok(),
                None if value.is_empty() => args.next()?.parse().ok(),
                None => continue,
            };
        }
    }
    None
}

/// Shows, restores and focuses the main window.
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Hides the main window when it is visible and not minimised, otherwise shows it.
pub fn toggle_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    let shown = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
    if shown {
        let _ = window.hide();
    } else {
        show_main(app);
    }
}

/// Quit from the tray or ✕: with an armed or paused power task, shows the main window and emits
/// `app:quit-requested` so the UI can ask; otherwise exits.
pub fn request_quit(app: &AppHandle) {
    let state = app.state::<AppState>();
    if active_power_task(&state.scheduler.list()).is_some() {
        log::info!("quit requested while a power task is active; asking the UI");
        show_main(app);
        events::emit(app, events::APP_QUIT_REQUESTED, ());
    } else {
        exit(app);
    }
}

/// `app_quit`: optionally hands the power task to Windows (shutdown and restart only, with the task's own
/// `force`), then exits. Call it on a worker thread. When the hand-off fails AFKit keeps running and the
/// error is returned.
pub fn quit(app: &AppHandle, state: &AppState, handoff: bool) -> Result<(), AppError> {
    if handoff
        && let Some(task) = active_power_task(&state.scheduler.list()).cloned()
        && let ScheduledAction::Power { action, force } = task.action
    {
        let seconds = u32::try_from(task.remaining_ms.div_ceil(1_000)).unwrap_or(u32::MAX);
        afkit_power::handoff_to_windows(action, force, seconds)?;
        log::info!(
            "power task {} handed off to Windows: {action} in {seconds} s",
            task.id
        );
        // Windows owns it now; do not let AFKit perform it as well before it exits.
        if let Err(error) = state.scheduler.cancel(task.id) {
            log::info!("handed-off task {}: {error}", task.id);
        }
    }
    exit(app);
    Ok(())
}

/// `app_relaunch_as_admin`: starts an elevated copy that waits for this process, then exits. Blocks while
/// the UAC prompt is open; call it on a worker thread. [`afkit_power::PowerError::Cancelled`] when the
/// user declines.
///
/// Armed and paused tasks move to the new instance (`--restore-tasks`): armed ones keep their deadline,
/// paused ones their remaining time. Once the elevated copy has started, they are cancelled here so only
/// the new instance performs them.
pub fn relaunch_as_admin(app: &AppHandle, state: &AppState) -> Result<(), AppError> {
    let tasks = state.scheduler.list();
    let mut args = vec![format!("{WAIT_PID_ARG}={}", std::process::id())];
    if let Some(carried) = encode_tasks(&tasks) {
        args.push(format!("{RESTORE_TASKS_ARG}={carried}"));
    }
    elevation::relaunch_as_admin(&args)?;
    for task in &tasks {
        if let Err(error) = state.scheduler.cancel(task.id) {
            // Fired while the UAC prompt was open: the new instance skips it too.
            log::info!("task {} not handed over: {error}", task.id);
        }
    }
    log::info!(
        "elevated instance started with {} task(s); exiting",
        tasks.len()
    );
    exit(app);
    Ok(())
}

/// Exits the app; clean-up runs in [`on_exit`].
pub fn exit(app: &AppHandle) {
    log::info!("exiting");
    app.exit(0);
}

/// Window events of every window (main thread).
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    let app = window.app_handle();
    match window.label() {
        MAIN_LABEL => {
            api.prevent_close();
            let close_to_tray = app.state::<AppState>().settings.lock().close_to_tray;
            if close_to_tray {
                let _ = window.hide();
            } else {
                request_quit(app);
            }
        }
        WARNING_LABEL => {
            api.prevent_close();
            overlays::dismiss_warning(&app.state::<AppState>());
        }
        LOUPE_LABEL => {
            api.prevent_close();
            let _ = window.hide();
        }
        _ => {}
    }
}

/// Last clean-up before the process ends: no capture left waiting, no mouse button left down, no
/// keep-awake request left behind.
pub fn on_exit(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.hooks.cancel_capture();
        state.clicker.stop();
        state.keep_awake.set(false);
    }
    log::info!("AFKit stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn wait_pid_argument() {
        assert_eq!(wait_pid_arg(args(&["afkit.exe"])), None);
        assert_eq!(
            wait_pid_arg(args(&["afkit.exe", "--wait-pid=1234"])),
            Some(1234)
        );
        assert_eq!(
            wait_pid_arg(args(&["afkit.exe", "--other", "--wait-pid", "77"])),
            Some(77)
        );
        assert_eq!(wait_pid_arg(args(&["afkit.exe", "--wait-pid=abc"])), None);
        assert_eq!(wait_pid_arg(args(&["afkit.exe", "--wait-pid"])), None);
        assert_eq!(
            wait_pid_arg(args(&["afkit.exe", "--wait-pidx=5", "--wait-pid=6"])),
            Some(6)
        );
        // The program name is never taken for an argument.
        assert_eq!(wait_pid_arg(args(&["--wait-pid=9"])), None);
    }

    fn task(id: u64, state: TaskState, fire_at_ms: Option<i64>, remaining_ms: u64) -> Task {
        Task {
            id,
            action: ScheduledAction::Kill {
                target: afkit_process::KillTarget::Pid {
                    pid: 1234,
                    created_ms: Some(1_795_046_400_123),
                },
                mode: afkit_process::KillMode::Force,
                tree: true,
                label: "game.exe".into(),
                stop_clicker: false,
            },
            trigger: Trigger::After { ms: 3_600_000 },
            state,
            fire_at_ms,
            remaining_ms,
            total_ms: 3_600_000,
            armed_at_ms: 0,
            error: None,
        }
    }

    #[test]
    fn tasks_survive_the_command_line() {
        let power = Task {
            action: ScheduledAction::Power {
                action: afkit_power::PowerAction::Shutdown,
                force: false,
            },
            ..task(1, TaskState::Armed, Some(2_000_000), 1_000_000)
        };
        let tasks = [power, task(2, TaskState::Paused, None, 90_000)];
        let value = encode_tasks(&tasks).expect("active tasks");
        assert!(
            value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{value}"
        );
        let carried = restore_tasks_arg(args(&[
            "afkit.exe",
            "--wait-pid=7",
            &format!("--restore-tasks={value}"),
        ]));
        assert_eq!(carried.len(), 2);
        assert_eq!(carried[0].action, tasks[0].action);
        assert_eq!(carried[0].fire_at_ms, Some(2_000_000));
        assert_eq!(carried[1].action, tasks[1].action);
        assert_eq!(carried[1].fire_at_ms, None);
        assert_eq!(carried[1].remaining_ms, 90_000);

        assert_eq!(encode_tasks(&[]), None);
        assert!(restore_tasks_arg(args(&["afkit.exe"])).is_empty());
        assert!(restore_tasks_arg(args(&["afkit.exe", "--restore-tasks=!!"])).is_empty());
    }

    #[test]
    fn restored_countdowns() {
        let armed = |deadline| CarriedTask {
            action: task(1, TaskState::Armed, None, 0).action,
            fire_at_ms: Some(deadline),
            remaining_ms: 0,
        };
        // Deadline still ahead: same deadline.
        assert_eq!(restored_countdown(&armed(70_000), 10_000, 5_000), Some((60_000, false)));
        // Reached after this process started (the old one had stopped): performed now, after 1 s.
        assert_eq!(restored_countdown(&armed(9_000), 10_000, 5_000), Some((1_000, false)));
        // Reached before this process started: the previous instance performed it.
        assert_eq!(restored_countdown(&armed(4_999), 10_000, 5_000), None);
        let paused = CarriedTask {
            fire_at_ms: None,
            remaining_ms: 90_000,
            ..armed(0)
        };
        assert_eq!(restored_countdown(&paused, 10_000, 5_000), Some((90_000, true)));
        let tiny = CarriedTask {
            remaining_ms: 0,
            ..paused
        };
        assert_eq!(restored_countdown(&tiny, 10_000, 5_000), Some((1_000, true)));
    }
}
