use cma_core_store::workspace_prepare_recovery::{rules::*, *};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::WorkspaceStatus;
use mongodb::bson::{doc, serialize_to_bson, Bson};

const NOW_MS: i64 = 1_794_000_000_000;

#[test]
fn recovery_rules_open_only_a_discarded_or_failed_preparation() {
    assert!(discarded_lease_is_valid(MajorOpKind::CreateWorkspace, 1));
    assert!(!discarded_lease_is_valid(MajorOpKind::CreateWorkspace, 0));
    assert!(!discarded_lease_is_valid(MajorOpKind::RemoveWorkspace, 1));

    let free = RecoveryCustody {
        status: WorkspaceStatus::Failed,
        ready_at: None,
        work_fence: None,
        operation: StoredField::Missing,
    };
    assert!(recovery_can_start(free));
    assert!(recovery_can_start(RecoveryCustody {
        operation: StoredField::Null,
        ..free
    }));
    for held in [
        RecoveryCustody {
            status: WorkspaceStatus::Ready,
            ..free
        },
        RecoveryCustody {
            status: WorkspaceStatus::Preparing,
            ..free
        },
        RecoveryCustody {
            status: WorkspaceStatus::Removed,
            ..free
        },
        RecoveryCustody {
            ready_at: Some("2026-11-14T00:00:00Z"),
            ..free
        },
        RecoveryCustody {
            work_fence: Some(1),
            ..free
        },
        RecoveryCustody {
            operation: StoredField::Stored,
            ..free
        },
    ] {
        assert!(!recovery_can_start(held), "{held:?}");
    }

    let discarded = "workspace_initialize_discarded";
    assert!(failure_has_its_lease(Some(discarded), discarded, Some(1)));
    assert!(!failure_has_its_lease(Some(discarded), discarded, None));
    assert!(failure_has_its_lease(
        Some("prepare_failed"),
        discarded,
        None
    ));
    assert!(failure_has_its_lease(None, discarded, None));

    for (reserved, available) in [
        (None, true),
        (Some(3), true),
        (Some(4), false),
        (Some(5), false),
    ] {
        assert_eq!(slot_is_available(reserved, 4), available);
    }
    for (null, field, counted) in [
        (None, StoredField::Missing, false),
        (Some(true), StoredField::Null, false),
        (Some(false), StoredField::Stored, true),
    ] {
        assert_eq!(stored_field(null), field);
        assert_eq!(slots_are_counted(field), counted);
    }
    for conflicts in [true, false] {
        let parent = RecoveryFailure::ParentLock {
            not_ready: conflicts,
        };
        let replacement = RecoveryFailure::Replacement {
            duplicate_key: conflicts,
        };
        assert_eq!(failure_is_conflict(parent), conflicts);
        assert_eq!(failure_is_conflict(replacement), conflicts);
    }
}

#[test]
fn a_discarded_initialization_is_read_back_exactly() {
    let row = |lease: Bson| doc! { DISCARDED_INITIALIZATION_LEASE: lease };
    let lease = |kind| {
        ActiveOpLease::successor(
            None,
            "create".into(),
            kind,
            "workspace-admission".into(),
            NOW_MS,
        )
        .unwrap()
    };
    let created = lease(MajorOpKind::CreateWorkspace);
    assert_eq!(discarded_initialization_lease(&doc! {}), Ok(None));
    assert_eq!(
        discarded_initialization_lease(&row(serialize_to_bson(&created).unwrap())),
        Ok(Some(created.clone()))
    );
    let invalid = Err(SandboxStoreError::Corrupt(
        "invalid discarded Workspace initialization lease".into(),
    ));
    let mut unnumbered = created;
    unnumbered.op_fence = 0;
    for lease in [unnumbered, lease(MajorOpKind::RemoveWorkspace)] {
        let stored = row(serialize_to_bson(&lease).unwrap());
        assert_eq!(discarded_initialization_lease(&stored), invalid);
    }
    assert!(matches!(
        discarded_initialization_lease(&row("lease".into())),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
