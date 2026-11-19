//! The OS abstraction used by the click engine, and its `SendInput` implementation.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use parking_lot::Mutex;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, POINT};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetSystemMetrics, GetWindowThreadProcessId, SM_SWAPBUTTON, WindowFromPoint,
};

use crate::screen::{cursor_position, is_on_monitor, virtual_screen};
use crate::types::{MouseButton, Point, Rect};
use crate::win::{DpiScope, OwnedHandle};

/// `dwExtraInfo` stamped on every event AFKit injects ("AFKT"), so our own hooks can recognise
/// them even without the `LLMHF_INJECTED` flag.
pub(crate) const INPUT_SIGNATURE: usize = 0x4146_4B54;

/// Abstraction over the OS so the engine is testable.
///
/// All methods are called from the engine thread and must return quickly.
pub trait InputBackend: Send + Sync + 'static {
    /// Current cursor position (physical virtual-screen pixels).
    fn cursor_pos(&self) -> Point;
    /// Moves the cursor to `p` without generating physical-movement signals.
    fn move_to(&self, p: Point);
    /// Presses `b` at the current cursor position.
    fn button_down(&self, b: MouseButton);
    /// Releases `b` at the current cursor position.
    fn button_up(&self, b: MouseButton);
    /// Whether the top-level window under `p` belongs to AFKit itself.
    fn is_own_window_at(&self, p: Point) -> bool;
    /// Whether Windows would silently drop input at `p` (UIPI): the top-level window there belongs to a
    /// process running at a higher integrity level than AFKit, e.g. one started as administrator. The engine
    /// skips such clicks (`Paused { ElevatedWindow }`). The default reports `false`.
    fn is_blocked_at(&self, p: Point) -> bool {
        let _ = p;
        false
    }
    /// Whether Windows rejected an input event since the previous call (which this call resets); for
    /// example while the workstation is locked or a secure desktop is shown. A click with a rejected event
    /// is not counted. The default reports `false`.
    fn take_rejected(&self) -> bool {
        false
    }
    /// Whether `p` lies on a connected monitor. The engine refuses to click a
    /// [`Target::Point`](crate::Target::Point) that is off every monitor (a clamped click would land
    /// somewhere else). The default accepts every point.
    fn is_on_screen(&self, p: Point) -> bool {
        let _ = p;
        true
    }
    /// The system double-click time in milliseconds; double clicks are timed well inside it.
    /// The default is the Windows default, 500 ms.
    fn double_click_time_ms(&self) -> u32 {
        500
    }
}

/// [`InputBackend`] on top of `SendInput`.
///
/// Moves use absolute virtual-desktop coordinates, so they work across monitors with negative
/// coordinates and are flagged `LLMHF_INJECTED` (they never count as user movement). Buttons are
/// logical: when the user swapped the mouse buttons, `Left` still produces a primary click.
#[derive(Debug)]
pub struct SendInputBackend {
    own_pid: u32,
    /// AFKit's own integrity level (RID), read once; `None` when it cannot be read (nothing is then
    /// reported as blocked).
    own_integrity: Option<u32>,
    failed_sends: AtomicU32,
    rejected: AtomicBool,
    /// The last UIPI verdict: `(root window, pid, blocked)`.
    blocked_cache: Mutex<Option<(isize, u32, bool)>>,
}

impl SendInputBackend {
    /// Creates a backend that treats windows of process `own_pid` as AFKit's own.
    pub fn new(own_pid: u32) -> Self {
        // SAFETY: the pseudo handle of the current process needs no closing.
        let own_integrity = integrity_of(unsafe { GetCurrentProcess() }).ok();
        if own_integrity.is_none() {
            log::warn!("cannot read AFKit's integrity level; clicks into elevated windows are not detected");
        }
        Self {
            own_pid,
            own_integrity,
            failed_sends: AtomicU32::new(0),
            rejected: AtomicBool::new(false),
            blocked_cache: Mutex::new(None),
        }
    }

