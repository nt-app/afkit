//! Administrator rights: checking them ([`is_elevated`]), relaunching through UAC ([`relaunch_as_admin`]) and
//! letting the new instance wait for the old one to exit ([`wait_for_pid_exit`]).
//!
//! The intended flow (`app_relaunch_as_admin`): the running instance calls [`relaunch_as_admin`] with
//! `--wait-pid=<its pid>` and exits on success; the elevated instance calls [`wait_for_pid_exit`] (≤ 5 s)
//! before the single-instance check, so the two never collide.

use std::marker::PhantomData;

use windows::Win32::Foundation::{
    ERROR_CANCELLED, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HRESULT, Owned, PCWSTR, w};

use crate::PowerError;
use crate::sys::{open_process_token, wide};

/// Whether this process runs elevated (with a full administrator token, `TokenElevation`).
///
/// False for a standard user and for an administrator under UAC without "Run as administrator". Failures to
/// query the token are logged and reported as `false`.
#[must_use]
pub fn is_elevated() -> bool {
    match token_is_elevated() {
        Ok(elevated) => elevated,
        Err(error) => {
            log::warn!("could not query the token elevation: {error}");
            false
        }
    }
}

fn token_is_elevated() -> Result<bool, PowerError> {
    let token = open_process_token(TOKEN_QUERY)?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: `elevation` is a valid, writable TOKEN_ELEVATION and its exact size is passed; `returned` is a
    // valid out-pointer; the token is open with TOKEN_QUERY.
    unsafe {
        GetTokenInformation(
            *token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }
    .map_err(|e| PowerError::os("GetTokenInformation", &e))?;
    Ok(elevation.TokenIsElevated != 0)
}

/// Starts an elevated copy of the current executable with `args` (`ShellExecuteExW`, verb `"runas"`), which
/// shows the UAC prompt. Returns once the new process has been started; it does **not** exit this process.
/// The new process starts in the executable's directory.
///
/// Arguments are quoted for the standard Windows command-line parser (`CommandLineToArgvW` / the Rust and
/// C runtimes), so each one arrives unchanged, spaces and quotes included.
///
/// # Errors
///
/// - [`PowerError::Cancelled`] when the user declines the UAC prompt.
/// - [`PowerError::InvalidArgument`] when an argument contains a NUL character.
/// - [`PowerError::Os`] when the executable path cannot be determined or the launch fails.
pub fn relaunch_as_admin(args: &[String]) -> Result<(), PowerError> {
    let parameters = build_parameters(args)?;
    let exe = std::env::current_exe().map_err(|e| PowerError::Os {
        call: "current_exe",
        code: e.raw_os_error().map_or(0, |c| c as u32),
        message: e.to_string(),
    })?;
    let file = wide(&exe);
    let parameters = (!parameters.is_empty()).then(|| wide(&parameters));
    // The executable's own directory: always reachable when the executable is, unlike the current directory,
    // which may be a mapped network drive the elevated token cannot see.
    let directory = exe.parent().map(wide);

    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: finish the launch before returning (the caller is about to exit). FLAG_NO_UI: report errors
        // to us instead of showing a message box; the UAC prompt itself is not affected.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: parameters
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        lpDirectory: directory
            .as_ref()
            .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    log::info!("relaunching {} as administrator", exe.display());
    let _com = ComApartment::enter();
    // SAFETY: `info` is fully initialised with its correct `cbSize`; every string pointer refers to a
    // NUL-terminated buffer (`file`, `parameters`, `directory`, static literals) that outlives the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(()),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
            log::info!("the UAC prompt was declined");
            Err(PowerError::Cancelled)
        }
        Err(error) => Err(PowerError::os("ShellExecuteExW", &error)),
    }
}

/// Waits up to `timeout_ms` milliseconds for the process `pid` to exit.
///
/// Returns `true` when no process with that id is running at the end: it exited during the wait, had already
/// exited, or never existed. Returns `false` when it is still running after the timeout, when it cannot be
/// waited on (access denied, or pid 0, the idle process), and for the current process's own id.
/// `u32::MAX` (`INFINITE`) waits without a limit. Process ids are reused by Windows, so pass the id of a
/// process that was alive moments ago (such as the instance that started this one), not a stale one.
#[must_use]
pub fn wait_for_pid_exit(pid: u32, timeout_ms: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        log::warn!("wait_for_pid_exit called with the current process id {pid}");
        return false;
    }
    // SAFETY: OpenProcess has no memory-safety preconditions.
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        // SAFETY: OpenProcess succeeded, so the handle is ours and `Owned` closes it exactly once.
        Ok(handle) => unsafe { Owned::new(handle) },
        // No process with this id (any more).
        Err(error) if error.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => return true,
        Err(error) => {
            log::warn!("cannot wait for process {pid}: {error}");
            return false;
        }
    };
    // SAFETY: `handle` is a valid process handle opened with SYNCHRONIZE access.
    match unsafe { WaitForSingleObject(*handle, timeout_ms) } {
        WAIT_OBJECT_0 => true,
        WAIT_TIMEOUT => false,
        other => {
            log::warn!(
                "waiting for process {pid} failed ({:#x}): {}",
                other.0,
                windows::core::Error::from_thread()
            );
            false
        }
    }
}

