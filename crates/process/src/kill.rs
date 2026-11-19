//! Ending processes: graceful (`WM_CLOSE`, wait, terminate), forced, whole trees, and the
//! "kill the foreground window's process" hotkey.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::protect::{eq_ignore_case, file_name, is_protected, is_shell, name_matches};
use crate::sys::{self, KILL_RIGHTS, OpenFailure, ProcEntry, Process};
use crate::toplevel::{self, foreground_owner};
use crate::tree::{self, ChildIndex, OrderItem, Visit};
use crate::{
    KillFailure, KillFailureReason, KillMode, KillReport, KillTarget, ProcessError, WindowOwner,
};

/// How long a terminated process may take to actually exit before it is reported as `StillRunning`.
const TERMINATE_CONFIRM: Duration = Duration::from_secs(5);
/// When `TerminateProcess` fails, how long to wait in case the process was already exiting.
const EXITING_GRACE: Duration = Duration::from_millis(500);
/// Hosts the frames of every UWP app; ending it closes all of them, so the hotkey never does.
const UWP_FRAME_HOST: &str = "ApplicationFrameHost.exe";

/// Ends processes and reports what happened. Blocking: the graceful mode waits up to its timeout, so call it off
/// the UI thread.
///
/// * `target`: one PID, or every process with a matching executable name (case-insensitive; see
///   [`KillTarget::Name`]).
/// * `mode`: [`KillMode::Graceful`] posts `WM_CLOSE` to the visible top-level windows of all processes being
///   ended (for a UWP app: its frame window), waits up to `timeout_ms` in total for those processes to exit,
///   then terminates whatever is still running. Processes without visible windows are not waited for; when
///   other processes of the same call have windows, they are terminated after that wait, so a multi-process app
///   (a browser and its helpers) can shut down by itself first. [`KillMode::Force`] terminates at once.
/// * `tree`: also end all descendants. Parent links are verified with creation times, so a PID reused by an
///   unrelated process is never taken for a child. A descendant that cannot even be opened for query (another
///   user's service) cannot be verified and is left alone, unreported, together with its own children.
/// * `own_pid`: AFKit's PID. It and its own descendants (e.g. WebView2) are never touched, nor are protected
///   processes ([`is_protected`]); they are reported as [`KillFailureReason::Protected`] and their subtrees are
///   left alone.
///
/// Processes are ended children first, and `ended` lists them in that order. A target that matches nothing is
/// reported as one [`KillFailureReason::NotFound`] failure (PID 0 for a name).
pub fn kill(target: &KillTarget, mode: &KillMode, tree: bool, own_pid: u32) -> KillReport {
    let started = Instant::now();
    let mut report = KillReport::default();
    let entries = match sys::process_entries() {
        Ok(entries) => entries,
        Err(error) => {
            report.failed.push(target_failure(
                target,
                KillFailureReason::Other {
                    message: error.to_string(),
                },
            ));
            return report;
        }
    };
    let victims = plan(&entries, target, tree, own_pid, &mut report);
    execute(&victims, mode, &mut report);
    log::info!(
        "kill {target:?} ({mode:?}, tree: {tree}): ended {:?}, failed {:?} in {:?}",
        report.ended,
        report.failed,
        started.elapsed()
    );
    report
}

/// Force-ends the process of the foreground window (the Ctrl+Alt+F4 hotkey).
///
/// Refuses protected processes, `explorer.exe` (the desktop and taskbar belong to it), `ApplicationFrameHost.exe`
/// (it hosts every UWP app's frame) and AFKit itself. UWP apps resolve to the app's process; a UWP frame whose
/// app is not attached yet counts as no foreground window. The process is pinned by its start time, so a PID
/// reused in between is never ended.
///
/// # Errors
/// [`ProcessError::NoForegroundWindow`] when there is no foreground window; [`ProcessError::Protected`] for a
/// refused process. Access problems are reported inside the returned [`KillReport`].
pub fn kill_foreground(own_pid: u32) -> Result<KillReport, ProcessError> {
    let owner = foreground_owner().ok_or(ProcessError::NoForegroundWindow)?;
    ensure_foreground_killable(&owner, own_pid)?;
    Ok(kill(
        &KillTarget::Pid {
            pid: owner.pid,
            created_ms: owner.created_ms,
        },
        &KillMode::Force,
        false,
        own_pid,
    ))
}

