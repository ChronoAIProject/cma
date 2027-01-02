use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::{
    prepared_child_fence, prepared_ready_sequence, prepared_startup_receipt,
    prepared_workspace_authority, PreparedChildFence, PreparedReadySequence, PreparedStartupSource,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[test]
fn prepared_startup_preserves_the_original_held_receipt() {
    use PreparedStartupSource::{Publication, Rollback};
    let check = prepared_startup_receipt::<u8, u64>;
    assert_eq!(check(Publication(Some(23)), true, Some(41)), Some(Some(41)));
    assert_eq!(check(Publication(None), false, None), Some(None));
    assert_eq!(check(Publication(None), true, Some(41)), None);
    assert_eq!(check(Publication(Some(23)), true, None), None);
    assert_eq!(check(Rollback, true, Some(41)), Some(Some(41)));
    assert_eq!(check(Rollback, false, Some(41)), None);
}

#[test]
fn prepared_children_keep_both_fences_and_ordered_ready_events() {
    assert_eq!(
        prepared_child_fence(18, 22, 5),
        Some(PreparedChildFence {
            receiver: 22,
            next: 23
        })
    );
    assert_eq!(
        prepared_child_fence(23, 16, 41),
        Some(PreparedChildFence {
            receiver: 23,
            next: 41
        })
    );
    assert_eq!(prepared_child_fence(18, i64::MAX as u64, 0), None);
    assert_eq!(
        prepared_ready_sequence(u64::MAX - 2),
        Some(PreparedReadySequence {
            opened: u64::MAX - 1,
            ready: u64::MAX
        })
    );
    assert_eq!(prepared_ready_sequence(u64::MAX - 1), None);
}

#[test]
fn prepared_workspace_requires_its_original_executing_custody() {
    use MajorOpKind::{ClaimPreparedSandbox, CreateWorkspace};
    use OpExecPhase::{Executing, FencingRollback};

    let authority = |key, kind, fence, origin, phase| {
        prepared_workspace_authority(key, "child", kind, fence, origin, 17, phase)
    };
    assert!(authority("child", CreateWorkspace, 17, 17, Executing));
    assert!(!authority("other", CreateWorkspace, 17, 17, Executing));
    assert!(!authority("child", ClaimPreparedSandbox, 17, 17, Executing));
    assert!(!authority("child", CreateWorkspace, 18, 17, Executing));
    assert!(!authority("child", CreateWorkspace, 17, 16, Executing));
    assert!(!authority(
        "child",
        CreateWorkspace,
        17,
        17,
        FencingRollback
    ));
}
