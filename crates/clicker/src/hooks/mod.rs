//! Low-level mouse and keyboard hooks on one dedicated thread (`afkit-hooks`) with its own
//! message loop.
//!
//! - `WH_MOUSE_LL` is installed only while a mouse watcher or a click capture needs it, and
//!   `WH_KEYBOARD_LL` only while a keyboard watcher or a capture (Esc) needs it. Otherwise no hook
//!   exists at all.
//! - Hook callbacks only record and signal: they never block, never call into the UI and catch
//!   panics, because Windows silently removes low-level hooks that answer slowly.
//! - While the keyboard hook is installed it is put back on top of the hook chain 300 ms after
//!   every foreground change and every 5 s. Low-level hooks are called newest first, and some
//!   programs (the Remote Desktop client, mstsc.exe) install their own keyboard hook when their
//!   window is activated and do not pass the keys on, so without this AFKit would not see typing
//!   in their windows.
//! - Injected events (`LLMHF_INJECTED`, or AFKit's own input signature) never count as user
//!   movement and are never captured, so AFKit's own clicks and cursor moves cannot trigger
//!   anything.

mod machine;

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender};
use parking_lot::{Condvar, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentThreadId, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetMessageW, HC_ACTION, HHOOK, HOOKPROC,
    KBDLLHOOKSTRUCT, KillTimer, WINEVENT_OUTOFCONTEXT,
    LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG, MSLLHOOKSTRUCT,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOWS_HOOK_ID, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
    WM_TIMER, WM_USER, WM_XBUTTONDOWN, WM_XBUTTONUP,
};
use windows::core::PCWSTR;

pub(crate) use machine::{CaptureMachine, CaptureSignal, HookButton, HookEvent, Verdict};

use crate::backend::INPUT_SIGNATURE;
use crate::error::ClickerError;
use crate::screen::{cursor_position, pack_point, unpack_point, virtual_screen};
use crate::types::Point;
use crate::win::{disable_power_throttling_for_current_thread, set_current_thread_priority};

/// Thread message: re-read the shared state and install or remove hooks accordingly.
const WM_AFKIT_SYNC: u32 = WM_APP + 0x41;
/// Thread message: leave the message loop.
const WM_AFKIT_QUIT: u32 = WM_APP + 0x42;
/// Thread message: the foreground window changed (posted by the WinEvent callback).
const WM_AFKIT_FOREGROUND: u32 = WM_APP + 0x43;
/// Delay after a foreground change before the keyboard hook is put back on top of the hook chain,
/// so it lands after a hook the newly active program installs on activation (mstsc.exe does).
const KEYBOARD_REFRESH_DELAY_MS: u32 = 300;
/// Period of the same refresh while the keyboard hook is installed, for hooks other programs
/// install without a foreground change.
const KEYBOARD_REFRESH_PERIOD_MS: u32 = 5_000;
/// How long callers wait for the hook thread to apply a change.
const SYNC_TIMEOUT: Duration = Duration::from_secs(2);
/// Period of the housekeeping timer that expires pending swallows.
const HOUSEKEEPING_PERIOD_MS: u32 = 500;
/// Minimum spacing of loupe position callbacks during a capture (~60 Hz).
const MOVE_STREAM_INTERVAL: Duration = Duration::from_millis(16);
/// How often a waiting capture checks that the hook thread is still alive.
const CAPTURE_POLL: Duration = Duration::from_millis(250);

thread_local! {
    /// The service state for hook procedures running on this (hook) thread.
    static HOOK_SHARED: RefCell<Option<Arc<HookShared>>> = const { RefCell::new(None) };
}

type InputCallback = Arc<dyn Fn(UserInput) + Send + Sync>;

/// Which kind of physical input a [`HookService::watch_user_input`] watcher saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UserInput {
    /// The mouse moved.
    Mouse,
    /// A key went down (modifier keys alone, Fn/OEM code 0xFF and ignored keys excluded).
    Keyboard,
}

#[derive(Clone)]
struct Watcher {
    id: u64,
    mouse: bool,
    keyboard: bool,
    on_input: InputCallback,
}

/// Keys whose presses are never typing: Shift, Ctrl, Alt and Win (generic, left and right), which are
/// held alone or as part of an AFKit hotkey, and 0xFF, which some laptops send for Fn and OEM keys.
const NOT_TYPING_KEYS: [u32; 12] = [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xFF];

struct CaptureSession {
    id: u64,
    tx: Sender<CaptureSignal>,
}

/// Event-processing state, used by the hook procedures.
#[derive(Default)]
struct HookCore {
    machine: CaptureMachine,
    session_id: u64,
    session_tx: Option<Sender<CaptureSignal>>,
}

/// What the hook thread has applied so far.
#[derive(Debug, Clone, Default)]
struct SyncState {
    requested: u64,
    completed: u64,
    mouse: bool,
    keyboard: bool,
    error: Option<String>,
}

/// Which hooks the current state needs.
struct Needs {
    mouse: bool,
    keyboard: bool,
    housekeeping: bool,
}

/// State shared between the public service, the hook thread and the guards.
pub(crate) struct HookShared {
    /// Test mode: no thread and no hooks; events are fed by tests.
    inert: bool,
    thread_id: AtomicU32,
    alive: AtomicBool,
    next_id: AtomicU64,
    /// Snapshot list so the hook procedure never holds the lock while calling out.
    watchers: Mutex<Arc<Vec<Watcher>>>,
    /// Virtual-key codes whose presses never count as typing (AFKit's own hotkeys).
    ignored_keys: Mutex<Arc<Vec<u32>>>,
    /// The capture requested by `capture_click` (desired state).
    capture: Mutex<Option<CaptureSession>>,
    core: Mutex<HookCore>,
    sync: Mutex<SyncState>,
    sync_cv: Condvar,
    /// Latest physical cursor position seen during a capture, packed.
    latest_move: AtomicU64,
    /// A `Moved` signal is queued and not yet consumed (coalesces 1000 Hz mice).
    move_pending: AtomicBool,
    /// Test knob: the inert service reports that hooks could not be installed.
    #[cfg(test)]
    fail_installs: AtomicBool,
}

