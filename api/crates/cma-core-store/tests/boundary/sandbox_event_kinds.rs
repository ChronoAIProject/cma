//! Every stored kind of a Sandbox event, and what each owner reads in it.

use super::create_rollback::cold_startup;
use cma_core_store::lifecycle_transaction::commit::rules::LifecycleEvent;
use cma_core_store::lifecycle_transaction::commit::staging::lifecycle_event;
use cma_core_store::sandbox_transactions::aggregate_commit::aggregate_event;
use cma_core_store::sandbox_transactions::aggregate_commit::rules::AggregateEvent;
use layer2_core::ids::{WorkspaceId, WorktreeId};
use layer2_core::sandbox::{
    AgentStatus, RuntimeBinding, SandboxEventKind, SandboxServiceGrant,
    SandboxServiceScopeRevision, SandboxStatus, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoveryQuiescence, TypedFailure,
};
use layer2_core::ServiceId;
use std::collections::HashSet;
use std::mem::discriminant;

const AT: &str = "2027-01-01T00:00:00Z";
const FROM: SandboxStatus = SandboxStatus::Provisioning;
const TO: SandboxStatus = SandboxStatus::Active;

fn failure() -> TypedFailure {
    TypedFailure {
        class: "clone".into(),
        detail: "refused".into(),
    }
}

fn runtime() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(6),
        bound_at: AT.into(),
    }
}

/// The events of a Workspace, a Worktree and an Agent.
fn child_kinds() -> Vec<SandboxEventKind> {
    use SandboxEventKind::*;
    let agent_id = cold_startup().1.agent.id;
    let workspace_id = WorkspaceId("wks_fixture".into());
    let worktree_id = WorktreeId("wtr_fixture".into());
    vec![
        WorkspaceCreated {
            workspace_id: workspace_id.clone(),
        },
        WorkspaceReady {
            workspace_id: workspace_id.clone(),
            resolved_commit: "a".repeat(40),
        },
        WorkspaceFailed {
            workspace_id: workspace_id.clone(),
            failure: failure(),
        },
        WorkspaceRemoved {
            workspace_id: workspace_id.clone(),
        },
        WorktreeCreated {
            workspace_id: workspace_id.clone(),
            worktree_id: worktree_id.clone(),
        },
        WorktreeRemoved {
            workspace_id: workspace_id.clone(),
            worktree_id: worktree_id.clone(),
        },
        AgentCreated {
            workspace_id,
            worktree_id,
            agent_id: agent_id.clone(),
        },
        AgentStatusChanged {
            agent_id: agent_id.clone(),
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
        AgentDeleted { agent_id },
    ]
}

/// The events of a runtime recovery.
fn recovery_kinds() -> Vec<SandboxEventKind> {
    let sandbox_id = cold_startup().0.id;
    let plan = serde_json::json!({"process": "absent"});
    let digest = SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan).unwrap();
    vec![
        SandboxEventKind::RuntimeRecoveryAdmitted {
            previous_status: TO,
            target_runtime_version: "image".into(),
            proof: Box::new(SandboxUnpublishedRecoveryProof {
                sandbox_id,
                runtime_id: "runtime".into(),
                runtime_generation: 6,
                reserved_provision: None,
                observed_provision_generation: None,
                home_identity: "home".into(),
                boot_id: None,
                runtime_process_absent: true,
                requires_native_quiescence: true,
                provider_plan: plan,
                provider_plan_sha256: digest.clone(),
                conversations: Vec::new(),
            }),
        },
        SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(SandboxUnpublishedRecoveryQuiescence {
                operation_id: "update".into(),
                runtime_id: "runtime".into(),
                runtime_generation: 6,
                home_identity: "home".into(),
                boot_id: None,
                provider_plan_sha256: digest,
                runtime_process_absent: true,
                conversations: Vec::new(),
                completed_at: AT.into(),
            }),
        },
    ]
}

/// One real event of every kind.
pub(super) fn every_kind() -> Vec<SandboxEventKind> {
    use SandboxEventKind::*;
    let owner = cold_startup().0.owner;
    let services = vec![ServiceId::new("github")];
    let mut kinds = vec![
        Created,
        StatusChanged { from: FROM, to: TO },
        CredentialChanged { key_generation: 2 },
        CredentialRenewalApprovalRequired { key_generation: 2 },
        ServiceAccessGranted {
            grant: SandboxServiceGrant {
                services: services.clone(),
                authorized_by: owner.clone(),
                authorized_at: AT.into(),
                credential_generation_floor: 1,
            },
        },
        ServiceAccessRevised {
            scope: Box::new(SandboxServiceScopeRevision {
                revision: 2,
                services: services.clone(),
                connection: None,
                authorized_by: owner,
                authorized_at: AT.into(),
                credential_generation_floor: 1,
                runtime: runtime(),
                runtime_services: services,
            }),
        },
        PauseCancellationRequested {
            op_id: "pause".into(),
            op_fence: 2,
        },
        RecoveryPauseCancelled {
            op_id: "pause".into(),
            op_fence: 2,
        },
        Revived,
        HomeRestored {
            restore_id: "restore".into(),
            backup_id: "backup".into(),
            restored_to: AT.into(),
        },
        Rotated {
            runtime_version: "image".into(),
        },
        Failed { failure: failure() },
        Historical(serde_json::json!({"type": "workspace_ready"})),
    ];
    kinds.extend(child_kinds());
    kinds.extend(recovery_kinds());
    kinds
}

#[test]
fn every_stored_kind_is_named_for_both_owners() {
    let kinds = every_kind();
    let distinct: HashSet<_> = kinds.iter().map(discriminant).collect();
    assert_eq!((kinds.len(), distinct.len()), (24, 24));
    for kind in &kinds {
        // Who has to wake after the commit, and whose source has ended.
        let (aggregate, lifecycle) = match kind {
            SandboxEventKind::StatusChanged { from, to } => (
                AggregateEvent::StatusChanged {
                    from: *from,
                    to: *to,
                },
                LifecycleEvent::Other,
            ),
            SandboxEventKind::WorkspaceReady { .. } => {
                (AggregateEvent::WorkspaceReady, LifecycleEvent::Other)
            }
            SandboxEventKind::RuntimeRecoveryQuiesced { .. } => {
                (AggregateEvent::Other, LifecycleEvent::RecoveryQuiesced)
            }
            _ => (AggregateEvent::Other, LifecycleEvent::Other),
        };
        assert_eq!(aggregate_event(kind), aggregate, "{kind:?}");
        assert_eq!(lifecycle_event(kind), lifecycle, "{kind:?}");
    }
    // The statuses keep their direction.
    assert_eq!(
        aggregate_event(&kinds[1]),
        AggregateEvent::StatusChanged { from: FROM, to: TO }
    );
}
