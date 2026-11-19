//! Top-level windows: main-window titles, windows to close, and the process that owns a window.
//!
//! Window text is read with `InternalGetWindowText`, which never sends messages, so a hung application (or a
//! busy UI thread of our own process) cannot block these calls.
//!
//! UWP apps are drawn inside an `ApplicationFrameWindow` that belongs to `ApplicationFrameHost.exe`; the app's own
//! process owns a `Windows.UI.Core.CoreWindow` child of that frame. Such frames are attributed to the hosted app.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::{FALSE, HWND, LPARAM, POINT, TRUE};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetDesktopWindow, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowThreadProcessId,
    InternalGetWindowText, IsWindowVisible, WS_EX_TOOLWINDOW, WindowFromPoint,
};
use windows::core::BOOL;

use crate::WindowOwner;
use crate::protect::file_name;
use crate::sys::{self, Process, QUERY};

/// Class of the frame window that hosts UWP apps.
const FRAME_CLASS: &str = "ApplicationFrameWindow";
/// Class of a UWP app's core window.
const CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";
/// Longest window title read, in UTF-16 units.
const TITLE_CAPACITY: usize = 512;

/// All top-level windows of the current desktop, in Z order (topmost first).
fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` carries the `&mut Vec<HWND>` of `top_level_windows`, which outlives the synchronous
        // EnumWindows call; nothing else touches the vector meanwhile.
        let windows = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        windows.push(hwnd);
        TRUE
    }
    let mut windows: Vec<HWND> = Vec::with_capacity(512);
    // SAFETY: the callback only uses the vector passed through LPARAM, as described above.
    if let Err(error) = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut windows as isize)) } {
        log::debug!("EnumWindows stopped early: {error}");
    }
    windows
}

/// Process that created `hwnd`, or 0 for an invalid window.
fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer for the duration of the call; a stale handle only yields 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
    pid
}

/// The window's title, trimmed; `None` when empty. Never sends messages.
pub(crate) fn window_text(hwnd: HWND) -> Option<String> {
    let mut buffer = [0u16; TITLE_CAPACITY];
    // SAFETY: InternalGetWindowText writes at most `buffer.len()` units, including the terminating NUL.
    let len = unsafe { InternalGetWindowText(hwnd, &mut buffer) };
    let len = usize::try_from(len).unwrap_or(0).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn class_name(hwnd: HWND) -> Option<String> {
    let mut buffer = [0u16; 256];
    // SAFETY: GetClassNameW writes at most `buffer.len()` units, including the terminating NUL.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    let len = usize::try_from(len)
        .ok()
        .filter(|&len| len > 0)?
        .min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

fn has_class(hwnd: HWND, class: &str) -> bool {
    class_name(hwnd).as_deref() == Some(class)
}

fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: plain query on a window handle; a stale handle yields FALSE.
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

fn has_owner(hwnd: HWND) -> bool {
    // SAFETY: plain query on a window handle; a stale handle yields an error.
    unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|owner| !owner.is_invalid())
}

fn is_tool_window(hwnd: HWND) -> bool {
    // SAFETY: plain query on a window handle; a stale handle yields 0.
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    ex_style & WS_EX_TOOLWINDOW.0 != 0
}

/// Cloaked windows exist but are not shown: suspended UWP apps, windows on other virtual desktops.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: DWMWA_CLOAKED writes one DWORD into `cloaked`, whose size is passed.
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    result.is_ok() && cloaked != 0
}

/// For a UWP frame (owned by `frame_pid`), the PID of the hosted app's core window, if it is attached.
fn hosted_app_pid(frame: HWND, frame_pid: u32) -> Option<u32> {
    struct Search {
        frame_pid: u32,
        found: Option<u32>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` carries the `&mut Search` of `hosted_app_pid`, which outlives the synchronous
        // EnumChildWindows call; nothing else touches it meanwhile.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let pid = window_pid(hwnd);
        if pid != 0 && pid != search.frame_pid && has_class(hwnd, CORE_WINDOW_CLASS) {
            search.found = Some(pid);
            return FALSE;
        }
        TRUE
    }
    let mut search = Search {
        frame_pid,
        found: None,
    };
    // SAFETY: the callback only uses the `Search` passed through LPARAM, as described above. The return value
    // only says whether the enumeration ran to the end.
    let _ = unsafe { EnumChildWindows(Some(frame), Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

/// The PID a top-level window belongs to from the user's point of view (the hosted app for UWP frames).
///
/// `None` for a UWP frame whose app is not attached (still on its splash screen, or between suspend and
/// resume): the frame's own process, `ApplicationFrameHost.exe`, hosts the frames of every UWP app, so it is
/// never offered as the window's owner.
fn effective_pid(hwnd: HWND, raw_pid: u32) -> Option<u32> {
    if has_class(hwnd, FRAME_CLASS) {
        hosted_app_pid(hwnd, raw_pid)
    } else {
        Some(raw_pid)
    }
}

/// A candidate main-window title; lower `(rank, z)` wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MainTitle {
    /// See [`title_rank`].
    pub rank: u8,
    /// Position in Z order, topmost first.
    pub z: usize,
    pub title: String,
}

impl MainTitle {
    pub(crate) fn key(&self) -> (u8, usize) {
        (self.rank, self.z)
    }
}

/// Preference for picking a process's main window among its visible top-level windows with a title:
/// 0 = unowned, shown normally; 1 = unowned tool or cloaked window; 2 = owned (a dialog); 3 = owned tool or
/// cloaked window.
pub(crate) fn title_rank(owned: bool, tool: bool, cloaked: bool) -> u8 {
    u8::from(owned) * 2 + u8::from(tool || cloaked)
}

/// Keeps the better of the existing and the offered title for `pid`.
fn offer_title(titles: &mut HashMap<u32, MainTitle>, pid: u32, candidate: MainTitle) {
    match titles.entry(pid) {
        Entry::Occupied(mut slot) => {
            if candidate.key() < slot.get().key() {
                slot.insert(candidate);
            }
        }
        Entry::Vacant(slot) => {
            slot.insert(candidate);
        }
    }
}

/// The best main-window title of every process with a visible, titled top-level window (`skip_pid` excluded).
pub(crate) fn main_window_titles(skip_pid: u32) -> HashMap<u32, MainTitle> {
    let mut titles = HashMap::new();
    for (z, hwnd) in top_level_windows().into_iter().enumerate() {
        let raw_pid = window_pid(hwnd);
        if raw_pid == 0 || raw_pid == skip_pid || !is_visible(hwnd) {
            continue;
        }
        let Some(title) = window_text(hwnd) else {
            continue;
        };
        let candidate = MainTitle {
            rank: title_rank(has_owner(hwnd), is_tool_window(hwnd), is_cloaked(hwnd)),
            z,
            title,
        };
        if has_class(hwnd, FRAME_CLASS) {
            if let Some(app_pid) = hosted_app_pid(hwnd, raw_pid) {
                offer_title(&mut titles, app_pid, candidate.clone());
            }
        }
        offer_title(&mut titles, raw_pid, candidate);
    }
    titles
}

/// Visible top-level windows belonging to one of `pids`, as `(window, pid)` pairs.
pub(crate) fn visible_windows_of(pids: &HashSet<u32>) -> Vec<(HWND, u32)> {
    let mut found = Vec::new();
    for hwnd in top_level_windows() {
        let raw_pid = window_pid(hwnd);
        if raw_pid == 0 || !is_visible(hwnd) {
            continue;
        }
        if pids.contains(&raw_pid) {
            found.push((hwnd, raw_pid));
        } else if has_class(hwnd, FRAME_CLASS) {
            if let Some(app_pid) = hosted_app_pid(hwnd, raw_pid).filter(|pid| pids.contains(pid)) {
                found.push((hwnd, app_pid));
            }
        }
    }
    found
}

/// Executable name of `pid` (from its image path, else from the toolhelp snapshot) and its start time in
/// Unix epoch ms, both read through one handle where possible.
fn process_name(pid: u32) -> Option<(String, Option<u64>)> {
    let process = Process::open(pid, QUERY).ok();
    let created_ms = process
        .as_ref()
        .and_then(Process::creation_time)
        .map(sys::filetime_to_unix_ms);
    if let Some(path) = process.as_ref().and_then(Process::image_path) {
        return Some((file_name(&path).to_owned(), created_ms));
    }
    sys::process_entries()
        .ok()?
        .into_iter()
        .find(|entry| entry.pid == pid)
        .map(|entry| (entry.name, created_ms))
}

/// Owner of a top-level window.
fn window_owner(root: HWND) -> Option<WindowOwner> {
    let raw_pid = window_pid(root);
    if raw_pid == 0 {
        return None;
    }
    let Some(pid) = effective_pid(root, raw_pid) else {
        log::debug!("UWP frame {root:?} has no attached app; no owner reported");
        return None;
    };
    let (name, created_ms) = process_name(pid)?;
    Some(WindowOwner {
        pid,
        name,
        title: window_text(root),
        created_ms,
    })
}

/// Owner of the top-level window that contains `hwnd`; `None` for no window or the desktop window itself.
fn root_owner(hwnd: HWND) -> Option<WindowOwner> {
    if hwnd.is_invalid() {
        return None;
    }
    // SAFETY: plain query on a window handle; a stale handle yields null.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let root = if root.is_invalid() { hwnd } else { root };
    // SAFETY: plain FFI call without arguments.
    if root == unsafe { GetDesktopWindow() } {
        return None;
    }
    window_owner(root)
}

/// Switches the calling thread to per-monitor-v2 DPI awareness until dropped, so window APIs take physical
/// pixels whatever the process's own awareness is.
struct PhysicalPixels(DPI_AWARENESS_CONTEXT);

impl PhysicalPixels {
    fn enter() -> Self {
        // SAFETY: changes only the calling thread's DPI awareness; `Drop` restores the previous value.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PhysicalPixels {
    fn drop(&mut self) {
        // A null previous context means the switch failed (pre-1607 Windows): nothing to restore.
        if !self.0.0.is_null() {
            // SAFETY: restores the context returned by the matching SetThreadDpiAwarenessContext call.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// The process owning the window under a screen point, in physical pixels of the virtual screen.
///
/// `WindowFromPoint` → `GetAncestor(GA_ROOT)` → owning process. UWP frames resolve to the hosted app
/// (e.g. `CalculatorApp.exe`, not `ApplicationFrameHost.exe`). Hidden, disabled and click-through windows are
/// skipped by Windows. `None` when no window (or only the desktop window) is there.
pub fn owner_at_point(x: i32, y: i32) -> Option<WindowOwner> {
    let hwnd = {
        let _physical = PhysicalPixels::enter();
        // SAFETY: plain FFI call with a by-value POINT.
        unsafe { WindowFromPoint(POINT { x, y }) }
    };
    root_owner(hwnd)
}

/// The process owning the foreground window (UWP frames resolve to the hosted app); `None` when there is no
/// foreground window, e.g. while the workstation is locked.
pub fn foreground_owner() -> Option<WindowOwner> {
    // SAFETY: plain FFI call without arguments.
    root_owner(unsafe { GetForegroundWindow() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_prefers_plain_unowned_windows() {
        assert_eq!(title_rank(false, false, false), 0);
        assert_eq!(title_rank(false, true, false), 1);
        assert_eq!(title_rank(false, false, true), 1);
        assert_eq!(title_rank(true, false, false), 2);
        assert_eq!(title_rank(true, true, true), 3);
    }

    #[test]
    fn offer_title_keeps_lowest_rank_then_topmost() {
        let mut titles = HashMap::new();
        let title = |rank, z, text: &str| MainTitle {
            rank,
            z,
            title: text.into(),
        };
        offer_title(&mut titles, 1, title(2, 0, "dialog"));
        offer_title(&mut titles, 1, title(0, 9, "main"));
        offer_title(&mut titles, 1, title(0, 12, "second main"));
        offer_title(&mut titles, 1, title(1, 1, "tool"));
        assert_eq!(titles[&1].title, "main");
        offer_title(&mut titles, 1, title(0, 3, "front main"));
        assert_eq!(titles[&1].title, "front main");
        offer_title(&mut titles, 2, title(3, 5, "only"));
        assert_eq!(titles[&2].title, "only");
    }

    #[test]
    fn window_queries_tolerate_invalid_handles() {
        let invalid = HWND::default();
        assert_eq!(window_pid(invalid), 0);
        assert_eq!(window_text(invalid), None);
        assert_eq!(class_name(invalid), None);
        assert!(!is_visible(invalid));
        assert!(!has_owner(invalid));
        assert!(!is_tool_window(invalid));
        assert!(!is_cloaked(invalid));
        assert_eq!(root_owner(invalid), None);
        assert_eq!(effective_pid(invalid, 42), Some(42));
    }

    #[test]
    fn desktop_window_has_no_owner_to_report() {
        // SAFETY: plain FFI call without arguments.
        let desktop = unsafe { GetDesktopWindow() };
        assert_eq!(root_owner(desktop), None);
    }

    #[test]
    fn enumerates_windows_without_own_process() {
        let own = std::process::id();
        let titles = main_window_titles(own);
        assert!(!titles.contains_key(&own));
        assert!(
            titles
                .values()
                .all(|t| !t.title.trim().is_empty() && t.rank <= 3)
        );
        // Never panics and never reports PID 0.
        assert!(!titles.contains_key(&0));
        assert!(visible_windows_of(&HashSet::new()).is_empty());
    }

    #[test]
    fn physical_pixels_scope_restores_awareness() {
        // SAFETY: query-and-restore of the calling thread's awareness.
        let before =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // SAFETY: restores the value we just replaced.
        unsafe { SetThreadDpiAwarenessContext(before) };
        {
            let _scope = PhysicalPixels::enter();
        }
        // SAFETY: reads (and immediately restores) the current awareness.
        let after =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // SAFETY: restores the value we just replaced.
        unsafe { SetThreadDpiAwarenessContext(after) };
        assert_eq!(before, after);
    }
}