    fn send(&self, dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: INPUT_SIGNATURE },
            },
        };
        // SAFETY: `input` is a fully initialised mouse INPUT and the size argument matches it.
        let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
        if sent != 1 {
            self.rejected.store(true, Ordering::Relaxed);
            // Blocked input (secure desktop, locked session, another thread's BlockInput).
            // Log the first failure and then rarely, so a long locked session does not flood the log.
            let failures = self.failed_sends.fetch_add(1, Ordering::Relaxed);
            if failures % 1000 == 0 {
                // SAFETY: GetLastError has no preconditions.
                let error = unsafe { GetLastError() };
                log::warn!("SendInput rejected a mouse event (flags {:#x}): {error:?}", flags.0);
            }
        }
    }
}

impl InputBackend for SendInputBackend {
    fn cursor_pos(&self) -> Point {
        cursor_position()
    }

    fn move_to(&self, p: Point) {
        let (dx, dy) = normalize_absolute(p, virtual_screen());
        self.send(dx, dy, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
    }

    fn button_down(&self, b: MouseButton) {
        self.send(0, 0, button_flags(b, buttons_swapped(), true));
    }

    fn button_up(&self, b: MouseButton) {
        self.send(0, 0, button_flags(b, buttons_swapped(), false));
    }

    fn is_own_window_at(&self, p: Point) -> bool {
        own_window_at(p, self.own_pid)
    }

    fn is_blocked_at(&self, p: Point) -> bool {
        let Some(own) = self.own_integrity else {
            return false;
        };
        let Some((root, pid)) = root_window_at(p) else {
            return false;
        };
        if pid == self.own_pid {
            return false;
        }
        let key = (root.0 as isize, pid);
        let mut cache = self.blocked_cache.lock();
        if let Some((window, owner, blocked)) = *cache {
            if (window, owner) == key {
                return blocked;
            }
        }
        let blocked = match process_integrity(pid) {
            Ok(level) => level > own,
            Err(Unreadable::Denied) => true,
            Err(Unreadable::Other) => false,
        };
        if blocked {
            log::debug!("window {root:?} of PID {pid} runs at a higher integrity level; clicks are skipped");
        }
        *cache = Some((key.0, key.1, blocked));
        blocked
    }

    fn take_rejected(&self) -> bool {
        self.rejected.swap(false, Ordering::Relaxed)
    }

    fn is_on_screen(&self, p: Point) -> bool {
        is_on_monitor(p)
    }

    fn double_click_time_ms(&self) -> u32 {
        // SAFETY: GetDoubleClickTime has no preconditions.
        unsafe { GetDoubleClickTime() }
    }
}

/// `WindowFromPoint` → `GetAncestor(GA_ROOT)` → owning pid. The root ancestor matters because
/// WebView2 content windows belong to another process while their top-level window is ours.
fn own_window_at(p: Point, own_pid: u32) -> bool {
    root_window_at(p).is_some_and(|(_, pid)| pid == own_pid)
}

/// The top-level window under `p` (physical pixels) and its process id.
fn root_window_at(p: Point) -> Option<(HWND, u32)> {
    let _dpi = DpiScope::per_monitor_v2();
    // SAFETY: plain value argument.
    let hwnd = unsafe { WindowFromPoint(POINT { x: p.x, y: p.y }) };
    if hwnd.is_invalid() {
        return None;
    }
    // SAFETY: `hwnd` was just returned by WindowFromPoint; a stale handle only makes the call fail.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let root = if root.is_invalid() { hwnd } else { root };
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out pointer for the duration of the call.
    unsafe { GetWindowThreadProcessId(root, Some(&mut pid)) };
    (pid != 0).then_some((root, pid))
}

/// Why a process's integrity level could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unreadable {
    /// Access denied: the process (or its token) is out of AFKit's reach, which for a window owner means a
    /// higher integrity level or another account.
    Denied,
    /// The process exited, or another error.
    Other,
}

/// The mandatory integrity level (RID: 0x1000 low, 0x2000 medium, 0x3000 high, 0x4000 system) of `pid`.
fn process_integrity(pid: u32) -> Result<u32, Unreadable> {
    // SAFETY: plain FFI call; the returned handle is owned (and closed) by `OwnedHandle`.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map(OwnedHandle::new)
        .map_err(|error| classify(&error))?;
    integrity_of(process.raw())
}

