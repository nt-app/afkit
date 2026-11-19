//! The grouped process list.

use std::collections::HashMap;
use std::time::Instant;

use crate::protect::{group_key, is_protected, is_shell};
use crate::sys::{self, LIST_RIGHTS, OpenFailure, ProcEntry, Process};
use crate::toplevel::{self, MainTitle};
use crate::tree::{self, ChildIndex};
use crate::{ProcessError, ProcessGroup, ProcessInfo, ProcessSnapshot, ProcessWarning, version};

/// Lists running processes grouped by executable name, largest memory first.
///
/// Left out: protected system processes (counted in `hidden_system_count`, see [`is_protected`]) and AFKit
/// itself, i.e. `own_pid` and its verified descendants such as its WebView2 processes. Each process gets its
/// image path, private working set, main window title and whether AFKit may end it; each group gets the
/// `FileDescription` of its executable and a warning for `explorer.exe`.
///
/// Typically takes 10–40 ms for ~300 processes (descriptions are cached per path after the first call).
///
/// # Errors
/// [`ProcessError::Os`] when the toolhelp snapshot cannot be taken.
pub fn snapshot(own_pid: u32) -> Result<ProcessSnapshot, ProcessError> {
    let started = Instant::now();
    let entries = sys::process_entries()?;

    let mut hidden_system_count = 0;
    let mut listed: Vec<(&ProcEntry, Inspection)> = Vec::with_capacity(entries.len());
    let mut created: HashMap<u32, u64> = HashMap::with_capacity(entries.len());
    for entry in &entries {
        if is_protected(&entry.name, entry.pid) {
            hidden_system_count += 1;
            continue;
        }
        if entry.pid == own_pid {
            continue;
        }
        let Some(inspection) = inspect(entry.pid) else {
            continue; // exited in the meantime
        };
        if let Some(time) = inspection.created {
            created.insert(entry.pid, time);
        }
        listed.push((entry, inspection));
    }

    let index = ChildIndex::new(&entries);
    let own_created = sys::creation_time_of(own_pid);
    let own = tree::own_tree(&entries, &index, own_pid, |pid| {
        if pid == own_pid {
            own_created
        } else {
            created.get(&pid).copied()
        }
    });
    let titles = toplevel::main_window_titles(own_pid);

    let rows = listed
        .into_iter()
        .filter(|(entry, _)| !own.contains(&entry.pid))
        .map(|(entry, inspection)| {
            let main = titles.get(&entry.pid);
            Row {
                info: ProcessInfo {
                    pid: entry.pid,
                    parent_pid: entry.ppid,
                    name: entry.name.clone(),
                    path: inspection.path,
                    title: main.map(|m| m.title.clone()),
                    memory_bytes: inspection.memory_bytes,
                    accessible: inspection.accessible,
                    created_ms: inspection.created.map(sys::filetime_to_unix_ms),
                },
                title_key: main.map(MainTitle::key),
            }
        })
        .collect();
    let mut groups = group_rows(rows);
    for group in &mut groups {
        group.description = group.path.as_deref().and_then(version::file_description);
    }

    log::debug!(
        "process snapshot: {} groups, {} hidden system processes, {:?}",
        groups.len(),
        hidden_system_count,
        started.elapsed()
    );
    Ok(ProcessSnapshot {
        groups,
        hidden_system_count,
    })
}

/// What could be read about one process.
struct Inspection {
    accessible: bool,
    path: Option<String>,
    memory_bytes: u64,
    created: Option<u64>,
}

/// Opens `pid` for query (proving along the way whether it could be ended). `None` if it no longer runs.
fn inspect(pid: u32) -> Option<Inspection> {
    let process = match Process::open_first(pid, &LIST_RIGHTS) {
        Ok(process) => process,
        Err(OpenFailure::Gone) => return None,
        Err(_) => {
            return Some(Inspection {
                accessible: false,
                path: None,
                memory_bytes: 0,
                created: None,
            });
        }
    };
    if process.has_exited() {
        return None;
    }
    Some(Inspection {
        accessible: process.can_terminate(),
        path: process.image_path(),
        memory_bytes: process.private_working_set().unwrap_or(0),
        created: process.creation_time(),
    })
}

/// One process ready for grouping; `title_key` ranks its main window (see [`MainTitle::key`]).
pub(crate) struct Row {
    pub info: ProcessInfo,
    pub title_key: Option<(u8, usize)>,
}