impl HookShared {
    fn new(inert: bool) -> Self {
        Self {
            #[cfg(test)]
            fail_installs: AtomicBool::new(false),
            inert,
            thread_id: AtomicU32::new(0),
            alive: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            watchers: Mutex::new(Arc::new(Vec::new())),
            ignored_keys: Mutex::new(Arc::new(Vec::new())),
            capture: Mutex::new(None),
            core: Mutex::new(HookCore::default()),
            sync: Mutex::new(SyncState::default()),
            sync_cv: Condvar::new(),
            latest_move: AtomicU64::new(0),
            move_pending: AtomicBool::new(false),
        }
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn add_watcher(&self, watcher: Watcher) {
        let mut list = self.watchers.lock();
        let mut next: Vec<Watcher> = list.iter().cloned().collect();
        next.push(watcher);
        *list = Arc::new(next);
    }

    fn remove_watcher(&self, id: u64) {
        let mut list = self.watchers.lock();
        let next: Vec<Watcher> = list.iter().filter(|w| w.id != id).cloned().collect();
        *list = Arc::new(next);
    }

    /// Calls every watcher interested in `kind`.
    fn notify_watchers(&self, kind: UserInput) {
        let watchers = Arc::clone(&self.watchers.lock());
        for watcher in watchers.iter() {
            let wanted = match kind {
                UserInput::Mouse => watcher.mouse,
                UserInput::Keyboard => watcher.keyboard,
            };
            // A panicking callback must neither unwind into Windows nor starve the others.
            if wanted && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (watcher.on_input)(kind))).is_err() {
                log::error!("a user-input watcher panicked");
            }
        }
    }

    /// Whether a key press counts as typing: not a modifier alone and not one of AFKit's hotkeys.
    fn counts_as_typing(&self, vk: u32) -> bool {
        !NOT_TYPING_KEYS.contains(&vk) && !self.ignored_keys.lock().contains(&vk)
    }

    /// Asks the hook thread to apply the current desired state. Returns the request number to
    /// pass to [`wait_sync`](Self::wait_sync).
    fn request_sync(&self) -> u64 {
        let seq = {
            let mut sync = self.sync.lock();
            sync.requested += 1;
            sync.requested
        };
        if self.inert {
            let needs = self.refresh_core();
            #[cfg(test)]
            if self.fail_installs.load(Ordering::SeqCst) && (needs.mouse || needs.keyboard) {
                self.complete_sync(seq, false, false, Some("simulated hook failure".into()));
                return seq;
            }
            self.complete_sync(seq, needs.mouse, needs.keyboard, None);
        } else {
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 && self.alive.load(Ordering::SeqCst) {
                // SAFETY: plain value arguments; posting to a thread that exited only fails.
                if let Err(err) = unsafe { PostThreadMessageW(tid, WM_AFKIT_SYNC, WPARAM(0), LPARAM(0)) } {
                    log::warn!("cannot reach the hook thread: {err}");
                }
            }
        }
        seq
    }

    /// Waits until request `seq` was applied; `None` when the hook thread does not answer.
    fn wait_sync(&self, seq: u64, timeout: Duration) -> Option<SyncState> {
        let deadline = Instant::now() + timeout;
        let mut sync = self.sync.lock();
        while sync.completed < seq {
            if !self.inert && !self.alive.load(Ordering::SeqCst) {
                return None;
            }
            if self.sync_cv.wait_until(&mut sync, deadline).timed_out() {
                return (sync.completed >= seq).then(|| sync.clone());
            }
        }
        Some(sync.clone())
    }

    fn complete_sync(&self, seq: u64, mouse: bool, keyboard: bool, error: Option<String>) {
        let mut sync = self.sync.lock();
        sync.completed = sync.completed.max(seq);
        sync.mouse = mouse;
        sync.keyboard = keyboard;
        sync.error = error;
        self.sync_cv.notify_all();
    }

    /// Brings the event-processing state in line with the requested capture and reports which
    /// hooks are needed.
    fn refresh_core(&self) -> Needs {
        let desired = self.capture.lock().as_ref().map(|s| (s.id, s.tx.clone()));
        let (mouse_watchers, keyboard_watchers) = {
            let watchers = self.watchers.lock();
            (watchers.iter().any(|w| w.mouse), watchers.iter().any(|w| w.keyboard))
        };
        let mut core = self.core.lock();
        match desired {
            Some((id, tx)) => {
                if core.session_id != id {
                    core.session_id = id;
                    core.session_tx = Some(tx);
                    core.machine.begin();
                }
            }
            None => {
                if core.session_id != 0 {
                    core.session_id = 0;
                    core.session_tx = None;
                    core.machine.end();
                }
            }
        }
        core.machine.expire(Instant::now());
        Needs {
            mouse: mouse_watchers || core.machine.needs_mouse_hook(),
            keyboard: keyboard_watchers || core.machine.needs_keyboard_hook(),
            housekeeping: core.machine.next_deadline().is_some(),
        }
    }

    /// Processes one hook event. Runs inside the hook procedure: must stay fast and never block
    /// (the core lock is only tried; on the live hook thread nothing else ever holds it).
    pub(crate) fn handle_event(&self, event: HookEvent) -> Verdict {
        match event {
            HookEvent::MouseMove { injected: false, .. } => self.notify_watchers(UserInput::Mouse),
            HookEvent::Key { vk, down: true, injected: false } if self.counts_as_typing(vk) => {
                self.notify_watchers(UserInput::Keyboard);
            }
            _ => {}
        }
        let now = Instant::now();
        let mut outcome = None;
        if let Some(mut core) = self.core.try_lock() {
            let needs_before = (core.machine.needs_mouse_hook(), core.machine.needs_keyboard_hook());
            let (verdict, signal) = core.machine.handle(event, now);
            let needs_after = (core.machine.needs_mouse_hook(), core.machine.needs_keyboard_hook());
            let tx = signal.and(core.session_tx.clone());
            outcome = Some((verdict, signal.zip(tx), needs_before != needs_after));
        }
        let Some((verdict, signal, hooks_changed)) = outcome else {
            return Verdict::Pass;
        };
        if let Some((signal, tx)) = signal {
            match signal {
                CaptureSignal::Moved(pt) => {
                    self.latest_move.store(pack_point(pt), Ordering::SeqCst);
                    if !self.move_pending.swap(true, Ordering::SeqCst) {
                        let _ = tx.send(signal);
                    }
                }
                CaptureSignal::Clicked(_) | CaptureSignal::Cancelled => {
                    let _ = tx.send(signal);
                }
            }
        }
        if hooks_changed {
            // Uninstalling from inside the hook procedure is not allowed: let the loop do it.
            self.request_sync();
        }
        verdict
    }
}

