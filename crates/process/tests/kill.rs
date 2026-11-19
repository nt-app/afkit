//! `kill` against processes the tests start themselves (see `common` for the safety rules).

mod common;

use std::time::{Duration, Instant};

use afkit_process::{KillFailure, KillFailureReason, KillMode, KillTarget, kill};
use common::*;

const EXIT_WAIT: Duration = Duration::from_secs(10);
const START_WAIT: Duration = Duration::from_secs(30);
/// Exit code `kill` gives terminated processes.
const TERMINATED: i32 = 1;

fn pid_target(pid: u32) -> KillTarget {
    KillTarget::pid(pid)
}

#[test]
fn force_kill_by_pid_ends_the_process() {
    let exe = TestExe::ping();
    let mut ping = exe.spawn_ping();
    let report = kill(&pid_target(ping.pid()), &KillMode::Force, false, NOT_OWN);
    assert_eq!(report.ended, vec![ping.pid()], "{report:?}");
    assert!(report.failed.is_empty(), "{report:?}");
    let status = ping.wait_exit(EXIT_WAIT).expect("process exited");
    assert_eq!(status.code(), Some(TERMINATED));
}

#[test]
fn graceful_kill_of_a_windowless_process_terminates_without_waiting() {
    let exe = TestExe::ping();
    let mut ping = exe.spawn_ping();
    let started = Instant::now();
    let report = kill(
        &pid_target(ping.pid()),
        &KillMode::Graceful { timeout_ms: 30_000 },
        false,
        NOT_OWN,
    );
    assert_eq!(report.ended, vec![ping.pid()], "{report:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waited {:?}",
        started.elapsed()
    );
    assert_eq!(
        ping.wait_exit(EXIT_WAIT).and_then(|s| s.code()),
        Some(TERMINATED)
    );
}

#[test]
fn a_pinned_pid_is_ended_only_with_its_own_start_time() {
    let exe = TestExe::ping();
    let mut ping = exe.spawn_ping();
    let created = afkit_process::process_created_ms(ping.pid()).expect("start time");
    // Another start time: the PID "now belongs to another program"; nothing is ended.
    let stale = KillTarget::Pid {
        pid: ping.pid(),
        created_ms: Some(created.saturating_sub(60_000)),
    };
    let report = kill(&stale, &KillMode::Force, true, NOT_OWN);
    assert!(report.ended.is_empty(), "{report:?}");
    assert_eq!(
        report.failed,
        vec![KillFailure {
            pid: ping.pid(),
            name: String::new(),
            reason: KillFailureReason::NotFound,
        }]
    );
    assert!(ping.is_running());
    // The right start time ends it.
    let pinned = KillTarget::Pid {
        pid: ping.pid(),
        created_ms: Some(created),
    };
    let report = kill(&pinned, &KillMode::Force, false, NOT_OWN);
    assert_eq!(report.ended, vec![ping.pid()], "{report:?}");
    assert!(ping.wait_exit(EXIT_WAIT).is_some());
}

#[test]
fn kill_by_name_ends_every_instance_case_insensitively() {
    let exe = TestExe::ping();
    let mut first = exe.spawn_ping();
    let mut second = exe.spawn_ping();
    let report = kill(
        &KillTarget::Name {
            name: exe.file_name().to_uppercase(),
        },
        &KillMode::Force,
        false,
        NOT_OWN,
    );
    let mut ended = report.ended.clone();
    ended.sort_unstable();
    let mut expected = vec![first.pid(), second.pid()];
    expected.sort_unstable();
    assert_eq!(ended, expected, "{report:?}");
    assert!(report.failed.is_empty(), "{report:?}");
    assert!(first.wait_exit(EXIT_WAIT).is_some());
    assert!(second.wait_exit(EXIT_WAIT).is_some());
}

#[test]
fn kill_by_name_accepts_padding_and_a_missing_extension() {
    let exe = TestExe::ping();
    let mut ping = exe.spawn_ping();
    let stem = exe.file_name().trim_end_matches(".exe").to_owned();
    let report = kill(
        &KillTarget::Name {
            name: format!("  {stem}  "),
        },
        &KillMode::Force,
        false,
        NOT_OWN,
    );
    assert_eq!(report.ended, vec![ping.pid()], "{report:?}");
    assert!(ping.wait_exit(EXIT_WAIT).is_some());
}

