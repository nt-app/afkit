//! Backend texts in Russian and English: tray menu, tray tooltip and notifications.
//!
//! The UI owns its own translations (i18next); these are only the strings Windows shows on AFKit's behalf.

use afkit_clicker::{ClickerState, PauseReason};
use afkit_power::PowerAction;
use afkit_scheduler::TaskState;
use serde::{Deserialize, Serialize};

use crate::action::{ScheduledAction, Task};

/// Language of the backend texts (`app_set_language`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lang {
    /// Русский.
    Ru,
    /// English.
    En,
}

impl Lang {
    /// The Windows display language: Russian when the user's UI language is Russian, English otherwise.
    /// The UI replaces it with the user's choice through `app_set_language` right after start.
    pub fn system() -> Self {
        // SAFETY: plain FFI call without arguments or preconditions.
        let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        Self::from_lang_id(lang_id)
    }

    /// Maps a Windows LANGID to a language by its primary language (the low 10 bits).
    fn from_lang_id(lang_id: u16) -> Self {
        const LANG_RUSSIAN: u16 = 0x19;
        if lang_id & 0x3ff == LANG_RUSSIAN {
            Self::Ru
        } else {
            Self::En
        }
    }
}

/// Tray menu item that shows or hides the main window.
pub fn menu_show_hide(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "Показать/скрыть окно",
        Lang::En => "Show/hide window",
    }
}

/// Tray menu item that starts or stops the clicker.
pub fn menu_clicker(lang: Lang, active: bool) -> &'static str {
    match (lang, active) {
        (Lang::Ru, false) => "Кликер: старт",
        (Lang::Ru, true) => "Кликер: стоп",
        (Lang::En, false) => "Clicker: start",
        (Lang::En, true) => "Clicker: stop",
    }
}

/// Tray menu item that cancels the power timer.
pub fn menu_cancel_power(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "Отменить таймер питания",
        Lang::En => "Cancel power timer",
    }
}

/// Tray menu item that quits AFKit.
pub fn menu_quit(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "Выход",
        Lang::En => "Quit",
    }
}

/// Tooltip line for the clicker; `None` while it is idle.
pub fn clicker_line(lang: Lang, state: &ClickerState) -> Option<String> {
    let text = match (lang, state) {
        (_, ClickerState::Idle) => return None,
        (Lang::Ru, ClickerState::Countdown { remaining_ms }) => {
            format!("Кликер: старт через {} с", remaining_ms.div_ceil(1_000))
        }
        (Lang::En, ClickerState::Countdown { remaining_ms }) => {
            format!("Clicker: starting in {} s", remaining_ms.div_ceil(1_000))
        }
        (Lang::Ru, ClickerState::Running) => "Кликер работает".to_owned(),
        (Lang::En, ClickerState::Running) => "Clicker running".to_owned(),
        (
            Lang::Ru,
            ClickerState::Paused {
                reason: PauseReason::UserMoving,
            },
        ) => "Кликер: пауза, двигается мышь".to_owned(),
        (
            Lang::En,
            ClickerState::Paused {
                reason: PauseReason::UserMoving,
            },
        ) => "Clicker: paused, mouse moving".to_owned(),
        (
            Lang::Ru,
            ClickerState::Paused {
                reason: PauseReason::UserTyping,
            },
        ) => "Кликер: пауза, ввод с клавиатуры".to_owned(),
        (
            Lang::En,
            ClickerState::Paused {
                reason: PauseReason::UserTyping,
            },
        ) => "Clicker: paused, typing".to_owned(),
        (
            Lang::Ru,
            ClickerState::Paused {
                reason: PauseReason::OverOwnWindow,
            },
        ) => "Кликер: пауза, точка под окном AFKit".to_owned(),
        (
            Lang::En,
            ClickerState::Paused {
                reason: PauseReason::OverOwnWindow,
            },
        ) => "Clicker: paused, point under AFKit".to_owned(),
        (
            Lang::Ru,
            ClickerState::Paused {
                reason: PauseReason::ElevatedWindow,
            },
        ) => "Кликер: пауза, окно администратора".to_owned(),
        (
            Lang::En,
            ClickerState::Paused {
                reason: PauseReason::ElevatedWindow,
            },
        ) => "Clicker: paused, administrator window".to_owned(),
    };
    Some(text)
}