/// Low-level hooks on one dedicated thread with its own message loop; installed only while needed.
///
/// Dropping the service stops the thread and removes every hook.
pub struct HookService {
    shared: Arc<HookShared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for HookService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookService")
            .field("thread_id", &self.shared.thread_id.load(Ordering::Relaxed))
            .field("alive", &self.shared.alive.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl HookService {
    /// Starts the `afkit-hooks` thread. No hook is installed until a watcher or a capture needs
    /// one. If the thread cannot be started, watchers report inactive and captures fail with
    /// [`ClickerError::Hook`].
    pub fn new() -> Arc<Self> {
        let shared = Arc::new(HookShared::new(false));
        let (ready_tx, ready_rx) = crossbeam_channel::bounded(1);
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("afkit-hooks".into())
            .spawn(move || hook_thread(thread_shared, ready_tx));
        let thread = match thread {
            Ok(handle) => {
                if ready_rx.recv_timeout(Duration::from_secs(5)).is_err() {
                    log::error!("the hook thread did not start in time");
                }
                Some(handle)
            }
            Err(err) => {
                log::error!("cannot start the hook thread: {err}");
                None
            }
        };
        Arc::new(Self { shared, thread: Mutex::new(thread) })
    }

    /// A service without thread or hooks whose events are fed by tests.
    #[cfg(test)]
    pub(crate) fn inert() -> Arc<Self> {
        Arc::new(Self { shared: Arc::new(HookShared::new(true)), thread: Mutex::new(None) })
    }

    /// Feeds an event as if a hook had seen it (inert test services only).
    #[cfg(test)]
    pub(crate) fn feed(&self, event: HookEvent) -> Verdict {
        assert!(self.shared.inert, "feeding events into a live hook service");
        self.shared.handle_event(event)
    }

    /// Number of registered user-move watchers.
    #[cfg(test)]
    pub(crate) fn watcher_count(&self) -> usize {
        self.shared.watchers.lock().len()
    }

    /// Makes the inert service report that hooks cannot be installed.
    #[cfg(test)]
    pub(crate) fn simulate_install_failure(&self, fail: bool) {
        self.shared.fail_installs.store(fail, Ordering::SeqCst);
    }

    /// Calls `on_move` for physical (non-injected) mouse movement until the guard is dropped.
    ///
    /// Installs the mouse hook if needed and waits (briefly) until it is in place; check
    /// [`WatchGuard::is_active`] to learn whether that worked. `on_move` runs on the hook thread
    /// for every movement event, up to the mouse's report rate: it must only record and signal.
    pub fn watch_user_moves(&self, on_move: impl Fn() + Send + Sync + 'static) -> WatchGuard {
        self.watch_user_input(true, false, move |_| on_move())
    }

    /// Calls `on_input` for physical mouse movement (when `mouse`) and physical key presses (when
    /// `keyboard`) until the guard is dropped.
    ///
    /// Injected input never counts. A key counts on its key-down (auto-repeat included) unless it
    /// is a modifier (Shift, Ctrl, Alt, Win) or one of the [ignored keys](Self::set_ignored_keys).
    /// Installs the hooks it needs and waits (briefly) until they are in place; check
    /// [`WatchGuard::is_active`] to learn whether that worked. `on_input` runs on the hook thread
    /// for every event, up to the mouse's report rate: it must only record and signal.
    pub fn watch_user_input(
        &self,
        mouse: bool,
        keyboard: bool,
        on_input: impl Fn(UserInput) + Send + Sync + 'static,
    ) -> WatchGuard {
        let id = self.shared.next_id();
        self.shared.add_watcher(Watcher { id, mouse, keyboard, on_input: Arc::new(on_input) });
        let seq = self.shared.request_sync();
        let active = match self.shared.wait_sync(seq, SYNC_TIMEOUT) {
            Some(state) if (state.mouse || !mouse) && (state.keyboard || !keyboard) => true,
            Some(state) => {
                log::error!("input hooks not installed: {}", state.error.as_deref().unwrap_or("unknown error"));
                false
            }
            None => {
                log::error!("input hooks not installed: the hook thread is not running");
                false
            }
        };
        if !active {
            self.shared.remove_watcher(id);
            self.shared.request_sync();
        }
        WatchGuard { shared: Arc::clone(&self.shared), id, active }
    }

    /// Blocks until the next physical left click (swallowed, down and up) → `Some(point)`, or
    /// a physical right click / Esc (swallowed) or [`cancel_capture`](Self::cancel_capture) → `None`.
    ///
    /// `on_move` streams physical cursor positions for the loupe on the calling thread: once
    /// immediately, then on movement at most every 16 ms (the latest position wins).
    /// Fails with [`ClickerError::CaptureBusy`] while another capture runs and with
    /// [`ClickerError::Hook`] when the hooks cannot be installed.
    pub fn capture_click(
        &self,
        on_move: Option<Box<dyn Fn(Point) + Send + Sync>>,
    ) -> Result<Option<Point>, ClickerError> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let id = self.shared.next_id();
        {
            let mut capture = self.shared.capture.lock();
            if capture.is_some() {
                return Err(ClickerError::CaptureBusy);
            }
            *capture = Some(CaptureSession { id, tx });
        }
        let _session = SessionGuard { shared: &self.shared, id };
        self.shared.move_pending.store(false, Ordering::SeqCst);

        let seq = self.shared.request_sync();
        match self.shared.wait_sync(seq, SYNC_TIMEOUT) {
            Some(state) if state.mouse && state.keyboard => {}
            Some(state) => {
                return Err(ClickerError::Hook(state.error.unwrap_or_else(|| "hooks were not installed".into())));
            }
            None => return Err(ClickerError::Hook("the hook thread is not running".into())),
        }

        let mut stream = MoveStream::new(on_move);
        stream.push(cursor_position());
        stream.flush(Instant::now());
        loop {
            let now = Instant::now();
            let timeout = stream.next_flush().map_or(CAPTURE_POLL, |at| at.saturating_duration_since(now));
            match rx.recv_timeout(timeout) {
                Ok(CaptureSignal::Moved(_)) => {
                    self.shared.move_pending.store(false, Ordering::SeqCst);
                    stream.push(unpack_point(self.shared.latest_move.load(Ordering::SeqCst)));
                }
                Ok(CaptureSignal::Clicked(point)) => return Ok(Some(point)),
                Ok(CaptureSignal::Cancelled) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {
                    if !self.shared.inert && !self.shared.alive.load(Ordering::SeqCst) {
                        return Err(ClickerError::Hook("the hook thread stopped".into()));
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
            stream.flush(Instant::now());
        }
    }

    /// Makes a running [`capture_click`](Self::capture_click) return `None`. No-op otherwise.
    pub fn cancel_capture(&self) {
        if let Some(session) = self.shared.capture.lock().as_ref() {
            let _ = session.tx.send(CaptureSignal::Cancelled);
        }
    }

    /// Whether a capture is in progress.
    pub fn is_capturing(&self) -> bool {
        self.shared.capture.lock().is_some()
    }

    /// Replaces the virtual-key codes whose presses never count as typing for
    /// [`watch_user_input`](Self::watch_user_input). The app passes the main keys of its global
    /// hotkeys, so pressing F6 or F8 does not pause a run that pauses on typing.
    pub fn set_ignored_keys(&self, vks: &[u32]) {
        let mut keys = vks.to_vec();
        keys.sort_unstable();
        keys.dedup();
        *self.shared.ignored_keys.lock() = Arc::new(keys);
    }
}

impl Drop for HookService {
    fn drop(&mut self) {
        let tid = self.shared.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            // SAFETY: plain value arguments; posting to an exited thread only fails.
            let _ = unsafe { PostThreadMessageW(tid, WM_AFKIT_QUIT, WPARAM(0), LPARAM(0)) };
        }
        let handle = self.thread.lock().take();
        if let Some(handle) = handle {
            // Never join ourselves (the service dropped from one of its own callbacks).
            if handle.thread().id() != thread::current().id() && handle.join().is_err() {
                log::error!("the hook thread panicked");
            }
        }
    }
}

/// Keeps a [`HookService::watch_user_input`] (or [`HookService::watch_user_moves`]) watcher
/// registered; dropping it unregisters the watcher (and removes hooks nothing else needs).
pub struct WatchGuard {
    shared: Arc<HookShared>,
    id: u64,
    active: bool,
}

impl WatchGuard {
    /// Whether the watcher is registered and the hooks it needs are installed. An inactive guard never
    /// calls its callback.
    pub fn is_active(&self) -> bool {
        self.active
    }
}

impl std::fmt::Debug for WatchGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchGuard").field("id", &self.id).field("active", &self.active).finish()
    }
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        if self.active {
            self.shared.remove_watcher(self.id);
            self.shared.request_sync();
        }
    }
}

