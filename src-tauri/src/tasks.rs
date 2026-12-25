//! Scheduler wiring: arming power and process timers, and handling the scheduler's events (list
//! updates, warnings, firing, missed deadlines).
//!
//! The scheduler calls [`on_scheduler_event`] on its own `afkit-scheduler` thread. Everything slow runs
//! elsewhere: power actions and kills on their own threads (a sleep blocks until resume, a graceful kill
//! waits up to its timeout), window work on the `afkit-ui` thread.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use afkit_clicker::ClickerConfig;
use afkit_power::{PowerAction, PowerError};
use afkit_process::{KillMode, KillReport, KillTarget};
use afkit_scheduler::{SchedulerEvent, Trigger};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::action::{ScheduledAction, Task, active_power_task};
use crate::error::AppError;
use crate::events::{self, ProcessKilled, TaskFailed, TaskWarning};
use crate::i18n;
use crate::overlays::{self, WARNING_WINDOW_THRESHOLD_MS};
use crate::state::{AppState, KeepAwakeHold};

/// `SetSuspendState` returns at once on Modern Standby PCs (AFKit turns the display off instead); a sleep
/// that returned faster than this did not suspend this thread.
const SLEEP_RETURNED_AT_ONCE: Duration = Duration::from_secs(10);
/// After such a sleep keep-awake stays off this long, so it does not hold the PC in the screen-off state.
const MODERN_STANDBY_HOLD: Duration = Duration::from_secs(120);

/// `power_arm`: arms a power task, replacing the active one.
///
/// The trigger is validated (and sleep or hibernation checked against the PC's capabilities) before the
/// old task is cancelled, so a rejected request leaves it armed.
pub fn power_arm(
    state: &AppState,
    trigger: Trigger,
    action: PowerAction,
    force: bool,
) -> Result<Task, AppError> {
    trigger.validate()?;
    let caps = afkit_power::capabilities();
    let supported = match action {
        PowerAction::Sleep => caps.sleep,
        PowerAction::Hibernate => caps.hibernate,
        _ => true,
    };
    if !supported {
        return Err(PowerError::NotSupported { action }.into());
    }
    let _serial = state.power_arm.lock();
    for task in state.scheduler.list() {
        if task.action.is_power() {
            match state.scheduler.cancel(task.id) {
                Ok(_) => log::info!("power task {} replaced", task.id),
                // It fired or was cancelled in the meantime: nothing left to replace.
                Err(error) => log::info!("power task {} not cancelled: {error}", task.id),
            }
        }
    }
    let task = state
        .scheduler
        .arm(trigger, ScheduledAction::Power { action, force })?;
    log::info!(
        "power task {} armed: {action} (force: {force}), {trigger:?}",
        task.id
    );
    Ok(task)
}

/// `process_arm`: arms a process timer (several may be active).
///
/// A PID target is pinned to the process's start time (see [`pin_kill_target`]), so a timer that fires hours
/// later never ends a program that has reused the PID in the meantime.
pub fn process_arm(
    state: &AppState,
    trigger: Trigger,
    target: KillTarget,
    mode: KillMode,
    tree: bool,
    label: String,
    stop_clicker: bool,
) -> Result<Task, AppError> {
    validate_kill_target(&target)?;
    trigger.validate()?;
    let target = pin_kill_target(target, afkit_process::process_created_ms)?;
    let task = state.scheduler.arm(
        trigger,
        ScheduledAction::Kill {
            target,
            mode,
            tree,
            label,
            stop_clicker,
        },
    )?;
    log::info!(
        "process task {} armed: {:?}, {trigger:?}",
        task.id,
        task.action
    );
    Ok(task)
}

