//! Process-tree logic, kept free of OS calls so it can be tested with made-up processes.
//!
//! Parent PIDs in a snapshot can be stale: when a parent exits, Windows may hand its PID to an unrelated new
//! process, which then looks like the parent of the old one's children. A child is therefore accepted only if it
//! was created no earlier than its parent. (A PID reused between the snapshot and the moment a process is opened
//! is caught when it is opened, by its image name; see `kill::open_victim`.)

use std::collections::{HashMap, HashSet, VecDeque};

use crate::sys::ProcEntry;

/// Children of every PID in a snapshot, as indices into the entry slice.
pub(crate) struct ChildIndex(HashMap<u32, Vec<usize>>);

impl ChildIndex {
    pub(crate) fn new(entries: &[ProcEntry]) -> Self {
        let mut map: HashMap<u32, Vec<usize>> = HashMap::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            if entry.pid != entry.ppid {
                map.entry(entry.ppid).or_default().push(index);
            }
        }
        Self(map)
    }

    pub(crate) fn children(&self, pid: u32) -> &[usize] {
        self.0.get(&pid).map_or(&[], Vec::as_slice)
    }
}

/// What the caller learned about a candidate child.
pub(crate) enum Visit<T> {
    /// Live process created at `created`: keep it and walk its children.
    Descend { created: u64, data: T },
    /// Live process created at `created`: keep it but do not walk its children (protected or own).
    Stop { created: u64, data: T },
    /// Could not be inspected (exited, inaccessible): ignore it and its children.
    Skip,
}

/// A verified descendant.
pub(crate) struct Found<T> {
    /// Index into the entry slice.
    pub index: usize,
    pub data: T,
}

/// Breadth-first walk over the verified descendants of `root_pid` (created at `root_created`).
///
/// `visit` is called once per candidate. Accepted PIDs are added to `visited` and never visited again, so several
/// walks can share one set. Rejected candidates (older than their parent) are not added: they may still be
/// legitimate roots of their own.
pub(crate) fn walk_descendants<T>(
    entries: &[ProcEntry],
    index: &ChildIndex,
    root_pid: u32,
    root_created: u64,
    visited: &mut HashSet<u32>,
    mut visit: impl FnMut(&ProcEntry) -> Visit<T>,
) -> Vec<Found<T>> {
    let mut found = Vec::new();
    let mut queue = VecDeque::from([(root_pid, root_created)]);
    while let Some((parent, parent_created)) = queue.pop_front() {
        for &child_index in index.children(parent) {
            let child = &entries[child_index];
            if child.pid == 0 || child.pid == root_pid || visited.contains(&child.pid) {
                continue;
            }
            let (created, data, descend) = match visit(child) {
                Visit::Descend { created, data } => (created, data, true),
                Visit::Stop { created, data } => (created, data, false),
                Visit::Skip => continue,
            };
            if created < parent_created {
                log::debug!(
                    "PID {} ({}) is not a child of PID {parent}: the parent PID was reused",
                    child.pid,
                    child.name
                );
                continue;
            }
            visited.insert(child.pid);
            if descend {
                queue.push_back((child.pid, created));
            }
            found.push(Found {
                index: child_index,
                data,
            });
        }
    }
    found
}

/// AFKit's own process and its verified descendants (e.g. the WebView2 processes): never listed nor ended.
///
/// `created_of` returns a live process's creation time, or `None` when it cannot be read.
pub(crate) fn own_tree(
    entries: &[ProcEntry],
    index: &ChildIndex,
    own_pid: u32,
    mut created_of: impl FnMut(u32) -> Option<u64>,
) -> HashSet<u32> {
    let mut own = HashSet::from([own_pid]);
    if own_pid == 0 || !entries.iter().any(|e| e.pid == own_pid) {
        return own;
    }
    let Some(own_created) = created_of(own_pid) else {
        return own;
    };
    let mut visited = HashSet::from([own_pid]);
    let found = walk_descendants(
        entries,
        index,
        own_pid,
        own_created,
        &mut visited,
        |child| match created_of(child.pid) {
            Some(created) => Visit::Descend { created, data: () },
            None => Visit::Skip,
        },
    );
    own.extend(found.iter().map(|f| entries[f.index].pid));
    own
}

/// A process scheduled to be ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OrderItem {
    pub pid: u32,
    pub ppid: u32,
    pub created: u64,
}

