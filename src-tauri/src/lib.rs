//! AFKit application: Tauri setup, commands, events, windows, tray and hotkeys.
//! The feature logic lives in the workspace crates under `crates/`; the contract is `docs/ARCHITECTURE.md`.

mod action;
mod commands;
mod error;
mod events;
mod hotkeys;
mod i18n;
mod instance;
mod lifecycle;
mod loupe;
mod overlays;
mod state;
mod tasks;
mod tray;
mod tray_icons;
mod ui;

use tauri::{Manager, RunEvent};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

use crate::state::AppState;

/// Largest log file before it is rotated.
const LOG_FILE_MAX_BYTES: u128 = 1_000_000;
/// Rotated log files kept next to the current one.
const LOG_FILES_KEPT: usize = 5;

/// Runs AFKit.
pub fn run() {
    // An elevated relaunch waits for the instance that started it, before the single-instance plugin
    // looks for a running instance. The logger does not exist yet; the outcome is logged in `setup`.
    let waited = lifecycle::wait_pid_arg(std::env::args()).map(|pid| {
        let exited = afkit_power::elevation::wait_for_pid_exit(pid, lifecycle::WAIT_PID_TIMEOUT_MS);
        (pid, exited)
    });
    // An elevated AFKit is out of the plugin's reach (see `instance`): show it and do not start another.
    if instance::forward_to_elevated_instance() {
        std::process::exit(0);
    }
    // Tasks handed over by `app_relaunch_as_admin`; restored only once the previous instance has exited.
    let carried = match waited {
        Some((_, true)) => lifecycle::restore_tasks_arg(std::env::args()),
        _ => Vec::new(),
    };
    install_panic_logger();

    let app = tauri::Builder::default()
        // Must be registered first: a second launch focuses the running instance and exits.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            lifecycle::show_main(app);
        }))
        .plugin(log_plugin())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(hotkeys::on_shortcut)
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(move |app| {
            let handle = app.handle();
            if let Some((pid, exited)) = waited {
                if exited {
                    log::info!("previous instance (PID {pid}) has exited");
                } else {
                    log::warn!("previous instance (PID {pid}) still running after the wait");
                }
            }
            let elevated = afkit_power::elevation::is_elevated();
            log::info!(
                "AFKit {} starting (PID {}, elevated: {elevated})",
                app.package_info().version,
                std::process::id()
            );
            if elevated {
                instance::accept_forwarding_from_lower_integrity();
            }
            app.manage(AppState::new(handle, elevated));
            lifecycle::restore_tasks(&app.state::<AppState>(), &carried);
            tray::create(handle)?;
            app.state::<AppState>().ui.tray_dirty();
            Ok(())
        })
        .on_window_event(lifecycle::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::clicker_start,
            commands::clicker_stop,
            commands::clicker_toggle,
            commands::clicker_set_config,
            commands::clicker_status,
            commands::cursor_position,
            commands::capture_point,
            commands::capture_window,
            commands::capture_cancel,
            commands::power_capabilities,
            commands::power_arm,
            commands::power_abort_handoff,
            commands::process_arm,
            commands::task_pause,
            commands::task_resume,
            commands::task_cancel,
            commands::task_extend,
            commands::tasks_list,
            commands::keep_awake_set,
            commands::process_snapshot,
            commands::process_icon,
            commands::process_kill,
            commands::hotkeys_apply,
            commands::app_set_language,
            commands::app_set_close_to_tray,
            commands::app_info,
            commands::app_relaunch_as_admin,
            commands::app_quit,
        ])
        .build(tauri::generate_context!());

    let app = match app {
        Ok(app) => app,
        Err(error) => {
            log::error!("AFKit failed to start: {error}");
            eprintln!("AFKit failed to start: {error}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            lifecycle::on_exit(app);
        }
    });
}

/// `tauri-plugin-log`: a rotating file in the app log dir (`%LOCALAPPDATA%\com.ntappw.afkit\logs`), plus
/// stdout in debug builds.
fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let mut targets = vec![Target::new(TargetKind::LogDir {
        file_name: Some("afkit".into()),
    })];
    if cfg!(debug_assertions) {
        targets.push(Target::new(TargetKind::Stdout));
    }
    let level = if cfg!(debug_assertions) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .targets(targets)
        .level(log::LevelFilter::Info)
        .level_for("afkit_lib", level)
        .level_for("afkit_clicker", level)
        .level_for("afkit_power", level)
        .level_for("afkit_process", level)
        .level_for("afkit_scheduler", level)
        .max_file_size(LOG_FILE_MAX_BYTES)
        .rotation_strategy(RotationStrategy::KeepSome(LOG_FILES_KEPT))
        .timezone_strategy(TimezoneStrategy::UseLocal)
        .build()
}

/// Logs panics (with their location) before the default hook prints them, so they reach the log file.
fn install_panic_logger() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        log::error!(
            "panic on thread {}: {info}",
            thread.name().unwrap_or("<unnamed>")
        );
        default_hook(info);
    }));
}