/// Pins a PID target to the start time of the process that holds the PID now (`created_ms_of`, normally
/// [`afkit_process::process_created_ms`]). A start time sent by the UI (from the process list or the
/// crosshair) must still match, so a process that exited after the user picked it is refused too. Name
/// targets are returned unchanged.
///
/// # Errors
/// `invalidInput` when the process is no longer running, cannot be identified, or is not the one the UI saw.
pub fn pin_kill_target(
    target: KillTarget,
    created_ms_of: impl Fn(u32) -> Option<u64>,
) -> Result<KillTarget, AppError> {
    let KillTarget::Pid { pid, created_ms } = target else {
        return Ok(target);
    };
    let Some(current) = created_ms_of(pid) else {
        return Err(AppError::InvalidInput(format!(
            "process {pid} is not running or cannot be identified"
        )));
    };
    if created_ms.is_some_and(|expected| expected != current) {
        return Err(AppError::InvalidInput(format!(
            "process {pid} has exited; the PID now belongs to another process"
        )));
    }
    Ok(KillTarget::Pid {
        pid,
        created_ms: Some(current),
    })
}

/// Rejects targets that can never match: PID 0 and blank names.
pub fn validate_kill_target(target: &KillTarget) -> Result<(), AppError> {
    match target {
        KillTarget::Pid { pid: 0, .. } => {
            Err(AppError::InvalidInput("pid 0 is not a process".into()))
        }
        KillTarget::Name { name } if name.trim().is_empty() => {
            Err(AppError::InvalidInput("the process name is empty".into()))
        }
        _ => Ok(()),
    }
}

/// Handles one scheduler event (on the `afkit-scheduler` thread).
pub fn on_scheduler_event(app: &AppHandle, event: SchedulerEvent<ScheduledAction>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    match event {
        SchedulerEvent::Changed(tasks) | SchedulerEvent::Tick(tasks) => {
            events::emit(app, events::TASKS_CHANGED, &tasks);
            let power_task = active_power_task(&tasks).cloned();
            *state.tasks.lock() = tasks;
            state.apply_keep_awake();
            overlays::update_warning(&state, power_task.as_ref());
            state.ui.tray_dirty();
        }
        SchedulerEvent::Warning { task, threshold_ms } => {
            events::emit(
                app,
                events::TASKS_WARNING,
                TaskWarning {
                    task: &task,
                    threshold_ms,
                },
            );
            if let ScheduledAction::Power { action, .. } = task.action {
                if threshold_ms <= WARNING_WINDOW_THRESHOLD_MS {
                    overlays::warning_reached(&state, &task);
                } else {
                    notify_power_warning(app, &state, action, task.remaining_ms);
                }
            }
        }
        SchedulerEvent::Fire(task) => {
            events::emit(app, events::TASKS_FIRED, &task);
            match task.action.clone() {
                ScheduledAction::Power { action, force } => fire_power(app, task, action, force),
                ScheduledAction::Kill {
                    target,
                    mode,
                    tree,
                    stop_clicker,
                    ..
                } => fire_kill(app, task, target, mode, tree, stop_clicker),
            }
        }
        SchedulerEvent::Missed(task) => {
            log::warn!(
                "task {} missed its deadline (the PC was probably asleep): {:?}",
                task.id,
                task.action
            );
            events::emit(app, events::TASKS_MISSED, &task);
        }
    }
}

/// The 5 and 1 minute notifications of a power task.
fn notify_power_warning(app: &AppHandle, state: &AppState, action: PowerAction, remaining_ms: u64) {
    let lang = state.settings.lock().lang;
    let minutes = remaining_ms.div_ceil(60_000).max(1);
    let body = i18n::power_warning_body(lang, action, minutes);
    log::info!("power warning notification: {body}");
    if let Err(error) = app
        .notification()
        .builder()
        .title("AFKit")
        .body(body)
        .show()
    {
        log::warn!("cannot show the power warning notification: {error}");
    }
}

/// Performs a fired power task on an `afkit-power-action` thread; a failure marks the task failed and
/// emits `tasks:failed`.
fn fire_power(app: &AppHandle, task: Task, action: PowerAction, force: bool) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("afkit-power-action".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            let suspends = matches!(action, PowerAction::Sleep | PowerAction::Hibernate);
            if suspends {
                // An active system-required request could keep a Modern Standby PC in the screen-off state.
                *state.keep_awake_hold.lock() = KeepAwakeHold::Executing;
                state.apply_keep_awake();
            }
            let started = Instant::now();
            let result = afkit_power::execute(action, force);
            if suspends {
                release_keep_awake_hold(&app, &state, action, result.is_ok(), started.elapsed());
            }
            if let Err(error) = result {
                report_power_failure(&app, &state, &task, &error);
            }
        });
    if let Err(error) = spawned {
        log::error!("cannot start the power action thread: {error}");
    }
}