/// Name of a power action as the subject of "… через 05:00" / "… in 05:00".
pub fn power_action_name(lang: Lang, action: PowerAction) -> &'static str {
    match (lang, action) {
        (Lang::Ru, PowerAction::Shutdown) => "Выключение",
        (Lang::Ru, PowerAction::Restart) => "Перезагрузка",
        (Lang::Ru, PowerAction::Sleep) => "Сон",
        (Lang::Ru, PowerAction::Hibernate) => "Гибернация",
        (Lang::Ru, PowerAction::Lock) => "Блокировка",
        (Lang::Ru, PowerAction::LogOff) => "Выход из системы",
        (Lang::En, PowerAction::Shutdown) => "Shutdown",
        (Lang::En, PowerAction::Restart) => "Restart",
        (Lang::En, PowerAction::Sleep) => "Sleep",
        (Lang::En, PowerAction::Hibernate) => "Hibernation",
        (Lang::En, PowerAction::Lock) => "Lock",
        (Lang::En, PowerAction::LogOff) => "Sign-out",
    }
}

/// Subject of a task line: the power action, or "Завершение <label>" for a kill task.
fn task_subject(lang: Lang, action: &ScheduledAction) -> String {
    match action {
        ScheduledAction::Power { action, .. } => power_action_name(lang, *action).to_owned(),
        ScheduledAction::Kill { label, .. } => {
            let label = shorten(label, 40);
            match lang {
                Lang::Ru => format!("Завершение {label}"),
                Lang::En => format!("End {label}"),
            }
        }
    }
}

/// Tooltip line for a task: "Выключение через 01:23:45", or "…: пауза, осталось 05:00" while paused.
///
/// `now_ms` (unix epoch ms) recomputes the remaining time of an armed task from its deadline, so the
/// line stays exact between scheduler ticks.
pub fn task_line(lang: Lang, task: &Task, now_ms: i64) -> String {
    let subject = task_subject(lang, &task.action);
    let remaining_ms = match (task.state, task.fire_at_ms) {
        (TaskState::Armed, Some(fire_at_ms)) => {
            u64::try_from(fire_at_ms.saturating_sub(now_ms)).unwrap_or(0)
        }
        _ => task.remaining_ms,
    };
    let time = format_countdown(remaining_ms);
    match (lang, task.state) {
        (Lang::Ru, TaskState::Paused) => format!("{subject}: пауза, осталось {time}"),
        (Lang::En, TaskState::Paused) => format!("{subject}: paused, {time} left"),
        (Lang::Ru, _) => format!("{subject} через {time}"),
        (Lang::En, _) => format!("{subject} in {time}"),
    }
}

/// "и ещё 2" / "and 2 more" for tasks not shown in the tooltip.
pub fn more_tasks(lang: Lang, count: usize) -> String {
    match lang {
        Lang::Ru => format!("и ещё {count}"),
        Lang::En => format!("and {count} more"),
    }
}

/// Body of the 5 and 1 minute power notifications: "Выключение через 5 минут".
pub fn power_warning_body(lang: Lang, action: PowerAction, minutes: u64) -> String {
    let subject = power_action_name(lang, action);
    match lang {
        Lang::Ru => {
            let unit = ru_plural(minutes, "минуту", "минуты", "минут");
            format!("{subject} через {minutes} {unit}. Отменить или отложить можно в AFKit.")
        }
        Lang::En => {
            let unit = if minutes == 1 { "minute" } else { "minutes" };
            format!("{subject} in {minutes} {unit}. Cancel or postpone it in AFKit.")
        }
    }
}

/// Russian plural form for `n`: 1 минуту, 2 минуты, 5 минут, 11 минут, 21 минуту.
fn ru_plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    match (n % 10, n % 100) {
        (1, rest) if rest != 11 => one,
        (2..=4, rest) if !(12..=14).contains(&rest) => few,
        _ => many,
    }
}

