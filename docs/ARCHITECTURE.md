# AFKit architecture

Contract for the v1 implementation (2026-11-18, updated 2026-11-19 after integration). Product requirements live
in [SPEC.md](SPEC.md) (Russian). This file fixes module boundaries, public APIs, IPC commands and events. If an
implementation has to deviate, update this file in the same change and say why.

## Overview

```
React UI (src/)  ── src/lib/ipc ──▶  Tauri app (src-tauri/, crate `afkit`, lib `afkit_lib`)
                                       owns state, threads, windows, tray, global shortcuts
        ┌──────────────────┬───────────────┼──────────────────┬──────────────────┐
  afkit-clicker       afkit-power     afkit-process      afkit-scheduler
  input, hooks,       power actions,  list, icons,       condition → action,
  click engine,       keep-awake,     termination,       platform independent
  capture, loupe      elevation       window owner
```

- Feature crates (`crates/*`) know nothing about Tauri. They expose plain Rust APIs, report through callbacks
  and are tested on their own.
- `afkit` (`src-tauri/`) wires them together: commands, events, windows, tray, global shortcuts, elevation relaunch.
- The UI owns user settings (persisted from JS with `@tauri-apps/plugin-store`) and pushes what the backend needs
  (clicker config, hotkeys, language, close behaviour, keep-awake mode) through commands. The backend keeps no
  settings of its own and registers no hotkeys until the UI applies them.

## Conventions

- Rust edition 2024; shared dependency versions in the root `Cargo.toml`. Add `windows` crate features in the
  crate's own `Cargo.toml` as needed (`windows` 0.62). Feature crates keep the workspace MSRV 1.85 (no let-chains);
  the app crate needs Rust 1.90 (Tauri 2.12) and uses let-chains.
- Types that cross IPC derive `Serialize`/`Deserialize` with `#[serde(rename_all = "camelCase")]`.
  Data-carrying enums are internally tagged: `#[serde(tag = "kind", rename_all = "camelCase")]`, plus
  `rename_all_fields = "camelCase"` so multi-word fields of struct variants are camelCase too
  (`{"kind":"graceful","timeoutMs":5000}`, `{"state":"countdown","remainingMs":2000}`).
- Units: milliseconds as `u64` with an `_ms` suffix; screen coordinates as `i32` **physical pixels in
  virtual-screen space** (may be negative on monitors left of / above the primary one).
- Errors: one `thiserror` enum per crate (`ClickerError`, `PowerError`, `ProcessError`, `SchedulerError`), each with
  `kind() -> &'static str`. Each implements `Serialize` as `{ "kind": "<variantInCamelCase>", "message": "<Display
  text>" }` so the UI can localise by `kind`. The app's `AppError` keeps the crate's `kind` (see "Errors" below).
- Logging through `log`; no `println!`. No panics on user input or OS failures; `expect` only for true invariants.
- Background threads are named (`afkit-clicker`, `afkit-clicker-status`, `afkit-hooks`, `afkit-scheduler`,
  `afkit-keep-awake`, `afkit-ui`, `afkit-loupe`, …) and stop cleanly on `Drop`.
- Every `unsafe` block is minimal and carries a `// SAFETY:` comment. Every opened handle is closed (RAII wrappers).
- Gates: `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `npm run typecheck`,
  `npm run build`.

### Safety rules for tests and manual checks (mandatory)

- **Never send real mouse or keyboard input** (no `SendInput` / `SetCursorPos` in tests). The click engine is tested
  through a fake `InputBackend`.
- **Never perform a real power action** (shutdown, restart, sleep, hibernate, lock, log off) and never run
  `shutdown.exe`. Test flag and argument builders as pure functions.
- **Only terminate processes the test itself spawned** (for example a hidden `ping -n 60 127.0.0.1`), never existing
  user processes.
- Do not install global hooks in automated tests.

## afkit-scheduler

Platform independent: a deterministic core plus a threaded wrapper. `#![forbid(unsafe_code)]`.

