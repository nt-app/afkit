//! The tray icon: three procedural icons, a RU/EN menu and a status tooltip (updated at most once per
//! second). Left click shows and focuses the main window; the menu is on right click.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use afkit_clicker::ClickerState;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::action::{Task, active_power_task};
use crate::i18n::{self, Lang};
use crate::lifecycle;
use crate::state::AppState;
use crate::tray_icons::{self, TrayIconKind};

/// Id of AFKit's tray icon.
pub const TRAY_ID: &str = "afkit";

const MENU_SHOW_HIDE: &str = "show-hide";
const MENU_CLICKER: &str = "clicker-toggle";
const MENU_CANCEL_POWER: &str = "cancel-power";
const MENU_QUIT: &str = "quit";

/// "Кликер: старт" from the tray counts down at least this long (the 3-2-1 of SPEC §5), so the user can
/// move the cursor away from the tray before the first click.
const TRAY_START_DELAY_MS: u64 = 3_000;

/// Shortest time between two tooltip updates.
const TOOLTIP_PERIOD: Duration = Duration::from_secs(1);

/// Longest tooltip in UTF-16 units; Windows keeps 127 plus the terminator.
const TOOLTIP_MAX: usize = 120;

/// What the menu shows; it is rebuilt when this changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MenuModel {
    lang: Lang,
    clicker_active: bool,
    power_active: bool,
}

/// Creates the tray icon (during setup, on the main thread).
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let model = {
        let state = app.state::<AppState>();
        let lang = state.settings.lock().lang;
        MenuModel {
            lang,
            clicker_active: false,
            power_active: false,
        }
    };
    let menu = build_menu(app, model)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icons::image(TrayIconKind::Idle))
        .tooltip("AFKit")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(on_tray_icon_event)
        .build(app)?;
    Ok(())
}

fn build_menu(app: &AppHandle, model: MenuModel) -> tauri::Result<Menu<tauri::Wry>> {
    let lang = model.lang;
    let show_hide = MenuItem::with_id(
        app,
        MENU_SHOW_HIDE,
        i18n::menu_show_hide(lang),
        true,
        None::<&str>,
    )?;
    let clicker = MenuItem::with_id(
        app,
        MENU_CLICKER,
        i18n::menu_clicker(lang, model.clicker_active),
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, MENU_QUIT, i18n::menu_quit(lang), true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    if model.power_active {
        let cancel = MenuItem::with_id(
            app,
            MENU_CANCEL_POWER,
            i18n::menu_cancel_power(lang),
            true,
            None::<&str>,
        )?;
        Menu::with_items(app, &[&show_hide, &clicker, &cancel, &separator, &quit])
    } else {
        Menu::with_items(app, &[&show_hide, &clicker, &separator, &quit])
    }
}

/// Menu clicks (main thread): nothing here may block.
fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        MENU_SHOW_HIDE => lifecycle::toggle_main(app),
        MENU_CLICKER => crate::commands::toggle_clicker_in_background(app, TRAY_START_DELAY_MS),
        MENU_CANCEL_POWER => {
            let state = app.state::<AppState>();
            for task in state.scheduler.list() {
                if task.action.is_power() {
                    match state.scheduler.cancel(task.id) {
                        Ok(_) => log::info!("power task {} cancelled from the tray", task.id),
                        Err(error) => {
                            log::warn!("cancelling power task {} from the tray: {error}", task.id)
                        }
                    }
                }
            }
        }
        MENU_QUIT => lifecycle::request_quit(app),
        other => log::debug!("unknown tray menu item {other}"),
    }
}

/// Tray icon clicks (main thread).
fn on_tray_icon_event(tray: &TrayIcon, event: TrayIconEvent) {
    if let TrayIconEvent::Click {
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        ..
    } = event
    {
        lifecycle::show_main(tray.app_handle());
    }
}

/// What the tray currently shows; owned by the `afkit-ui` thread, which applies only the differences.
#[derive(Default)]
pub struct TrayView {
    icon: Option<TrayIconKind>,
    menu: Option<MenuModel>,
    tooltip: Option<String>,
    tooltip_set_at: Option<Instant>,
}