/// The hotkey's refusal rules.
fn ensure_foreground_killable(owner: &WindowOwner, own_pid: u32) -> Result<(), ProcessError> {
    if owner.pid == own_pid
        || is_protected(&owner.name, owner.pid)
        || is_shell(&owner.name)
        || eq_ignore_case(&owner.name, UWP_FRAME_HOST)
    {
        return Err(ProcessError::Protected {
            pid: owner.pid,
            name: owner.name.clone(),
        });
    }
    Ok(())
}

/// A process that will be ended; its handle keeps the PID from being reused until we are done.
struct Victim {
    pid: u32,
    ppid: u32,
    name: String,
    created: u64,
    process: Process,
}

/// A verified child found while walking a tree.
enum Child {
    Victim(Process, u64),
    Protected,
}

/// Resolves the target (and its trees) to open processes; refusals go straight to `report`.
fn plan(
    entries: &[ProcEntry],
    target: &KillTarget,
    tree: bool,
    own_pid: u32,
    report: &mut KillReport,
) -> Vec<Victim> {
    let roots = find_roots(entries, target);
    let expected_created = match target {
        KillTarget::Pid { created_ms, .. } => *created_ms,
        KillTarget::Name { .. } => None,
    };
    // A pinned PID that now has another start time belongs to a program that reused it: not the target.
    let reused = |pid: u32| {
        expected_created.is_some_and(|expected| {
            sys::creation_time_of(pid).map(sys::filetime_to_unix_ms) != Some(expected)
        })
    };
    if roots.is_empty() || roots.iter().any(|&root| reused(entries[root].pid)) {
        report
            .failed
            .push(target_failure(target, KillFailureReason::NotFound));
        return Vec::new();
    }
    let index = ChildIndex::new(entries);
    let own = tree::own_tree(entries, &index, own_pid, sys::creation_time_of);
    let untouchable =
        |entry: &ProcEntry| own.contains(&entry.pid) || is_protected(&entry.name, entry.pid);

    let mut visited = HashSet::new();
    let mut victims = Vec::new();
    for root in roots {
        let entry = &entries[root];
        if !visited.insert(entry.pid) {
            continue; // already part of an earlier root's tree
        }
        if untouchable(entry) {
            report
                .failed
                .push(failure(entry, KillFailureReason::Protected));
            continue;
        }
        let process = match open_victim(entry) {
            Ok(process) => process,
            Err(reason) => {
                report.failed.push(failure(entry, reason));
                continue;
            }
        };
        let created = process.creation_time();
        // Checked again on the open handle, which pins the process from here on.
        if expected_created.is_some_and(|expected| {
            created.map(sys::filetime_to_unix_ms) != Some(expected)
        }) {
            report
                .failed
                .push(target_failure(target, KillFailureReason::NotFound));
            continue;
        }
        victims.push(Victim {
            pid: entry.pid,
            ppid: entry.ppid,
            name: entry.name.clone(),
            created: created.unwrap_or(0),
            process,
        });
        if !tree {
            continue;
        }
        let Some(created) = created else {
            log::warn!(
                "PID {} ({}): creation time unknown, children left alone",
                entry.pid,
                entry.name
            );
            continue;
        };
        let children =
            tree::walk_descendants(entries, &index, entry.pid, created, &mut visited, |child| {
                if untouchable(child) {
                    // Report it only if it really is a child (it may be a stale PID link).
                    return match sys::creation_time_of(child.pid) {
                        Some(created) => Visit::Stop {
                            created,
                            data: Child::Protected,
                        },
                        None => Visit::Skip,
                    };
                }
                match open_victim(child) {
                    Ok(process) => match process.creation_time() {
                        Some(created) => Visit::Descend {
                            created,
                            data: Child::Victim(process, created),
                        },
                        None => Visit::Skip,
                    },
                    Err(_) => Visit::Skip,
                }
            });
        for found in children {
            let child = &entries[found.index];
            match found.data {
                Child::Victim(process, created) => victims.push(Victim {
                    pid: child.pid,
                    ppid: child.ppid,
                    name: child.name.clone(),
                    created,
                    process,
                }),
                Child::Protected => report
                    .failed
                    .push(failure(child, KillFailureReason::Protected)),
            }
        }
    }
    victims
}

