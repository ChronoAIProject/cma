use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn memory_reconcile_retains_actual_parent_and_target() {
    use MemoryReconcileNext as Next;
    use MemoryReconcileObservation as Observation;
    let observe = memory_initialization_reconcile::<u64, u64, u64, u64>;
    assert_eq!(observe(Observation::Pin(None)), Next::Continue);
    assert_eq!(observe(Observation::Pin(Some(7))), Next::ReadParent(7));
    assert_eq!(
        observe(Observation::Parent {
            pin: 7,
            owner: "owner",
            parent: None
        }),
        Next::Conflict
    );
    assert_eq!(
        observe(Observation::Parent {
            pin: 7,
            owner: "owner",
            parent: Some(("other", SandboxStatus::Retiring, 11))
        }),
        Next::Conflict
    );
    for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        assert_eq!(
            observe(Observation::Parent {
                pin: 7,
                owner: "owner",
                parent: Some(("owner", status, 11))
            }),
            Next::Continue
        );
    }
    assert_eq!(
        observe(Observation::Parent {
            pin: 7,
            owner: "owner",
            parent: Some(("owner", SandboxStatus::Active, 13))
        }),
        Next::CheckTarget { pin: 7, parent: 13 }
    );
    assert_eq!(
        observe(Observation::Target(Ok(17))),
        Next::Compare(Some(17))
    );
    assert_eq!(
        observe(Observation::Target(Err(
            MemoryReconcileTargetError::Conflict
        ))),
        Next::Compare(None)
    );
    assert_eq!(
        observe(Observation::Target(Err(MemoryReconcileTargetError::Other(
            19
        )))),
        Next::Error(19)
    );
}

#[test]
fn memory_claim_route_requires_the_actual_effect() {
    use MemoryClaimRoute as Route;
    assert_eq!(
        memory_workspace_claim_route::<u64>(Some(MajorOpKind::CreateWorkspace), None),
        Route::Create(None)
    );
    assert_eq!(
        memory_workspace_claim_route(Some(MajorOpKind::CreateWorkspace), Some(7u64)),
        Route::Create(Some(7))
    );
    assert_eq!(
        memory_workspace_claim_route(Some(MajorOpKind::RemoveWorkspace), Some(11u64)),
        Route::Remove(11)
    );
    assert_eq!(
        memory_workspace_claim_route::<u64>(Some(MajorOpKind::RemoveWorkspace), None),
        Route::Decline
    );
    assert_eq!(
        memory_workspace_claim_route(None, Some(13u64)),
        Route::Decline
    );
    assert_eq!(
        memory_workspace_claim_route::<u64>(None, None),
        Route::Decline
    );
}

#[test]
fn memory_numbered_expiry_keeps_the_checked_value() {
    assert_eq!(memory_numbered_expiry(-1), None);
    assert_eq!(memory_numbered_expiry(i64::MIN), None);
    assert_eq!(memory_numbered_expiry(0), Some(0));
    assert_eq!(memory_numbered_expiry(13), Some(13));
    assert_eq!(memory_numbered_expiry(i64::MAX), Some(i64::MAX as u64));
}

#[test]
fn memory_expectation_uses_the_exact_aggregate_comparison() {
    assert!(memory_workspace_expectation(None, 8u64, |_, _| panic!(
        "no expected row"
    )));
    assert!(memory_workspace_expectation(Some(7u64), 7u64, |a, b| a == b));
    assert!(!memory_workspace_expectation(Some(7u64), 8u64, |a, b| a == b));
}

#[test]
fn memory_timestamp_conversion_preserves_exact_boundary() {
    assert_eq!(memory_timestamp_millis(None), None);
    assert_eq!(memory_timestamp_millis(Some(0)), Some(0));
    assert_eq!(memory_timestamp_millis(Some(13)), Some(13_000));
    assert_eq!(
        memory_timestamp_millis(Some((i64::MAX as u64) / 1_000)),
        Some(9_223_372_036_854_775_000)
    );
    assert_eq!(
        memory_timestamp_millis(Some((i64::MAX as u64) / 1_000 + 1)),
        None
    );
    assert_eq!(memory_timestamp_millis(Some(u64::MAX)), None);
}

#[test]
fn memory_expiry_requires_selected_phase_and_effect() {
    assert_eq!(
        memory_expiry_write(Some(OpExecPhase::FencingRollback), Some(7u64)),
        Some((7, OpExecPhase::FencingRollback))
    );
    assert_eq!(
        memory_expiry_write::<u64>(Some(OpExecPhase::FencingRollback), None),
        None
    );
    assert_eq!(memory_expiry_write(None, Some(11u64)), None);
    assert_eq!(memory_expiry_write::<u64>(None, None), None);
}

#[test]
fn memory_ready_commit_keeps_normalization_error_priority() {
    assert_eq!(memory_ready_commit::<u64, u64>(Ok(()), Some(7)), Ok(7));
    assert_eq!(
        memory_ready_commit::<u64, u64>(Ok(()), None),
        Err(MemoryReadyCommitError::Missing)
    );
    assert_eq!(
        memory_ready_commit::<u64, u64>(Err(11), Some(13)),
        Err(MemoryReadyCommitError::Invalid(11))
    );
    assert_eq!(
        memory_ready_commit::<u64, u64>(Err(17), None),
        Err(MemoryReadyCommitError::Invalid(17))
    );
}

#[test]
fn memory_discard_write_requires_terminal_success() {
    assert_eq!(
        memory_discard_write::<u64, u64, u64>(Ok(7), 11, "original", 13),
        Ok((7, 11, "original", 13))
    );
    assert_eq!(
        memory_discard_write::<u64, u64, u64>(Err(17), 19, "other", 23),
        Err(17)
    );
}

#[test]
fn lifecycle_child_requires_actual_owner_parent_profile_and_state() {
    let base = LifecycleWorkspaceChild {
        parent_owner: "owner",
        child_owner: "owner",
        parent_id: "parent",
        child_parent: "parent",
        profile_slot: Some(0),
        profile_matches: true,
        status: WorkspaceStatus::Preparing,
        failed: false,
        removed: false,
    };
    assert!(lifecycle_workspace_child(base));
    assert!(lifecycle_workspace_child(LifecycleWorkspaceChild {
        status: WorkspaceStatus::Ready,
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        child_owner: "other",
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        child_parent: "other",
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        profile_slot: None,
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        profile_matches: false,
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        status: WorkspaceStatus::Removing,
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        failed: true,
        ..base
    }));
    assert!(!lifecycle_workspace_child(LifecycleWorkspaceChild {
        removed: true,
        ..base
    }));
}

#[test]
fn lifecycle_deferral_requires_preparation_without_recovery() {
    assert!(lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Preparing,
        false,
        false,
        false
    ));
    assert!(lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Preparing,
        false,
        false,
        true
    ));
    assert!(lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Preparing,
        false,
        true,
        false
    ));
    assert!(!lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Preparing,
        false,
        true,
        true
    ));
    assert!(!lifecycle_workspace_deferral(
        false,
        true,
        WorkspaceStatus::Preparing,
        false,
        false,
        false
    ));
    assert!(!lifecycle_workspace_deferral(
        true,
        false,
        WorkspaceStatus::Preparing,
        false,
        false,
        false
    ));
    assert!(!lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Ready,
        false,
        false,
        false
    ));
    assert!(!lifecycle_workspace_deferral(
        true,
        true,
        WorkspaceStatus::Preparing,
        true,
        false,
        false
    ));
}
