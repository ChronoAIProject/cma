use cma_operation_runner::fenced_timeout::create_workspace_rules::*;
use cma_operation_runner::workspace::parent::WorkspaceParentWitness;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

const WITNESS: WorkspaceParentWitness<'static> = WorkspaceParentWitness {
    sandbox_id: "sandbox",
    owner: "owner",
    status: SandboxStatus::Active,
    runtime: None,
    credential_generation: 9,
    runtime_high_water: 10,
};

#[test]
fn parent_authority_preserves_snapshot_and_numbered_custody() {
    let lease = ActiveOpLease::successor(
        None,
        "parent:operation:1".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    let current = WorkspaceParentAuthority {
        witness: WITNESS,
        lease: Some(&lease),
    };
    let foreign = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            sandbox_id: "foreign",
            ..WITNESS
        },
        lease: None,
    };
    assert!(!workspace_parent_authority_changed(foreign, current));
    let changed = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            credential_generation: 10,
            ..WITNESS
        },
        ..current
    };
    assert!(workspace_parent_authority_changed(changed, current));
    assert!(workspace_parent_authority_changed(
        WorkspaceParentAuthority {
            lease: None,
            ..current
        },
        current
    ));
    assert!(!workspace_parent_authority_changed(current, current));

    let mut member = lease.clone();
    member.owner_member = "member-b".into();
    let mut fence = lease.clone();
    fence.op_fence += 1;
    let mut deadline = lease.clone();
    deadline.deadline_at_ms += 1;
    let mut phase = lease.clone();
    phase.phase = OpExecPhase::FencingRollback;
    let mut operation = lease.clone();
    operation.op_id = "parent:operation:2".into();
    let mut kind = lease.clone();
    kind.op_kind = MajorOpKind::PauseSandbox;
    for changed in [&member, &fence, &deadline, &phase, &operation, &kind] {
        assert!(workspace_parent_authority_changed(
            WorkspaceParentAuthority {
                lease: Some(changed),
                ..current
            },
            current,
        ));
        let foreign_changed = WorkspaceParentAuthority {
            lease: Some(changed),
            ..foreign
        };
        assert!(!workspace_parent_authority_changed(
            foreign_changed,
            current
        ));
    }
    let renewed = lease.renew(2_000).unwrap();
    assert!(!workspace_parent_authority_changed(
        WorkspaceParentAuthority {
            lease: Some(&renewed),
            ..current
        },
        current
    ));

    let mut original = lease.reacquire_expired(lease.lease_until_ms).unwrap();
    let mut without_origin = lease.clone();
    without_origin.op_fence = original.op_fence;
    original.lease_until_ms = without_origin.lease_until_ms;
    assert_ne!(
        original.originating_fence(),
        without_origin.originating_fence()
    );
    assert!(!workspace_parent_authority_changed(
        WorkspaceParentAuthority {
            lease: Some(&original),
            ..current
        },
        WorkspaceParentAuthority {
            lease: Some(&without_origin),
            ..current
        }
    ));
}

#[test]
fn parent_authority_fold_checks_the_entire_roster() {
    let current = WorkspaceParentAuthority {
        witness: WITNESS,
        lease: None,
    };
    let foreign = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            sandbox_id: "foreign",
            ..WITNESS
        },
        ..current
    };
    let changed = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            runtime_high_water: 11,
            ..WITNESS
        },
        ..current
    };
    assert!(!workspace_parent_authority_fold(&[], current));
    assert!(!workspace_parent_authority_fold(
        &[None, Some(foreign), Some(current)],
        current
    ));
    assert!(workspace_parent_authority_fold(
        &[None, Some(foreign), Some(current), Some(changed)],
        current
    ));
    assert!(workspace_parent_authority_fold(
        &[Some(changed), None, Some(foreign), Some(current)],
        current
    ));
}
