//! Safe wrappers over the Win32 process APIs: the toolhelp snapshot and an owned process handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, FILETIME, HANDLE,
    STILL_ACTIVE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::core::{HRESULT, Owned, PWSTR};

use crate::ProcessError;

/// Exit code given to terminated processes (the same as `taskkill /f`).
const TERMINATED_EXIT_CODE: u32 = 1;
/// Poll interval when a handle cannot be waited on (no `SYNCHRONIZE` right).
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// Longest single wait; keeps clear of `INFINITE` (`u32::MAX`).
const MAX_WAIT_MS: u128 = 0x7FFF_FFFF;

/// Read-only access that works across integrity levels (elevated and most service processes).
pub(crate) const QUERY: PROCESS_ACCESS_RIGHTS = PROCESS_QUERY_LIMITED_INFORMATION;
/// Rights tried in order when ending a process: full, then enough to wait for a graceful exit, then query only.
pub(crate) const KILL_RIGHTS: [PROCESS_ACCESS_RIGHTS; 3] = [
    PROCESS_ACCESS_RIGHTS(
        PROCESS_TERMINATE.0 | PROCESS_SYNCHRONIZE.0 | PROCESS_QUERY_LIMITED_INFORMATION.0,
    ),
    PROCESS_ACCESS_RIGHTS(PROCESS_SYNCHRONIZE.0 | PROCESS_QUERY_LIMITED_INFORMATION.0),
    PROCESS_QUERY_LIMITED_INFORMATION,
];
/// Rights tried in order when listing: the first one also proves the process could be ended.
pub(crate) const LIST_RIGHTS: [PROCESS_ACCESS_RIGHTS; 2] = [
    PROCESS_ACCESS_RIGHTS(PROCESS_TERMINATE.0 | PROCESS_QUERY_LIMITED_INFORMATION.0),
    PROCESS_QUERY_LIMITED_INFORMATION,
];

/// Set once `PROCESS_MEMORY_COUNTERS_EX2` turned out to be unsupported (older Windows 10 builds).
static EX2_UNSUPPORTED: AtomicBool = AtomicBool::new(false);

/// One process from the toolhelp snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

