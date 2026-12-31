use cma_runtime::held_storage_rules::*;

#[test]
fn held_metadata_contract() {
    assert!(held_file_allowed(0o100600, 1, 40, 40));
    assert!(!held_file_allowed(0o100600, 2, 40, 40));
    assert!(!held_file_allowed(0o100600, 1, 41, 40));
    assert!(!held_file_allowed(0o100640, 1, 40, 40));
    assert!(!held_file_allowed(0o040700, 1, 40, 40));
    assert!(same_held_file((1, 9), (1, 9)));
    assert!(!same_held_file((1, 9), (2, 9)));
    assert!(!same_held_file((1, 9), (1, 2)));

    assert!(allocated_reserve(16_777_216, 32_768, 16_777_216));
    assert!(!allocated_reserve(16_777_216, 32_767, 16_777_216));
    assert!(!allocated_reserve(16_777_215, 32_768, 16_777_216));
    assert!(!allocated_reserve(16_777_216, u64::MAX, 16_777_216));
}

#[test]
fn held_transfer_contract() {
    assert_eq!(transfer_window(4, 7), Some((4, 7)));
    assert_eq!(transfer_window(-1, 0), None);
    assert_eq!(transfer_window(0, -1), None);
    assert_eq!(file_offset(0), Some(0));
    assert_eq!(file_offset(-1), None);
    assert_eq!(held_read_step(Ok(3), 4), ReadStep::Advance(3));
    assert_eq!(held_read_step(Ok(0), 4), ReadStep::ZeroFill);
    assert_eq!(held_read_step(Err(Some(4)), 4), ReadStep::Retry);
    assert_eq!(held_read_step(Err(Some(9)), 4), ReadStep::Refuse);
    assert_eq!(signed_file_size(Some(16_384)), Some(16_384));
    assert_eq!(signed_file_size(Some(u64::MAX)), Some(-1));
    assert_eq!(signed_file_size(None), None);
    assert!(sync_directory_after_file(b"ledger.sqlite3-journal"));
    assert!(!sync_directory_after_file(b"ledger.sqlite3"));
    assert!(!sync_directory_after_file(b"ledger.sqlite3-journal\0"));
    assert_eq!(held_file_control(1), FileControl::LockState);
    assert_eq!(held_file_control(20), FileControl::HasMoved);
    assert_eq!(held_file_control(19), FileControl::Unsupported);
}

#[test]
fn held_lock_contract() {
    let take_pending = ByteRange {
        mode: RangeMode::Read,
        start: 1_073_741_824,
        length: 1,
    };
    let take_shared = ByteRange {
        mode: RangeMode::Read,
        start: 1_073_741_826,
        length: 510,
    };
    let clear_pending = ByteRange {
        mode: RangeMode::Unlock,
        start: 1_073_741_824,
        length: 1,
    };
    assert_eq!(
        lock_plan(0, 1),
        LockPlan::Shared(take_pending, take_shared, clear_pending)
    );
    assert_eq!(lock_plan(4, 1), LockPlan::Keep);
    assert_eq!(lock_plan(0, 3), LockPlan::Refuse);
    let all = ByteRange {
        mode: RangeMode::Unlock,
        start: 1_073_741_824,
        length: 512,
    };
    assert_eq!(unlock_plan(0), UnlockPlan::All(all));
    assert_eq!(unlock_plan(2), UnlockPlan::Refuse);
    assert_eq!(sqlite_status_precedence(5, 10), 10);
    assert_eq!(sqlite_status_precedence(5, 0), 5);
    assert_eq!(retained_lock_level(5, 3, 4), 3);
    assert_eq!(retained_lock_level(0, 3, 4), 4);
    assert_eq!(range_result(-1, Some(13), 11, 13), RangeResult::Busy);
    assert_eq!(range_result(-1, Some(9), 11, 13), RangeResult::Failed);
    assert_eq!(range_result(0, Some(13), 11, 13), RangeResult::Set);
    assert!(!reserved_in_memory(1));
    assert!(reserved_in_memory(2));
    assert_eq!(observed_reserved_lock(0, 2, 2), Some(0));
    assert_eq!(observed_reserved_lock(0, 1, 2), Some(1));
    assert_eq!(observed_reserved_lock(-1, 1, 2), None);
}

#[test]
fn held_release_contract() {
    let (path, effect) = reserve_release_plan();
    assert_eq!(path, b"emergency.reserve\0");
    assert_eq!(effect, [ReserveStep::Truncate(0), ReserveStep::Sync]);
}

#[test]
fn held_sqlite_constants_match_the_pinned_headers() {
    use rusqlite::ffi;
    assert_eq!(LOCK_NONE, ffi::SQLITE_LOCK_NONE);
    assert_eq!(LOCK_SHARED, ffi::SQLITE_LOCK_SHARED);
    assert_eq!(LOCK_RESERVED, ffi::SQLITE_LOCK_RESERVED);
    assert_eq!(LOCK_PENDING, ffi::SQLITE_LOCK_PENDING);
    assert_eq!(LOCK_EXCLUSIVE, ffi::SQLITE_LOCK_EXCLUSIVE);
    assert_eq!(
        held_file_control(ffi::SQLITE_FCNTL_LOCKSTATE),
        FileControl::LockState
    );
    assert_eq!(
        held_file_control(ffi::SQLITE_FCNTL_HAS_MOVED),
        FileControl::HasMoved
    );
}