/// Entry indices matching the target.
fn find_roots(entries: &[ProcEntry], target: &KillTarget) -> Vec<usize> {
    match target {
        KillTarget::Pid { pid, .. } => entries
            .iter()
            .position(|entry| entry.pid == *pid)
            .into_iter()
            .collect(),
        KillTarget::Name { name } => entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| name_matches(&entry.name, name))
            .map(|(index, _)| index)
            .collect(),
    }
}

/// Opens a snapshot entry to end it, with the strongest rights granted, and checks it is still that process:
/// alive, and running the same executable (a PID reused since the snapshot would almost certainly run another
/// one). From here on the open handle pins the process, so the PID cannot change hands any more.
fn open_victim(entry: &ProcEntry) -> Result<Process, KillFailureReason> {
    let process =
        Process::open_first(entry.pid, &KILL_RIGHTS).map_err(|failure| match failure {
            OpenFailure::Gone => KillFailureReason::NotFound,
            OpenFailure::Denied => KillFailureReason::AccessDenied,
            OpenFailure::Other(message) => KillFailureReason::Other { message },
        })?;
    if process.has_exited() || !image_matches(process.image_path().as_deref(), &entry.name) {
        return Err(KillFailureReason::NotFound);
    }
    Ok(process)
}

/// Whether an image path belongs to the snapshot entry called `name`. An unknown path (minimal processes have
/// none) cannot contradict the snapshot and is accepted.
fn image_matches(image_path: Option<&str>, name: &str) -> bool {
    image_path.is_none_or(|path| eq_ignore_case(file_name(path), name))
}

/// Graceful close (if asked for), then termination children first.
fn execute(victims: &[Victim], mode: &KillMode, report: &mut KillReport) {
    if victims.is_empty() {
        return;
    }
    if let KillMode::Graceful { timeout_ms } = *mode {
        close_windows_and_wait(victims, timeout_ms);
    }
    let items: Vec<OrderItem> = victims
        .iter()
        .map(|victim| OrderItem {
            pid: victim.pid,
            ppid: victim.ppid,
            created: victim.created,
        })
        .collect();
    for index in tree::kill_order(&items) {
        let victim = &victims[index];
        match end(&victim.process) {
            Ok(()) => report.ended.push(victim.pid),
            Err(reason) => report.failed.push(KillFailure {
                pid: victim.pid,
                name: victim.name.clone(),
                reason,
            }),
        }
    }
}

/// Posts `WM_CLOSE` to every visible top-level window of the victims, then waits (shared deadline) for the
/// processes that were asked.
fn close_windows_and_wait(victims: &[Victim], timeout_ms: u64) {
    let pids: HashSet<u32> = victims.iter().map(|victim| victim.pid).collect();
    let mut asked = HashSet::new();
    for (hwnd, pid) in toplevel::visible_windows_of(&pids) {
        // SAFETY: PostMessageW only queues a message; a stale handle (or UIPI) makes it fail harmlessly.
        match unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) } {
            Ok(()) => {
                asked.insert(pid);
            }
            Err(error) => log::debug!("WM_CLOSE to window {hwnd:?} of PID {pid} failed: {error}"),
        }
    }
    if asked.is_empty() {
        return;
    }
    let deadline = sys::deadline_after(timeout_ms);
    for victim in victims.iter().filter(|victim| asked.contains(&victim.pid)) {
        victim.process.wait_until(deadline);
    }
}

/// Makes sure the process has exited, terminating it if needed.
fn end(process: &Process) -> Result<(), KillFailureReason> {
    if process.has_exited() {
        return Ok(());
    }
    if !process.can_terminate() {
        return Err(KillFailureReason::AccessDenied);
    }
    match process.terminate() {
        Ok(()) if process.wait_until(Instant::now() + TERMINATE_CONFIRM) => Ok(()),
        Ok(()) => Err(KillFailureReason::StillRunning),
        // TerminateProcess also fails for a process that is already on its way out.
        Err(_) if process.wait_until(Instant::now() + EXITING_GRACE) => Ok(()),
        Err(error) if sys::is_access_denied(&error) => Err(KillFailureReason::AccessDenied),
        Err(error) => Err(KillFailureReason::Other {
            message: error.message(),
        }),
    }
}

fn failure(entry: &ProcEntry, reason: KillFailureReason) -> KillFailure {
    KillFailure {
        pid: entry.pid,
        name: entry.name.clone(),
        reason,
    }
}