/// All live processes (toolhelp snapshot). Entries without threads (already exited) are skipped.
pub(crate) fn process_entries() -> Result<Vec<ProcEntry>, ProcessError> {
    // SAFETY: plain FFI call without pointer arguments; ownership of the handle is taken right below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| ProcessError::os("CreateToolhelp32Snapshot", &e))?;
    // SAFETY: the snapshot handle is ours alone; `Owned` closes it exactly once.
    let snapshot = unsafe { Owned::new(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut entries = Vec::with_capacity(512);
    // SAFETY: `entry` is a writable PROCESSENTRY32W with `dwSize` set, as the API requires.
    let mut more = unsafe { Process32FirstW(*snapshot, &mut entry) }.is_ok();
    while more {
        if entry.cntThreads > 0 {
            entries.push(ProcEntry {
                pid: entry.th32ProcessID,
                ppid: entry.th32ParentProcessID,
                name: wide_to_string(&entry.szExeFile),
            });
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(*snapshot, &mut entry) }.is_ok();
    }
    Ok(entries)
}

/// UTF-16 up to the first NUL (or the whole slice) as a `String`.
pub(crate) fn wide_to_string(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

/// NUL-terminated UTF-16 for Win32 calls.
pub(crate) fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `Instant::now() + timeout_ms`, saturating far in the future instead of overflowing.
pub(crate) fn deadline_after(timeout_ms: u64) -> Instant {
    let now = Instant::now();
    now.checked_add(Duration::from_millis(timeout_ms))
        .or_else(|| now.checked_add(Duration::from_secs(365 * 24 * 60 * 60)))
        .unwrap_or(now)
}

fn filetime_to_u64(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// 100 ns intervals between the FILETIME epoch (1601-01-01) and the Unix epoch (1970-01-01).
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// A FILETIME value as Unix epoch milliseconds (0 for times before 1970). Process creation times change at
/// clock-tick granularity, so nothing that tells two processes apart is lost, and the value fits a JS number.
pub(crate) fn filetime_to_unix_ms(time: u64) -> u64 {
    time.saturating_sub(FILETIME_UNIX_EPOCH) / 10_000
}

/// Why a process could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenFailure {
    /// There is no process with this PID (any more).
    Gone,
    /// The process exists but the requested rights are denied.
    Denied,
    /// Any other error, with the system message.
    Other(String),
}

fn classify(error: &windows::core::Error) -> OpenFailure {
    let code = error.code();
    if code == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) {
        OpenFailure::Gone
    } else if code == HRESULT::from_win32(ERROR_ACCESS_DENIED.0) {
        OpenFailure::Denied
    } else {
        OpenFailure::Other(error.message())
    }
}

/// `true` when a Windows error means "access denied".
pub(crate) fn is_access_denied(error: &windows::core::Error) -> bool {
    error.code() == HRESULT::from_win32(ERROR_ACCESS_DENIED.0)
}

/// An open process handle, closed on drop. Holding it also keeps the PID from being reused.
pub(crate) struct Process {
    handle: Owned<HANDLE>,
    rights: PROCESS_ACCESS_RIGHTS,
}

impl Process {
    /// Opens `pid` with exactly `rights`.
    pub(crate) fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, OpenFailure> {
        // SAFETY: plain FFI call; ownership of the returned handle is taken right below.
        let handle = unsafe { OpenProcess(rights, false, pid) }.map_err(|e| classify(&e))?;
        Ok(Self {
            // SAFETY: OpenProcess returned a new handle that only this value closes.
            handle: unsafe { Owned::new(handle) },
            rights,
        })
    }

    /// Opens `pid` with the first of `levels` that is granted. Stops early when the process does not exist.
    pub(crate) fn open_first(
        pid: u32,
        levels: &[PROCESS_ACCESS_RIGHTS],
    ) -> Result<Self, OpenFailure> {
        let mut last = OpenFailure::Denied;
        for &rights in levels {
            match Self::open(pid, rights) {
                Ok(process) => return Ok(process),
                Err(OpenFailure::Gone) => return Err(OpenFailure::Gone),
                Err(other) => last = other,
            }
        }
        Err(last)
    }

    /// Whether the handle allows `TerminateProcess`.
    pub(crate) fn can_terminate(&self) -> bool {
        self.rights.contains(PROCESS_TERMINATE)
    }

    fn can_wait(&self) -> bool {
        self.rights.contains(PROCESS_SYNCHRONIZE)
    }

    /// Creation time as a `FILETIME` value.
    pub(crate) fn creation_time(&self) -> Option<u64> {
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: four valid, writable FILETIME out pointers; the handle has PROCESS_QUERY_LIMITED_INFORMATION.
        unsafe {
            GetProcessTimes(
                *self.handle,
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        }
        .ok()?;
        Some(filetime_to_u64(created))
    }

    /// Full Win32 path of the executable.
    pub(crate) fn image_path(&self) -> Option<String> {
        for capacity in [1024_usize, 32 * 1024] {
            let mut buffer = vec![0u16; capacity];
            let mut len = capacity as u32;
            // SAFETY: `buffer` holds `len` writable UTF-16 units; on success `len` is set to the length written.
            let result = unsafe {
                QueryFullProcessImageNameW(
                    *self.handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(buffer.as_mut_ptr()),
                    &mut len,
                )
            };
            match result {
                Ok(()) => {
                    let path = String::from_utf16_lossy(&buffer[..(len as usize).min(capacity)]);
                    return (!path.is_empty()).then_some(path);
                }
                Err(error) if error.code() == HRESULT::from_win32(ERROR_INSUFFICIENT_BUFFER.0) => {
                    continue;
                }
                Err(_) => return None,
            }
        }
        None
    }

    /// Private working set in bytes (Task Manager's "Memory" column).
    ///
    /// Uses `PROCESS_MEMORY_COUNTERS_EX2`; where Windows does not support it (Windows 10 builds before the
    /// structure was introduced) falls back to the private commit (`PrivateUsage`).
    pub(crate) fn private_working_set(&self) -> Option<u64> {
        if !EX2_UNSUPPORTED.load(Ordering::Relaxed) {
            let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
                cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
                PrivateWorkingSetSize: usize::MAX,
                ..Default::default()
            };
            // SAFETY: `counters` is a writable PROCESS_MEMORY_COUNTERS_EX2 and `cb` holds its exact size.
            let ok = unsafe {
                K32GetProcessMemoryInfo(
                    *self.handle,
                    (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                    counters.cb,
                )
            }
            .as_bool();
            if ok {
                if counters.PrivateWorkingSetSize != usize::MAX {
                    return Some(counters.PrivateWorkingSetSize as u64);
                }
                // Accepted the size but did not fill the EX2 fields: an older kernel.
                EX2_UNSUPPORTED.store(true, Ordering::Relaxed);
                return Some(counters.PrivateUsage as u64);
            }
        }
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: `counters` is a writable PROCESS_MEMORY_COUNTERS_EX and `cb` holds its exact size.
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                *self.handle,
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
        }
        .as_bool();
        if !ok {
            return None;
        }
        if !EX2_UNSUPPORTED.load(Ordering::Relaxed) {
            // EX works where EX2 just failed on the same handle: EX2 is not supported here.
            log::debug!(
                "PROCESS_MEMORY_COUNTERS_EX2 unsupported; reporting private commit instead"
            );
            EX2_UNSUPPORTED.store(true, Ordering::Relaxed);
        }
        Some(counters.PrivateUsage as u64)
    }

    /// `true` once the process has exited.
    pub(crate) fn has_exited(&self) -> bool {
        if self.can_wait() {
            // SAFETY: zero-timeout wait on a handle we own that has SYNCHRONIZE access.
            return unsafe { WaitForSingleObject(*self.handle, 0) } == WAIT_OBJECT_0;
        }
        let mut code = 0u32;
        // SAFETY: `code` is a valid out pointer; the handle has PROCESS_QUERY_LIMITED_INFORMATION.
        unsafe { GetExitCodeProcess(*self.handle, &mut code) }.is_ok()
            && code != STILL_ACTIVE.0 as u32
    }

    /// Waits until the process exits or `deadline` passes; `true` if it exited.
    pub(crate) fn wait_until(&self, deadline: Instant) -> bool {
        loop {
            if self.has_exited() {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining = deadline - now;
            if self.can_wait() {
                let ms = remaining.as_millis().clamp(1, MAX_WAIT_MS) as u32;
                // SAFETY: bounded wait on a handle we own that has SYNCHRONIZE access.
                let outcome = unsafe { WaitForSingleObject(*self.handle, ms) };
                if outcome == WAIT_OBJECT_0 {
                    return true;
                }
                if outcome != WAIT_TIMEOUT {
                    std::thread::sleep(POLL_INTERVAL.min(remaining));
                }
            } else {
                std::thread::sleep(POLL_INTERVAL.min(remaining));
            }
        }
    }

    /// Starts terminating the process (asynchronous; see [`Process::wait_until`]).
    pub(crate) fn terminate(&self) -> windows::core::Result<()> {
        // SAFETY: plain FFI call on a handle we own; Windows checks the PROCESS_TERMINATE right.
        unsafe { TerminateProcess(*self.handle, TERMINATED_EXIT_CODE) }
    }
}

/// Creation time of `pid`, or `None` when it cannot be opened for query.
pub(crate) fn creation_time_of(pid: u32) -> Option<u64> {
    Process::open(pid, QUERY).ok()?.creation_time()
}

/// When process `pid` was started, in Unix epoch milliseconds; `None` when there is no such process or it
/// cannot even be opened for query (protected system processes).
///
/// Together with the PID this identifies a process: a PID that Windows hands to a new process gets a later
/// creation time. Pass it as `created_ms` of [`KillTarget::Pid`](crate::KillTarget::Pid) so [`kill`](crate::kill)
/// never ends a process that merely reuses the PID.
pub fn process_created_ms(pid: u32) -> Option<u64> {
    let process = Process::open(pid, QUERY).ok()?;
    if process.has_exited() {
        return None;
    }
    process.creation_time().map(filetime_to_unix_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_round_trip() {
        let wide = to_wide("chrome.exe");
        assert_eq!(wide.last(), Some(&0));
        assert_eq!(wide_to_string(&wide), "chrome.exe");
        assert_eq!(wide_to_string(&[0x41, 0x42]), "AB");
        assert_eq!(wide_to_string(&[0x41, 0, 0x42]), "A");
        assert_eq!(wide_to_string(&[]), "");
        assert_eq!(wide_to_string(&to_wide("Программа")), "Программа");
    }

    #[test]
    fn filetime_conversion() {
        let time = FILETIME {
            dwLowDateTime: 2,
            dwHighDateTime: 1,
        };
        assert_eq!(filetime_to_u64(time), (1u64 << 32) | 2);
        assert_eq!(filetime_to_unix_ms(FILETIME_UNIX_EPOCH), 0);
        assert_eq!(filetime_to_unix_ms(0), 0);
        // 2026-11-19T00:00:00Z.
        assert_eq!(
            filetime_to_unix_ms(FILETIME_UNIX_EPOCH + 1_795_046_400_000 * 10_000 + 9_999),
            1_795_046_400_000
        );
        assert!(filetime_to_unix_ms(u64::MAX) < (1u64 << 53));
    }

    #[test]
    fn own_creation_time_in_unix_ms() {
        let own = process_created_ms(std::process::id()).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert!(own <= now && now - own < 24 * 60 * 60 * 1000, "{own} vs {now}");
        assert_eq!(
            Some(own),
            creation_time_of(std::process::id()).map(filetime_to_unix_ms)
        );
        assert_eq!(process_created_ms(u32::MAX - 3), None);
        assert_eq!(process_created_ms(0), None);
    }

    #[test]
    fn deadline_never_overflows() {
        let before = Instant::now();
        assert!(deadline_after(0) >= before);
        assert!(deadline_after(1_000) >= before + Duration::from_millis(1_000));
        assert!(deadline_after(u64::MAX) > before + Duration::from_secs(24 * 60 * 60));
    }

    #[test]
    fn rights_levels_are_ordered_from_strongest() {
        assert!(KILL_RIGHTS[0].contains(PROCESS_TERMINATE));
        assert!(KILL_RIGHTS[0].contains(PROCESS_SYNCHRONIZE));
        assert!(!KILL_RIGHTS[1].contains(PROCESS_TERMINATE));
        assert!(KILL_RIGHTS[1].contains(PROCESS_SYNCHRONIZE));
        assert_eq!(KILL_RIGHTS[2], PROCESS_QUERY_LIMITED_INFORMATION);
        assert!(LIST_RIGHTS[0].contains(PROCESS_TERMINATE));
        assert_eq!(LIST_RIGHTS[1], PROCESS_QUERY_LIMITED_INFORMATION);
    }

    #[test]
    fn toolhelp_lists_this_process_and_system() {
        let entries = process_entries().unwrap();
        let own = std::process::id();
        let me = entries
            .iter()
            .find(|e| e.pid == own)
            .expect("own process listed");
        assert!(me.name.to_lowercase().ends_with(".exe"), "{}", me.name);
        assert!(entries.iter().any(|e| e.pid == 4), "System (PID 4) listed");
    }

    #[test]
    fn own_process_can_be_inspected() {
        let own = Process::open(std::process::id(), QUERY).unwrap();
        assert!(!own.can_terminate());
        assert!(!own.has_exited());
        let created = own.creation_time().unwrap();
        // 2020-01-01 is about 1.32e17 × 100 ns after 1601-01-01, the FILETIME epoch.
        assert!(created > 132_000_000_000_000_000, "{created}");
        let path = own.image_path().unwrap();
        assert!(std::path::Path::new(&path).is_absolute(), "{path}");
        assert!(own.private_working_set().unwrap() > 0);
        assert_eq!(creation_time_of(std::process::id()), Some(created));
    }

    #[test]
    fn private_working_set_is_part_of_the_working_set() {
        let own = Process::open(std::process::id(), QUERY).unwrap();
        let private = own.private_working_set().unwrap();
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: `counters` is a writable PROCESS_MEMORY_COUNTERS_EX and `cb` holds its exact size.
        let ok = unsafe {
            K32GetProcessMemoryInfo(*own.handle, (&raw mut counters).cast(), counters.cb)
        };
        assert!(ok.as_bool());
        assert!(private > 0);
        if !EX2_UNSUPPORTED.load(Ordering::Relaxed) {
            // Only the EX2 value is a working-set figure; the fallback (private commit) may exceed it.
            assert!(
                private as usize <= counters.WorkingSetSize,
                "{private} > {}",
                counters.WorkingSetSize
            );
        }
    }

    #[test]
    fn opening_missing_or_system_processes_fails_cleanly() {
        // PIDs are multiples of 4 well below this value.
        assert_eq!(
            Process::open(u32::MAX - 3, QUERY).err(),
            Some(OpenFailure::Gone)
        );
        assert_eq!(
            Process::open_first(u32::MAX - 3, &KILL_RIGHTS).err(),
            Some(OpenFailure::Gone)
        );
        assert!(creation_time_of(u32::MAX - 3).is_none());
        // PID 0 is the idle pseudo process; it can never be opened.
        assert!(Process::open(0, QUERY).is_err());
    }
}
