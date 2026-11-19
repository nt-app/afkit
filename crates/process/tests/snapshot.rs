//! `snapshot` against the live system and processes the tests start themselves.

mod common;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use afkit_process::{ProcessInfo, ProcessSnapshot, ProcessWarning, is_protected, snapshot};
use common::*;

const START_WAIT: Duration = Duration::from_secs(30);

fn find_instance(snapshot: &ProcessSnapshot, pid: u32) -> Option<&ProcessInfo> {
    snapshot
        .groups
        .iter()
        .flat_map(|group| &group.instances)
        .find(|info| info.pid == pid)
}

/// Polls until `pid` shows up (a freshly started process may not have its window or image mapped yet).
fn snapshot_with(pid: u32, ready: impl Fn(&ProcessInfo) -> bool) -> ProcessSnapshot {
    let deadline = Instant::now() + START_WAIT;
    loop {
        let snapshot = snapshot(NOT_OWN).expect("snapshot");
        if find_instance(&snapshot, pid).is_some_and(&ready) || Instant::now() >= deadline {
            return snapshot;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn lists_a_spawned_process_with_its_details() {
    let exe = TestExe::ping();
    let ping = exe.spawn_ping();
    let snapshot = snapshot_with(ping.pid(), |info| info.memory_bytes > 0);
    let group = snapshot
        .groups
        .iter()
        .find(|group| group.name.eq_ignore_ascii_case(&exe.file_name()))
        .expect("group of the ping copy");
    assert_eq!(group.count, 1);
    assert_eq!(group.instances.len(), 1);
    let info = &group.instances[0];
    assert_eq!(info.pid, ping.pid());
    assert_eq!(info.parent_pid, std::process::id());
    assert!(info.name.eq_ignore_ascii_case(&exe.file_name()));
    let path = info.path.as_deref().expect("image path");
    assert!(
        path.eq_ignore_ascii_case(&exe.path().to_string_lossy()),
        "{path}"
    );
    assert_eq!(group.path.as_deref(), Some(path));
    assert!(info.accessible);
    assert!(info.memory_bytes > 0);
    assert_eq!(group.memory_bytes, info.memory_bytes);
    assert_eq!(info.title, None);
    assert_eq!(group.title, None);
    assert_eq!(group.warning, None);
    // The copy keeps PING.EXE's version resource ("TCP/IP Ping Command" on English Windows).
    assert!(
        group.description.as_deref().is_some_and(|d| !d.is_empty()),
        "{:?}",
        group.description
    );
}

#[test]
fn reports_the_main_window_title() {
    let helper = spawn_window_helper(HelperMode::Polite);
    wait_for_helper_window(helper.pid(), START_WAIT).expect("helper window shown");
    let snapshot = snapshot_with(helper.pid(), |info| info.title.is_some());
    let info = find_instance(&snapshot, helper.pid()).expect("helper listed");
    assert_eq!(info.title.as_deref(), Some(HELPER_TITLE));
    let group = snapshot
        .groups
        .iter()
        .find(|g| g.instances.iter().any(|i| i.pid == helper.pid()))
        .unwrap();
    assert!(group.title.is_some());
}

#[test]
fn leaves_out_own_process_and_its_children() {
    let exe = TestExe::ping();
    let ping = exe.spawn_ping();
    let own = std::process::id();
    // Wait until the child is visible to a snapshot that does not treat it as own.
    snapshot_with(ping.pid(), |_| true);
    let snapshot = snapshot(own).expect("snapshot");
    assert!(
        find_instance(&snapshot, own).is_none(),
        "own process listed"
    );
    assert!(
        find_instance(&snapshot, ping.pid()).is_none(),
        "own child listed"
    );
    // Without an own PID both are listed.
    let everything = snapshot_with(ping.pid(), |_| true);
    assert!(find_instance(&everything, own).is_some());
    assert!(find_instance(&everything, ping.pid()).is_some());
}

#[test]
fn hides_protected_processes_and_counts_them() {
    let snapshot = snapshot(std::process::id()).expect("snapshot");
    let listed: Vec<&ProcessInfo> = snapshot
        .groups
        .iter()
        .flat_map(|group| &group.instances)
        .collect();
    assert!(
        listed
            .iter()
            .all(|info| !is_protected(&info.name, info.pid))
    );
    assert!(listed.iter().all(|info| info.pid != 0 && info.pid != 4));
    // PID 0, System, Registry, smss, csrss, services, lsass, svchost, … exist on every Windows.
    let protected_running = process_table()
        .iter()
        .filter(|(pid, _, name)| is_protected(name, *pid))
        .count();
    assert!(
        snapshot.hidden_system_count >= 5,
        "{}",
        snapshot.hidden_system_count
    );
    assert!(
        snapshot.hidden_system_count.abs_diff(protected_running) <= 10,
        "hidden {} vs running {protected_running}",
        snapshot.hidden_system_count
    );
}

#[test]
fn groups_are_consistent() {
    let snapshot = snapshot(std::process::id()).expect("snapshot");
    assert!(!snapshot.groups.is_empty());
    let mut names = HashSet::new();
    let mut pids = HashSet::new();
    for group in &snapshot.groups {
        assert!(
            names.insert(group.name.to_lowercase()),
            "duplicate group {}",
            group.name
        );
        assert!(!group.instances.is_empty());
        assert_eq!(group.count, group.instances.len());
        assert_eq!(
            group.memory_bytes,
            group.instances.iter().map(|i| i.memory_bytes).sum::<u64>()
        );
        assert!(
            group
                .instances
                .windows(2)
                .all(|w| w[0].memory_bytes >= w[1].memory_bytes)
        );
        for info in &group.instances {
            assert!(
                info.name.eq_ignore_ascii_case(&group.name)
                    || info.name.to_lowercase() == group.name.to_lowercase()
            );
            assert!(pids.insert(info.pid), "PID {} listed twice", info.pid);
            if let Some(path) = &info.path {
                assert!(std::path::Path::new(path).is_absolute(), "{path}");
            }
            if !info.accessible && info.path.is_none() {
                assert_eq!(info.memory_bytes, 0);
            }
            assert!(info.title.as_deref().is_none_or(|t| !t.trim().is_empty()));
        }
        let expected_warning = group
            .name
            .eq_ignore_ascii_case("explorer.exe")
            .then_some(ProcessWarning::ShellRestarts);
        assert_eq!(group.warning, expected_warning, "{}", group.name);
        if let Some(title) = &group.title {
            assert!(
                group
                    .instances
                    .iter()
                    .any(|i| i.title.as_ref() == Some(title))
            );
        }
    }
    assert!(
        snapshot
            .groups
            .windows(2)
            .all(|w| w[0].memory_bytes >= w[1].memory_bytes)
    );
}

/// Manual check: `cargo test -p afkit-process --test snapshot print_snapshot -- --ignored --nocapture`.
#[test]
#[ignore = "prints the live process list for manual inspection"]
fn print_snapshot() {
    let snapshot = snapshot(std::process::id()).expect("snapshot");
    println!("hidden system processes: {}", snapshot.hidden_system_count);
    for group in &snapshot.groups {
        println!(
            "{:>9} KB  {} ×{}  [{}]  {:?}  title={:?}  warning={:?}",
            group.memory_bytes / 1024,
            group.name,
            group.count,
            group.description.as_deref().unwrap_or("-"),
            group.path.as_deref().unwrap_or("-"),
            group.title,
            group.warning
        );
        for info in group
            .instances
            .iter()
            .filter(|info| !info.accessible || info.title.is_some())
        {
            println!(
                "            pid {} (parent {}) accessible={} memory={} KB title={:?}",
                info.pid,
                info.parent_pid,
                info.accessible,
                info.memory_bytes / 1024,
                info.title
            );
        }
    }
    println!("foreground: {:?}", afkit_process::foreground_owner());
}

#[test]
fn is_fast_enough() {
    let own = std::process::id();
    // The first call in a process also reads the version resources (descriptions are cached afterwards).
    let started = Instant::now();
    snapshot(own).expect("first snapshot");
    let first = started.elapsed();
    println!("first snapshot (cold description cache unless other tests ran first): {first:?}");
    assert!(
        first < Duration::from_secs(5),
        "first snapshot took {first:?}"
    );
    let mut best = Duration::MAX;
    let mut processes = 0;
    for _ in 0..3 {
        let started = Instant::now();
        let snapshot = snapshot(own).expect("snapshot");
        best = best.min(started.elapsed());
        processes =
            snapshot.groups.iter().map(|g| g.count).sum::<usize>() + snapshot.hidden_system_count;
    }
    println!("snapshot of {processes} processes: best {best:?}");
    // The target is < 150 ms for ~300 processes; leave headroom for loaded CI machines and debug builds.
    assert!(
        best < Duration::from_millis(1_500),
        "snapshot took {best:?}"
    );
}
