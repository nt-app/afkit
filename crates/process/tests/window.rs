//! `owner_at_point` and `foreground_owner`. `kill_foreground` is deliberately never called: it would end the
//! user's active application.

mod common;

use std::time::Duration;

use afkit_process::{foreground_owner, owner_at_point};
use common::*;

#[test]
fn foreground_owner_is_a_real_process_when_present() {
    // There may be no foreground window at all (locked workstation, service session).
    if let Some(owner) = foreground_owner() {
        assert_ne!(owner.pid, 0);
        assert!(!owner.name.is_empty());
        assert!(owner.title.as_deref().is_none_or(|t| !t.trim().is_empty()));
    }
}

#[test]
fn owner_at_point_finds_the_window_there() {
    let helper = spawn_window_helper(HelperMode::Polite);
    wait_for_helper_window(helper.pid(), Duration::from_secs(30)).expect("helper window shown");
    let (x, y) = helper_position(helper.pid());
    let owner = owner_at_point(x, y).expect("a window at the helper's position");
    assert_eq!(owner.pid, helper.pid());
    let exe = std::env::current_exe().unwrap();
    assert!(
        owner
            .name
            .eq_ignore_ascii_case(&exe.file_name().unwrap().to_string_lossy()),
        "{}",
        owner.name
    );
    assert_eq!(owner.title.as_deref(), Some(HELPER_TITLE));
}

#[test]
fn owner_at_point_handles_any_coordinates() {
    for (x, y) in [(0, 0), (i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (-1, 5)] {
        if let Some(owner) = owner_at_point(x, y) {
            assert_ne!(owner.pid, 0);
            assert!(!owner.name.is_empty());
        }
    }
}