```rust
pub type TaskId = u64;                        // starts at 1, never reused
pub const MIN_DURATION_MS: u64 = 1_000;
pub const MAX_DURATION_MS: u64 = 604_800_000; // 7 days

#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Trigger {
    After { ms: u64 },             // counted from the moment of arming
    At { hour: u8, minute: u8 },   // next local occurrence: today, or tomorrow if already past
}
impl Trigger { pub fn validate(&self) -> Result<(), SchedulerError>; } // check before replacing a task

#[serde(rename_all = "camelCase")]
pub enum TaskState { Armed, Paused, Fired, Cancelled, Missed, Failed }
impl TaskState { pub const fn is_active(&self) -> bool; pub const fn as_str(&self) -> &'static str; } // + Display

#[serde(rename_all = "camelCase")]
pub struct TaskInfo<A> {
    pub id: TaskId,
    pub action: A,
    pub trigger: Trigger,
    pub state: TaskState,
    pub fire_at_ms: Option<i64>, // unix epoch ms; None while paused or finished
    pub remaining_ms: u64,       // frozen while paused; 0 when finished
    pub total_ms: u64,           // length of the current countdown, for progress rings; grows with extend;
                                 // reported as max(total, remaining)
    pub armed_at_ms: i64,
    pub error: Option<String>,   // set when Failed
}

pub enum SchedulerEvent<A> {
    Changed(Vec<TaskInfo<A>>),                         // after any state change; payload = active tasks
    Tick(Vec<TaskInfo<A>>),                            // ~1 Hz while at least one task is armed
    Warning { task: TaskInfo<A>, threshold_ms: u64 },  // once per threshold per countdown
    Fire(TaskInfo<A>),                                 // deadline reached: perform the action now
    Missed(TaskInfo<A>),                               // deadline passed long ago (PC slept): NOT performed
}

pub struct SchedulerConfig {   // Default: warnings [300_000, 60_000, 30_000], grace 120_000, late re-warn Some(5_000)
    pub warnings_ms: Vec<u64>, // order and duplicates do not matter; 0 is ignored
    pub missed_grace_ms: u64,
    pub late_rewarn_ms: Option<u64>, // None: a late deadline (inside the grace) fires at once
}

pub enum SchedulerError { NotFound { id }, NotActive { id, state }, InvalidDuration { ms }, InvalidTime { hour, minute } }
// kinds: notFound | notActive | invalidDuration | invalidTime

pub trait Clock: Send + Sync { fn now(&self) -> chrono::DateTime<chrono::Local>; }
pub struct SystemClock;

/// Deterministic core: all time comes from the `now` argument.
pub struct SchedulerCore<A> { /* … */ }
impl<A: Clone> SchedulerCore<A> {
    pub fn new(config: SchedulerConfig) -> Self;
    pub fn arm / pause / resume / extend / cancel / fail(&mut self, now, …) -> Result<TaskInfo<A>, SchedulerError>;
    pub fn list(&self, now) -> Vec<TaskInfo<A>>;          // armed by deadline, then paused by remaining; ties by id
    pub fn advance(&mut self, now) -> Vec<SchedulerEvent<A>>; // Warning / Fire / Missed (+ one Changed)
    pub fn next_wakeup(&self, now) -> Option<std::time::Duration>; // deadlines and thresholds of armed tasks
}

/// One `afkit-scheduler` worker thread; wakes for deadlines and thresholds and once per second for Tick.
pub struct Scheduler<A> { /* … */ } // Send + Sync; Drop stops the worker
impl<A: Clone + Send + Sync + 'static> Scheduler<A> {
    pub fn new(config: SchedulerConfig, clock: Arc<dyn Clock>,
               on_event: impl Fn(SchedulerEvent<A>) + Send + 'static) -> Self;
    // arm / pause / resume / extend / cancel / fail / list: same as the core, without `now`.
}
```

Rules:
- `After` deadlines are wall-clock (`armed_at + ms`), so the UI can show "Выключение в 23:41" and a sleeping PC does
  not stretch the countdown. (SPEC §8 says "monotonic"; wall clock is the intended behaviour.) `At` resolves once,
  at arm time, to the next local hour:minute: the current minute means tomorrow; a time that occurs twice (clocks
  turned back) resolves to its next occurrence; a DST gap resolves to the instant the clocks jump. A later change
  of the time zone does not move the deadline.
- Pause freezes `remaining_ms`; resume sets the deadline to `now + remaining`. Pausing a paused task or resuming an
  armed one is a no-op that returns the snapshot. Extend (1 s ..= 7 days) adds to the deadline (or to the frozen
  remaining) and to `total_ms`; thresholds **below** the new remaining re-arm (those the countdown crosses again).
- Warnings fire only for thresholds below `total_ms`, once each. If several are crossed at once (wake-up), emit only
  the smallest relevant one.
- Fire when `now >= deadline` and `now - deadline <= missed_grace_ms`; Missed when later. Both remove the task from
  the active list (`Changed` follows).
- A deadline noticed more than `late_rewarn_ms` late but inside the grace window (the PC slept or AFKit was
  suspended through it) is not fired at once when a warning threshold lies below the task's `total_ms`: the
  deadline moves to `now` + the smallest such threshold, that `Warning` is emitted (the 30 s window for a power
  task) and `Changed` follows; the task then fires on the new deadline unless the user cancels or extends it. So
  a power action never runs right after resume without its last warning.
- The last 64 finished tasks are remembered: commands on them return `NotActive` instead of `NotFound`, and `fail`
  also accepts a task that already fired (the app marks a failed power action this way).
- Validation: `After.ms` in 1 s ..= 7 days; `At` hour < 24, minute < 60.
- The threaded wrapper advances the core before every command and in `list()` (an overdue task fires or is missed
  before a command can change it), so `list()` may trigger events. Every successful command is followed by an
  asynchronous `Changed`. `on_event` runs only on the worker thread and never under the lock, so it may call back
  into the scheduler; panics in it are caught and logged. Ticks land ~20 ms after the soonest countdown crosses a
  whole second.

## afkit-power

