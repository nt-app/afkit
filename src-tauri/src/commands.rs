//! IPC commands (`docs/ARCHITECTURE.md`, "Commands").
//!
//! Synchronous commands run on the main thread, so they only do quick work. Everything that can block
//! (the clicker waits for its engine and hooks, captures wait for a click, kills wait for processes,
//! the shutdown hand-off and the UAC prompt wait for Windows) is an `async` command that moves the work to
//! a blocking worker thread.

use std::thread;

use afkit_clicker::{ClickerConfig, ClickerStatus, Point};
use afkit_power::{PowerAction, PowerCapabilities};
use afkit_process::{KillMode, KillTarget, ProcessSnapshot, WindowOwner};
use afkit_scheduler::{TaskId, Trigger};
use base64::Engine as _;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::action::Task;
use crate::error::AppError;
use crate::hotkeys::{self, HotkeyConfig, HotkeyResult};
use crate::i18n::Lang;
use crate::state::{AppState, KeepAwakeMode};
use crate::{lifecycle, loupe, tasks};

/// Edge length of the process icons in pixels (shown at 16 px, sharp up to 200 % scaling).
const PROCESS_ICON_SIZE: u32 = 32;

/// Runs `work` on a blocking worker thread with the app state.
async fn blocking<T, F>(app: AppHandle, work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        work(&app, &state)
    })
    .await
    .map_err(|error| AppError::Internal(format!("worker task failed: {error}")))?
}

// ----- clicker -----

/// Starts the clicker (restarts it when active) and remembers `config` for the hotkey.
#[tauri::command]
pub async fn clicker_start(app: AppHandle, config: ClickerConfig) -> Result<(), AppError> {
    blocking(app, move |_, state| {
        let _control = state.clicker_control.lock();
        tasks::start_clicker(state, config.clone())?;
        state.settings.lock().clicker_config = Some(config);
        Ok(())
    })
    .await
}

/// Stops the clicker; returns once it is idle.
#[tauri::command]
pub async fn clicker_stop(app: AppHandle) -> Result<(), AppError> {
    blocking(app, |_, state| {
        let _control = state.clicker_control.lock();
        state.clicker.stop();
        Ok(())
    })
    .await
}

/// Stops the clicker when active, otherwise starts it with `config` or the last configuration set.
/// Returns whether it is active afterwards.
#[tauri::command]
pub async fn clicker_toggle(
    app: AppHandle,
    config: Option<ClickerConfig>,
) -> Result<bool, AppError> {
    blocking(app, move |_, state| {
        let _control = state.clicker_control.lock();
        let config = match config {
            Some(config) => {
                if config.validate().is_ok() {
                    state.settings.lock().clicker_config = Some(config.clone());
                }
                config
            }
            None => state.clicker_config(),
        };
        tasks::toggle_clicker(state, &config)
    })
    .await
}

/// Remembers `config` for the hotkey and the tray (validated first).
#[tauri::command]
pub fn clicker_set_config(
    state: State<'_, AppState>,
    config: ClickerConfig,
) -> Result<(), AppError> {
    config.validate()?;
    state.settings.lock().clicker_config = Some(config);
    Ok(())
}

/// The clicker's current status.
#[tauri::command]
pub fn clicker_status(state: State<'_, AppState>) -> ClickerStatus {
    state.clicker.status()
}

/// Toggles the clicker with the last configuration on a worker thread (hotkey and tray). A start waits at
/// least `min_start_delay_ms` (the tray uses a countdown, so the first click does not land on the tray).
pub fn toggle_clicker_in_background(app: &AppHandle, min_start_delay_ms: u64) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("afkit-clicker-toggle".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            let _control = state.clicker_control.lock();
            let mut config = state.clicker_config();
            config.start_delay_ms = config.start_delay_ms.max(min_start_delay_ms);
            match tasks::toggle_clicker(&state, &config) {
                Ok(active) => log::info!("clicker toggled: active = {active}"),
                Err(error) => log::warn!("clicker toggle failed: {error}"),
            }
        });
    if let Err(error) = spawned {
        log::error!("cannot start the clicker toggle thread: {error}");
    }
}

