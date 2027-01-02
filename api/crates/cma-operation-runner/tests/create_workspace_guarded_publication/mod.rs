use cma_operation_runner::fenced_timeout::create_workspace_guarded_publication::*;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn locked_parent_checks_every_authority_coordinate() {
    let runtime = RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "v1".into(),
        provision_generation: Some(7),
        bound_at: "bound".into(),
    };
    let parent = WorkspacePublicationParent {
        owner: "owner",
        status: SandboxStatus::Active,
        credential_generation: 7,
        runtime: Some(&runtime),
        runtime_high_water: 9,
        capturing: false,
        archive_pending: false,
    };
    assert!(workspace_locked_publication_parent_matches(
        parent,
        parent,
        7,
        7,
        |a, b| a == b
    ));
    assert!(!workspace_locked_publication_parent_matches(
        parent,
        parent,
        7,
        8,
        |a, b| a == b
    ));
    for wrong in [
        WorkspacePublicationParent {
            owner: "other",
            ..parent
        },
        WorkspacePublicationParent {
            status: SandboxStatus::Paused,
            ..parent
        },
        WorkspacePublicationParent {
            credential_generation: 8,
            ..parent
        },
        WorkspacePublicationParent {
            runtime: None,
            ..parent
        },
        WorkspacePublicationParent {
            runtime_high_water: 10,
            ..parent
        },
        WorkspacePublicationParent {
            capturing: true,
            ..parent
        },
        WorkspacePublicationParent {
            archive_pending: true,
            ..parent
        },
    ] {
        assert!(!workspace_locked_publication_parent_matches(
            parent,
            wrong,
            7,
            7,
            |a, b| a == b
        ));
    }
    for wrong in [
        RuntimeBinding {
            boot_id: None,
            ..runtime.clone()
        },
        RuntimeBinding {
            boot_id: Some("other".into()),
            ..runtime.clone()
        },
        RuntimeBinding {
            runtime_id: "other".into(),
            ..runtime.clone()
        },
        RuntimeBinding {
            runtime_version: "v2".into(),
            ..runtime.clone()
        },
        RuntimeBinding {
            provision_generation: Some(8),
            ..runtime.clone()
        },
        RuntimeBinding {
            bound_at: "other".into(),
            ..runtime.clone()
        },
    ] {
        assert!(!workspace_locked_publication_parent_matches(
            parent,
            WorkspacePublicationParent {
                runtime: Some(&wrong),
                ..parent
            },
            7,
            7,
            |a, b| a == b,
        ));
    }
}

#[test]
fn workspace_rollback_guard_includes_exact_server_equality_and_lease() {
    let mut lease = ActiveOpLease::successor(
        None,
        "workspace:sample:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    let plan = workspace_rollback_fence(WorkspaceStatus::Preparing, &lease).unwrap();
    assert_eq!(
        (
            plan.status,
            plan.kind,
            plan.phase,
            plan.rollback_phase,
            plan.deadline_comparison
        ),
        (
            "preparing",
            "create_workspace",
            "executing",
            "fencing_rollback",
            "$lte"
        )
    );
    assert_eq!(
        (plan.operation, plan.member, plan.fence, plan.deadline_at_ms),
        ("workspace:sample:create", "member", 1, 181000)
    );
    assert!(workspace_rollback_fence(WorkspaceStatus::Removing, &lease).is_none());
    lease.phase = OpExecPhase::FencingRollback;
    assert!(workspace_rollback_fence(WorkspaceStatus::Preparing, &lease).is_none());
    lease.phase = OpExecPhase::Executing;
    lease.op_kind = MajorOpKind::RemoveWorkspace;
    let plan = workspace_rollback_fence(WorkspaceStatus::Removing, &lease).unwrap();
    assert_eq!(
        (plan.status, plan.kind, plan.deadline_comparison),
        ("removing", "remove_workspace", "$lte")
    );
}

#[test]
fn rollback_write_requires_one_match() {
    assert_eq!(workspace_rollback_write(1), WorkspaceRollbackWrite::Applied);
    assert_eq!(
        workspace_rollback_write(0),
        WorkspaceRollbackWrite::InspectMiss
    );
    assert_eq!(
        workspace_rollback_write(2),
        WorkspaceRollbackWrite::InspectMiss
    );
}

#[test]
fn rollback_miss_preserves_stale_and_superseded_distinction() {
    assert_eq!(
        workspace_fence_miss(WorkspaceFenceObservation::Stale),
        WorkspaceFenceMiss::Stale
    );
    assert_eq!(
        workspace_fence_miss(WorkspaceFenceObservation::Current),
        WorkspaceFenceMiss::Superseded
    );
    assert_eq!(
        workspace_fence_miss(WorkspaceFenceObservation::Superseded),
        WorkspaceFenceMiss::Superseded
    );
}
