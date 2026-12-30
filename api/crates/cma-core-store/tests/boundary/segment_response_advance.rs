use cma_core_store::segment_response_advance::{
    advance_result,
    rules::{advance_proven, capture_check, should_read, CaptureCheck},
};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn advance_requires_targeted_source_evidence() {
    assert!(!advance_proven(None, true));
    assert!(!advance_proven(Some(5), false));
    assert!(advance_proven(Some(5), true));
}

#[test]
fn only_a_proved_and_allowed_advance_can_continue() {
    assert_eq!(advance_result(true, true), Ok(()));
    assert_eq!(
        advance_result(true, false),
        Err(SandboxStoreError::CaptureAdvanced)
    );
    assert_eq!(
        advance_result(false, true),
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        advance_result(false, false),
        Err(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn same_cursor_and_changed_cursor_use_different_evidence() {
    assert_eq!(capture_check(5, 5, 9, 8, false), CaptureCheck::Keep);
    assert_eq!(
        capture_check(5, 5, 8, 8, false),
        CaptureCheck::RequireSameHead
    );
    assert_eq!(
        capture_check(5, 5, 9, 8, true),
        CaptureCheck::RequireSameHead
    );
    assert_eq!(capture_check(6, 5, 9, 8, false), CaptureCheck::ReadHistory);
    assert_eq!(capture_check(4, 5, 9, 8, true), CaptureCheck::ReadHistory);
}

#[test]
fn only_trusted_potential_advances_read_history() {
    assert!(!should_read(false, true));
    assert!(!should_read(true, false));
    assert!(should_read(true, true));
}
