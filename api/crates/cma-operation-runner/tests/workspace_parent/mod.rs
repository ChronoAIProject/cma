#[test]
fn parent_witness_checks_every_runtime_field() {
    use cma_operation_runner::workspace::parent::{
        workspace_parent_witness, WorkspaceParentComparison::*, WorkspaceParentWitness,
        WorkspaceRuntimeWitness,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let runtime = WorkspaceRuntimeWitness {
        boot_id: Some("boot"),
        runtime_id: "runtime",
        runtime_version: "v1",
        provision_generation: Some(7),
        bound_at: "binding-time",
    };
    let original = WorkspaceParentWitness {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Active,
        runtime: Some(runtime),
        credential_generation: 11,
        runtime_high_water: 7,
    };
    let missing = WorkspaceParentWitness {
        runtime: None,
        ..original
    };
    assert_eq!(workspace_parent_witness(original, original), CheckOperation);
    assert_eq!(workspace_parent_witness(missing, missing), CheckOperation);
    assert_eq!(workspace_parent_witness(missing, original), Changed);
    assert_eq!(
        workspace_parent_witness(
            original,
            WorkspaceParentWitness {
                sandbox_id: "foreign",
                owner: "changed",
                ..original
            }
        ),
        Unrelated,
    );
    for observed in [
        missing,
        WorkspaceParentWitness {
            owner: "changed",
            ..original
        },
        WorkspaceParentWitness {
            status: SandboxStatus::Paused,
            ..original
        },
        WorkspaceParentWitness {
            credential_generation: 12,
            ..original
        },
        WorkspaceParentWitness {
            runtime_high_water: 8,
            ..original
        },
    ] {
        assert_eq!(workspace_parent_witness(original, observed), Changed);
    }
    for observed in [
        WorkspaceRuntimeWitness {
            boot_id: None,
            ..runtime
        },
        WorkspaceRuntimeWitness {
            boot_id: Some("other-boot"),
            ..runtime
        },
        WorkspaceRuntimeWitness {
            runtime_id: "other-runtime",
            ..runtime
        },
        WorkspaceRuntimeWitness {
            runtime_version: "v2",
            ..runtime
        },
        WorkspaceRuntimeWitness {
            provision_generation: None,
            ..runtime
        },
        WorkspaceRuntimeWitness {
            provision_generation: Some(8),
            ..runtime
        },
        WorkspaceRuntimeWitness {
            bound_at: "other-time",
            ..runtime
        },
    ] {
        let observed = WorkspaceParentWitness {
            runtime: Some(observed),
            ..original
        };
        assert_eq!(workspace_parent_witness(original, observed), Changed);
    }
}

#[test]
fn parent_operation_requires_exact_custody_and_ignores_expiry() {
    use cma_operation_runner::workspace::parent::workspace_parent_operation_matches;
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let lease = ActiveOpLease::successor(
        None,
        "parent:operation:1".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    assert!(workspace_parent_operation_matches(None, None));
    assert!(!workspace_parent_operation_matches(Some(&lease), None));
    assert!(!workspace_parent_operation_matches(None, Some(&lease)));
    assert!(workspace_parent_operation_matches(
        Some(&lease),
        Some(&lease)
    ));

    let renewed = lease.renew(2_000).unwrap();
    assert!(renewed.lease_until_ms > lease.lease_until_ms);
    assert!(workspace_parent_operation_matches(
        Some(&lease),
        Some(&renewed)
    ));
    assert!(workspace_parent_operation_matches(
        Some(&renewed),
        Some(&lease)
    ));

    let mut prior_origin = lease.reacquire_expired(lease.lease_until_ms).unwrap();
    let mut no_origin = lease.clone();
    no_origin.op_fence = prior_origin.op_fence;
    prior_origin.lease_until_ms = no_origin.lease_until_ms;
    assert_ne!(
        prior_origin.originating_fence(),
        no_origin.originating_fence()
    );
    assert!(workspace_parent_operation_matches(
        Some(&prior_origin),
        Some(&no_origin)
    ));

    let mut changed_id = lease.clone();
    changed_id.op_id = "parent:operation:2".into();
    let mut changed_kind = lease.clone();
    changed_kind.op_kind = MajorOpKind::PauseSandbox;
    let mut changed_fence = lease.clone();
    changed_fence.op_fence += 1;
    let mut changed_owner = lease.clone();
    changed_owner.owner_member = "member-b".into();
    let mut changed_deadline = lease.clone();
    changed_deadline.deadline_at_ms += 1;
    let mut changed_phase = lease.clone();
    changed_phase.phase = OpExecPhase::FencingRollback;
    for changed in [
        changed_id,
        changed_kind,
        changed_fence,
        changed_owner,
        changed_deadline,
        changed_phase,
    ] {
        assert!(!workspace_parent_operation_matches(
            Some(&lease),
            Some(&changed)
        ));
    }
}