/// The cursor position in physical virtual-screen pixels.
#[tauri::command]
pub fn cursor_position() -> Point {
    afkit_clicker::cursor_position()
}

/// Shows the loupe and waits for a click: `Some(point)`, or `None` on Esc / right click.
#[tauri::command]
pub async fn capture_point(app: AppHandle) -> Result<Option<Point>, AppError> {
    blocking(app, loupe::capture_point).await
}

/// Waits for a click and returns the process owning the window under it (`None` on Esc / right click).
#[tauri::command]
pub async fn capture_window(app: AppHandle) -> Result<Option<WindowOwner>, AppError> {
    blocking(app, |_, state| loupe::capture_window(state)).await
}

/// Cancels a running `capture_point` or `capture_window`, which then resolves to `None`. Does nothing when
/// no capture runs.
#[tauri::command]
pub fn capture_cancel(state: State<'_, AppState>) {
    if state.hooks.is_capturing() {
        log::info!("capture cancelled by the UI");
        state.hooks.cancel_capture();
    }
}

// ----- power and tasks -----

/// Which optional power actions this PC supports.
#[tauri::command]
pub fn power_capabilities() -> PowerCapabilities {
    afkit_power::capabilities()
}

/// Arms a power task, replacing the active one.
#[tauri::command]
pub fn power_arm(
    state: State<'_, AppState>,
    trigger: Trigger,
    action: PowerAction,
    force: bool,
) -> Result<Task, AppError> {
    tasks::power_arm(&state, trigger, action, force)
}

/// Cancels a shutdown or restart handed over to Windows (by an earlier `app_quit { handoff: true }` or
/// any other scheduled Windows shutdown). Succeeds when nothing is pending.
#[tauri::command]
pub async fn power_abort_handoff(app: AppHandle) -> Result<(), AppError> {
    blocking(app, |_, _| Ok(afkit_power::abort_windows_shutdown()?)).await
}

/// Arms a process timer. With `stop_clicker` the clicker is stopped when the timer fires, before the
/// processes are ended.
#[tauri::command]
pub fn process_arm(
    state: State<'_, AppState>,
    trigger: Trigger,
    target: KillTarget,
    mode: KillMode,
    tree: bool,
    label: String,
    stop_clicker: bool,
) -> Result<Task, AppError> {
    tasks::process_arm(&state, trigger, target, mode, tree, label, stop_clicker)
}

/// Pauses a task.
#[tauri::command]
pub fn task_pause(state: State<'_, AppState>, id: TaskId) -> Result<Task, AppError> {
    let task = state.scheduler.pause(id)?;
    log::info!("task {id} paused");
    Ok(task)
}

/// Resumes a paused task.
#[tauri::command]
pub fn task_resume(state: State<'_, AppState>, id: TaskId) -> Result<Task, AppError> {
    let task = state.scheduler.resume(id)?;
    log::info!("task {id} resumed");
    Ok(task)
}

/// Cancels a task.
#[tauri::command]
pub fn task_cancel(state: State<'_, AppState>, id: TaskId) -> Result<Task, AppError> {
    let task = state.scheduler.cancel(id)?;
    log::info!("task {id} cancelled");
    Ok(task)
}

/// Adds `ms` (1 s ..= 7 days) to a task's countdown.
#[tauri::command]
pub fn task_extend(state: State<'_, AppState>, id: TaskId, ms: u64) -> Result<Task, AppError> {
    let task = state.scheduler.extend(id, ms)?;
    log::info!("task {id} extended by {ms} ms");
    Ok(task)
}

/// The active tasks: armed by deadline, then paused.
#[tauri::command]
pub fn tasks_list(state: State<'_, AppState>) -> Vec<Task> {
    state.scheduler.list()
}