/// Ends the keep-awake hold after a sleep or hibernation: at once when the call returned after resume
/// (classic sleep, hibernation, failure), a while later when it returned at once (Modern Standby).
fn release_keep_awake_hold(
    app: &AppHandle,
    state: &AppState,
    action: PowerAction,
    ok: bool,
    took: Duration,
) {
    let modern_standby = ok && action == PowerAction::Sleep && took < SLEEP_RETURNED_AT_ONCE;
    if modern_standby {
        *state.keep_awake_hold.lock() = KeepAwakeHold::Until(Instant::now() + MODERN_STANDBY_HOLD);
        let app = app.clone();
        let spawned = thread::Builder::new()
            .name("afkit-keep-awake-hold".into())
            .spawn(move || {
                thread::sleep(MODERN_STANDBY_HOLD);
                app.state::<AppState>().apply_keep_awake();
            });
        if let Err(error) = spawned {
            log::warn!("cannot start the keep-awake hold timer: {error}");
            *state.keep_awake_hold.lock() = KeepAwakeHold::None;
        }
    } else {
        *state.keep_awake_hold.lock() = KeepAwakeHold::None;
    }
    state.apply_keep_awake();
}

fn report_power_failure(app: &AppHandle, state: &AppState, task: &Task, error: &PowerError) {
    let message = error.to_string();
    let failed = match state.scheduler.fail(task.id, message.clone()) {
        Ok(failed) => failed,
        Err(fail_error) => {
            log::warn!("cannot mark task {} failed: {fail_error}", task.id);
            let mut failed = task.clone();
            failed.state = afkit_scheduler::TaskState::Failed;
            failed.error = Some(message.clone());
            failed
        }
    };
    events::emit(
        app,
        events::TASKS_FAILED,
        TaskFailed {
            task: failed,
            message,
        },
    );
}

/// Counts the process kills that stop the clicker and are still running. While one runs (a graceful
/// close waits up to its timeout) the clicker must not start again, from the UI, the hotkey or the
/// tray, so no click lands on the closing program.
#[derive(Debug, Default)]
pub struct ClickerHolds(AtomicUsize);

impl ClickerHolds {
    /// Starts a hold; clicker starts are refused until the returned guard is dropped.
    pub fn hold(&self) -> ClickerHold<'_> {
        self.0.fetch_add(1, Ordering::SeqCst);
        ClickerHold(self)
    }

    /// Whether any hold is active.
    pub fn is_held(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

/// An active [`ClickerHolds`] hold; dropping it releases it.
#[derive(Debug)]
pub struct ClickerHold<'a>(&'a ClickerHolds);

impl Drop for ClickerHold<'_> {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Stops the clicker for a process kill that asked for it («Остановить кликер») and holds it stopped
/// until the returned guard is dropped (after the kill). Called before the processes are ended, so no
/// click lands on the closing program (a "Save changes?" prompt during a graceful close) or on whatever
/// is left under the cursor once it is gone. The hold is taken under `clicker_control` before the stop,
/// so a hotkey toggle waiting for the lock sees it and does not start the clicker again.
///
/// Returns whether a running clicker was stopped. When the engine does not confirm the stop the kill
/// still goes ahead (ending the process is what the user scheduled) and `false` is returned, so no
/// notice claims the clicker stopped.
pub fn stop_clicker_for_kill(state: &AppState) -> (bool, ClickerHold<'_>) {
    let _control = state.clicker_control.lock();
    let hold = state.clicker_holds.hold();
    if !state.clicker.is_active() {
        return (false, hold);
    }
    match state.clicker.try_stop() {
        Ok(()) => {
            log::info!("clicker stopped together with a process kill");
            (true, hold)
        }
        Err(error) => {
            log::error!("the clicker did not confirm the stop before a process kill ({error}); ending the process anyway");
            (false, hold)
        }
    }
}

/// Starts (or restarts) the clicker with `config`, unless a process kill holds it stopped. Call with
/// `clicker_control` held.
pub fn start_clicker(state: &AppState, config: ClickerConfig) -> Result<(), AppError> {
    if state.clicker_holds.is_held() {
        return Err(AppError::ProcessEnding);
    }
    Ok(state.clicker.start(config)?)
}