/// Clears the capture request when `capture_click` returns, however it returns.
struct SessionGuard<'a> {
    shared: &'a HookShared,
    id: u64,
}

impl Drop for SessionGuard<'_> {
    fn drop(&mut self) {
        {
            let mut capture = self.shared.capture.lock();
            if capture.as_ref().is_some_and(|s| s.id == self.id) {
                *capture = None;
            }
        }
        self.shared.request_sync();
    }
}

/// Throttled delivery of cursor positions to the loupe callback.
struct MoveStream {
    on_move: Option<Box<dyn Fn(Point) + Send + Sync>>,
    pending: Option<Point>,
    last: Option<(Instant, Point)>,
}

impl MoveStream {
    fn new(on_move: Option<Box<dyn Fn(Point) + Send + Sync>>) -> Self {
        Self { on_move, pending: None, last: None }
    }

    fn push(&mut self, p: Point) {
        if self.on_move.is_some() {
            self.pending = Some(p);
        }
    }

    /// When the pending position may be delivered.
    fn next_flush(&self) -> Option<Instant> {
        self.pending?;
        Some(self.last.map_or_else(Instant::now, |(at, _)| at + MOVE_STREAM_INTERVAL))
    }

    fn flush(&mut self, now: Instant) {
        let (Some(p), Some(on_move)) = (self.pending, self.on_move.as_ref()) else {
            return;
        };
        if self.last.is_some_and(|(at, _)| now < at + MOVE_STREAM_INTERVAL) {
            return;
        }
        self.pending = None;
        let p = virtual_screen().clamp(p);
        if self.last.is_none_or(|(_, previous)| previous != p) {
            on_move(p);
            self.last = Some((now, p));
        }
    }
}

/// Hook handles owned by the hook thread.
#[derive(Default)]
struct InstalledHooks {
    mouse: Option<HHOOK>,
    keyboard: Option<HHOOK>,
    /// Housekeeping timer (pending swallows of a capture).
    timer: usize,
    /// Keeps the keyboard hook on top while it is installed (see the module docs).
    on_top: KeyboardOnTop,
}

