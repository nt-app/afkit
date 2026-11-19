//! The windows AFKit opens besides `main`: the `loupe` (point capture) and the `warning` (30 s before a
//! power action). Both are created on first use, never on the main thread (creating a webview window there
//! deadlocks on Windows), and hidden instead of closed so the next use is instant.

use afkit_clicker::Point;
use afkit_scheduler::{TaskId, TaskState};
use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetWindowPos,
};

use crate::action::Task;
use crate::error::AppError;
use crate::state::AppState;

/// Label of the loupe window (route `#/loupe`).
pub const LOUPE_LABEL: &str = "loupe";
/// Label of the warning window (route `#/warning`).
pub const WARNING_LABEL: &str = "warning";

/// Logical size of the loupe window.
pub const LOUPE_SIZE: (f64, f64) = (168.0, 196.0);
/// Logical gap between the cursor and the loupe window.
pub const LOUPE_CURSOR_GAP: f64 = 24.0;
/// Logical size of the warning window.
pub const WARNING_SIZE: (f64, f64) = (340.0, 150.0);

/// The warning window appears for warning thresholds up to this many ms (the 30 s warning).
pub const WARNING_WINDOW_THRESHOLD_MS: u64 = 30_000;
/// The window stays up while the remaining time is at most this (the threshold plus tick jitter).
const WARNING_WINDOW_KEEP_MS: u64 = WARNING_WINDOW_THRESHOLD_MS + 1_500;

/// A rectangle in physical virtual-screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    fn contains(&self, p: Point) -> bool {
        p.x >= self.x
            && p.y >= self.y
            && i64::from(p.x) < i64::from(self.x) + i64::from(self.width)
            && i64::from(p.y) < i64::from(self.y) + i64::from(self.height)
    }
}

/// A monitor's full bounds, work area and scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub bounds: Bounds,
    pub work_area: Bounds,
    pub scale: f64,
}

impl From<&Monitor> for Screen {
    fn from(monitor: &Monitor) -> Self {
        let work = monitor.work_area();
        Self {
            bounds: Bounds {
                x: monitor.position().x,
                y: monitor.position().y,
                width: clamp_i32(monitor.size().width),
                height: clamp_i32(monitor.size().height),
            },
            work_area: Bounds {
                x: work.position.x,
                y: work.position.y,
                width: clamp_i32(work.size.width),
                height: clamp_i32(work.size.height),
            },
            scale: monitor.scale_factor(),
        }
    }
}

fn clamp_i32(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// The monitors, or the virtual screen at 100 % when Windows does not list any.
pub fn screens(app: &AppHandle) -> Vec<Screen> {
    let screens: Vec<Screen> = app
        .available_monitors()
        .map(|monitors| monitors.iter().map(Screen::from).collect())
        .unwrap_or_default();
    if screens.is_empty() {
        let rect = afkit_clicker::virtual_screen();
        let bounds = Bounds {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        };
        return vec![Screen {
            bounds,
            work_area: bounds,
            scale: 1.0,
        }];
    }
    screens
}

/// The screen containing `p`, else the first one.
pub fn screen_at(screens: &[Screen], p: Point) -> Option<&Screen> {
    screens
        .iter()
        .find(|screen| screen.bounds.contains(p))
        .or_else(|| screens.first())
}

/// Physical size of a logical size on a screen with `scale`.
pub fn physical_size(logical: (f64, f64), scale: f64) -> (i32, i32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (
        (logical.0 * scale).round() as i32,
        (logical.1 * scale).round() as i32,
    )
}

/// Top-left corner of the loupe: below right of the cursor, flipped to the other side of the cursor
/// when it would leave the monitor, and kept on the monitor.
pub fn loupe_position(cursor: Point, monitor: Bounds, size: (i32, i32), gap: i32) -> (i32, i32) {
    let (width, height) = size;
    let right = monitor.x.saturating_add(monitor.width);
    let bottom = monitor.y.saturating_add(monitor.height);
    let mut x = cursor.x.saturating_add(gap);
    if x.saturating_add(width) > right {
        x = cursor.x.saturating_sub(gap).saturating_sub(width);
    }
    let mut y = cursor.y.saturating_add(gap);
    if y.saturating_add(height) > bottom {
        y = cursor.y.saturating_sub(gap).saturating_sub(height);
    }
    (
        x.min(right.saturating_sub(width)).max(monitor.x),
        y.min(bottom.saturating_sub(height)).max(monitor.y),
    )
}

/// Top-left corner that centres `size` in `area`.
pub fn centered(area: Bounds, size: (i32, i32)) -> (i32, i32) {
    (
        area.x.saturating_add((area.width - size.0) / 2),
        area.y.saturating_add((area.height - size.1) / 2),
    )
}

/// The loupe window, created hidden on first use: transparent, click-through, not focusable, always on top,
/// without a taskbar button. Call off the main thread.
pub fn loupe_window(app: &AppHandle) -> Result<WebviewWindow, AppError> {
    if let Some(window) = app.get_webview_window(LOUPE_LABEL) {
        return Ok(window);
    }
    log::debug!("creating the loupe window");
    let window = WebviewWindowBuilder::new(
        app,
        LOUPE_LABEL,
        WebviewUrl::App("index.html#/loupe".into()),
    )
    .title("AFKit")
    .inner_size(LOUPE_SIZE.0, LOUPE_SIZE.1)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .focusable(false)
    .visible(false)
    .build()?;
    window.set_ignore_cursor_events(true)?;
    Ok(window)
}

/// The warning window, created hidden on first use: undecorated, always on top, without a taskbar
/// button. It is shown without activation ([`show_without_activation`]). Call off the main thread.
fn warning_window(app: &AppHandle) -> Result<WebviewWindow, AppError> {
    if let Some(window) = app.get_webview_window(WARNING_LABEL) {
        return Ok(window);
    }
    log::debug!("creating the warning window");
    let window = WebviewWindowBuilder::new(
        app,
        WARNING_LABEL,
        WebviewUrl::App("index.html#/warning".into()),
    )
    .title("AFKit")
    .inner_size(WARNING_SIZE.0, WARNING_SIZE.1)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .shadow(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(false)
    .build()?;
    Ok(window)
}

/// Shows `window` on top without activating it, so the warning never takes the keyboard (or a full-screen
/// game's focus) from the app the user is in; a click on it activates it as usual.
///
/// `WebviewWindow::show` cannot do this: tao shows a window created hidden with `SW_SHOW`, which activates
/// it. Tao keeps considering the window hidden, which is harmless: hiding still goes through
/// `WebviewWindow::hide` (tao always applies `SW_HIDE` to a window it considers hidden).
fn show_without_activation(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|error| error.to_string())?;
    // SAFETY: `hwnd` is the live warning window; SWP_ASYNCWINDOWPOS posts the change to its own (main)
    // thread instead of waiting for it.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS,
        )
    }
    .map_err(|error| error.to_string())
}