/// Groups rows case-insensitively by executable name and sorts groups and instances by memory (descending).
/// Descriptions are left empty for the caller.
pub(crate) fn group_rows(rows: Vec<Row>) -> Vec<ProcessGroup> {
    let mut slots: HashMap<String, usize> = HashMap::new();
    let mut buckets: Vec<Vec<Row>> = Vec::new();
    for row in rows {
        let slot = *slots.entry(group_key(&row.info.name)).or_insert_with(|| {
            buckets.push(Vec::new());
            buckets.len() - 1
        });
        buckets[slot].push(row);
    }

    let mut groups: Vec<ProcessGroup> = buckets
        .into_iter()
        .map(|mut rows| {
            rows.sort_by(|a, b| {
                b.info
                    .memory_bytes
                    .cmp(&a.info.memory_bytes)
                    .then(a.info.pid.cmp(&b.info.pid))
            });
            let title = rows
                .iter()
                .filter_map(|row| Some((row.title_key?, row.info.title.as_ref()?)))
                .min_by_key(|(key, _)| *key)
                .map(|(_, title)| title.clone());
            let name = rows[0].info.name.clone();
            ProcessGroup {
                path: rows.iter().find_map(|row| row.info.path.clone()),
                description: None,
                count: rows.len(),
                memory_bytes: rows
                    .iter()
                    .fold(0u64, |sum, row| sum.saturating_add(row.info.memory_bytes)),
                title,
                warning: is_shell(&name).then_some(ProcessWarning::ShellRestarts),
                instances: rows.into_iter().map(|row| row.info).collect(),
                name,
            }
        })
        .collect();
    groups.sort_by(|a, b| {
        b.memory_bytes
            .cmp(&a.memory_bytes)
            .then_with(|| group_key(&a.name).cmp(&group_key(&b.name)))
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, name: &str, memory: u64, title: Option<(&str, u8, usize)>) -> Row {
        Row {
            info: ProcessInfo {
                pid,
                parent_pid: 1,
                name: name.into(),
                path: Some(format!("C:\\Apps\\{name}")),
                title: title.map(|(text, _, _)| text.to_owned()),
                memory_bytes: memory,
                accessible: true,
                created_ms: None,
            },
            title_key: title.map(|(_, rank, z)| (rank, z)),
        }
    }

    #[test]
    fn groups_case_insensitively_and_sums_memory() {
        let groups = group_rows(vec![
            row(10, "chrome.exe", 100, None),
            row(11, "Chrome.EXE", 300, None),
            row(12, "chrome.exe", 200, None),
            row(20, "notepad.exe", 50, None),
        ]);
        assert_eq!(groups.len(), 2);
        let chrome = &groups[0];
        assert_eq!(chrome.count, 3);
        assert_eq!(chrome.memory_bytes, 600);
        assert_eq!(
            chrome.instances.iter().map(|i| i.pid).collect::<Vec<_>>(),
            vec![11, 12, 10]
        );
        // Name and path come from the largest instance.
        assert_eq!(chrome.name, "Chrome.EXE");
        assert_eq!(chrome.path.as_deref(), Some("C:\\Apps\\Chrome.EXE"));
        assert_eq!(groups[1].name, "notepad.exe");
        assert_eq!(groups[1].count, groups[1].instances.len());
    }

    #[test]
    fn sorts_groups_by_memory_then_name() {
        let groups = group_rows(vec![
            row(1, "b.exe", 10, None),
            row(2, "a.exe", 10, None),
            row(3, "c.exe", 30, None),
            row(4, "B.exe", 5, None),
        ]);
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec!["c.exe", "b.exe", "a.exe"]);
        assert_eq!(groups[1].memory_bytes, 15);
    }

    #[test]
    fn instances_with_equal_memory_sort_by_pid() {
        let groups = group_rows(vec![
            row(30, "a.exe", 0, None),
            row(10, "a.exe", 0, None),
            row(20, "a.exe", 0, None),
        ]);
        assert_eq!(
            groups[0]
                .instances
                .iter()
                .map(|i| i.pid)
                .collect::<Vec<_>>(),
            vec![10, 20, 30]
        );
    }

    #[test]
    fn representative_title_is_the_best_ranked_window() {
        let groups = group_rows(vec![
            row(1, "app.exe", 500, Some(("Dialog", 2, 0))),
            row(2, "app.exe", 100, Some(("Main window", 0, 7))),
            row(3, "app.exe", 50, Some(("Other main", 0, 9))),
            row(4, "app.exe", 10, None),
        ]);
        assert_eq!(groups[0].title.as_deref(), Some("Main window"));
        let titles: Vec<Option<&str>> = groups[0]
            .instances
            .iter()
            .map(|i| i.title.as_deref())
            .collect();
        assert_eq!(
            titles,
            vec![
                Some("Dialog"),
                Some("Main window"),
                Some("Other main"),
                None
            ]
        );
    }

    #[test]
    fn groups_without_windows_have_no_title() {
        let groups = group_rows(vec![row(1, "svc.exe", 1, None)]);
        assert_eq!(groups[0].title, None);
    }

    #[test]
    fn path_falls_back_to_any_known_instance() {
        let mut big = row(1, "x.exe", 100, None);
        big.info.path = None;
        let mut small = row(2, "x.exe", 1, None);
        small.info.path = Some("C:\\x.exe".into());
        let groups = group_rows(vec![big, small]);
        assert_eq!(groups[0].path.as_deref(), Some("C:\\x.exe"));
        let mut lonely = row(3, "y.exe", 1, None);
        lonely.info.path = None;
        assert_eq!(group_rows(vec![lonely])[0].path, None);
    }

    #[test]
    fn explorer_gets_the_shell_warning() {
        let groups = group_rows(vec![
            row(1, "Explorer.EXE", 1, None),
            row(2, "iexplore.exe", 1, None),
        ]);
        let explorer = groups.iter().find(|g| g.name == "Explorer.EXE").unwrap();
        assert_eq!(explorer.warning, Some(ProcessWarning::ShellRestarts));
        let other = groups.iter().find(|g| g.name == "iexplore.exe").unwrap();
        assert_eq!(other.warning, None);
    }

    #[test]
    fn memory_sum_saturates() {
        let groups = group_rows(vec![
            row(1, "a.exe", u64::MAX, None),
            row(2, "a.exe", 5, None),
        ]);
        assert_eq!(groups[0].memory_bytes, u64::MAX);
    }

    #[test]
    fn empty_input_gives_no_groups() {
        assert!(group_rows(Vec::new()).is_empty());
    }
}