/// What keeps the keyboard hook on top of the hook chain: a foreground WinEvent hook and two timers.
#[derive(Default)]
struct KeyboardOnTop {
    active: bool,
    foreground: Option<HWINEVENTHOOK>,
    /// One-shot refresh shortly after a foreground change; 0 when not pending.
    soon: usize,
    periodic: usize,
}

impl InstalledHooks {
    /// Applies the desired state: installs or removes hooks and the housekeeping timer.
    fn sync(&mut self, shared: &HookShared) {
        let target = shared.sync.lock().requested;
        let needs = shared.refresh_core();
        let mut errors = Vec::new();
        if let Err(err) = toggle_hook(&mut self.mouse, needs.mouse, WH_MOUSE_LL, Some(mouse_proc)) {
            errors.push(format!("WH_MOUSE_LL: {err}"));
        }
        if let Err(err) = toggle_hook(&mut self.keyboard, needs.keyboard, WH_KEYBOARD_LL, Some(keyboard_proc)) {
            errors.push(format!("WH_KEYBOARD_LL: {err}"));
        }
        self.keep_keyboard_on_top(self.keyboard.is_some());
        if needs.housekeeping && self.timer == 0 {
            // SAFETY: a thread timer (no window, no callback): WM_TIMER is posted to this thread.
            self.timer = unsafe { SetTimer(None, 0, HOUSEKEEPING_PERIOD_MS, None) };
        } else if !needs.housekeeping && self.timer != 0 {
            // SAFETY: the timer was created by SetTimer on this thread.
            let _ = unsafe { KillTimer(None, self.timer) };
            self.timer = 0;
        }
        for error in &errors {
            log::error!("cannot install hook: {error}");
        }
        let error = (!errors.is_empty()).then(|| errors.join("; "));
        shared.complete_sync(target, self.mouse.is_some(), self.keyboard.is_some(), error);
    }

    /// Starts or stops keeping the keyboard hook on top of the hook chain.
    fn keep_keyboard_on_top(&mut self, wanted: bool) {
        let state = &mut self.on_top;
        if wanted == state.active {
            return;
        }
        state.active = wanted;
        if wanted {
            // SAFETY: an out-of-context WinEvent hook: `foreground_proc` runs on this thread while it
            // waits in GetMessageW; it is removed before the thread exits.
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(foreground_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if hook.is_invalid() {
                log::warn!("cannot watch foreground changes; the keyboard hook is refreshed by its timer only");
            } else {
                state.foreground = Some(hook);
            }
            // SAFETY: a thread timer (no window, no callback): WM_TIMER is posted to this thread.
            state.periodic = unsafe { SetTimer(None, 0, KEYBOARD_REFRESH_PERIOD_MS, None) };
        } else {
            if let Some(hook) = state.foreground.take() {
                // SAFETY: the WinEvent hook was installed by this thread and is removed exactly once.
                let _ = unsafe { UnhookWinEvent(hook) };
            }
            for timer in [std::mem::take(&mut state.soon), std::mem::take(&mut state.periodic)] {
                if timer != 0 {
                    // SAFETY: the timer was created by SetTimer on this thread.
                    let _ = unsafe { KillTimer(None, timer) };
                }
            }
        }
    }

    /// The foreground window changed: put the keyboard hook back on top a little later.
    fn on_foreground(&mut self) {
        if !self.on_top.active {
            return;
        }
        if self.on_top.soon != 0 {
            // SAFETY: the timer was created by SetTimer on this thread.
            let _ = unsafe { KillTimer(None, self.on_top.soon) };
        }
        // SAFETY: a thread timer (no window, no callback): WM_TIMER is posted to this thread.
        self.on_top.soon = unsafe { SetTimer(None, 0, KEYBOARD_REFRESH_DELAY_MS, None) };
    }

    /// Handles WM_TIMER for timer `id`.
    fn on_timer(&mut self, shared: &HookShared, id: usize) {
        if id != 0 && id == self.on_top.soon {
            // SAFETY: the timer was created by SetTimer on this thread.
            let _ = unsafe { KillTimer(None, id) };
            self.on_top.soon = 0;
            self.refresh_keyboard();
        } else if id != 0 && id == self.on_top.periodic {
            self.refresh_keyboard();
        } else {
            self.sync(shared);
        }
    }

    /// Re-installs the keyboard hook so it is the newest one again. The new hook goes in before the
    /// old one is removed, so no key press can slip through in between (one may be seen twice, which
    /// only records the same activity twice).
    fn refresh_keyboard(&mut self) {
        let Some(old) = self.keyboard else {
            return;
        };
        match install_hook(WH_KEYBOARD_LL, Some(keyboard_proc)) {
            Ok(new) => {
                self.keyboard = Some(new);
                // SAFETY: the old hook was installed by this thread and is removed exactly once.
                if let Err(err) = unsafe { UnhookWindowsHookEx(old) } {
                    log::warn!("UnhookWindowsHookEx failed: {err}");
                }
                log::trace!("keyboard hook re-installed on top");
            }
            Err(err) => log::warn!("cannot re-install the keyboard hook: {err}"),
        }
    }

    fn remove_all(&mut self) {
        self.keep_keyboard_on_top(false);
        let _ = toggle_hook(&mut self.mouse, false, WH_MOUSE_LL, None);
        let _ = toggle_hook(&mut self.keyboard, false, WH_KEYBOARD_LL, None);
        if self.timer != 0 {
            // SAFETY: the timer was created by SetTimer on this thread.
            let _ = unsafe { KillTimer(None, self.timer) };
            self.timer = 0;
        }
    }
}

/// Installs a global low-level hook with a procedure in this module.
fn install_hook(kind: WINDOWS_HOOK_ID, proc_: HOOKPROC) -> windows::core::Result<HHOOK> {
    // SAFETY: GetModuleHandleW(NULL) returns the module of the running executable.
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }?;
    // SAFETY: global low-level hook with a procedure in this module; it is removed before the
    // thread that installed it exits.
    unsafe { SetWindowsHookExW(kind, proc_, Some(module.into()), 0) }
}

