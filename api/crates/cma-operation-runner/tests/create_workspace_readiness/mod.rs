use cma_operation_runner::fenced_timeout::{
    create_workspace_readiness::*, create_workspace_rules::WorkspaceParentAuthority,
    create_workspace_runtime::WorkspaceParentPolicy,
};
use cma_operation_runner::workspace::parent::WorkspaceParentWitness;
use cma_sandbox_domain::{
    status::{SandboxStatus, WorkspaceStatus},
    workspace_bootstrap::{BootstrapParent, BootstrapRuntime, BootstrapWorkspace},
};

#[test]
fn runtime_parent_read_distinguishes_absence_and_store_failure() {
    assert!(matches!(
        workspace_runtime_parent_read::<u64, u64>(Ok(None)),
        WorkspaceRuntimeParentRead::Missing
    ));
    assert!(matches!(
        workspace_runtime_parent_read::<u64, u64>(Err(9)),
        WorkspaceRuntimeParentRead::StoreUnavailable
    ));
    assert!(matches!(
        workspace_runtime_parent_read::<u64, u64>(Ok(Some(7))),
        WorkspaceRuntimeParentRead::Found(7)
    ));
}

#[test]
fn runtime_authority_read_preserves_exact_roster_or_expiry() {
    assert!(matches!(
        workspace_runtime_authority_read::<u64, u64>(Err(9)),
        WorkspaceRuntimeAuthorityRead::Expired
    ));
    assert!(matches!(
        workspace_runtime_authority_read::<u64, u64>(Ok(7)),
        WorkspaceRuntimeAuthorityRead::Current(7)
    ));
}

#[test]
fn later_changed_parent_wins_over_retired_or_not_ready() {
    let witness = WorkspaceParentWitness {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Retired,
        runtime: None,
        credential_generation: 7,
        runtime_high_water: 9,
    };
    let current = WorkspaceParentAuthority {
        witness,
        lease: None,
    };
    let foreign = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            sandbox_id: "foreign",
            ..witness
        },
        ..current
    };
    let changed = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            credential_generation: 8,
            ..witness
        },
        ..current
    };
    let parent = BootstrapParent {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Retired,
        lifecycle: None,
        profiles: &[],
        credential_delivered: false,
    };
    let child = BootstrapWorkspace {
        sandbox_id: "sandbox",
        owner: "owner",
        status: WorkspaceStatus::Preparing,
        profile_slot: None,
        profile_id: "profile",
        profile_revision: 1,
        has_work_lease: true,
        failed: false,
        removed: false,
    };
    let runtime = BootstrapRuntime {
        high_water: 9,
        binding: None,
        home: None,
    };
    let policy = WorkspaceParentPolicy {
        parent,
        child,
        runtime,
        capturing: false,
        archive_pending: false,
    };
    let clear = [None, Some(foreign), Some(current)];
    let late = [None, Some(foreign), Some(current), Some(changed)];
    assert_eq!(
        workspace_runtime_readiness(&late, current, policy),
        WorkspaceRuntimeReadiness::ParentChanged
    );
    assert_eq!(
        workspace_runtime_readiness(&clear, current, policy),
        WorkspaceRuntimeReadiness::ParentRetired
    );
    let capturing = WorkspaceParentPolicy {
        capturing: true,
        ..policy
    };
    assert_eq!(
        workspace_runtime_readiness(&late, current, capturing),
        WorkspaceRuntimeReadiness::ParentChanged
    );
    assert_eq!(
        workspace_runtime_readiness(&clear, current, capturing),
        WorkspaceRuntimeReadiness::NotReady
    );
    let early = [Some(changed), None, Some(foreign), Some(current)];
    assert_eq!(
        workspace_runtime_readiness(&early, current, capturing),
        WorkspaceRuntimeReadiness::ParentChanged
    );
    let active = WorkspaceParentPolicy {
        parent: BootstrapParent {
            status: SandboxStatus::Active,
            credential_delivered: true,
            ..parent
        },
        ..policy
    };
    let active_parent = WorkspaceParentAuthority {
        witness: WorkspaceParentWitness {
            status: SandboxStatus::Active,
            ..witness
        },
        ..current
    };
    assert_eq!(
        workspace_runtime_readiness(&[Some(active_parent)], active_parent, active),
        WorkspaceRuntimeReadiness::Inspect
    );
}