/// Indices of `items` ordered so that every process comes before its parent (children first).
///
/// The depth of an item is the length of its chain of parents inside `items`, following only links where the
/// parent is not newer than the child. Deeper items go first; ties: newest first, then input order.
pub(crate) fn kill_order(items: &[OrderItem]) -> Vec<usize> {
    let by_pid: HashMap<u32, usize> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.pid, i))
        .collect();
    let depths: Vec<usize> = (0..items.len())
        .map(|start| {
            let mut depth = 0;
            let mut current = start;
            // Bounded by the number of items, so even a corrupt PID cycle terminates.
            while depth < items.len() {
                match by_pid.get(&items[current].ppid) {
                    Some(&parent)
                        if parent != current && items[parent].created <= items[current].created =>
                    {
                        depth += 1;
                        current = parent;
                    }
                    _ => break,
                }
            }
            depth
        })
        .collect();
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        depths[b]
            .cmp(&depths[a])
            .then(items[b].created.cmp(&items[a].created))
            .then(a.cmp(&b))
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pid: u32, ppid: u32) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            name: format!("p{pid}.exe"),
        }
    }

    /// Walks from `root` with creation times from `times` (missing = cannot be inspected).
    fn walk(entries: &[ProcEntry], root: u32, times: &HashMap<u32, u64>) -> Vec<u32> {
        let index = ChildIndex::new(entries);
        let mut visited = HashSet::from([root]);
        walk_descendants(
            entries,
            &index,
            root,
            times[&root],
            &mut visited,
            |child| match times.get(&child.pid) {
                Some(&created) => Visit::Descend {
                    created,
                    data: child.pid,
                },
                None => Visit::Skip,
            },
        )
        .into_iter()
        .map(|f| f.data)
        .collect()
    }

    #[test]
    fn walks_a_whole_tree_breadth_first() {
        // 10 ─┬─ 20 ── 40
        //     └─ 30 ── 50 ── 60
        let entries = [
            entry(10, 1),
            entry(20, 10),
            entry(30, 10),
            entry(40, 20),
            entry(50, 30),
            entry(60, 50),
        ];
        let times = HashMap::from([
            (10, 100),
            (20, 110),
            (30, 120),
            (40, 130),
            (50, 140),
            (60, 150),
        ]);
        assert_eq!(walk(&entries, 10, &times), vec![20, 30, 40, 50, 60]);
        assert_eq!(walk(&entries, 30, &times), vec![50, 60]);
        assert_eq!(walk(&entries, 60, &times), Vec::<u32>::new());
    }

    #[test]
    fn rejects_children_older_than_their_parent() {
        // PID 10 exited; its PID was reused by a newer process. 20 is the old 10's child, not the new one's.
        let entries = [entry(10, 1), entry(20, 10), entry(30, 20)];
        let times = HashMap::from([(10, 500), (20, 100), (30, 600)]);
        assert_eq!(walk(&entries, 10, &times), Vec::<u32>::new());
    }

    #[test]
    fn newer_children_are_accepted_whatever_the_clock_says() {
        // No wall-clock bound: a creation time "in the future" (the clock was set back) is still a child.
        let entries = [entry(10, 1), entry(20, 10), entry(30, 20)];
        let times = HashMap::from([(10, 100), (20, u64::MAX - 1), (30, u64::MAX)]);
        assert_eq!(walk(&entries, 10, &times), vec![20, 30]);
    }

    #[test]
    fn equal_creation_times_count_as_children() {
        // Creation times can be identical when a child starts within the same clock tick.
        let entries = [entry(10, 1), entry(20, 10)];
        let times = HashMap::from([(10, 100), (20, 100)]);
        assert_eq!(walk(&entries, 10, &times), vec![20]);
    }

    #[test]
    fn skipped_children_hide_their_subtree() {
        let entries = [entry(10, 1), entry(20, 10), entry(30, 20)];
        let times = HashMap::from([(10, 100), (30, 300)]);
        assert_eq!(walk(&entries, 10, &times), Vec::<u32>::new());
    }

    #[test]
    fn stop_keeps_the_child_but_not_its_subtree() {
        let entries = [entry(10, 1), entry(20, 10), entry(30, 20), entry(40, 10)];
        let index = ChildIndex::new(&entries);
        let mut visited = HashSet::from([10]);
        let found = walk_descendants(&entries, &index, 10, 100, &mut visited, |child| match child
            .pid
        {
            20 => Visit::Stop {
                created: 200,
                data: child.pid,
            },
            pid => Visit::Descend {
                created: 300,
                data: pid,
            },
        });
        let pids: Vec<u32> = found.iter().map(|f| f.data).collect();
        assert_eq!(pids, vec![20, 40]);
        assert!(visited.contains(&20));
        assert!(!visited.contains(&30));
    }

    #[test]
    fn self_parented_and_cyclic_entries_terminate() {
        // PID 0 is its own parent in toolhelp; a corrupt cycle 20 ↔ 30 must not loop forever.
        let entries = [
            entry(0, 0),
            entry(4, 0),
            entry(10, 4),
            entry(20, 30),
            entry(30, 20),
        ];
        let times = HashMap::from([(0, 0), (4, 0), (10, 50), (20, 100), (30, 100)]);
        assert_eq!(walk(&entries, 0, &times), vec![4, 10]);
        assert_eq!(walk(&entries, 20, &times), vec![30]);
    }

    #[test]
    fn shared_visited_set_prevents_duplicates() {
        let entries = [entry(10, 1), entry(20, 10), entry(30, 20)];
        let index = ChildIndex::new(&entries);
        let mut visited = HashSet::from([10]);
        let first = walk_descendants(&entries, &index, 10, 100, &mut visited, |c| {
            Visit::Descend {
                created: 200 + c.pid as u64,
                data: (),
            }
        });
        assert_eq!(first.len(), 2);
        let second = walk_descendants(&entries, &index, 20, 220, &mut visited, |c| {
            Visit::Descend {
                created: 200 + c.pid as u64,
                data: (),
            }
        });
        assert!(second.is_empty());
    }

    #[test]
    fn own_tree_contains_own_pid_and_verified_descendants() {
        let entries = [
            entry(100, 1),
            entry(200, 100),
            entry(300, 200),
            entry(400, 100), // PID reuse: older than 100
            entry(500, 9),
        ];
        let times = HashMap::from([(100, 10), (200, 20), (300, 30), (400, 5), (500, 40)]);
        let index = ChildIndex::new(&entries);
        let own = own_tree(&entries, &index, 100, |pid| times.get(&pid).copied());
        assert_eq!(own, HashSet::from([100, 200, 300]));
    }

    #[test]
    fn own_tree_of_unknown_or_unreadable_pid_is_just_that_pid() {
        let entries = [entry(100, 1), entry(200, 100)];
        let index = ChildIndex::new(&entries);
        assert_eq!(
            own_tree(&entries, &index, 7, |_| Some(1)),
            HashSet::from([7])
        );
        assert_eq!(
            own_tree(&entries, &index, 100, |_| None),
            HashSet::from([100])
        );
        assert_eq!(
            own_tree(&[entry(0, 0), entry(4, 0)], &index, 0, |_| Some(1)),
            HashSet::from([0])
        );
    }

    fn item(pid: u32, ppid: u32, created: u64) -> OrderItem {
        OrderItem { pid, ppid, created }
    }

    fn ordered_pids(items: &[OrderItem]) -> Vec<u32> {
        kill_order(items)
            .into_iter()
            .map(|i| items[i].pid)
            .collect()
    }

    #[test]
    fn children_come_before_parents() {
        // 1 → 2 → 3, 1 → 4
        let items = [
            item(1, 0, 10),
            item(2, 1, 20),
            item(3, 2, 30),
            item(4, 1, 15),
        ];
        let order = ordered_pids(&items);
        let pos = |pid| order.iter().position(|&p| p == pid).unwrap();
        assert!(pos(3) < pos(2));
        assert!(pos(2) < pos(1));
        assert!(pos(4) < pos(1));
        assert_eq!(order.len(), 4);
    }

    #[test]
    fn order_does_not_depend_on_input_order() {
        // Roots listed child-first, e.g. a name target matching both a process and its grandchild.
        let items = [
            item(3, 2, 30),
            item(1, 0, 10),
            item(2, 1, 20),
            item(5, 3, 40),
        ];
        assert_eq!(ordered_pids(&items), vec![5, 3, 2, 1]);
    }

    #[test]
    fn stale_parent_links_do_not_affect_order() {
        // 2 claims parent 1, but 1 is newer: PID reuse, so they are unrelated; newest first among equals.
        let items = [item(1, 0, 50), item(2, 1, 20)];
        assert_eq!(ordered_pids(&items), vec![1, 2]);
    }

    #[test]
    fn unrelated_processes_keep_newest_first_then_input_order() {
        let items = [
            item(1, 0, 10),
            item(2, 0, 30),
            item(3, 0, 30),
            item(4, 0, 20),
        ];
        assert_eq!(ordered_pids(&items), vec![2, 3, 4, 1]);
    }

    #[test]
    fn order_handles_cycles_and_empty_input() {
        assert!(kill_order(&[]).is_empty());
        let items = [item(1, 2, 10), item(2, 1, 10), item(3, 3, 5)];
        let order = kill_order(&items);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2]);
    }
}