fn toggle_hook(slot: &mut Option<HHOOK>, wanted: bool, kind: WINDOWS_HOOK_ID, proc_: HOOKPROC) -> windows::core::Result<()> {
    match (wanted, *slot) {
        (true, None) => {
            let hook = install_hook(kind, proc_)?;
            *slot = Some(hook);
            log::debug!("installed low-level hook {}", kind.0);
        }
        (false, Some(hook)) => {
            *slot = None;
            // SAFETY: the hook was installed by this thread and is removed exactly once.
            if let Err(err) = unsafe { UnhookWindowsHookEx(hook) } {
                // Windows may already have removed a hook that timed out.
                log::warn!("UnhookWindowsHookEx failed: {err}");
            }
            log::debug!("removed low-level hook {}", kind.0);
        }
        _ => {}
    }
    Ok(())
}

fn hook_thread(shared: Arc<HookShared>, ready: Sender<()>) {
    set_current_thread_priority(THREAD_PRIORITY_HIGHEST);
    disable_power_throttling_for_current_thread();
    let mut msg = MSG::default();
    // Create the message queue before anybody posts to this thread.
    // SAFETY: `msg` is a valid out pointer; PM_NOREMOVE leaves the (empty) queue untouched.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
    // SAFETY: no preconditions.
    let tid = unsafe { GetCurrentThreadId() };
    HOOK_SHARED.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&shared)));
    shared.thread_id.store(tid, Ordering::SeqCst);
    shared.alive.store(true, Ordering::SeqCst);
    let _ = ready.send(());

    let mut hooks = InstalledHooks::default();
    loop {
        // SAFETY: `msg` is a valid out pointer for the duration of the call.
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 == 0 || result.0 == -1 {
            break; // WM_QUIT or an invalid call
        }
        if msg.hwnd.is_invalid() {
            match msg.message {
                WM_AFKIT_SYNC => hooks.sync(&shared),
                WM_TIMER => hooks.on_timer(&shared, msg.wParam.0),
                WM_AFKIT_FOREGROUND => hooks.on_foreground(),
                WM_AFKIT_QUIT => break,
                _ => {}
            }
        } else {
            // SAFETY: standard dispatch of a message retrieved by GetMessageW.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    hooks.remove_all();
    shared.alive.store(false, Ordering::SeqCst);
    shared.thread_id.store(0, Ordering::SeqCst);
    let _ = HOOK_SHARED.try_with(|cell| cell.borrow_mut().take());
    // Release everybody still waiting for this thread.
    let requested = shared.sync.lock().requested;
    shared.complete_sync(requested, false, false, Some("the hook thread stopped".into()));
    log::debug!("hook thread stopped");
}

/// WinEvent callback for foreground changes (runs on the hook thread): only posts a note to the loop.
unsafe extern "system" fn foreground_proc(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // SAFETY: plain value arguments; the message goes to this very thread's queue.
    let _ = unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_AFKIT_FOREGROUND, WPARAM(0), LPARAM(0)) };
}

/// Runs `handle_event` for the service owning this thread; never panics, never blocks.
fn dispatch(event: HookEvent) -> Verdict {
    std::panic::catch_unwind(|| {
        HOOK_SHARED
            .try_with(|cell| match cell.try_borrow() {
                Ok(shared) => shared.as_ref().map_or(Verdict::Pass, |s| s.handle_event(event)),
                Err(_) => Verdict::Pass,
            })
            .unwrap_or(Verdict::Pass)
    })
    .unwrap_or(Verdict::Pass)
}

fn mouse_event(message: u32, info: &MSLLHOOKSTRUCT) -> HookEvent {
    let injected =
        info.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 || info.dwExtraInfo == INPUT_SIGNATURE;
    let pt = Point::new(info.pt.x, info.pt.y);
    let button = |button, down| HookEvent::MouseButton { button, down, pt, injected };
    match message {
        WM_MOUSEMOVE => HookEvent::MouseMove { pt, injected },
        WM_LBUTTONDOWN => button(HookButton::Left, true),
        WM_LBUTTONUP => button(HookButton::Left, false),
        WM_RBUTTONDOWN => button(HookButton::Right, true),
        WM_RBUTTONUP => button(HookButton::Right, false),
        WM_MBUTTONDOWN => button(HookButton::Middle, true),
        WM_MBUTTONUP => button(HookButton::Middle, false),
        WM_XBUTTONDOWN => button(HookButton::X, true),
        WM_XBUTTONUP => button(HookButton::X, false),
        _ => HookEvent::Other,
    }
}

