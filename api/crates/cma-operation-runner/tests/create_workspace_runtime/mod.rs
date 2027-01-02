use cma_operation_runner::fenced_timeout::create_workspace_runtime::*;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    profiles::WorkspaceProfileRef,
    status::{SandboxStatus, WorkspaceStatus},
    workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace},
};
use cma_types::WorkspaceProfileId;

fn policy(profiles: &[WorkspaceProfileRef]) -> WorkspaceParentPolicy<'_> {
    WorkspaceParentPolicy {
        parent: BootstrapParent {
            sandbox_id: "sandbox",
            owner: "owner",
            status: SandboxStatus::Active,
            lifecycle: None,
            profiles,
            credential_delivered: true,
        },
        child: BootstrapWorkspace {
            sandbox_id: "sandbox",
            owner: "owner",
            status: WorkspaceStatus::Preparing,
            profile_slot: None,
            profile_id: "profile",
            profile_revision: 1,
            has_work_lease: true,
            failed: false,
            removed: false,
        },
        runtime: BootstrapRuntime {
            high_water: 7,
            binding: Some((Some(7), Some("boot"))),
            home: Some((true, false)),
        },
        capturing: false,
        archive_pending: false,
    }
}

#[test]
fn workspace_runtime_inspection_keeps_retirement_priority_and_archive_behavior() {
    use WorkspaceRuntimeInspection::*;
    let active = policy(&[]);
    assert_eq!(workspace_runtime_inspection(active), Inspect);
    assert_eq!(
        workspace_runtime_inspection(WorkspaceParentPolicy {
            archive_pending: true,
            ..active
        }),
        Inspect
    );
    let retired = WorkspaceParentPolicy {
        parent: BootstrapParent {
            status: SandboxStatus::Retired,
            credential_delivered: false,
            ..active.parent
        },
        ..active
    };
    assert_eq!(workspace_runtime_inspection(retired), ParentRetired);
    assert_eq!(
        workspace_runtime_inspection(WorkspaceParentPolicy {
            archive_pending: true,
            ..retired
        }),
        NotReady
    );
    assert_eq!(
        workspace_runtime_inspection(WorkspaceParentPolicy {
            capturing: true,
            ..retired
        }),
        NotReady
    );
    assert_eq!(
        workspace_runtime_inspection(WorkspaceParentPolicy {
            child: BootstrapWorkspace {
                owner: "other",
                ..active.child
            },
            ..active
        }),
        NotReady
    );
    let profiles = [WorkspaceProfileRef::new(
        WorkspaceProfileId("profile".into()),
        1,
    )];
    let mut bootstrap = policy(&profiles);
    bootstrap.parent.status = SandboxStatus::Provisioning;
    bootstrap.child.profile_slot = Some(0);
    assert_eq!(workspace_runtime_inspection(bootstrap), Inspect);
    bootstrap.child.status = WorkspaceStatus::Ready;
    bootstrap.child.has_work_lease = false;
    assert_eq!(workspace_runtime_inspection(bootstrap), Inspect);
    assert_eq!(workspace_effect_parent_status(bootstrap), None);
}

#[test]
fn workspace_effect_parent_status_requires_current_delivered_authority() {
    let active = policy(&[]);
    assert_eq!(
        workspace_effect_parent_status(active),
        Some(SandboxStatus::Active)
    );
    assert_eq!(
        workspace_effect_parent_status(WorkspaceParentPolicy {
            archive_pending: true,
            ..active
        }),
        None
    );
    assert_eq!(
        workspace_effect_parent_status(WorkspaceParentPolicy {
            capturing: true,
            ..active
        }),
        None
    );
    assert_eq!(
        workspace_effect_parent_status(WorkspaceParentPolicy {
            parent: BootstrapParent {
                credential_delivered: false,
                ..active.parent
            },
            ..active
        }),
        None
    );
    let profiles = [WorkspaceProfileRef::new(
        WorkspaceProfileId("profile".into()),
        1,
    )];
    let mut bootstrap = policy(&profiles);
    bootstrap.parent.status = SandboxStatus::Provisioning;
    bootstrap.child.profile_slot = Some(0);
    assert_eq!(
        workspace_effect_parent_status(bootstrap),
        Some(SandboxStatus::Provisioning)
    );
    bootstrap.child.profile_revision = 2;
    assert_eq!(workspace_effect_parent_status(bootstrap), None);
}