```rust
#[serde(rename_all = "camelCase")]
pub enum PowerAction { Shutdown, Restart, Sleep, Hibernate, Lock, LogOff } // + Display

#[serde(rename_all = "camelCase")]
pub struct PowerCapabilities { pub sleep: bool, pub hibernate: bool }

pub enum PowerError {
    Cancelled, NotSupported { action }, HandoffUnsupported { action }, PrivilegeNotHeld, ShutdownInProgress,
    InvalidArgument { message }, Spawn { message }, Os { call, code, message },
} // kinds: cancelled | notSupported | handoffUnsupported | privilegeNotHeld | shutdownInProgress |
  //        invalidArgument | spawn | os

pub fn capabilities() -> PowerCapabilities;
pub fn execute(action: PowerAction, force: bool) -> Result<(), PowerError>;
pub fn fast_startup_enabled() -> bool;

/// Pure: InitiateShutdownW flags; Some only for Shutdown (POWEROFF [| HYBRID]) and Restart (RESTART),
/// plus FORCE_OTHERS | FORCE_SELF when `force`.
pub fn handoff_flags(action: PowerAction, force: bool, hybrid: bool) -> Option<u32>;
pub fn handoff_to_windows(action: PowerAction, force: bool, seconds: u32) -> Result<(), PowerError>;
pub fn abort_windows_shutdown() -> Result<(), PowerError>; // AbortSystemShutdownW; Ok when nothing is pending

/// Holds ES_CONTINUOUS | ES_SYSTEM_REQUIRED on the `afkit-keep-awake` thread while enabled.
pub struct KeepAwake { /* … */ }
impl KeepAwake { pub fn new() -> Self; pub fn set(&self, enabled: bool); pub fn enabled(&self) -> bool; }

pub mod elevation {
    pub fn is_elevated() -> bool;
    /// ShellExecuteExW "runas" on the current exe. PowerError::Cancelled if UAC was declined.
    pub fn relaunch_as_admin(args: &[String]) -> Result<(), PowerError>;
    /// true = no such process at the end; pid 0 and the own pid → false; u32::MAX waits forever.
    pub fn wait_for_pid_exit(pid: u32, timeout_ms: u32) -> bool;
}
```

- Shutdown behaves like Start → Shut down: hybrid (fast startup) exactly when `fast_startup_enabled()` (the
  `HiberbootEnabled` setting or policy, plus S4 with a hiberfile). Shutdown and Restart go through `ExitWindowsEx`
  after enabling `SE_SHUTDOWN_NAME`; LogOff needs no privilege. `force` maps to `EWX_FORCE`, otherwise
  `EWX_FORCEIFHUNG`; reason: planned / other. The hand-off calls `InitiateShutdownW` (after enabling
  `SE_SHUTDOWN_NAME`) with the grace period clamped to 10 years, the same `hybrid` decision (`handoff_flags` takes
  it as a parameter so it stays pure) and reason planned / other; Windows keeps the countdown after AFKit exits.
  It is forced only when the task is: `shutdown.exe /t N` was dropped because any `/t N > 0` implies `/f`, which
  would close applications without saving. `PowerError::Spawn` is no longer produced (kept for stable kinds).
- Sleep and Hibernate use `SetSuspendState` (after enabling `SE_SHUTDOWN_NAME`); Lock uses `LockWorkStation`;
  `force` is ignored for them. On S1–S3 PCs `execute(Sleep)` returns after resume. On Modern Standby (S0 low-power
  idle) PCs it turns the display off (`SC_MONITORPOWER` to a private window) and returns at once, because
  `SetSuspendState` would hibernate there; an active keep-awake request can hold such a PC in the screen-off state.
- `capabilities()` reads `GetPwrCapabilities`: sleep = S1/S2/S3 or AoAc; hibernate = `SystemS4 && HiberFilePresent`
  with a full (not reduced) hiberfile. If the query fails both are reported available (and a warning is logged).

## afkit-process

```rust
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,           // "chrome.exe"
    pub path: Option<String>,   // full image path when it can be queried
    pub title: Option<String>,  // main visible top-level window title
    pub memory_bytes: u64,      // private working set; 0 when it cannot be read
    pub accessible: bool,       // false when AFKit cannot END it (elevated, another user's, OS-protected);
                                // path and memory may still be known
    pub created_ms: Option<u64>, // start time, Unix epoch ms (identifies the process together with the PID)
}

#[serde(rename_all = "camelCase")] pub enum ProcessWarning { ShellRestarts } // explorer.exe

#[serde(rename_all = "camelCase")]
pub struct ProcessGroup {
    pub name: String,
    pub path: Option<String>,
    pub description: Option<String>, // FileDescription from version info, e.g. "Google Chrome"
    pub count: usize,
    pub memory_bytes: u64,
    pub title: Option<String>,       // representative window title
    pub instances: Vec<ProcessInfo>, // largest memory first
    pub warning: Option<ProcessWarning>,
}

#[serde(rename_all = "camelCase")]
pub struct ProcessSnapshot { pub groups: Vec<ProcessGroup>, pub hidden_system_count: usize }

pub fn snapshot(own_pid: u32) -> Result<ProcessSnapshot, ProcessError>; // excludes protected processes, own_pid
                                                                        // and own_pid's descendants (WebView2)
pub fn is_protected(name: &str, pid: u32) -> bool; // SPEC §7 list + PIDs 0/4 + OS aliases; accepts a full path
pub fn icon_png(path: &str, size: u32) -> Result<Vec<u8>, ProcessError>; // 1..=256 px; stock icon fallback
pub fn process_created_ms(pid: u32) -> Option<u64>; // start time of a running process (Unix epoch ms)

#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum KillTarget {
    Pid { pid: u32, created_ms: Option<u64> }, // createdMs omitted from JSON when None; KillTarget::pid(pid)
    Name { name: String },
}

#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum KillMode { Graceful { timeout_ms: u64 }, Force } // Default: Graceful 5 000 ms

#[serde(rename_all = "camelCase")]
pub struct KillReport { pub ended: Vec<u32>, pub failed: Vec<KillFailure> } // ended in order, children first
pub struct KillFailure { pub pid: u32, pub name: String, pub reason: KillFailureReason }
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum KillFailureReason { AccessDenied, Protected, NotFound, StillRunning, Other { message: String } }

pub enum ProcessError { Os { context, code, message }, InvalidArgument(String), NoIcon { path }, Encode(String),
                        NoForegroundWindow, Protected { pid, name } }
// kinds: os | invalidArgument | noIcon | encode | noForegroundWindow | protected

/// Blocking (graceful waits up to its timeout); the app calls it off the main thread.
pub fn kill(target: &KillTarget, mode: &KillMode, tree: bool, own_pid: u32) -> KillReport;

#[serde(rename_all = "camelCase")]
pub struct WindowOwner { pub pid: u32, pub name: String, pub title: Option<String>, pub created_ms: Option<u64> }
pub fn owner_at_point(x: i32, y: i32) -> Option<WindowOwner>; // WindowFromPoint → GetAncestor(GA_ROOT) → pid
pub fn foreground_owner() -> Option<WindowOwner>;
/// Force-ends the foreground window's process (pinned by its start time); Err(Protected) for protected processes,
/// explorer.exe, ApplicationFrameHost.exe and own_pid, Err(NoForegroundWindow) without one; access problems come
/// back inside the report.
pub fn kill_foreground(own_pid: u32) -> Result<KillReport, ProcessError>;
```