fn key_event(message: u32, info: &KBDLLHOOKSTRUCT) -> HookEvent {
    let injected = info.flags.contains(LLKHF_INJECTED) || info.flags.contains(LLKHF_LOWER_IL_INJECTED);
    let down = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
    HookEvent::Key { vk: info.vkCode, down, injected }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        // SAFETY: for WH_MOUSE_LL with HC_ACTION, lparam points to an MSLLHOOKSTRUCT that is
        // valid for the duration of this call; it is copied out immediately.
        let info = unsafe { *(lparam.0 as *const MSLLHOOKSTRUCT) };
        if dispatch(mouse_event(wparam.0 as u32, &info)) == Verdict::Swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: forwards the unchanged arguments to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, lparam points to a KBDLLHOOKSTRUCT that is
        // valid for the duration of this call; it is copied out immediately.
        let info = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if dispatch(key_event(wparam.0 as u32, &info)) == Verdict::Swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: forwards the unchanged arguments to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{WM_KEYUP, WM_MOUSEWHEEL, WM_SYSKEYUP};

    fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn physical_move(x: i32, y: i32) -> HookEvent {
        HookEvent::MouseMove { pt: Point::new(x, y), injected: false }
    }

    fn physical_button(button: HookButton, down: bool, x: i32, y: i32) -> HookEvent {
        HookEvent::MouseButton { button, down, pt: Point::new(x, y), injected: false }
    }

    #[test]
    fn live_service_starts_and_stops_its_thread_without_installing_hooks() {
        let service = HookService::new();
        assert!(service.shared.alive.load(Ordering::SeqCst));
        assert_ne!(service.shared.thread_id.load(Ordering::SeqCst), 0);
        // A sync round-trip through the real message loop, with nothing to install.
        let seq = service.shared.request_sync();
        let state = service.shared.wait_sync(seq, SYNC_TIMEOUT).expect("hook thread answers");
        assert!(!state.mouse && !state.keyboard && state.error.is_none());
        assert!(!service.is_capturing());
        let shared = Arc::clone(&service.shared);
        drop(service);
        assert!(!shared.alive.load(Ordering::SeqCst));
        assert_eq!(shared.thread_id.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn hook_structs_translate_to_events() {
        let info = MSLLHOOKSTRUCT { pt: POINT { x: -5, y: 9 }, flags: 0, ..Default::default() };
        assert_eq!(mouse_event(WM_MOUSEMOVE, &info), physical_move(-5, 9));
        assert_eq!(mouse_event(WM_LBUTTONDOWN, &info), physical_button(HookButton::Left, true, -5, 9));
        assert_eq!(mouse_event(WM_RBUTTONUP, &info), physical_button(HookButton::Right, false, -5, 9));
        assert_eq!(mouse_event(WM_MBUTTONDOWN, &info), physical_button(HookButton::Middle, true, -5, 9));
        assert_eq!(mouse_event(WM_XBUTTONUP, &info), physical_button(HookButton::X, false, -5, 9));
        assert_eq!(mouse_event(WM_MOUSEWHEEL, &info), HookEvent::Other);
        for injected in [
            MSLLHOOKSTRUCT { flags: LLMHF_INJECTED, ..info },
            MSLLHOOKSTRUCT { flags: LLMHF_LOWER_IL_INJECTED, ..info },
            MSLLHOOKSTRUCT { dwExtraInfo: INPUT_SIGNATURE, ..info },
        ] {
            assert_eq!(mouse_event(WM_MOUSEMOVE, &injected), HookEvent::MouseMove { pt: Point::new(-5, 9), injected: true });
        }
        let key = KBDLLHOOKSTRUCT { vkCode: 0x1B, ..Default::default() };
        assert_eq!(key_event(WM_KEYDOWN, &key), HookEvent::Key { vk: 0x1B, down: true, injected: false });
        assert_eq!(key_event(WM_SYSKEYDOWN, &key), HookEvent::Key { vk: 0x1B, down: true, injected: false });
        assert_eq!(key_event(WM_KEYUP, &key), HookEvent::Key { vk: 0x1B, down: false, injected: false });
        assert_eq!(key_event(WM_SYSKEYUP, &key), HookEvent::Key { vk: 0x1B, down: false, injected: false });
        let injected_key = KBDLLHOOKSTRUCT { flags: LLKHF_INJECTED, ..key };
        assert_eq!(key_event(WM_KEYDOWN, &injected_key), HookEvent::Key { vk: 0x1B, down: true, injected: true });
    }

    #[test]
    fn watchers_see_only_physical_moves_until_dropped() {
        let service = HookService::inert();
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let guard = service.watch_user_moves(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        assert!(guard.is_active());
        assert_eq!(service.watcher_count(), 1);
        assert_eq!(service.feed(physical_move(1, 1)), Verdict::Pass);
        assert_eq!(service.feed(HookEvent::MouseMove { pt: Point::new(2, 2), injected: true }), Verdict::Pass);
        assert_eq!(service.feed(physical_button(HookButton::Left, true, 1, 1)), Verdict::Pass);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        drop(guard);
        assert_eq!(service.watcher_count(), 0);
        service.feed(physical_move(3, 3));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn keyboard_watchers_see_physical_typing_only() {
        let service = HookService::inert();
        service.set_ignored_keys(&[0x75, 0x75]); // F6, given twice
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let guard = service.watch_user_input(false, true, move |kind| log.lock().push(kind));
        assert!(guard.is_active());
        let state = service.shared.sync.lock().clone();
        assert!(state.keyboard && !state.mouse, "only the keyboard hook is needed");
        let key = |vk, down, injected| HookEvent::Key { vk, down, injected };
        for event in [
            key(0x41, true, false),  // A down: typing
            key(0x41, false, false), // A up: not counted
            key(0xA0, true, false),  // left Shift alone: a modifier
            key(0x75, true, false),  // F6: an ignored hotkey
            key(0x42, true, true),   // B injected by a program
            physical_move(5, 5),     // the mouse is not watched
            key(0x42, true, false),  // B down: typing
        ] {
            assert_eq!(service.feed(event), Verdict::Pass, "watching never swallows input");
        }
        assert_eq!(*seen.lock(), vec![UserInput::Keyboard, UserInput::Keyboard]);
        drop(guard);
        assert!(!service.shared.sync.lock().keyboard, "the keyboard hook goes with the last watcher");
    }

    /// Runs `capture_click` on a helper thread and waits until the capture is registered.
    fn start_capture(
        service: &Arc<HookService>,
        positions: Option<Arc<Mutex<Vec<Point>>>>,
    ) -> thread::JoinHandle<Result<Option<Point>, ClickerError>> {
        let worker = Arc::clone(service);
        let handle = thread::spawn(move || {
            let on_move = positions.map(|log| -> Box<dyn Fn(Point) + Send + Sync> {
                Box::new(move |p| log.lock().push(p))
            });
            worker.capture_click(on_move)
        });
        wait_for("the capture to start", || service.shared.core.lock().machine.is_capturing());
        handle
    }

    #[test]
    fn capture_returns_the_clicked_point_and_swallows_the_click() {
        let service = HookService::inert();
        let screen = virtual_screen();
        let target = Point::new(screen.x + 3, screen.y + 4);
        let capture = start_capture(&service, None);
        assert!(service.is_capturing());
        assert_eq!(service.feed(physical_button(HookButton::Left, true, target.x, target.y)), Verdict::Swallow);
        assert_eq!(capture.join().unwrap(), Ok(Some(target)));
        assert!(!service.is_capturing());
        assert_eq!(service.feed(physical_button(HookButton::Left, false, target.x, target.y)), Verdict::Swallow);
        assert_eq!(service.feed(physical_button(HookButton::Left, true, 0, 0)), Verdict::Pass);
    }

    #[test]
    fn capture_is_cancelled_by_right_click_escape_or_cancel_capture() {
        let service = HookService::inert();
        let capture = start_capture(&service, None);
        assert_eq!(service.feed(physical_button(HookButton::Right, true, 0, 0)), Verdict::Swallow);
        assert_eq!(capture.join().unwrap(), Ok(None));
        assert_eq!(service.feed(physical_button(HookButton::Right, false, 0, 0)), Verdict::Swallow);

        let capture = start_capture(&service, None);
        let esc = HookEvent::Key { vk: machine::VK_ESCAPE_CODE, down: true, injected: false };
        assert_eq!(service.feed(esc), Verdict::Swallow);
        assert_eq!(capture.join().unwrap(), Ok(None));

        let capture = start_capture(&service, None);
        service.cancel_capture();
        assert_eq!(capture.join().unwrap(), Ok(None));
        assert!(!service.is_capturing());
        wait_for("the capture state to clear", || !service.shared.core.lock().machine.is_capturing());
        // After cancel_capture a physical click is the user's again.
        assert_eq!(service.feed(physical_button(HookButton::Left, true, 0, 0)), Verdict::Pass);
        // cancel_capture without a capture is a no-op.
        service.cancel_capture();
    }

    #[test]
    fn a_second_concurrent_capture_is_busy() {
        let service = HookService::inert();
        let capture = start_capture(&service, None);
        assert_eq!(service.capture_click(None), Err(ClickerError::CaptureBusy));
        service.cancel_capture();
        assert_eq!(capture.join().unwrap(), Ok(None));
        // Free again afterwards.
        let capture = start_capture(&service, None);
        service.cancel_capture();
        assert_eq!(capture.join().unwrap(), Ok(None));
    }

    #[test]
    fn capture_streams_positions_throttled_and_ignores_injected_input() {
        let service = HookService::inert();
        let screen = virtual_screen();
        let positions = Arc::new(Mutex::new(Vec::new()));
        let capture = start_capture(&service, Some(Arc::clone(&positions)));
        wait_for("the initial position", || positions.lock().len() == 1);
        let initial = positions.lock()[0];
        assert_eq!(initial, virtual_screen().clamp(initial));

        // A burst of 200 physical moves is coalesced to a handful of callbacks.
        let start = Instant::now();
        for i in 0..200 {
            service.feed(physical_move(screen.x + i, screen.y + 1));
        }
        // Injected moves and clicks are ignored entirely.
        assert_eq!(service.feed(HookEvent::MouseMove { pt: Point::new(screen.x, screen.y), injected: true }), Verdict::Pass);
        let injected_click =
            HookEvent::MouseButton { button: HookButton::Left, down: true, pt: Point::new(1, 1), injected: true };
        assert_eq!(service.feed(injected_click), Verdict::Pass);
        let last = Point::new(screen.x + 199, screen.y + 1);
        wait_for("the trailing position", || positions.lock().last() == Some(&last));
        let delivered = positions.lock().len() - 1;
        let max_expected = (start.elapsed().as_millis() / MOVE_STREAM_INTERVAL.as_millis()) as usize + 2;
        assert!(delivered <= max_expected, "{delivered} callbacks for a burst (max {max_expected})");

        // Out-of-screen positions are clamped.
        service.feed(physical_move(screen.x - 50, screen.y - 50));
        wait_for("the clamped position", || positions.lock().last() == Some(&Point::new(screen.x, screen.y)));

        service.feed(physical_button(HookButton::Left, true, screen.x + 7, screen.y + 8));
        assert_eq!(capture.join().unwrap(), Ok(Some(Point::new(screen.x + 7, screen.y + 8))));
    }

    #[test]
    fn install_failures_are_reported_and_cleaned_up() {
        let service = HookService::inert();
        service.simulate_install_failure(true);
        let guard = service.watch_user_moves(|| {});
        assert!(!guard.is_active());
        assert_eq!(service.watcher_count(), 0, "an inactive watcher is not kept");
        drop(guard);
        match service.capture_click(None) {
            Err(ClickerError::Hook(message)) => assert!(message.contains("simulated"), "{message}"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(!service.is_capturing(), "a failed capture leaves nothing behind");
        assert!(!service.shared.core.lock().machine.is_capturing());
        service.simulate_install_failure(false);
        let guard = service.watch_user_moves(|| {});
        assert!(guard.is_active());
        assert_eq!(service.watcher_count(), 1);
    }

    #[test]
    fn panicking_watcher_does_not_break_dispatch() {
        let service = HookService::inert();
        let _bad = service.watch_user_moves(|| panic!("watcher bug"));
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let _good = service.watch_user_moves(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        HOOK_SHARED.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&service.shared)));
        assert_eq!(dispatch(physical_move(1, 1)), Verdict::Pass);
        assert_eq!(count.load(Ordering::SeqCst), 1, "the other watcher still runs");
        HOOK_SHARED.with(|cell| cell.borrow_mut().take());
        // Without a service on this thread every event passes.
        assert_eq!(dispatch(physical_button(HookButton::Left, true, 0, 0)), Verdict::Pass);
    }
}
