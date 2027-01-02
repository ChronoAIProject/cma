use cma_operation_runner::fenced_timeout::create_workspace_prepared_admission::*;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
    status::{SandboxStatus, WorkspaceStatus},
};

#[test]
fn snapshot_match_preserves_read_error_absence_and_exact_pair() {
    assert_eq!(
        prepared_snapshot_matches::<u64, u64>(Ok(None), 7, |_, _| panic!(
            "absent row cannot compare"
        )),
        Ok(false)
    );
    assert_eq!(
        prepared_snapshot_matches::<u64, u64>(Err(31), 7, |_, _| panic!(
            "failed row cannot compare"
        )),
        Err(31)
    );
    assert_eq!(
        prepared_snapshot_matches::<u64, u64>(Ok(Some(9)), 7, |a, b| a == b),
        Ok(false)
    );
    assert_eq!(
        prepared_snapshot_matches::<u64, u64>(Ok(Some(7)), 7, |a, b| a == b),
        Ok(true)
    );
}

#[test]
fn opening_preserves_proof_ownership_and_setup_order() {
    assert_eq!(
        prepared_completion_opening::<u64, u64, u64>(Err(19), Err(27), None),
        Err(19)
    );
    assert_eq!(
        prepared_completion_opening::<u64, u64, u64>(Ok(()), Err(27), None),
        Err(27)
    );
    assert_eq!(
        prepared_completion_opening::<u64, u64, u64>(Ok(()), Ok(7), None),
        Ok(None)
    );
    assert_eq!(
        prepared_completion_opening::<u64, u64, u64>(Ok(()), Ok(7), Some(9)),
        Ok(Some((7, 9)))
    );
}

#[test]
fn prepared_admission_requires_exact_parent_and_workspace() {
    let runtime = RuntimeBinding {
        boot_id: Some("boot".into()),
        runtime_id: "handle".into(),
        runtime_version: "version".into(),
        provision_generation: Some(7),
        bound_at: "original".into(),
    };
    let mut replacement = runtime.clone();
    replacement.boot_id = Some("another".into());
    let mut rebound = runtime.clone();
    rebound.bound_at = "rebound".into();
    let lease = ActiveOpLease::successor(
        None,
        "create:sandbox".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "member".into(),
        1000,
    )
    .unwrap();
    let mut fenced = lease.clone();
    fenced.phase = OpExecPhase::FencingRollback;
    let parent = PreparedAdmittedParent {
        sandbox: "sandbox",
        owner: "owner",
        lifecycle_operation: Some("lifecycle"),
        runtime: Some(&runtime),
        delivered: true,
        capturing: false,
        status: SandboxStatus::Provisioning,
        operation_lease: Some(&lease),
    };
    let execution = PreparedExecutionFields {
        depth: 7,
        command_seconds: 30,
        total_seconds: 60,
    };
    let child = PreparedAdmittedWorkspace {
        profile_slot: Some(0),
        owner: "owner",
        parent: "sandbox",
        workspace: "workspace",
        name: "project",
        path: "path",
        empty: true,
        execution: Some(execution),
        status: WorkspaceStatus::Preparing,
        has_work_lease: true,
        resolved_commit: None,
    };
    let proof = PreparedReceiptAdmission {
        owner: "owner",
        lifecycle_operation: "lifecycle",
        runtime: Some(&runtime),
        workspace: "workspace",
        name: "project",
        path: "path",
        execution,
        commit: "commit",
    };
    assert!(prepared_receipt_admission(parent, child, proof));
    assert!(prepared_receipt_admission(
        PreparedAdmittedParent {
            status: SandboxStatus::Active,
            runtime: Some(&rebound),
            ..parent
        },
        PreparedAdmittedWorkspace {
            resolved_commit: Some("commit"),
            ..child
        },
        proof
    ));
    for wrong in [
        PreparedAdmittedParent {
            owner: "foreign",
            ..parent
        },
        PreparedAdmittedParent {
            lifecycle_operation: Some("foreign"),
            ..parent
        },
        PreparedAdmittedParent {
            runtime: Some(&replacement),
            ..parent
        },
        PreparedAdmittedParent {
            capturing: true,
            ..parent
        },
        PreparedAdmittedParent {
            delivered: false,
            ..parent
        },
        PreparedAdmittedParent {
            status: SandboxStatus::Retiring,
            ..parent
        },
        PreparedAdmittedParent {
            operation_lease: Some(&fenced),
            ..parent
        },
        PreparedAdmittedParent {
            operation_lease: None,
            ..parent
        },
    ] {
        assert!(!prepared_receipt_admission(wrong, child, proof));
    }
    for wrong in [
        PreparedAdmittedWorkspace {
            profile_slot: Some(1),
            ..child
        },
        PreparedAdmittedWorkspace {
            owner: "foreign",
            ..child
        },
        PreparedAdmittedWorkspace {
            parent: "foreign",
            ..child
        },
        PreparedAdmittedWorkspace {
            workspace: "foreign",
            ..child
        },
        PreparedAdmittedWorkspace {
            name: "foreign",
            ..child
        },
        PreparedAdmittedWorkspace {
            path: "foreign",
            ..child
        },
        PreparedAdmittedWorkspace {
            empty: false,
            ..child
        },
        PreparedAdmittedWorkspace {
            execution: Some(PreparedExecutionFields {
                depth: 8,
                ..execution
            }),
            ..child
        },
        PreparedAdmittedWorkspace {
            status: WorkspaceStatus::Ready,
            ..child
        },
        PreparedAdmittedWorkspace {
            has_work_lease: false,
            ..child
        },
        PreparedAdmittedWorkspace {
            resolved_commit: Some("foreign"),
            ..child
        },
    ] {
        assert!(!prepared_receipt_admission(parent, wrong, proof));
    }
}