/// A failure for the target as a whole (nothing matched, or no snapshot).
fn target_failure(target: &KillTarget, reason: KillFailureReason) -> KillFailure {
    match target {
        KillTarget::Pid { pid, .. } => KillFailure {
            pid: *pid,
            name: String::new(),
            reason,
        },
        KillTarget::Name { name } => KillFailure {
            pid: 0,
            name: name.trim().to_owned(),
            reason,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32, ppid: u32, name: &str) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            name: name.into(),
        }
    }

    fn owner(pid: u32, name: &str) -> WindowOwner {
        WindowOwner {
            pid,
            name: name.into(),
            title: Some("Title".into()),
            created_ms: None,
        }
    }

    #[test]
    fn foreground_refuses_own_shell_and_protected() {
        let own = 500;
        for (pid, name) in [
            (500, "afkit.exe"),
            (8, "explorer.exe"),
            (12, "EXPLORER.EXE"),
            (14, "ApplicationFrameHost.exe"),
            (18, "applicationframehost.EXE"),
            (16, "dwm.exe"),
            (4, "System"),
        ] {
            let refused = ensure_foreground_killable(&owner(pid, name), own);
            assert_eq!(
                refused,
                Err(ProcessError::Protected {
                    pid,
                    name: name.into()
                }),
                "{name}"
            );
        }
        assert_eq!(
            ensure_foreground_killable(&owner(20, "notepad.exe"), own),
            Ok(())
        );
        assert_eq!(
            ensure_foreground_killable(&owner(24, "CalculatorApp.exe"), own),
            Ok(())
        );
    }

    #[test]
    fn roots_by_pid_and_name() {
        let entries = [
            entry(0, 0, "[System Process]"),
            entry(4, 0, "System"),
            entry(100, 4, "chrome.exe"),
            entry(104, 100, "CHROME.EXE"),
            entry(108, 4, "notepad.exe"),
        ];
        assert_eq!(find_roots(&entries, &KillTarget::pid(108)), vec![4]);
        assert!(find_roots(&entries, &KillTarget::pid(112)).is_empty());
        assert_eq!(
            find_roots(
                &entries,
                &KillTarget::Name {
                    name: "Chrome.exe".into()
                }
            ),
            vec![2, 3]
        );
        assert_eq!(
            find_roots(
                &entries,
                &KillTarget::Name {
                    name: " chrome ".into()
                }
            ),
            vec![2, 3]
        );
        assert!(
            find_roots(
                &entries,
                &KillTarget::Name {
                    name: String::new()
                }
            )
            .is_empty()
        );
        assert!(
            find_roots(
                &entries,
                &KillTarget::Name {
                    name: "chrom".into()
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn target_failures_name_the_target() {
        assert_eq!(
            target_failure(&KillTarget::pid(7), KillFailureReason::NotFound),
            KillFailure {
                pid: 7,
                name: String::new(),
                reason: KillFailureReason::NotFound
            }
        );
        assert_eq!(
            target_failure(
                &KillTarget::Name {
                    name: " a.exe ".into()
                },
                KillFailureReason::NotFound
            ),
            KillFailure {
                pid: 0,
                name: "a.exe".into(),
                reason: KillFailureReason::NotFound
            }
        );
    }

    #[test]
    fn protected_and_own_roots_are_refused_without_opening() {
        // PIDs 0 and 4 are protected; u32::MAX - 3 stands for "own" here. None of them may be opened.
        let entries = [
            entry(0, 0, "[System Process]"),
            entry(4, 0, "System"),
            entry(u32::MAX - 3, 4, "afkit.exe"),
            entry(u32::MAX - 7, 4, "svchost.exe"),
        ];
        let mut report = KillReport::default();
        for pid in [0, 4, u32::MAX - 3, u32::MAX - 7] {
            let victims = plan(
                &entries,
                &KillTarget::pid(pid),
                true,
                u32::MAX - 3,
                &mut report,
            );
            assert!(victims.is_empty());
        }
        assert_eq!(report.failed.len(), 4);
        assert!(
            report
                .failed
                .iter()
                .all(|f| f.reason == KillFailureReason::Protected)
        );
        let names: Vec<&str> = report.failed.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["[System Process]", "System", "afkit.exe", "svchost.exe"]
        );
    }

    #[test]
    fn names_matching_only_protected_processes_are_refused() {
        let entries = [
            entry(u32::MAX - 3, 4, "svchost.exe"),
            entry(u32::MAX - 7, 4, "SVCHOST.EXE"),
        ];
        let mut report = KillReport::default();
        let victims = plan(
            &entries,
            &KillTarget::Name {
                name: "svchost".into(),
            },
            false,
            1,
            &mut report,
        );
        assert!(victims.is_empty());
        assert_eq!(report.failed.len(), 2);
        assert!(
            report
                .failed
                .iter()
                .all(|f| f.reason == KillFailureReason::Protected)
        );
    }

    #[test]
    fn unmatched_targets_report_not_found() {
        let entries = [entry(100, 4, "a.exe")];
        let mut report = KillReport::default();
        assert!(
            plan(
                &entries,
                &KillTarget::pid(200),
                false,
                1,
                &mut report
            )
            .is_empty()
        );
        assert!(
            plan(
                &entries,
                &KillTarget::Name {
                    name: "b.exe".into()
                },
                true,
                1,
                &mut report
            )
            .is_empty()
        );
        assert_eq!(
            report.failed,
            vec![
                KillFailure {
                    pid: 200,
                    name: String::new(),
                    reason: KillFailureReason::NotFound
                },
                KillFailure {
                    pid: 0,
                    name: "b.exe".into(),
                    reason: KillFailureReason::NotFound
                },
            ]
        );
    }

    #[test]
    fn vanished_processes_report_not_found() {
        // Listed in the (made-up) snapshot but not running: opening fails with "no such process".
        let entries = [entry(u32::MAX - 3, 4, "gone.exe")];
        let mut report = KillReport::default();
        let victims = plan(
            &entries,
            &KillTarget::pid(u32::MAX - 3),
            false,
            1,
            &mut report,
        );
        assert!(victims.is_empty());
        assert_eq!(report.failed[0].reason, KillFailureReason::NotFound);
        assert_eq!(report.failed[0].name, "gone.exe");
    }

    #[test]
    fn image_names_must_match_the_snapshot() {
        assert!(image_matches(Some(r"C:\Apps\Tool.exe"), "tool.EXE"));
        assert!(image_matches(None, "Registry"));
        assert!(!image_matches(Some(r"C:\Apps\Other.exe"), "tool.exe"));
        assert!(!image_matches(Some(r"C:\Apps\tool.exe.bak"), "tool.exe"));
    }

    #[test]
    fn a_reused_pid_is_not_taken_for_the_listed_process() {
        // Our own process stands in for "the PID now runs another executable". Nothing is terminated: the
        // handle is only opened and dropped.
        let own = std::process::id();
        let renamed = entry(own, 0, "definitely-another-program.exe");
        assert_eq!(
            open_victim(&renamed).err(),
            Some(KillFailureReason::NotFound)
        );
        let path = Process::open(own, sys::QUERY)
            .unwrap()
            .image_path()
            .unwrap();
        let same = entry(own, 0, file_name(&path));
        assert!(open_victim(&same).is_ok());
    }

    #[test]
    fn a_pinned_pid_with_another_start_time_is_not_found() {
        // Our own process stands in for "a process that now holds the PID". `plan` only opens handles; the
        // victims are dropped, never terminated.
        let own = std::process::id();
        let path = Process::open(own, sys::QUERY)
            .unwrap()
            .image_path()
            .unwrap();
        let entries = [entry(own, 0, file_name(&path))];
        let created = sys::process_created_ms(own).unwrap();

        let mut report = KillReport::default();
        let reused = KillTarget::Pid {
            pid: own,
            created_ms: Some(created - 1_000),
        };
        assert!(plan(&entries, &reused, true, 1, &mut report).is_empty());
        assert_eq!(
            report.failed,
            vec![KillFailure {
                pid: own,
                name: String::new(),
                reason: KillFailureReason::NotFound
            }]
        );

        let mut report = KillReport::default();
        let same = KillTarget::Pid {
            pid: own,
            created_ms: Some(created),
        };
        let victims = plan(&entries, &same, false, 1, &mut report);
        assert_eq!(victims.len(), 1, "{:?}", report.failed);
        assert!(report.failed.is_empty());
        drop(victims);

        // Unpinned: whatever holds the PID.
        let mut report = KillReport::default();
        assert_eq!(
            plan(&entries, &KillTarget::pid(own), false, 1, &mut report).len(),
            1
        );
    }

    #[test]
    fn execute_without_victims_does_nothing() {
        let mut report = KillReport::default();
        execute(&[], &KillMode::Graceful { timeout_ms: 60_000 }, &mut report);
        assert_eq!(report, KillReport::default());
    }
}