/// Stops the clicker when active, otherwise starts it with `config` (see [`start_clicker`]). Returns
/// whether it is active afterwards. Call with `clicker_control` held.
pub fn toggle_clicker(state: &AppState, config: &ClickerConfig) -> Result<bool, AppError> {
    if state.clicker.is_active() {
        state.clicker.stop();
        return Ok(false);
    }
    start_clicker(state, config.clone()).map(|()| true)
}

/// Result of `process_kill`: what was ended, and whether a running clicker was stopped first.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KillOutcome {
    /// What was ended and what was not.
    pub report: KillReport,
    /// The kill asked to stop the clicker and a running clicker was stopped.
    pub clicker_stopped: bool,
}

/// Performs a fired process task on an `afkit-kill` thread (stopping the clicker first when the task
/// asks for it), then emits `process:killed`.
fn fire_kill(
    app: &AppHandle,
    task: Task,
    target: KillTarget,
    mode: KillMode,
    tree: bool,
    stop_clicker: bool,
) {
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("afkit-kill".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            let (clicker_stopped, hold) = if stop_clicker {
                let (stopped, hold) = stop_clicker_for_kill(&state);
                (stopped, Some(hold))
            } else {
                (false, None)
            };
            let report = afkit_process::kill(&target, &mode, tree, state.own_pid);
            drop(hold);
            events::emit(
                &app,
                events::PROCESS_KILLED,
                ProcessKilled {
                    task: Some(task),
                    report,
                    clicker_stopped,
                },
            );
        });
    if let Err(error) = spawned {
        log::error!("cannot start the kill thread: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicker_holds_last_until_every_overlapping_kill_ends() {
        let holds = ClickerHolds::default();
        assert!(!holds.is_held());
        let first = holds.hold();
        let second = holds.hold(); // two kills that stop the clicker overlap
        drop(first);
        assert!(holds.is_held(), "the second kill still runs");
        drop(second);
        assert!(!holds.is_held());
    }

    #[test]
    fn kill_outcome_json() {
        let value = serde_json::to_value(KillOutcome {
            report: KillReport {
                ended: vec![7],
                failed: Vec::new(),
            },
            clicker_stopped: true,
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({ "report": { "ended": [7], "failed": [] }, "clickerStopped": true })
        );
    }

    #[test]
    fn pid_targets_are_pinned_to_the_running_process() {
        let started = |pid: u32| (pid == 40).then_some(1_000_u64);
        let pinned = KillTarget::Pid {
            pid: 40,
            created_ms: Some(1_000),
        };
        assert_eq!(
            pin_kill_target(KillTarget::pid(40), started).unwrap(),
            pinned
        );
        assert_eq!(pin_kill_target(pinned.clone(), started).unwrap(), pinned);
        // The process the UI saw has exited and its PID was reused.
        assert!(matches!(
            pin_kill_target(
                KillTarget::Pid {
                    pid: 40,
                    created_ms: Some(999)
                },
                started
            ),
            Err(AppError::InvalidInput(_))
        ));
        // No such process.
        assert!(matches!(
            pin_kill_target(KillTarget::pid(44), started),
            Err(AppError::InvalidInput(_))
        ));
        let name = KillTarget::Name {
            name: "chrome".into(),
        };
        assert_eq!(pin_kill_target(name.clone(), started).unwrap(), name);
        // The real lookup finds this test process.
        let own = std::process::id();
        assert!(matches!(
            pin_kill_target(KillTarget::pid(own), afkit_process::process_created_ms),
            Ok(KillTarget::Pid {
                created_ms: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn kill_targets_that_cannot_match_are_rejected() {
        assert!(validate_kill_target(&KillTarget::pid(0)).is_err());
        assert!(validate_kill_target(&KillTarget::Name { name: "  ".into() }).is_err());
        assert!(validate_kill_target(&KillTarget::pid(4242)).is_ok());
        assert!(
            validate_kill_target(&KillTarget::Name {
                name: "chrome".into()
            })
            .is_ok()
        );
    }
}