- Graceful: post `WM_CLOSE` to the visible top-level windows of all victims (UWP: the frame), wait on the handles
  with one shared deadline, then `TerminateProcess` children first. A lone windowless process is terminated at once.
- Tree: descendants from the toolhelp snapshot, verified with creation times; an opened victim must still run the
  listed image, and its handle pins the PID until it is ended.
- `Name` matches case-insensitively, trims spaces and lets `chrome` match `chrome.exe`; all instances. A target that
  matches nothing gives one `NotFound` failure (pid 0 for a name). Protected processes, `own_pid` and its descendants
  are never touched (`Protected`).
- `Pid` with `created_ms`: the process holding the PID must have that start time (checked before and again on the
  open handle); otherwise the PID was reused by another program, nothing is ended and the target is reported as one
  `NotFound` failure (empty name). Start times are FILETIMEs converted to Unix ms (they change at clock-tick
  granularity, so nothing is lost, and the value fits a JS number).
- `owner_at_point` takes physical pixels whatever the caller's DPI awareness; UWP frames resolve to the hosted app.
  A UWP frame whose app is not attached (splash screen, suspend/resume) has no owner (`None`), so
  `ApplicationFrameHost.exe`, which hosts every UWP app, is never offered as a target.
- Snapshot cost: ~6–15 ms for ~270 processes (FileDescription cached per path inside the crate); icons are cached by
  the app.

## afkit-clicker