/// Shows the warning window centred on the monitor under the cursor (on the `afkit-ui` thread), without
/// taking the focus.
fn show_warning(app: &AppHandle) {
    let window = match warning_window(app) {
        Ok(window) => window,
        Err(error) => {
            log::error!("cannot create the warning window: {error}");
            return;
        }
    };
    let screens = screens(app);
    if let Some(screen) = screen_at(&screens, afkit_clicker::cursor_position()) {
        let (x, y) = centered(screen.work_area, physical_size(WARNING_SIZE, screen.scale));
        if let Err(error) = window.set_position(PhysicalPosition::new(x, y)) {
            log::warn!("warning window position: {error}");
        }
    }
    if let Err(error) = show_without_activation(&window) {
        log::warn!("cannot show the warning window: {error}");
    }
}

/// Hides the warning window if it exists (on the `afkit-ui` thread).
fn hide_warning(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WARNING_LABEL)
        && let Err(error) = window.hide()
    {
        log::warn!("cannot hide the warning window: {error}");
    }
}

/// When the warning window is up.
///
/// It appears with the 30 s warning of a power task and stays while that task is armed with at most
/// ~30 s left: it hides when the task is paused, extended, cancelled or done, comes back when a paused
/// task resumes inside the last 30 s, and stays away for the countdown once the user closed it.
#[derive(Debug, Default)]
pub struct WarningState {
    /// Power task whose 30 s warning fired.
    task: Option<TaskId>,
    /// The user closed the window for that task.
    dismissed: bool,
    /// Whether the window was last asked to show.
    visible: bool,
}

impl WarningState {
    /// Records the 30 s warning of power task `id`.
    fn reached(&mut self, id: TaskId) {
        self.task = Some(id);
        self.dismissed = false;
    }

    /// The new visibility when it changes, given the active power task.
    fn update(&mut self, power_task: Option<&Task>) -> Option<bool> {
        let wanted = match (power_task, self.task) {
            (Some(task), Some(id)) => {
                task.id == id
                    && task.state == TaskState::Armed
                    && task.remaining_ms <= WARNING_WINDOW_KEEP_MS
                    && !self.dismissed
            }
            _ => false,
        };
        (wanted != self.visible).then(|| {
            self.visible = wanted;
            wanted
        })
    }

    /// The user closed the window.
    fn dismiss(&mut self) -> Option<bool> {
        self.dismissed = true;
        self.visible.then(|| {
            self.visible = false;
            false
        })
    }
}

/// Posts a show or hide to the `afkit-ui` thread. Called with the warning lock held, so jobs are queued in
/// the order the decisions were made.
fn post(state: &AppState, visible: bool) {
    if visible {
        state.ui.run(show_warning);
    } else {
        state.ui.run(hide_warning);
    }
}