/// Sets the keep-awake mode.
#[tauri::command]
pub fn keep_awake_set(state: State<'_, AppState>, mode: KeepAwakeMode) {
    state.settings.lock().keep_awake = mode;
    state.apply_keep_awake();
    log::info!("keep-awake mode: {mode:?}");
}

// ----- processes -----

/// Running processes, grouped by executable.
#[tauri::command]
pub async fn process_snapshot(app: AppHandle) -> Result<ProcessSnapshot, AppError> {
    blocking(app, |_, state| Ok(afkit_process::snapshot(state.own_pid)?)).await
}

/// The icon of an executable as a PNG data URL (cached); `None` when it has none.
#[tauri::command]
pub async fn process_icon(app: AppHandle, path: String) -> Result<Option<String>, AppError> {
    blocking(app, move |_, state| {
        let key = path.trim().to_lowercase();
        if let Some(cached) = state.cached_icon(&key) {
            return Ok(cached);
        }
        let icon = match afkit_process::icon_png(&path, PROCESS_ICON_SIZE) {
            Ok(png) => Some(format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(png)
            )),
            Err(error) => {
                log::debug!("no icon for {path}: {error}");
                None
            }
        };
        state.cache_icon(key, icon.clone());
        Ok(icon)
    })
    .await
}

/// Ends processes now. A PID target with `createdMs` ends nothing when the PID now belongs to another
/// process (reported as `notFound`). With `stop_clicker` a running clicker is stopped first.
#[tauri::command]
pub async fn process_kill(
    app: AppHandle,
    target: KillTarget,
    mode: KillMode,
    tree: bool,
    stop_clicker: bool,
) -> Result<tasks::KillOutcome, AppError> {
    blocking(app, move |_, state| {
        tasks::validate_kill_target(&target)?;
        let (clicker_stopped, hold) = if stop_clicker {
            let (stopped, hold) = tasks::stop_clicker_for_kill(state);
            (stopped, Some(hold))
        } else {
            (false, None)
        };
        let report = afkit_process::kill(&target, &mode, tree, state.own_pid);
        drop(hold);
        Ok(tasks::KillOutcome {
            report,
            clicker_stopped,
        })
    })
    .await
}

// ----- hotkeys and app -----

/// Replaces the global shortcuts; one result per action.
#[tauri::command]
pub fn hotkeys_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    config: HotkeyConfig,
) -> Vec<HotkeyResult> {
    hotkeys::apply(&app, &state, &config)
}

/// Language of the tray menu, tooltip and notifications.
#[tauri::command]
pub fn app_set_language(state: State<'_, AppState>, lang: Lang) {
    state.settings.lock().lang = lang;
    state.ui.tray_dirty();
}

/// Whether ✕ hides the main window to the tray (default) or quits.
#[tauri::command]
pub fn app_set_close_to_tray(state: State<'_, AppState>, enabled: bool) {
    state.settings.lock().close_to_tray = enabled;
}

/// Version, process id and elevation of the running app.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    /// App version, e.g. "0.1.0".
    pub version: String,
    /// Process id.
    pub pid: u32,
    /// Whether AFKit runs as administrator.
    pub elevated: bool,
}

/// Version, process id and elevation.
#[tauri::command]
pub fn app_info(app: AppHandle, state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        pid: state.own_pid,
        elevated: state.elevated,
    }
}

/// Restarts AFKit as administrator (error `cancelled` when UAC is declined); active tasks move to the new
/// instance.
#[tauri::command]
pub async fn app_relaunch_as_admin(app: AppHandle) -> Result<(), AppError> {
    blocking(app, lifecycle::relaunch_as_admin).await
}

/// Quits; with `handoff`, first hands an active shutdown or restart task over to Windows.
#[tauri::command]
pub async fn app_quit(app: AppHandle, handoff: bool) -> Result<(), AppError> {
    blocking(app, move |app, state| lifecycle::quit(app, state, handoff)).await
}