```rust
#[serde(rename_all = "camelCase")] pub enum MouseButton { Left, Right, Middle } // logical: Left = primary
#[serde(rename_all = "camelCase")] pub enum ClickKind { Single, Double }
#[serde(rename_all = "camelCase")] pub struct Point { pub x: i32, pub y: i32 }
#[serde(rename_all = "camelCase")] pub struct Rect { pub x: i32, pub y: i32, pub width: i32, pub height: i32 }

#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target { Cursor, Point { x: i32, y: i32 } }

#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StopCondition { Never, AfterMs { ms: u64 }, AfterClicks { clicks: u64 } }

#[serde(rename_all = "camelCase")]
pub struct ClickerConfig {
    pub target: Target,
    pub button: MouseButton,
    pub kind: ClickKind,
    pub hold_ms: u32,             // 0..=500
    pub interval_ms: u64,         // 1 ..= 86_400_000
    pub interval_jitter_ms: u64,  // 0..=86_400_000, 0 = off; every pause stays in interval ± jitter and ≥ 1 ms
    pub position_jitter_px: u32,  // 0..=50, uniform within a circle (also for Target::Cursor)
    pub stop: StopCondition,      // AfterMs 1 ..= 7 days; AfterClicks ≥ 1
    pub start_delay_ms: u64,      // 0..=10_000
    pub pause_on_user_move: bool, // both target modes
    #[serde(default)]
    pub pause_on_user_keys: bool, // typing; modifiers alone and ignored keys do not count
    pub resume_after_ms: u64,     // 250..=60_000, without movement or typing (whichever is watched)
}
impl Default for ClickerConfig { /* SPEC defaults */ }
impl ClickerConfig { pub fn validate(&self) -> Result<(), ClickerError>; } // + MAX_/MIN_ range constants

#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ClickerState { Idle, Countdown { remaining_ms: u64 }, Running, Paused { reason: PauseReason } }
#[serde(rename_all = "camelCase")] pub enum PauseReason { UserMoving, UserTyping, OverOwnWindow, ElevatedWindow }
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum StopReason { Finished, Stopped, Error { message: String } }

#[serde(rename_all = "camelCase")]
pub struct ClickerStatus {
    pub state: ClickerState,           // nested: {"state":{"state":"countdown","remainingMs":2000}, …}
    pub clicks: u64,                   // sent clicks; a double click counts once
    pub elapsed_ms: u64,               // since the run started (end of the countdown), pauses included
    pub cps: f64,                      // measured over the last ~2 s
    pub remaining_ms: Option<u64>,
    pub remaining_clicks: Option<u64>,
    pub last_stop: Option<StopReason>, // None while active
}

pub enum ClickerError { InvalidConfig { field, message }, PointOffScreen { x, y }, Hook(String), CaptureBusy,
                        Screen(String), InvalidArgument(String), EngineUnavailable }
// kinds: invalidConfig (field is the camelCase IPC name, e.g. "intervalMs", "stop.ms") | pointOffScreen | hook |
//        captureBusy | screen | invalidArgument | engineUnavailable

/// Abstraction over the OS so the engine is testable.
pub trait InputBackend: Send + Sync + 'static {
    fn cursor_pos(&self) -> Point;
    fn move_to(&self, p: Point);
    fn button_down(&self, b: MouseButton);
    fn button_up(&self, b: MouseButton);
    fn is_own_window_at(&self, p: Point) -> bool;
    fn is_blocked_at(&self, p: Point) -> bool { false } // UIPI: the window there has a higher integrity level
    fn take_rejected(&self) -> bool { false }           // an input event was rejected since the last call
    fn is_on_screen(&self, p: Point) -> bool { true }   // off-screen Point targets are refused
    fn double_click_time_ms(&self) -> u32 { 500 }
}
pub struct SendInputBackend { /* own_pid */ }
impl SendInputBackend { pub fn new(own_pid: u32) -> Self; }

/// Low-level hooks on the `afkit-hooks` thread with its own message loop; installed only while needed
/// (mouse: watchers and captures; keyboard: captures only).
pub struct HookService { /* … */ }
impl HookService {
    pub fn new() -> Arc<Self>;
    /// Calls `on_move` for physical (non-injected) mouse movement until the guard is dropped. Waits ≤ 2 s for the
    /// hook; check `WatchGuard::is_active()`.
    pub fn watch_user_moves(&self, on_move: impl Fn() + Send + Sync + 'static) -> WatchGuard;
    /// Physical mouse movement (when `mouse`) and key-downs (when `keyboard`; modifiers alone and ignored keys
    /// excluded). Installs only the hooks it needs.
    pub fn watch_user_input(&self, mouse: bool, keyboard: bool, on_input: impl Fn(UserInput) + Send + Sync + 'static)
        -> WatchGuard;
    /// Virtual-key codes that never count as typing; the app passes the main keys of its hotkeys.
    pub fn set_ignored_keys(&self, vks: &[u32]);
    // While the keyboard hook is installed, the hook thread re-installs it on top of the hook chain 300 ms after
    // every foreground change (EVENT_SYSTEM_FOREGROUND WinEvent hook) and every 5 s: mstsc.exe installs its own
    // WH_KEYBOARD_LL hook on activation and swallows the keys, and low-level hooks run newest first. The new hook
    // goes in before the old one is removed.
    /// Blocks until the next physical left click (swallowed, down and up) → Some(point),
    /// or right click / Esc / cancel_capture → None. `on_move` streams cursor positions on the calling thread
    /// (once at once, then ≤ every 16 ms). CaptureBusy while another capture runs.
    pub fn capture_click(&self, on_move: Option<Box<dyn Fn(Point) + Send + Sync>>)
        -> Result<Option<Point>, ClickerError>;
    pub fn cancel_capture(&self);
    pub fn is_capturing(&self) -> bool;
}

pub struct Clicker { /* afkit-clicker engine thread + afkit-clicker-status thread */ }
impl Clicker {
    pub fn new(backend: Arc<dyn InputBackend>, hooks: Arc<HookService>,
               on_status: impl Fn(&ClickerStatus) + Send + Sync + 'static) -> Self;
    pub fn start(&self, config: ClickerConfig) -> Result<(), ClickerError>; // restarts if active; returns after the
                                                                            // engine acknowledged (may wait ≤ 2 s
                                                                            // for the mouse hook)
    pub fn stop(&self);                                                     // returns once idle
    pub fn toggle(&self, config: &ClickerConfig) -> Result<bool, ClickerError>; // → active after the call
    pub fn status(&self) -> ClickerStatus;
    pub fn is_active(&self) -> bool;
}

pub fn cursor_position() -> Point;       // last known position when Windows refuses (secure desktop)
pub fn virtual_screen() -> Rect;
pub const MAX_GRAB_HALF: u32 = 512;
pub struct PixelGrab { pub width: u32, pub height: u32, pub rgba: Vec<u8> }
pub fn grab_rgba(center: Point, half: u32) -> Result<PixelGrab, ClickerError>; // (2*half+1)² pixels, opaque RGBA;
                                                                                // layered windows are not captured
```

Engine rules:
- Dedicated `afkit-clicker` thread (HIGHEST priority, no EcoQoS). Click n is due at `anchor + n·interval + jitter_n`
  with jitter uniform in ±J/2 (offsets never accumulate, and every pause stays within interval ± J). After a stall
  one late click is sent, no catch-up burst. Accuracy target ±1 ms; near-zero CPU when the interval is ≥ 50 ms.
- A click = optional move → button down → `hold_ms` → button up; Double repeats after min(double-click time / 4,
  40 ms), holds shortened to stay inside the double-click time. Target::Point saves the cursor, clicks at the point
  (± jitter) and moves the cursor back. Stop, restart and user input (movement or typing, whichever is watched) interrupt a hold
  (button released).
- Injected events carry `LLMHF_INJECTED` and an AFKit signature in `dwExtraInfo`; they never count as user movement
  and are never captured.
