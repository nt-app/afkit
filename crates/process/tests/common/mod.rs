//! Helpers shared by the integration tests.
//!
//! Safety rules (docs/ARCHITECTURE.md): tests end only processes they started themselves. Every process ended
//! here is a uniquely named copy of `PING.EXE` (`afkit_test_<pid>_<n>.exe`), a uniquely named copy of this test
//! binary, or this test binary started as a child, so no user process can match a PID or name used by a test.
//! Cleanup goes through process handles the test holds, so a PID reused by Windows is never hit.

#![allow(dead_code)] // each test binary uses a different subset

use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, TranslateMessage, WM_CLOSE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WS_VISIBLE,
};
use windows::core::{BOOL, Owned, PWSTR, w};

/// An `own_pid` that matches no process, so the test's own children may be ended.
pub const NOT_OWN: u32 = u32::MAX;
/// A PID that never exists (PIDs are multiples of 4 far below this).
pub const MISSING_PID: u32 = u32::MAX - 3;

/// Environment variable that turns this test binary into a helper process.
const HELPER_ENV: &str = "AFKIT_PROCESS_TEST_HELPER";
/// Title of the helper's window.
pub const HELPER_TITLE: &str = "afkit-process test helper";

/// Where the 1×1 window of helper `pid` sits: far outside every monitor, so the user never sees it, and
/// distinct per process, so helpers of concurrent test runs do not cover each other.
pub fn helper_position(pid: u32) -> (i32, i32) {
    (-20_000 - ((pid / 4) % 4_000) as i32, -20_000)
}
/// Longest lifetime of any helper process, in case a test dies before cleaning up.
const HELPER_LIFETIME: Duration = Duration::from_secs(60);

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub fn system32(file: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join(file)
}

/// A unique path `<temp>\afkit-process-tests\afkit_test_<pid>_<n>.exe`.
fn unique_exe_path() -> PathBuf {
    let dir = std::env::temp_dir().join("afkit-process-tests");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    dir.join(format!("afkit_test_{}_{n}.exe", std::process::id()))
}

/// A uniquely named copy of an executable, deleted on drop (declare it before the processes it runs).
pub struct TestExe {
    path: PathBuf,
}

impl TestExe {
    /// A copy of `PING.EXE`.
    pub fn ping() -> Self {
        Self::copy_of(&system32("PING.EXE"))
    }

    /// A copy of this test binary (its helper modes work from the copy too).
    pub fn this_binary() -> Self {
        Self::copy_of(&std::env::current_exe().expect("current exe"))
    }

