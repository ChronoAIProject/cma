use cma_core_store::agent_log_segments::writer_plan::{
    ensure_append_batch_size,
    rollover::{action, normal_required, RolloverAction, RolloverRefusal},
    AppendCapacity, RolloverPermission, SourceFormat,
};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn batch_size_keeps_the_last_slot() {
    assert!(ensure_append_batch_size(0).is_ok());
    assert!(ensure_append_batch_size(64).is_ok());
    for count in [65, usize::MAX] {
        assert!(matches!(
            ensure_append_batch_size(count),
            Err(SandboxStoreError::AgentLogCapacityExceeded)
        ));
    }
}

#[test]
fn normal_hint_requires_a_nonempty_batch_that_fits_an_empty_segment() {
    let full = (10_000, 67_108_864);
    assert_eq!(normal_required(full, (0, 0)), Some(false));
    assert_eq!(normal_required(full, (1, 1)), Some(true));
    assert_eq!(normal_required((9_999, 67_108_863), (1, 1)), Some(false));
    assert_eq!(normal_required((0, 0), (1, 67_108_865)), None);
}

#[test]
fn legacy_full_recovery_and_closed_admission_keep_their_order() {
    let full = (10_000, 67_108_864);
    let legacy = SourceFormat::Legacy;
    let segmented = SourceFormat::Segmented;
    let normal = AppendCapacity::Normal;
    let allowed = RolloverPermission::Normal;
    let closed = RolloverPermission::Closed;
    let recovery = RolloverPermission::SegmentedRecovery;
    for (source, permission, ordinal, active, pending, expected) in [
        (legacy, allowed, 0, full, (0, 0), Ok(RolloverAction::Seal)),
        (
            legacy,
            closed,
            1,
            full,
            (10_001, 0),
            Err(RolloverRefusal::Corrupt),
        ),
        (
            legacy,
            closed,
            0,
            full,
            (10_001, 0),
            Err(RolloverRefusal::AdmissionClosed),
        ),
        (
            segmented,
            closed,
            2,
            full,
            (0, 0),
            Ok(RolloverAction::Append),
        ),
        (
            segmented,
            closed,
            2,
            full,
            (1, 1),
            Err(RolloverRefusal::AdmissionClosed),
        ),
        (
            segmented,
            recovery,
            2,
            (1, 80),
            (0, 0),
            Ok(RolloverAction::Seal),
        ),
        (
            segmented,
            recovery,
            2,
            full,
            (1, 1),
            Err(RolloverRefusal::Corrupt),
        ),
        (
            segmented,
            recovery,
            2,
            full,
            (10_001, 0),
            Err(RolloverRefusal::Capacity),
        ),
        (
            segmented,
            recovery,
            2,
            (0, 0),
            (0, 0),
            Err(RolloverRefusal::Capacity),
        ),
    ] {
        assert_eq!(
            action(source, permission, ordinal, normal, active, pending),
            expected
        );
    }
    assert_eq!(
        action(
            segmented,
            allowed,
            2,
            AppendCapacity::Delete,
            (10_128, 1),
            (1, 0)
        ),
        Err(RolloverRefusal::Capacity)
    );
}