- Before each click, `is_own_window_at` (WindowFromPoint → GetAncestor(GA_ROOT) → pid). Covered → skip the click,
  state `Paused { OverOwnWindow }`. Then `is_blocked_at`: `SendInputBackend` compares the integrity level of that
  window's process (`OpenProcess` → `OpenProcessToken` → `TokenIntegrityLevel`; access denied counts as higher)
  with its own, cached per window and pid. Higher → skip the click, state `Paused { ElevatedWindow }` (SPEC §5: the
  UI shows the hint and "Restart as administrator"), because UIPI would drop the input without any error.
- A click with an event that `SendInput` rejected (locked workstation, secure desktop; `take_rejected`) is not
  counted.
- Pause on user input (both target modes): physical movement → `Paused { UserMoving }`, typing →
  `Paused { UserTyping }` (the latest input names the pause); resume after `resume_after_ms` without either, on a
  fresh schedule. `AfterClicks` counts clicks actually sent; `AfterMs` counts from the start (the end of the
  countdown) and keeps running through user pauses and skipped clicks, so it can end the run during a pause; reaching
  it inside a click cuts the hold short (button released) and suppresses the second press of a double click.
- Status callback on its own thread: on every state change (≤ 40 Hz) and at 10 Hz while active.
- Hook callbacks only record and signal (Windows silently removes slow low-level hooks).

## App wiring (src-tauri, crate `afkit`)

Modules: `commands` (IPC), `events` (names and payloads), `state` (`AppState`), `action` (`ScheduledAction`),
`tasks` (scheduler wiring), `overlays` (loupe and warning windows), `loupe` (point capture), `tray` and
`tray_icons`, `hotkeys`, `lifecycle` (close, quit, relaunch with task hand-over, exit), `instance` (single
instance across integrity levels), `i18n` (RU/EN backend texts), `ui` (the `afkit-ui` thread), `error`
(`AppError`).

Scheduler payload:

```rust
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ScheduledAction {
    Power { action: PowerAction, force: bool },
    Kill { target: KillTarget, mode: KillMode, tree: bool, label: String, #[serde(default)] stop_clicker: bool },
}
pub type Task = TaskInfo<ScheduledAction>; // the `TaskInfo` of the tables below
```

### Commands

Arguments are passed by name in camelCase (`invoke('task_extend', { id, ms })`). Commands marked *async* run their
work on a blocking worker thread; the others are quick and run on the main thread.

| Command | Arguments | Returns |
|---|---|---|
| `clicker_start` *async* | `config: ClickerConfig` (also remembered for the hotkey and the tray) | `()` |
| `clicker_stop` *async* | — | `()` (once idle) |
| `clicker_toggle` *async* | `config: Option<ClickerConfig>` (remembered when valid; `null` → the last one set, else `ClickerConfig::default()`) | `bool` active |
| `clicker_set_config` | `config: ClickerConfig` (validated, remembered for the hotkey and the tray) | `()` |
| `clicker_status` | — | `ClickerStatus` |
| `cursor_position` | — | `Point` |
| `capture_point` *async* | — | `Option<Point>` (shows the loupe; Esc / right click → `None`) |
| `capture_window` *async* | — | `Option<WindowOwner>` (no loupe) |
| `capture_cancel` | — | `()` (a running `capture_point` / `capture_window` resolves to `None`; no-op otherwise) |
| `power_capabilities` | — | `PowerCapabilities` |
| `power_arm` | `trigger: Trigger, action: PowerAction, force: bool` (replaces an existing power task) | `TaskInfo` |
| `power_abort_handoff` *async* | — | `()` (cancels a shutdown/restart pending in Windows, e.g. a hand-off; `Ok` when none) |
| `process_arm` | `trigger: Trigger, target: KillTarget, mode: KillMode, tree: bool, label: String, stop_clicker: bool` | `TaskInfo` (a `pid` target is pinned to its start time) |
| `task_pause` / `task_resume` / `task_cancel` | `id: TaskId` | `TaskInfo` |
| `task_extend` | `id: TaskId, ms: u64` (1 s ..= 7 days) | `TaskInfo` |
| `tasks_list` | — | `Vec<TaskInfo>` (armed by deadline, then paused) |
| `keep_awake_set` | `mode: "off" \| "whileArmed" \| "always"` | `()` |
| `process_snapshot` *async* | — | `ProcessSnapshot` |
| `process_icon` *async* | `path: String` | `Option<String>` PNG data URL, 32 px (cached by lower-case path, also when `None`) |
| `process_kill` *async* | `target: KillTarget, mode: KillMode, tree: bool, stop_clicker: bool` | `{ report: KillReport, clickerStopped }` (a running clicker is stopped first when asked) |
| `hotkeys_apply` | `config: HotkeyConfig` | `Vec<HotkeyResult>` (one per action, in field order) |
| `app_set_language` | `lang: "ru" \| "en"` (tray menu, tooltip, notifications) | `()` |
| `app_set_close_to_tray` | `enabled: bool` (default `true`) | `()` |
| `app_info` | — | `{ version, pid, elevated }` |
| `app_relaunch_as_admin` *async* | — | `()` (the app exits; active tasks move to the new instance) or error `cancelled` |
| `app_quit` *async* | `handoff: bool` (hand the power task to Windows first) | `()` (the app exits) |

Validation done by the app itself: `power_arm` checks the trigger and, for sleep and hibernation, the PC's
capabilities (`notSupported`) before it cancels the old power task; `process_arm` and `process_kill` reject PID 0
and blank names (`invalidInput`). `process_arm` pins a `pid` target to the start time of the process holding the
PID (`createdMs`); it fails with `invalidInput` when no such process runs, or when the UI sent a `createdMs`
(from `ProcessInfo` / `WindowOwner`) that no longer matches, i.e. the picked process has exited. A timer that fires
after the PID was reused then ends nothing (`process:killed` reports one `notFound` failure). The UI should pass
`createdMs` to `process_kill` as well.