#[test]
fn workspace_mutation_target_preserves_exact_receiver_and_refusal_order() {
    let active = policy(&[]);
    assert!(matches!(
        workspace_mutation_target(active, Some(11u64), 3),
        WorkspaceMutationTarget::Target {
            sandbox: "sandbox",
            generation: 7,
            boot: "boot",
            home: 11,
            originating_fence: 3
        }
    ));
    let no_binding = WorkspaceParentPolicy {
        runtime: BootstrapRuntime {
            binding: None,
            ..active.runtime
        },
        ..active
    };
    assert!(matches!(
        workspace_mutation_target(
            WorkspaceParentPolicy {
                child: BootstrapWorkspace {
                    sandbox_id: "foreign",
                    ..active.child
                },
                ..no_binding
            },
            None::<u64>,
            3
        ),
        WorkspaceMutationTarget::Conflict
    ));
    assert!(matches!(
        workspace_mutation_target(no_binding, Some(11u64), 3),
        WorkspaceMutationTarget::NotReady
    ));
    assert!(matches!(
        workspace_mutation_target(active, None::<u64>, 3),
        WorkspaceMutationTarget::NotReady
    ));
    let profiles = [WorkspaceProfileRef::new(
        WorkspaceProfileId("profile".into()),
        1,
    )];
    let mut bootstrap = policy(&profiles);
    bootstrap.parent.status = SandboxStatus::Provisioning;
    bootstrap.child.profile_slot = Some(0);
    assert!(matches!(
        workspace_mutation_target(bootstrap, Some(11u64), 3),
        WorkspaceMutationTarget::Target { .. }
    ));
    bootstrap.child.profile_slot = None;
    assert!(matches!(
        workspace_mutation_target(bootstrap, Some(11u64), 3),
        WorkspaceMutationTarget::Conflict
    ));
    for runtime in [
        BootstrapRuntime {
            binding: Some((Some(0), Some("boot"))),
            ..active.runtime
        },
        BootstrapRuntime {
            binding: Some((Some(8), Some("boot"))),
            ..active.runtime
        },
        BootstrapRuntime {
            binding: Some((Some(7), Some(""))),
            ..active.runtime
        },
        BootstrapRuntime {
            home: Some((true, true)),
            ..active.runtime
        },
    ] {
        assert!(matches!(
            workspace_mutation_target(WorkspaceParentPolicy { runtime, ..active }, Some(11u64), 3),
            WorkspaceMutationTarget::NotReady
        ));
    }
}

#[test]
fn workspace_deadline_requires_executing_and_accepts_nonnegative_time() {
    let mut lease = ActiveOpLease::successor(
        None,
        "workspace:sample:create".into(),
        MajorOpKind::CreateWorkspace,
        "member".into(),
        1000,
    )
    .unwrap();
    assert_eq!(workspace_effect_deadline(&lease), Some(181000));
    lease.deadline_at_ms = 0;
    assert_eq!(workspace_effect_deadline(&lease), Some(0));
    lease.deadline_at_ms = -1;
    assert_eq!(workspace_effect_deadline(&lease), None);
    lease.deadline_at_ms = 181000;
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(workspace_effect_deadline(&lease), None);
}

#[test]
fn workspace_epoch_sample_retains_before_epoch_and_bounds() {
    assert_eq!(workspace_epoch_nanos(Ok(0)), Some(0));
    assert_eq!(workspace_epoch_nanos(Err(1)), Some(-1));
    assert_eq!(
        workspace_epoch_nanos(Err(i128::MAX as u128 + 1)),
        Some(i128::MIN)
    );
    assert_eq!(workspace_epoch_nanos(Ok(i128::MAX as u128 + 1)), None);
}

#[test]
fn workspace_budget_preserves_deadline_equality_and_nanoseconds() {
    assert_eq!(workspace_effect_duration(1, 1_000_000), Some((0, 0)));
    assert_eq!(workspace_effect_duration(1, 999_999), Some((0, 1)));
    assert_eq!(workspace_effect_duration(1, 1_000_001), None);
    assert_eq!(workspace_effect_duration(0, -1), Some((0, 1)));
    let maximum = i128::from(u64::MAX) * 1_000_000_000 + 999_999_999;
    assert_eq!(
        workspace_effect_duration(0, -maximum),
        Some((u64::MAX, 999_999_999))
    );
    assert_eq!(workspace_effect_duration(0, -maximum - 1), None);
    assert_eq!(workspace_effect_duration(u64::MAX, i128::MIN), None);
}

#[test]
fn workspace_budget_distinguishes_elapsed_and_invalid_duration() {
    for (sample, expected) in [
        (2_999_999, Ok(Some((0, 1)))),
        (3_000_000, Ok(Some((0, 0)))),
        (3_000_001, Ok(None)),
        (i128::MIN, Err("invalid duration")),
    ] {
        let remaining = workspace_effect_duration(3, sample);
        assert_eq!(
            workspace_budget_observation(3, sample, remaining, "invalid duration"),
            expected
        );
    }
}