/// `MM:SS` below an hour, `H:MM:SS` above (hours are not wrapped at 24).
pub fn format_countdown(ms: u64) -> String {
    let total_s = ms.div_ceil(1_000);
    let (h, m, s) = (total_s / 3_600, total_s / 60 % 60, total_s % 60);
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// `text` cut to at most `max` characters, with an ellipsis when cut.
pub fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use afkit_process::{KillMode, KillTarget};
    use afkit_scheduler::{TaskInfo, Trigger};

    use super::*;

    fn task(
        action: ScheduledAction,
        state: TaskState,
        fire_at_ms: Option<i64>,
        remaining_ms: u64,
    ) -> Task {
        TaskInfo {
            id: 1,
            action,
            trigger: Trigger::After { ms: 60_000 },
            state,
            fire_at_ms,
            remaining_ms,
            total_ms: 60_000,
            armed_at_ms: 0,
            error: None,
        }
    }

    #[test]
    fn russian_plurals() {
        let forms: Vec<&str> = [1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111]
            .into_iter()
            .map(|n| ru_plural(n, "минуту", "минуты", "минут"))
            .collect();
        assert_eq!(
            forms,
            [
                "минуту",
                "минуты",
                "минуты",
                "минут",
                "минут",
                "минут",
                "минут",
                "минуту",
                "минуты",
                "минут",
                "минуту",
                "минут"
            ]
        );
    }

    #[test]
    fn countdown_format() {
        assert_eq!(format_countdown(0), "00:00");
        assert_eq!(format_countdown(1), "00:01");
        assert_eq!(format_countdown(59_001), "01:00");
        assert_eq!(format_countdown(3_599_000), "59:59");
        assert_eq!(format_countdown(3_600_000), "01:00:00");
        assert_eq!(format_countdown(5_025_000), "01:23:45");
        assert_eq!(format_countdown(604_800_000), "168:00:00");
    }

    #[test]
    fn notification_bodies() {
        assert_eq!(
            power_warning_body(Lang::Ru, PowerAction::Shutdown, 5),
            "Выключение через 5 минут. Отменить или отложить можно в AFKit."
        );
        assert_eq!(
            power_warning_body(Lang::Ru, PowerAction::Restart, 1),
            "Перезагрузка через 1 минуту. Отменить или отложить можно в AFKit."
        );
        assert_eq!(
            power_warning_body(Lang::En, PowerAction::Sleep, 1),
            "Sleep in 1 minute. Cancel or postpone it in AFKit."
        );
    }

    #[test]
    fn task_lines() {
        let power = ScheduledAction::Power {
            action: PowerAction::Shutdown,
            force: false,
        };
        let armed = task(power.clone(), TaskState::Armed, Some(10_000 + 5_025_000), 1);
        assert_eq!(
            task_line(Lang::Ru, &armed, 10_000),
            "Выключение через 01:23:45"
        );
        assert_eq!(task_line(Lang::En, &armed, 10_000), "Shutdown in 01:23:45");
        let paused = task(power, TaskState::Paused, None, 300_000);
        assert_eq!(
            task_line(Lang::Ru, &paused, 0),
            "Выключение: пауза, осталось 05:00"
        );
        let kill = ScheduledAction::Kill {
            target: KillTarget::Name {
                name: "chrome.exe".into(),
            },
            mode: KillMode::Force,
            tree: false,
            label: "chrome.exe".into(),
            stop_clicker: false,
        };
        let kill = task(kill, TaskState::Armed, Some(90_000), 0);
        assert_eq!(task_line(Lang::En, &kill, 0), "End chrome.exe in 01:30");
    }

    #[test]
    fn clicker_lines() {
        assert_eq!(clicker_line(Lang::Ru, &ClickerState::Idle), None);
        assert_eq!(
            clicker_line(
                Lang::Ru,
                &ClickerState::Countdown {
                    remaining_ms: 2_001
                }
            )
            .as_deref(),
            Some("Кликер: старт через 3 с")
        );
        assert_eq!(
            clicker_line(Lang::En, &ClickerState::Running).as_deref(),
            Some("Clicker running")
        );
    }

    #[test]
    fn language_from_lang_id() {
        assert_eq!(Lang::from_lang_id(0x0419), Lang::Ru);
        assert_eq!(Lang::from_lang_id(0x0409), Lang::En);
        assert_eq!(Lang::from_lang_id(0x0422), Lang::En);
    }

    #[test]
    fn shorten_cuts_long_labels() {
        assert_eq!(shorten("abc", 3), "abc");
        assert_eq!(shorten("abcdef", 4), "abc…");
    }
}