```rust
#[serde(rename_all = "camelCase")]
pub struct HotkeyConfig {           // accelerator strings, e.g. "F6", "Ctrl+Alt+F4"; None or blank = disabled
    pub clicker_toggle: Option<String>,  // default "F6"
    pub capture_point: Option<String>,   // default "F7"
    pub mini_toggle: Option<String>,     // default "F8"
    pub kill_foreground: Option<String>, // default "Ctrl+Alt+F4"
}
#[serde(rename_all = "camelCase")]
pub struct HotkeyResult {
    pub action: HotkeyAction,        // "clickerToggle" | "capturePoint" | "miniToggle" | "killForeground"
    pub accelerator: Option<String>, // as sent, trimmed; None when disabled
    pub ok: bool,                    // true when registered and for a disabled action
    pub error: Option<HotkeyError>,  // "invalidAccelerator" | "duplicate" | "unavailable" (details in the log)
}
```

`duplicate` means an earlier action of the same configuration already uses that shortcut (modifier order and case
do not matter); `unavailable` means Windows refused it (another program holds it).

### Errors

Every command fails with `AppError`, serialised as `{ kind, message }`. Errors from a feature crate keep that crate's
`kind` (listed in the crate sections above); the app adds `invalidInput` (an argument it rejects itself) and
`internal` (window, thread or runtime failure). `message` is English, for logs and details.

### Events (Rust → UI)

| Event | Payload |
|---|---|
| `clicker:status` | `ClickerStatus` (changes + ≤ 10 Hz while active) |
| `tasks:changed` | `Vec<TaskInfo>` (changes + ~1 Hz while armed) |
| `tasks:warning` | `{ task: TaskInfo, thresholdMs }` (all tasks; thresholds 300 000, 60 000, 30 000) |
| `tasks:fired` | `TaskInfo` (emitted before the action is performed) |
| `tasks:missed` | `TaskInfo` |
| `tasks:failed` | `{ task: TaskInfo, message }` (a fired power action failed; the task is `failed`) |
| `process:killed` | `{ task: Option<TaskInfo>, report: KillReport, clickerStopped }` (scheduled kills and the hotkey) |
| `hotkey:capture-point` | `Point` (current cursor position) |
| `hotkey:mini-toggle` | — (`null`) |
| `loupe:frame` | `{ x, y, width, height, rgba }` (`rgba` base64; 17 × 17 px around the cursor), ≤ 30 Hz, to the `loupe` window only |
| `app:quit-requested` | — (`null`; quit while a power task is active; the UI asks and calls `app_quit`) |

### Behaviour

- Threads: the main thread never waits for app work. The scheduler callback runs on `afkit-scheduler`; power
  actions run on `afkit-power-action` threads (sleep blocks until resume), scheduled kills and the kill hotkey on
  `afkit-kill` threads, hotkey/tray clicker toggles on `afkit-clicker-toggle`. Window and tray work that waits for
  the main thread runs on the `afkit-ui` thread, in posting order; no app lock is held while waiting for the main
  thread.
- Fire → `Power`: `tasks:fired`, then `afkit_power::execute` on its own thread; an error → scheduler `fail` +
  `tasks:failed`. `Kill`: `tasks:fired`, then on its own thread: stop the clicker when `stop_clicker` (before the
  kill, so no click lands on the closing program), `afkit_process::kill`, then `process:killed`. From the stop until
  the kill returns (a graceful close waits up to its timeout) clicker starts from the UI, hotkey or tray are refused
  with `processEnding`; overlapping kills are counted. If the engine does not confirm the stop, the kill still runs
  and `clickerStopped` is `false`.
  Missed → `tasks:missed` only.
