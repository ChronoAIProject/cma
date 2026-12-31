use cma_runtime::retirement_walk::*;

#[test]
fn retirement_walk_boundaries() {
    assert_eq!(following_table(Kind::Authority), Some(Kind::Cleanup));
    assert_eq!(following_table(Kind::Cleanup), Some(Kind::Scopes));
    assert_eq!(following_table(Kind::Scopes), Some(Kind::Processes));
    assert!(!finish_inventory(Kind::Scopes, false));
    assert!(cleanup_owner(CleanupKey::Process));
    assert!(cleanup_owner(CleanupKey::Worktree));
    assert_eq!(authority_width(8, 4, 8, 0, 1, 0), 21);
    assert_eq!(operation_width(8, 4, 8, 0), 29);
    assert_eq!(process_width(8, 1, 7, 5), 21);
    assert_eq!(resource_scope(7, CleanupKey::Process), 7);
    assert_eq!(following_table(Kind::Operations), Some(Kind::Authority));
    assert_eq!(following_table(Kind::Processes), None);
    assert_eq!(finish_inventory(Kind::Processes, false), true);
    assert_eq!(finish_inventory(Kind::Processes, true), false);
    assert_eq!(initial_scope(0), true);
    assert_eq!(initial_scope(1), false);
    assert_eq!(scope_only(Kind::Scopes), true);
    assert_eq!(scope_only(Kind::Cleanup), false);
    assert_eq!(authority_present(1), true);
    assert_eq!(authority_present(0), false);
    assert_eq!(operation_width(1, 2, 3, 4), 19usize);
    assert_eq!(operation_width(usize::MAX, 1, 1, 1), usize::MAX);
    assert_eq!(authority_width(1, 2, 3, 4, 5, 6), 21usize);
    assert_eq!(authority_width(usize::MAX, 1, 1, 1, 1, 1), usize::MAX);
    assert_eq!(cleanup_width(1, 2), 4usize);
    assert_eq!(cleanup_width(usize::MAX, 1), usize::MAX);
    assert_eq!(scope_width(8), 24usize);
    assert_eq!(scope_width(usize::MAX), usize::MAX);
    assert_eq!(process_width(1, 2, 3, 4), 10usize);
    assert_eq!(process_width(usize::MAX, 1, 1, 1), usize::MAX);
    assert_eq!(cleanup_owner(CleanupKey::Home), true);
    assert_eq!(cleanup_owner(CleanupKey::Skill), false);
    assert_eq!(scan_time(29999999999), true);
    assert_eq!(scan_time(30000000000), false);
    assert_eq!(selection_size_limit(4,4), true);
    assert_eq!(selection_size_limit(5,4), false);
    assert_eq!(resource_scope(9, CleanupKey::Skill), 0u64);
    assert_eq!(resource_scope(9, CleanupKey::Home), 9u64);
}