/// Initialises COM (single-threaded apartment) for the calling thread while alive, as `ShellExecuteExW`
/// requires; leaves an already initialised apartment of either kind alone.
struct ComApartment {
    initialized: bool,
    /// COM initialisation is per thread, so the guard must be dropped on the thread that created it.
    _not_send: PhantomData<*const ()>,
}

impl ComApartment {
    fn enter() -> Self {
        // SAFETY: plain FFI call; when it succeeds (S_OK or S_FALSE) it is balanced by CoUninitialize in Drop,
        // on the same thread (the guard is !Send). RPC_E_CHANGED_MODE (the thread is already in a
        // multithreaded apartment) is an error and leaves nothing to undo.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self {
            initialized: hr.is_ok(),
            _not_send: PhantomData,
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: balances the successful CoInitializeEx in `enter` on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Joins `args` into one command line for `ShellExecuteExW`'s `lpParameters`, quoted so that
/// `CommandLineToArgvW` (and the Rust / C runtimes) split it back into exactly `args`.
pub(crate) fn build_parameters(args: &[String]) -> Result<String, PowerError> {
    let mut line = String::new();
    for (index, arg) in args.iter().enumerate() {
        if arg.contains('\0') {
            return Err(PowerError::InvalidArgument {
                message: format!("argument {index} contains a NUL character"),
            });
        }
        if index > 0 {
            line.push(' ');
        }
        quote_into(arg, &mut line);
    }
    Ok(line)
}

/// Appends `arg`, quoted if needed, following the MSVC runtime rules: backslashes are literal unless they
/// precede a double quote; `2n` backslashes + quote → `n` backslashes and a delimiter, `2n+1` backslashes +
/// quote → `n` backslashes and a literal quote.
fn quote_into(arg: &str, line: &mut String) {
    let needs_quotes = arg.is_empty() || arg.contains([' ', '\t', '\n', '\u{0B}', '"']);
    if !needs_quotes {
        line.push_str(arg);
        return;
    }
    line.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Escape the backslashes before the quote and the quote itself.
                line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                line.push('"');
                backslashes = 0;
            }
            _ => {
                line.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                line.push(c);
            }
        }
    }
    // Trailing backslashes are doubled so they do not escape the closing quote.
    line.extend(std::iter::repeat_n('\\', backslashes * 2));
    line.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    /// Splits a command line the way Windows programs do, via `CommandLineToArgvW`.
    fn split(parameters: &str) -> Vec<String> {
        // A dummy program name first: the first token follows different rules.
        let line = wide(format!("prog.exe {parameters}"));
        let mut count = 0i32;
        // SAFETY: `line` is NUL-terminated; `count` is a valid out-pointer.
        let argv = unsafe { CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count) };
        assert!(!argv.is_null(), "CommandLineToArgvW failed");
        // SAFETY: on success `argv` points to `count` valid NUL-terminated strings.
        let args = unsafe {
            std::slice::from_raw_parts(argv, count as usize)
                .iter()
                .map(|arg| arg.to_string().expect("valid UTF-16"))
                .collect::<Vec<_>>()
        };
        // SAFETY: `argv` was allocated by CommandLineToArgvW with LocalAlloc and is freed once.
        let _ = unsafe { LocalFree(Some(HLOCAL(argv.cast()))) };
        args[1..].to_vec()
    }

    fn round_trip(args: &[&str]) {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let line = build_parameters(&owned).expect("valid arguments");
        assert_eq!(split(&line), owned, "command line: {line}");
    }

    #[test]
    fn plain_arguments_are_not_quoted() {
        let args = ["--wait-pid=1234".to_owned(), r"C:\dir\".to_owned()];
        assert_eq!(build_parameters(&args).unwrap(), r"--wait-pid=1234 C:\dir\");
        round_trip(&["--wait-pid=1234", "--minimized", r"C:\path\file.txt", r"a\\b"]);
    }

    #[test]
    fn empty_list_gives_empty_parameters() {
        assert_eq!(build_parameters(&[]).unwrap(), "");
    }

    #[test]
    fn spaces_tabs_and_empty_arguments_are_quoted() {
        assert_eq!(build_parameters(&[String::new()]).unwrap(), "\"\"");
        assert_eq!(
            build_parameters(&["a b".to_owned()]).unwrap(),
            "\"a b\""
        );
        round_trip(&["", "a b", "tab\there", "new\nline", "vt\u{0B}x", "  ", ""]);
    }

    #[test]
    fn quotes_and_backslashes_survive() {
        round_trip(&[
            r#"say "hi""#,
            r#"""#,
            r#"\""#,
            r#"\\""#,
            r#"a\"b"#,
            r#"a\\"b"#,
            r"C:\Program Files\AFKit\",
            r"C:\Program Files\AFKit\\",
            r"\\server\share\dir with space\",
            r#"x"y z"#,
            r#""quoted""#,
        ]);
        assert_eq!(
            build_parameters(&[r"C:\Program Files\".to_owned()]).unwrap(),
            r#""C:\Program Files\\""#
        );
        assert_eq!(
            build_parameters(&[r#"a\"b"#.to_owned()]).unwrap(),
            r#""a\\\"b""#
        );
    }

    #[test]
    fn unicode_survives() {
        round_trip(&["Привет мир", "日本語", "emoji 😀", "--path=C:\\Пользователи\\Иван\\"]);
    }

    #[test]
    fn nul_characters_are_rejected() {
        let error = build_parameters(&["ok".to_owned(), "bad\0arg".to_owned()]).unwrap_err();
        assert_eq!(
            error,
            PowerError::InvalidArgument {
                message: "argument 1 contains a NUL character".to_owned()
            }
        );
    }

    #[test]
    fn is_elevated_is_stable() {
        let elevated = is_elevated();
        eprintln!("test process elevated: {elevated}");
        assert_eq!(elevated, is_elevated());
        assert_eq!(token_is_elevated().expect("query works"), elevated);
    }

    /// A hidden `ping` that runs for about `seconds` seconds; only processes spawned here are ever ended.
    fn spawn_ping(seconds: u32) -> Child {
        Command::new("ping")
            .args(["-n", &seconds.to_string(), "127.0.0.1"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ping")
    }

    #[test]
    fn returns_true_for_an_exited_process() {
        let mut child = spawn_ping(1);
        child.wait().expect("ping exits");
        // `child` still holds its handle, so the id cannot be reused yet.
        assert!(wait_for_pid_exit(child.id(), 0));
        assert!(wait_for_pid_exit(child.id(), 1000));
    }

    #[test]
    fn returns_false_while_the_process_keeps_running() {
        let mut child = spawn_ping(60);
        let started = Instant::now();
        assert!(!wait_for_pid_exit(child.id(), 200));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(150), "{waited:?}");
        assert!(waited < Duration::from_secs(10), "{waited:?}");
        assert!(!wait_for_pid_exit(child.id(), 0), "zero timeout only polls");

        child.kill().expect("kill our own ping");
        assert!(wait_for_pid_exit(child.id(), 5000));
        child.wait().expect("reap");
    }

    #[test]
    fn returns_true_when_the_process_exits_during_the_wait() {
        let mut child = spawn_ping(2);
        let started = Instant::now();
        assert!(wait_for_pid_exit(child.id(), 30_000));
        assert!(started.elapsed() < Duration::from_secs(20));
        child.wait().expect("reap");
    }

    #[test]
    fn missing_process_counts_as_exited() {
        // Process ids are multiples of 4 well below this.
        assert!(wait_for_pid_exit(0xFFFF_FFF0, 1000));
    }

    #[test]
    fn idle_and_own_process_cannot_be_waited_on() {
        let started = Instant::now();
        assert!(!wait_for_pid_exit(0, 5000));
        assert!(!wait_for_pid_exit(std::process::id(), 5000));
        assert!(started.elapsed() < Duration::from_secs(1), "returned without waiting");
    }

    #[test]
    fn com_apartment_guard_nests() {
        // Entering twice on one thread and leaving in reverse order is balanced.
        let outer = ComApartment::enter();
        let inner = ComApartment::enter();
        drop(inner);
        drop(outer);
        // A thread that already has a multithreaded apartment is left alone.
        std::thread::spawn(|| {
            // SAFETY: plain FFI call, balanced below.
            let hr = unsafe {
                CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED)
            };
            assert!(hr.is_ok());
            let guard = ComApartment::enter();
            assert!(!guard.initialized, "RPC_E_CHANGED_MODE leaves the MTA alone");
            drop(guard);
            // SAFETY: balances the CoInitializeEx above on the same thread.
            unsafe { CoUninitialize() };
        })
        .join()
        .expect("thread");
    }
}