impl TrayView {
    /// Brings the tray up to date. Icon and menu change at once; the tooltip at most once per
    /// [`TOOLTIP_PERIOD`]. Returns when to call again for a postponed tooltip.
    pub fn refresh(&mut self, app: &AppHandle) -> Option<Instant> {
        let state = app.try_state::<AppState>()?;
        let tray = app.tray_by_id(TRAY_ID)?;
        let lang = state.settings.lock().lang;
        let clicker = state.clicker_status.lock().state;
        let tasks = state.tasks.lock().clone();

        let icon = icon_kind(&clicker, &tasks);
        if self.icon != Some(icon) {
            match tray.set_icon(Some(tray_icons::image(icon))) {
                Ok(()) => self.icon = Some(icon),
                Err(error) => log::warn!("tray icon: {error}"),
            }
        }

        let model = MenuModel {
            lang,
            clicker_active: clicker.is_active(),
            power_active: active_power_task(&tasks).is_some(),
        };
        if self.menu != Some(model) {
            match build_menu(app, model).and_then(|menu| tray.set_menu(Some(menu))) {
                Ok(()) => self.menu = Some(model),
                Err(error) => log::warn!("tray menu: {error}"),
            }
        }

        let tooltip = tooltip(lang, &clicker, &tasks, unix_ms());
        if self.tooltip.as_deref() != Some(tooltip.as_str()) {
            let now = Instant::now();
            if let Some(set_at) = self.tooltip_set_at {
                let due = set_at + TOOLTIP_PERIOD;
                if now < due {
                    return Some(due);
                }
            }
            match tray.set_tooltip(Some(&tooltip)) {
                Ok(()) => {
                    self.tooltip = Some(tooltip);
                    self.tooltip_set_at = Some(now);
                }
                Err(error) => log::warn!("tray tooltip: {error}"),
            }
        }
        None
    }
}

/// Clicker first, then timers, then idle.
fn icon_kind(clicker: &ClickerState, tasks: &[Task]) -> TrayIconKind {
    if clicker.is_active() {
        TrayIconKind::Clicker
    } else if tasks.iter().any(|task| task.state.is_active()) {
        TrayIconKind::Timer
    } else {
        TrayIconKind::Idle
    }
}

/// "AFKit", then the clicker state and the nearest task, one per line.
fn tooltip(lang: Lang, clicker: &ClickerState, tasks: &[Task], now_ms: i64) -> String {
    let mut lines = vec!["AFKit".to_owned()];
    lines.extend(i18n::clicker_line(lang, clicker));
    let mut active = tasks.iter().filter(|task| task.state.is_active());
    if let Some(nearest) = active.next() {
        let mut line = i18n::task_line(lang, nearest, now_ms);
        let more = active.count();
        if more > 0 {
            line.push_str(&format!(" ({})", i18n::more_tasks(lang, more)));
        }
        lines.push(line);
    }
    truncate_utf16(&lines.join("\n"), TOOLTIP_MAX)
}

/// `text` cut to at most `max` UTF-16 units, at a character boundary.
fn truncate_utf16(text: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for ch in text.chars() {
        units += ch.len_utf16();
        if units > max {
            break;
        }
        out.push(ch);
    }
    out
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use afkit_power::PowerAction;
    use afkit_scheduler::{TaskInfo, TaskState, Trigger};

    use super::*;
    use crate::action::ScheduledAction;

    fn power_task(state: TaskState) -> Task {
        TaskInfo {
            id: 1,
            action: ScheduledAction::Power {
                action: PowerAction::Shutdown,
                force: false,
            },
            trigger: Trigger::After { ms: 3_600_000 },
            state,
            fire_at_ms: (state == TaskState::Armed).then_some(5_025_000),
            remaining_ms: 5_025_000,
            total_ms: 5_025_000,
            armed_at_ms: 0,
            error: None,
        }
    }

    #[test]
    fn icon_priority() {
        let armed = [power_task(TaskState::Armed)];
        assert_eq!(icon_kind(&ClickerState::Idle, &[]), TrayIconKind::Idle);
        assert_eq!(icon_kind(&ClickerState::Idle, &armed), TrayIconKind::Timer);
        assert_eq!(
            icon_kind(&ClickerState::Running, &armed),
            TrayIconKind::Clicker
        );
    }

    #[test]
    fn tooltip_lines() {
        assert_eq!(tooltip(Lang::Ru, &ClickerState::Idle, &[], 0), "AFKit");
        let tasks = [power_task(TaskState::Armed), power_task(TaskState::Paused)];
        assert_eq!(
            tooltip(Lang::Ru, &ClickerState::Running, &tasks, 0),
            "AFKit\nКликер работает\nВыключение через 01:23:45 (и ещё 1)"
        );
        assert_eq!(
            tooltip(Lang::En, &ClickerState::Idle, &tasks[..1], 0),
            "AFKit\nShutdown in 01:23:45"
        );
    }

    #[test]
    fn tooltip_is_cut_to_the_windows_limit() {
        let long = "ж".repeat(300);
        assert_eq!(
            truncate_utf16(&long, TOOLTIP_MAX).chars().count(),
            TOOLTIP_MAX
        );
        let emoji = "😀".repeat(100);
        assert_eq!(truncate_utf16(&emoji, 5).chars().count(), 2);
    }
}