/// The integrity level (RID) of the process behind `process` (opened for `PROCESS_QUERY_LIMITED_INFORMATION`).
fn integrity_of(process: HANDLE) -> Result<u32, Unreadable> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out pointer; on success the handle is owned by `OwnedHandle` below.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.map_err(|error| classify(&error))?;
    let token = OwnedHandle::new(token);
    // TOKEN_MANDATORY_LABEL followed by the SID it points to; 64 u64s are far more than one SID needs.
    let mut buffer = [0u64; 64];
    let mut needed = 0u32;
    // SAFETY: `buffer` is writable, 8-byte aligned and its size in bytes is passed; `needed` is a valid
    // out pointer.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut needed,
        )
    }
    .map_err(|_| Unreadable::Other)?;
    // SAFETY: on success the buffer starts with a TOKEN_MANDATORY_LABEL (suitably aligned) whose SID points
    // into the same buffer, which outlives these reads; the SID is valid, so its sub-authority count and the
    // last sub-authority can be read.
    unsafe {
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let sid = label.Label.Sid;
        if sid.is_invalid() {
            return Err(Unreadable::Other);
        }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return Err(Unreadable::Other);
        }
        Ok(*GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

fn classify(error: &windows::core::Error) -> Unreadable {
    if error.code() == ERROR_ACCESS_DENIED.to_hresult() { Unreadable::Denied } else { Unreadable::Other }
}

fn buttons_swapped() -> bool {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}

/// `SendInput` button flags for a logical button. Injected button events go through the same
/// swap as hardware ones, so with swapped buttons the primary (logical left) click needs the
/// physical right flags and vice versa.
pub(crate) fn button_flags(button: MouseButton, swapped: bool, down: bool) -> MOUSE_EVENT_FLAGS {
    let physical = match (button, swapped) {
        (MouseButton::Left, false) | (MouseButton::Right, true) => MouseButton::Left,
        (MouseButton::Right, false) | (MouseButton::Left, true) => MouseButton::Right,
        (MouseButton::Middle, _) => MouseButton::Middle,
    };
    match (physical, down) {
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    }
}

/// Maps a virtual-screen pixel to `SendInput` normalised absolute coordinates
/// (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`, `0 ..= 65535` across the virtual screen).
/// Points outside `screen` are clamped to its edge.
pub(crate) fn normalize_absolute(p: Point, screen: Rect) -> (i32, i32) {
    (normalize_axis(p.x, screen.x, screen.width), normalize_axis(p.y, screen.y, screen.height))
}

/// `ceil(offset · 65535 / (size − 1))`.
///
/// Windows has been observed (and documented by various tools) to map a normalised value `n` back
/// to pixel `floor(n · size / 65536)`; the documentation instead describes a linear map of
/// `0 ..= 65535` onto the first..last pixel. This choice lands on exactly the intended pixel under
/// both readings (floor or round-to-nearest for the linear one), which the unit tests verify for
/// every pixel of several layouts.
fn normalize_axis(value: i32, origin: i32, size: i32) -> i32 {
    if size <= 1 {
        return 0;
    }
    let last = i64::from(size) - 1;
    let offset = (i64::from(value) - i64::from(origin)).clamp(0, last);
    // offset ≤ last, so the result is ≤ 65535 and fits an i32.
    ((offset * 65_535 + last - 1) / last) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `floor(n · size / 65536)`: the mapping observed in practice.
    fn denormalize_floor(n: i32, size: i32) -> i64 {
        (i64::from(n) * i64::from(size)) >> 16
    }

    /// Linear map of 0..=65535 onto 0..=size-1, truncating.
    fn denormalize_linear(n: i32, size: i32) -> i64 {
        i64::from(n) * (i64::from(size) - 1) / 65_535
    }

    /// Linear map of 0..=65535 onto 0..=size-1, rounding to nearest.
    fn denormalize_linear_rounded(n: i32, size: i32) -> i64 {
        (i64::from(n) * (i64::from(size) - 1) + 32_767) / 65_535
    }

    #[test]
    fn every_pixel_maps_back_to_itself() {
        // (origin, size): single monitors, side-by-side layouts with negative origins, odd sizes.
        let layouts = [
            (0, 1920),
            (0, 1080),
            (-1920, 3840),
            (-2560, 6400),
            (-1440, 2160 + 1440),
            (0, 7680),
            (0, 15_360),
            (37, 1023),
            (-32_000, 32_767),
            (0, 2),
            (5, 3),
        ];
        for (origin, size) in layouts {
            for value in origin..origin + size {
                let n = normalize_axis(value, origin, size);
                assert!((0..=65_535).contains(&n), "{value} in ({origin}, {size}) -> {n}");
                let expected = i64::from(value - origin);
                assert_eq!(denormalize_floor(n, size), expected, "floor model, {value} in ({origin}, {size})");
                assert_eq!(denormalize_linear(n, size), expected, "linear model, {value} in ({origin}, {size})");
                assert_eq!(
                    denormalize_linear_rounded(n, size),
                    expected,
                    "rounded linear model, {value} in ({origin}, {size})"
                );
            }
            assert_eq!(normalize_axis(origin, origin, size), 0);
            assert_eq!(normalize_axis(origin + size - 1, origin, size), 65_535);
        }
    }

    #[test]
    fn out_of_range_points_are_clamped_to_the_edges() {
        let screen = Rect { x: -1920, y: -200, width: 3840, height: 1280 };
        assert_eq!(normalize_absolute(Point::new(-5000, -5000), screen), (0, 0));
        assert_eq!(normalize_absolute(Point::new(5000, 5000), screen), (65_535, 65_535));
        assert_eq!(normalize_absolute(Point::new(i32::MIN, i32::MAX), screen), (0, 65_535));
        assert_eq!(normalize_absolute(Point::new(1919, 1079), screen), (65_535, 65_535));
        // The primary monitor's origin sits in the middle of this layout.
        let (x, y) = normalize_absolute(Point::new(0, 0), screen);
        assert_eq!(denormalize_floor(x, 3840) - 1920, 0);
        assert_eq!(denormalize_floor(y, 1280) - 200, 0);
    }

    #[test]
    fn degenerate_screens_do_not_divide_by_zero() {
        for size in [-5, 0, 1] {
            let screen = Rect { x: 10, y: 10, width: size, height: size };
            assert_eq!(normalize_absolute(Point::new(10, 10), screen), (0, 0));
            assert_eq!(normalize_absolute(Point::new(-99, 99), screen), (0, 0));
        }
    }

    #[test]
    fn button_flags_follow_the_logical_button() {
        use MouseButton::*;
        assert_eq!(button_flags(Left, false, true), MOUSEEVENTF_LEFTDOWN);
        assert_eq!(button_flags(Left, false, false), MOUSEEVENTF_LEFTUP);
        assert_eq!(button_flags(Right, false, true), MOUSEEVENTF_RIGHTDOWN);
        assert_eq!(button_flags(Right, false, false), MOUSEEVENTF_RIGHTUP);
        assert_eq!(button_flags(Middle, false, true), MOUSEEVENTF_MIDDLEDOWN);
        assert_eq!(button_flags(Middle, false, false), MOUSEEVENTF_MIDDLEUP);
        // Swapped buttons: the primary click needs the physical right flags and vice versa.
        assert_eq!(button_flags(Left, true, true), MOUSEEVENTF_RIGHTDOWN);
        assert_eq!(button_flags(Left, true, false), MOUSEEVENTF_RIGHTUP);
        assert_eq!(button_flags(Right, true, true), MOUSEEVENTF_LEFTDOWN);
        assert_eq!(button_flags(Right, true, false), MOUSEEVENTF_LEFTUP);
        assert_eq!(button_flags(Middle, true, true), MOUSEEVENTF_MIDDLEDOWN);
    }

    #[test]
    fn read_only_queries_are_sane() {
        let backend = SendInputBackend::new(std::process::id());
        let dct = backend.double_click_time_ms();
        assert!((1..=5_000).contains(&dct), "double-click time {dct}");
        let cursor = backend.cursor_pos();
        assert!(backend.is_on_screen(cursor));
        let screen = virtual_screen();
        assert!(!backend.is_on_screen(Point::new(screen.x - 1_000, screen.y - 1_000)));
        // Nothing (and certainly nothing of ours) exists far outside every monitor.
        assert!(!backend.is_own_window_at(Point::new(screen.x - 1_000, screen.y - 1_000)));
        assert!(!backend.is_blocked_at(Point::new(screen.x - 1_000, screen.y - 1_000)));
        assert!(!backend.take_rejected());
    }

    #[test]
    fn integrity_levels_are_read() {
        // SAFETY: pseudo handle of the current process.
        let own = integrity_of(unsafe { GetCurrentProcess() }).expect("own integrity level");
        // Low (0x1000) up to System (0x4000); a test runs at medium or high.
        assert!((0x1000..=0x4000).contains(&own), "{own:#x}");
        assert_eq!(process_integrity(std::process::id()), Ok(own));
        // PIDs are multiples of 4 well below this value.
        assert_eq!(process_integrity(u32::MAX - 3), Err(Unreadable::Other));
        let backend = SendInputBackend::new(std::process::id());
        assert_eq!(backend.own_integrity, Some(own));
    }

    /// Creates a real (tiny, topmost, never activated) window of this process and checks the
    /// WindowFromPoint → GA_ROOT → pid chain, including a child window. No input is sent.
    #[test]
    fn own_window_detection_uses_the_root_window_pid() {
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SW_SHOWNOACTIVATE, ShowWindow,
            UnregisterClassW, WNDCLASSEXW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            WS_VISIBLE,
        };
        use windows::core::{PCWSTR, w};

        unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            // SAFETY: forwards the unchanged arguments of a window procedure call.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        let class_name = w!("AfkitClickerOwnWindowTest");
        // SAFETY: GetModuleHandleW(NULL) returns the handle of the test executable.
        let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }.unwrap();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        // SAFETY: `class` is fully initialised and its strings are static.
        let atom = unsafe { RegisterClassExW(&class) };
        assert_ne!(atom, 0, "RegisterClassExW failed");

        let origin = Point::new(120, 120); // on the primary monitor, which always contains (0, 0)
        // SAFETY: valid class and instance; the window is destroyed below.
        let popup = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("afkit test"),
                WS_POPUP,
                origin.x,
                origin.y,
                24,
                24,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .unwrap();
        // SAFETY: `popup` is a valid window of this thread.
        unsafe {
            let _ = ShowWindow(popup, SW_SHOWNOACTIVATE);
        }
        let center = Point::new(origin.x + 12, origin.y + 12);
        let backend = SendInputBackend::new(std::process::id());
        let other = SendInputBackend::new(std::process::id().wrapping_add(1));

        // SAFETY: plain value argument.
        let hit = unsafe { WindowFromPoint(POINT { x: center.x, y: center.y }) };
        if hit == popup {
            assert!(backend.is_own_window_at(center));
            assert!(!other.is_own_window_at(center));
            assert!(!SendInputBackend::new(0).is_own_window_at(center));

            // A child window (like the WebView2 host) must resolve to the same root.
            // SAFETY: valid parent and class; destroyed together with the parent.
            let child = unsafe {
                CreateWindowExW(
                    Default::default(),
                    class_name,
                    w!("child"),
                    WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    24,
                    24,
                    Some(popup),
                    None,
                    Some(instance.into()),
                    None,
                )
            }
            .unwrap();
            // SAFETY: plain value argument.
            let hit_child = unsafe { WindowFromPoint(POINT { x: center.x, y: center.y }) };
            assert_eq!(hit_child, child);
            assert!(backend.is_own_window_at(center));
            assert!(!other.is_own_window_at(center));
        } else {
            eprintln!("skipping own-window assertions: another topmost window covers the test point");
        }

        // SAFETY: the window and class were created above by this thread.
        unsafe {
            DestroyWindow(popup).unwrap();
            UnregisterClassW(class_name, Some(instance.into())).unwrap();
        }
    }
}