    fn copy_of(source: &Path) -> Self {
        let path = unique_exe_path();
        std::fs::copy(source, &path)
            .unwrap_or_else(|e| panic!("copy {} → {}: {e}", source.display(), path.display()));
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// File name, e.g. `afkit_test_123_0.exe`.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    /// Runs this ping copy hidden for about a minute.
    pub fn spawn_ping(&self) -> Spawned {
        spawn_hidden(Command::new(&self.path).args(["-n", "60", "127.0.0.1"]))
    }
}

impl Drop for TestExe {
    fn drop(&mut self) {
        // The image stays locked for a moment after its last process exits.
        for _ in 0..100 {
            if std::fs::remove_file(&self.path).is_ok() || !self.path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A process started by the test; ended through its own handle on drop if still running.
pub struct Spawned {
    child: Child,
}

impl Spawned {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Waits for the process to exit; `None` on timeout.
    pub fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// Starts `command` without a console window and with null standard streams.
pub fn spawn_hidden(command: &mut Command) -> Spawned {
    let child = command
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn test process");
    Spawned { child }
}

/// A hidden `cmd.exe` that runs the ping copy `exe` as its child.
pub fn spawn_cmd_running(exe: &TestExe) -> Spawned {
    // /d skips AutoRun commands; the outer quotes are stripped by cmd, the inner ones protect the path.
    let line = format!("/d /c \"\"{}\" -n 60 127.0.0.1\"", exe.path().display());
    spawn_hidden(Command::new(system32("cmd.exe")).raw_arg(line))
}

/// One toolhelp row: (pid, parent pid, exe name).
pub fn process_table() -> Vec<(u32, u32, String)> {
    // SAFETY: plain FFI call; the handle is owned right below.
    let snapshot =
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.expect("toolhelp snapshot");
    // SAFETY: we own the snapshot handle.
    let snapshot = unsafe { Owned::new(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut rows = Vec::new();
    // SAFETY: `entry` is a writable PROCESSENTRY32W with dwSize set.
    let mut more = unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        rows.push((
            entry.th32ProcessID,
            entry.th32ParentProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..len]),
        ));
        // SAFETY: as above.
        more = unsafe { Process32NextW(*snapshot, &mut entry) }.is_ok();
    }
    rows
}

/// PIDs of processes called `name` (case-insensitive).
pub fn pids_named(name: &str) -> Vec<u32> {
    process_table()
        .into_iter()
        .filter(|(_, _, n)| n.eq_ignore_ascii_case(name))
        .map(|(pid, _, _)| pid)
        .collect()
}

/// Waits for a child of `parent` called `name`.
pub fn find_child(parent: u32, name: &str, timeout: Duration) -> Option<u32> {
    let deadline = Instant::now() + timeout;
    loop {
        let found = process_table()
            .into_iter()
            .find(|(_, ppid, n)| *ppid == parent && n.eq_ignore_ascii_case(name))
            .map(|(pid, _, _)| pid);
        if found.is_some() || Instant::now() >= deadline {
            return found;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits until `count` processes called `name` run.
pub fn wait_for_instances(name: &str, count: usize, timeout: Duration) -> Vec<u32> {
    let deadline = Instant::now() + timeout;
    loop {
        let pids = pids_named(name);
        if pids.len() >= count || Instant::now() >= deadline {
            return pids;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// All descendants of `pid` by parent PID (good enough for a tree the test just built).
pub fn descendants_of(pid: u32) -> HashSet<u32> {
    let table = process_table();
    let mut found = HashSet::new();
    let mut frontier = vec![pid];
    while let Some(parent) = frontier.pop() {
        for (child, ppid, _) in &table {
            if *ppid == parent && *child != parent && found.insert(*child) {
                frontier.push(*child);
            }
        }
    }
    found
}

/// A handle to a process the test started indirectly (e.g. the child of its `cmd.exe`), verified by image path.
/// Terminated on drop if still running; the handle pins the process, so a reused PID is never hit.
pub struct OwnedProcess {
    handle: Owned<HANDLE>,
}

impl OwnedProcess {
    /// Opens `pid` only if its image is `expected` (our unique copy).
    pub fn open_verified(pid: u32, expected: &Path) -> Option<Self> {
        let rights = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: plain FFI call; the handle is owned right below.
        let handle = unsafe { OpenProcess(rights, false, pid) }.ok()?;
        // SAFETY: OpenProcess returned a new handle that only this value closes.
        let handle = unsafe { Owned::new(handle) };
        let mut buffer = vec![0u16; 1024];
        let mut len = buffer.len() as u32;
        // SAFETY: `buffer` holds `len` writable units.
        unsafe {
            QueryFullProcessImageNameW(
                *handle,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()?;
        let image = PathBuf::from(String::from_utf16_lossy(&buffer[..len as usize]));
        let same = image
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy());
        same.then_some(Self { handle })
    }

    pub fn is_running(&self) -> bool {
        !self.wait(Duration::ZERO)
    }

    /// Waits for exit; `true` if it exited within `timeout`.
    pub fn wait(&self, timeout: Duration) -> bool {
        // SAFETY: bounded wait on our handle.
        let outcome = unsafe { WaitForSingleObject(*self.handle, timeout.as_millis() as u32) };
        outcome == WAIT_OBJECT_0
    }
}

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        if self.is_running() {
            // SAFETY: the handle pins the verified test process; terminating it cannot hit anything else.
            let _ = unsafe { TerminateProcess(*self.handle, 99) };
            self.wait(Duration::from_secs(5));
        }
    }
}

/// What a helper process does.
#[derive(Clone, Copy, Debug)]
pub enum HelperMode {
    /// Shows an off-screen window and exits with code 0 once it is closed by `WM_CLOSE`.
    Polite,
    /// Shows an off-screen window and ignores `WM_CLOSE`.
    Stubborn,
    /// Starts a helper of the same executable with `depth - 1`, then sleeps (a chain of same-named processes).
    Nest(u32),
}

impl HelperMode {
    fn encode(self) -> String {
        match self {
            Self::Polite => "polite".into(),
            Self::Stubborn => "stubborn".into(),
            Self::Nest(depth) => format!("nest:{depth}"),
        }
    }
}

/// Starts `exe` (this test binary or a copy of it) as a helper process.
pub fn spawn_helper(exe: &Path, mode: HelperMode) -> Spawned {
    spawn_hidden(
        Command::new(exe)
            .args([
                "--exact",
                "common::helper_process",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(HELPER_ENV, mode.encode()),
    )
}

/// Starts this test binary as a window helper.
pub fn spawn_window_helper(mode: HelperMode) -> Spawned {
    spawn_helper(&std::env::current_exe().expect("current exe"), mode)
}

/// Waits for a visible helper window of `pid`.
pub fn wait_for_helper_window(pid: u32, timeout: Duration) -> Option<HWND> {
    let deadline = Instant::now() + timeout;
    loop {
        let found = visible_windows_of(pid)
            .into_iter()
            .find(|(_, title)| title == HELPER_TITLE)
            .map(|(hwnd, _)| hwnd);
        if found.is_some() || Instant::now() >= deadline {
            return found;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Visible top-level windows of `pid` with their titles.
fn visible_windows_of(pid: u32) -> Vec<(HWND, String)> {
    struct Search {
        pid: u32,
        found: Vec<(HWND, String)>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` carries the `&mut Search` below for the duration of EnumWindows.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
        // SAFETY: plain query.
        if pid == search.pid && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            let mut buffer = [0u16; 256];
            // SAFETY: another process's window: GetWindowTextW reads the caption without sending messages.
            let len = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
            search
                .found
                .push((hwnd, String::from_utf16_lossy(&buffer[..len])));
        }
        BOOL(1)
    }
    let mut search = Search {
        pid,
        found: Vec::new(),
    };
    // SAFETY: the callback only uses `search` through LPARAM while EnumWindows runs.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    search.found
}

/// Body of the helper processes; does nothing in a normal test run.
#[test]
#[ignore = "body of the helper processes started by other tests"]
fn helper_process() {
    let Ok(mode) = std::env::var(HELPER_ENV) else {
        return;
    };
    if let Some(depth) = mode.strip_prefix("nest:") {
        let depth: u32 = depth.parse().unwrap_or(0);
        let _child = (depth > 0).then(|| {
            spawn_helper(
                &std::env::current_exe().expect("current exe"),
                HelperMode::Nest(depth - 1),
            )
        });
        std::thread::sleep(HELPER_LIFETIME);
        // `_child` is never dropped: the process exits here and the child keeps its own lifetime limit.
        std::process::exit(4);
    }
    run_window(mode == "stubborn");
}

/// Shows a 1×1 tool window far off-screen (no taskbar button, never activated) and pumps messages.
fn run_window(ignore_close: bool) -> ! {
    let (x, y) = helper_position(std::process::id());
    // SAFETY: creates a window of the predefined STATIC class on this thread; the strings are static.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("afkit-process test helper"),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            1,
            1,
            None,
            None,
            None,
            None,
        )
    }
    .expect("create helper window");
    let deadline = Instant::now() + HELPER_LIFETIME;
    let mut message = MSG::default();
    while Instant::now() < deadline {
        // SAFETY: standard message pump on the window's own thread.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if ignore_close && message.message == WM_CLOSE {
                continue;
            }
            // SAFETY: `message` was filled by PeekMessageW.
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        // SAFETY: plain query; the STATIC window destroys itself on WM_CLOSE.
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            std::process::exit(0);
        }
        // SAFETY: waits for input or 100 ms, no handles involved.
        unsafe { MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT) };
    }
    std::process::exit(3);
}