- Power warnings: notifications (`tauri-plugin-notification`, RU/EN, e.g. "Выключение через 5 минут. Отменить или
  отложить можно в AFKit.") for the 5 and 1 minute thresholds, the minutes rounded up from the remaining time. The
  30 s threshold shows the `warning` window (≈ 340×150, always on top, no taskbar button, centred in the work area of
  the monitor under the cursor, route `index.html#/warning`), shown without activation (`SetWindowPos` with
  `SWP_NOACTIVATE`, not `WebviewWindow::show`, which would take the focus from the user's app; a click activates it).
  A power task whose deadline passed while the PC slept gets this warning first (scheduler `late_rewarn_ms`). It stays up while that power task is armed with
  ≤ ~31.5 s left; it hides when the task is paused, extended past that, cancelled, fired or replaced, returns when a
  paused task resumes inside the last 30 s, and stays hidden for the countdown once the user closes it (✕ / Alt+F4
  hide it, the next 30 s warning shows it again). The UI in that window finds the task as the active power task.
- Keep-awake: `always`, or `whileArmed` while a power task is armed or paused → `KeepAwake::set(true)`; re-evaluated
  on every task list change and on `keep_awake_set`. It is held off while a fired sleep or hibernation executes, and
  for 2 minutes after a sleep that returned at once (Modern Standby), so it cannot keep the PC in the screen-off
  state.
- Windows created by the app, on first use, off the main thread (creating a webview window on the main thread
  deadlocks on Windows), and hidden instead of closed afterwards: `loupe` (168×196, transparent, click-through, not
  focusable, always on top, no taskbar button, route `#/loupe`) and `warning`. During `capture_point` the
  `afkit-loupe` thread places the loupe 24 px below right of the cursor, flipped to the other side at the monitor's
  right and bottom edges, and streams `loupe:frame` (on movement, and every 250 ms while the cursor rests). Both
  windows are in the `overlays` capability (`core:default`, dragging, hide/close, `store:default`, `log:default`).
- Tray: left click shows, restores and focuses the main window; right click opens the menu — Показать/скрыть окно,
  Кликер: старт/стоп, Отменить таймер питания (only while a power task is active), Выход (RU/EN). Starting the
  clicker from the tray uses the last configuration with a countdown of at least 3 s, so the first click does not
  land on the tray. Tooltip: "AFKit", the clicker state and the nearest task ("Выключение через 01:23:45 (и ещё 1)"),
  updated at most once per second. Three procedural 32×32 icons (graphite dial with a light rim): idle (tick and
  dot), clicker active (lit orange centre), task armed or paused (orange ¾ ring); the clicker icon wins over the
  timer icon.
- Global shortcuts (`tauri-plugin-global-shortcut`, Rust API) are registered only by `hotkeys_apply`, which first
  unregisters AFKit's previous ones and passes the main keys of all valid shortcuts to `HookService::set_ignored_keys`
  (pressing a hotkey never pauses a run that pauses on typing). On press: clicker toggle with the last config (`clicker_set_config` /
  `clicker_start`, else `ClickerConfig::default()`); capture point → `hotkey:capture-point` with the cursor
  position; mini toggle → `hotkey:mini-toggle`; kill foreground → `kill_foreground` → `process:killed` (a refused
  target is reported as one `protected` failure; no foreground window is only logged).
- Close: ✕ (or Alt+F4) on `main` hides it to the tray when close-to-tray is on (default); otherwise it quits like the
  tray's Выход. Quitting while a power task is armed or paused shows the main window and emits `app:quit-requested`;
  `app_quit { handoff: true }` calls `handoff_to_windows` for Shutdown/Restart with the task's `force` and the
  remaining seconds (rounded up; a paused task is handed off with its frozen remaining time), cancels the AFKit task
  and exits. A non-forced task stays non-forced in Windows (applications may ask to save). If the hand-off fails the
  command returns the error and AFKit keeps running. `power_abort_handoff` cancels a handed-off shutdown later. On
  exit any capture is cancelled, the clicker is stopped (no button left down) and keep-awake is released.
- Elevation: `app_relaunch_as_admin` starts the elevated copy with `--wait-pid=<pid>` and, when tasks are active,
  `--restore-tasks=<base64url JSON>` (each task's action, the deadline of an armed one, the remaining time of a
  paused one), then cancels its own tasks and exits. On startup a `--wait-pid=<pid>` (or `--wait-pid <pid>`)
  argument makes the new instance wait (≤ 5 s) for the old one before the single-instance plugin runs; if the old
  one exited, the carried tasks are re-armed as `After` with the same deadline (at least 1 s; paused ones with their
  remaining time, paused). A deadline that passed before the new process started was already performed by the old
  instance and is skipped. A second normal launch shows and focuses the running instance, also when that instance is
  elevated: the elevated instance allows `WM_COPYDATA` into the plugin's window (`ChangeWindowMessageFilterEx`), and a
  normal launch that cannot open the plugin's mutex (access denied: an elevated instance owns it) forwards itself
  with the plugin's message format and exits before the plugin would start a second instance (`instance` module).
- Language: the tray and notifications start in the Windows UI language (Russian or English) until
  `app_set_language`.
- Logging: `tauri-plugin-log` to `%LOCALAPPDATA%\com.ntappw.afkit\logs\afkit.log`, rotated at 1 MB keeping 5 old
  files, local time; level Info (Debug for AFKit's crates in debug builds); stdout too in debug builds. Panics are
  logged with their thread name before the default hook runs.

## Frontend IPC layer

`src/lib/ipc/` is the UI's only door to the backend; UI components never call `invoke` or `listen` directly.

- `types.ts`: TypeScript mirrors of every type above (camelCase; `Option<T>` is `T | null`; numbers for all integer
  widths), the payload types of the events, `TaskInfo<A>` with `PowerTask` / `KillTask` narrowing helpers, and the
  defaults `DEFAULT_CLICKER_CONFIG`, `DEFAULT_KILL_MODE`, `DEFAULT_HOTKEYS`.
- `commands.ts`: one typed wrapper per command (`clickerStart(config)`, `taskExtend(id, ms)`, `appQuit(handoff)`,
  …). Every wrapper rejects with an `IpcError`.
- `errors.ts`: `IpcError extends Error` with `kind` (the union of all crate kinds plus `invalidInput`, `internal` and
  `ipc` for transport failures), `toIpcError`, `isIpcError(value, kind?)`.
- `events.ts`: `EVENTS` (names), `EventPayloads`, a generic `subscribe(event, handler)` and one helper per event
  (`onClickerStatus`, `onTasksChanged`, …, `onQuitRequested`). Each returns an `Unsubscribe` function at once (usable
  as a React effect cleanup, safe to call twice or before registration finished) with a `ready` promise.
  `loupeFrameToImageData(frame)` decodes a loupe frame for a canvas.
- `index.ts` re-exports everything.