#[test]
fn unknown_targets_are_reported_as_not_found() {
    let report = kill(&pid_target(MISSING_PID), &KillMode::Force, true, NOT_OWN);
    assert!(report.ended.is_empty());
    assert_eq!(
        report.failed,
        vec![KillFailure {
            pid: MISSING_PID,
            name: String::new(),
            reason: KillFailureReason::NotFound
        }]
    );

    let name = format!("afkit_no_such_process_{}.exe", std::process::id());
    let report = kill(
        &KillTarget::Name { name: name.clone() },
        &KillMode::default(),
        true,
        NOT_OWN,
    );
    assert!(report.ended.is_empty());
    assert_eq!(
        report.failed,
        vec![KillFailure {
            pid: 0,
            name,
            reason: KillFailureReason::NotFound
        }]
    );

    let report = kill(
        &KillTarget::Name { name: "   ".into() },
        &KillMode::Force,
        false,
        NOT_OWN,
    );
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].reason, KillFailureReason::NotFound);
}

#[test]
fn own_process_is_never_touched() {
    let own = std::process::id();
    for mode in [KillMode::Force, KillMode::Graceful { timeout_ms: 1_000 }] {
        let report = kill(&pid_target(own), &mode, true, own);
        assert!(report.ended.is_empty(), "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert_eq!(report.failed[0].pid, own);
        assert_eq!(report.failed[0].reason, KillFailureReason::Protected);
    }
}

#[test]
fn own_child_processes_are_never_touched() {
    let exe = TestExe::ping();
    let mut ping = exe.spawn_ping();
    let own = std::process::id();
    let by_pid = kill(&pid_target(ping.pid()), &KillMode::Force, false, own);
    let by_name = kill(
        &KillTarget::Name {
            name: exe.file_name(),
        },
        &KillMode::Force,
        true,
        own,
    );
    for report in [by_pid, by_name] {
        assert!(report.ended.is_empty(), "{report:?}");
        assert_eq!(
            report.failed,
            vec![KillFailure {
                pid: ping.pid(),
                name: exe.file_name(),
                reason: KillFailureReason::Protected
            }]
        );
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(ping.is_running());
}

#[test]
fn system_pseudo_processes_are_protected() {
    for pid in [0, 4] {
        let report = kill(&pid_target(pid), &KillMode::Force, true, NOT_OWN);
        assert!(report.ended.is_empty(), "{report:?}");
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert_eq!(report.failed[0].pid, pid);
        assert_eq!(report.failed[0].reason, KillFailureReason::Protected);
    }
}

#[test]
fn tree_kill_ends_children_before_the_parent() {
    let exe = TestExe::ping();
    let mut cmd = spawn_cmd_running(&exe);
    let child_pid =
        find_child(cmd.pid(), &exe.file_name(), START_WAIT).expect("cmd started the ping copy");
    let child = OwnedProcess::open_verified(child_pid, exe.path()).expect("our ping copy");
    let tree_before = descendants_of(cmd.pid());
    assert!(tree_before.contains(&child_pid));

    let report = kill(&pid_target(cmd.pid()), &KillMode::Force, true, NOT_OWN);
    assert!(report.failed.is_empty(), "{report:?}");
    let position = |pid: u32| report.ended.iter().position(|&p| p == pid);
    let child_at = position(child_pid).expect("child ended");
    let cmd_at = position(cmd.pid()).expect("cmd ended");
    assert!(child_at < cmd_at, "{report:?}");
    assert_eq!(
        cmd_at,
        report.ended.len() - 1,
        "the root ends last: {report:?}"
    );
    for pid in &report.ended {
        assert!(
            *pid == cmd.pid() || tree_before.contains(pid),
            "PID {pid} is not in the tree: {report:?}"
        );
    }
    assert!(cmd.wait_exit(EXIT_WAIT).is_some());
    assert!(child.wait(EXIT_WAIT));
}

#[test]
fn without_tree_children_keep_running() {
    let exe = TestExe::ping();
    let mut cmd = spawn_cmd_running(&exe);
    let child_pid =
        find_child(cmd.pid(), &exe.file_name(), START_WAIT).expect("cmd started the ping copy");
    let child = OwnedProcess::open_verified(child_pid, exe.path()).expect("our ping copy");

    let report = kill(&pid_target(cmd.pid()), &KillMode::Force, false, NOT_OWN);
    assert_eq!(report.ended, vec![cmd.pid()], "{report:?}");
    assert!(cmd.wait_exit(EXIT_WAIT).is_some());
    std::thread::sleep(Duration::from_millis(200));
    assert!(child.is_running(), "the child must survive a non-tree kill");

    // The orphan is a root of its own now.
    let report = kill(
        &pid_target(child_pid),
        &KillMode::Graceful { timeout_ms: 2_000 },
        true,
        NOT_OWN,
    );
    assert_eq!(report.ended, vec![child_pid], "{report:?}");
    assert!(child.wait(EXIT_WAIT));
}

#[test]
fn name_and_tree_together_end_each_process_once_children_first() {
    // outer → middle → leaf, all the same uniquely named executable.
    let exe = TestExe::this_binary();
    let _outer = spawn_helper(exe.path(), HelperMode::Nest(2));
    let pids = wait_for_instances(&exe.file_name(), 3, START_WAIT);
    assert_eq!(pids.len(), 3, "three nested helpers running: {pids:?}");
    let guards: Vec<OwnedProcess> = pids
        .iter()
        .map(|&pid| OwnedProcess::open_verified(pid, exe.path()).expect("our helper"))
        .collect();
    let table = process_table();
    let parent_of = |pid: u32| {
        table
            .iter()
            .find(|(p, _, _)| *p == pid)
            .map(|(_, ppid, _)| *ppid)
            .unwrap()
    };
    let outer = *pids
        .iter()
        .find(|&&pid| !pids.contains(&parent_of(pid)))
        .expect("outer helper");
    let middle = *pids
        .iter()
        .find(|&&pid| parent_of(pid) == outer)
        .expect("middle helper");
    let leaf = *pids
        .iter()
        .find(|&&pid| parent_of(pid) == middle)
        .expect("leaf helper");
    // Each helper also owns a conhost.exe (console apps started without a window still get one).
    let tree_before = descendants_of(outer);

    let report = kill(
        &KillTarget::Name {
            name: exe.file_name(),
        },
        &KillMode::Force,
        true,
        NOT_OWN,
    );
    assert!(report.failed.is_empty(), "{report:?}");
    let helpers: Vec<u32> = report
        .ended
        .iter()
        .copied()
        .filter(|pid| pids.contains(pid))
        .collect();
    assert_eq!(helpers, vec![leaf, middle, outer], "{report:?}");
    let mut unique = report.ended.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        unique.len(),
        report.ended.len(),
        "a PID ended twice: {report:?}"
    );
    for pid in &report.ended {
        assert!(
            *pid == outer || tree_before.contains(pid),
            "PID {pid} is not in the tree: {report:?}"
        );
    }
    for guard in &guards {
        assert!(guard.wait(EXIT_WAIT));
    }
}

#[test]
fn graceful_kill_lets_a_window_close_itself() {
    let mut helper = spawn_window_helper(HelperMode::Polite);
    wait_for_helper_window(helper.pid(), START_WAIT).expect("helper window shown");
    let started = Instant::now();
    let report = kill(
        &pid_target(helper.pid()),
        &KillMode::Graceful { timeout_ms: 30_000 },
        false,
        NOT_OWN,
    );
    assert_eq!(report.ended, vec![helper.pid()], "{report:?}");
    assert!(report.failed.is_empty(), "{report:?}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "waited {:?}",
        started.elapsed()
    );
    let status = helper.wait_exit(EXIT_WAIT).expect("helper exited");
    assert_eq!(
        status.code(),
        Some(0),
        "the helper closed itself after WM_CLOSE"
    );
}

#[test]
fn graceful_kill_terminates_after_the_timeout() {
    let mut helper = spawn_window_helper(HelperMode::Stubborn);
    wait_for_helper_window(helper.pid(), START_WAIT).expect("helper window shown");
    let started = Instant::now();
    let report = kill(
        &pid_target(helper.pid()),
        &KillMode::Graceful { timeout_ms: 800 },
        false,
        NOT_OWN,
    );
    let elapsed = started.elapsed();
    assert_eq!(report.ended, vec![helper.pid()], "{report:?}");
    assert!(
        elapsed >= Duration::from_millis(750),
        "terminated before the timeout: {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(15), "{elapsed:?}");
    assert_eq!(
        helper.wait_exit(EXIT_WAIT).and_then(|s| s.code()),
        Some(TERMINATED)
    );
}

#[test]
fn force_kill_does_not_ask_windows_to_close() {
    let mut helper = spawn_window_helper(HelperMode::Polite);
    wait_for_helper_window(helper.pid(), START_WAIT).expect("helper window shown");
    let report = kill(&pid_target(helper.pid()), &KillMode::Force, false, NOT_OWN);
    assert_eq!(report.ended, vec![helper.pid()], "{report:?}");
    assert_eq!(
        helper.wait_exit(EXIT_WAIT).and_then(|s| s.code()),
        Some(TERMINATED)
    );
}

#[test]
fn graceful_zero_timeout_still_ends_the_process() {
    let mut helper = spawn_window_helper(HelperMode::Stubborn);
    wait_for_helper_window(helper.pid(), START_WAIT).expect("helper window shown");
    let report = kill(
        &pid_target(helper.pid()),
        &KillMode::Graceful { timeout_ms: 0 },
        false,
        NOT_OWN,
    );
    assert_eq!(report.ended, vec![helper.pid()], "{report:?}");
    assert!(helper.wait_exit(EXIT_WAIT).is_some());
}