/// The 30 s warning of power task `task` fired.
pub fn warning_reached(state: &AppState, task: &Task) {
    let mut warning = state.warning.lock();
    warning.reached(task.id);
    if let Some(visible) = warning.update(Some(task)) {
        post(state, visible);
    }
}

/// The task list changed; `power_task` is the active power task, if any.
pub fn update_warning(state: &AppState, power_task: Option<&Task>) {
    let mut warning = state.warning.lock();
    if let Some(visible) = warning.update(power_task) {
        post(state, visible);
    }
}

/// The user closed the warning window: hide it for the rest of this countdown.
pub fn dismiss_warning(state: &AppState) {
    let mut warning = state.warning.lock();
    if let Some(visible) = warning.dismiss() {
        post(state, visible);
    }
}

#[cfg(test)]
mod tests {
    use afkit_power::PowerAction;
    use afkit_scheduler::{TaskInfo, Trigger};

    use super::*;
    use crate::action::ScheduledAction;

    const MONITOR: Bounds = Bounds {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    #[test]
    fn loupe_sits_below_right_of_the_cursor() {
        assert_eq!(
            loupe_position(Point::new(100, 100), MONITOR, (168, 196), 24),
            (124, 124)
        );
    }

    #[test]
    fn loupe_flips_at_the_right_and_bottom_edges() {
        assert_eq!(
            loupe_position(Point::new(1900, 1070), MONITOR, (168, 196), 24),
            (1900 - 24 - 168, 1070 - 24 - 196)
        );
    }

    #[test]
    fn loupe_works_on_monitors_left_of_the_primary_one() {
        let left = Bounds {
            x: -2560,
            y: -200,
            width: 2560,
            height: 1440,
        };
        assert_eq!(
            loupe_position(Point::new(-10, -190), left, (252, 294), 36),
            (-10 - 36 - 252, -154)
        );
    }

    #[test]
    fn loupe_stays_on_tiny_monitors() {
        let tiny = Bounds {
            x: 0,
            y: 0,
            width: 200,
            height: 200,
        };
        assert_eq!(
            loupe_position(Point::new(100, 100), tiny, (168, 196), 24),
            (0, 0)
        );
    }

    #[test]
    fn centering_and_scaling() {
        assert_eq!(physical_size(WARNING_SIZE, 1.5), (510, 225));
        assert_eq!(physical_size(WARNING_SIZE, f64::NAN), (340, 150));
        let work = Bounds {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
        };
        assert_eq!(centered(work, (340, 150)), (-1920 + 790, 445));
    }

    #[test]
    fn screen_lookup_falls_back_to_the_first_screen() {
        let screens = [
            Screen {
                bounds: MONITOR,
                work_area: MONITOR,
                scale: 1.0,
            },
            Screen {
                bounds: Bounds {
                    x: 1920,
                    y: 0,
                    width: 1280,
                    height: 1024,
                },
                work_area: MONITOR,
                scale: 1.25,
            },
        ];
        assert_eq!(
            screen_at(&screens, Point::new(2000, 10)).map(|s| s.scale),
            Some(1.25)
        );
        assert_eq!(
            screen_at(&screens, Point::new(-5, -5)).map(|s| s.scale),
            Some(1.0)
        );
        assert!(screen_at(&[], Point::new(0, 0)).is_none());
    }

    fn power_task(id: TaskId, state: TaskState, remaining_ms: u64) -> Task {
        TaskInfo {
            id,
            action: ScheduledAction::Power {
                action: PowerAction::Shutdown,
                force: false,
            },
            trigger: Trigger::After { ms: 600_000 },
            state,
            fire_at_ms: None,
            remaining_ms,
            total_ms: 600_000,
            armed_at_ms: 0,
            error: None,
        }
    }

    #[test]
    fn warning_window_lifecycle() {
        let mut warning = WarningState::default();
        // Nothing before the 30 s warning.
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 31_000))),
            None
        );
        warning.reached(1);
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 30_000))),
            Some(true)
        );
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 29_000))),
            None
        );
        // Paused: hide; resumed inside the last 30 s: show again.
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Paused, 28_000))),
            Some(false)
        );
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 28_000))),
            Some(true)
        );
        // +10 min: hide.
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 628_000))),
            Some(false)
        );
        // Dismissed by the user: stays hidden until the next warning.
        warning.reached(1);
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 30_000))),
            Some(true)
        );
        assert_eq!(warning.dismiss(), Some(false));
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 20_000))),
            None
        );
        // Fired or replaced: hidden.
        warning.reached(1);
        assert_eq!(
            warning.update(Some(&power_task(1, TaskState::Armed, 10_000))),
            Some(true)
        );
        assert_eq!(
            warning.update(Some(&power_task(2, TaskState::Armed, 10_000))),
            Some(false)
        );
        assert_eq!(warning.update(None), None);
    }
}
