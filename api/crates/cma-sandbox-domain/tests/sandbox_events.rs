//! Which stored events the owner sees in the replay of a Sandbox.
use cma_sandbox_domain::credential::{SandboxServiceGrant, SandboxServiceScopeRevision};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox_event::SandboxEventKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::typed_failure::TypedFailure;
use cma_sandbox_domain::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryQuiescence,
};
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde_json::json;

const NOW: &str = "2026-01-02T03:00:00Z";

/// The number of the form and whether the owner sees it. A new form does not compile here.
fn expected(kind: &SandboxEventKind) -> (usize, bool) {
    match kind {
        SandboxEventKind::Created => (0, true),
        SandboxEventKind::StatusChanged { .. } => (1, true),
        SandboxEventKind::WorkspaceCreated { .. } => (2, true),
        SandboxEventKind::WorkspaceReady { .. } => (3, true),
        SandboxEventKind::WorkspaceFailed { .. } => (4, true),
        SandboxEventKind::WorkspaceRemoved { .. } => (5, true),
        SandboxEventKind::WorktreeCreated { .. } => (6, true),
        SandboxEventKind::WorktreeRemoved { .. } => (7, true),
        SandboxEventKind::AgentCreated { .. } => (8, true),
        SandboxEventKind::AgentStatusChanged { .. } => (9, true),
        SandboxEventKind::AgentDeleted { .. } => (10, true),
        SandboxEventKind::CredentialChanged { .. } => (11, true),
        SandboxEventKind::ServiceAccessGranted { .. } => (12, true),
        SandboxEventKind::ServiceAccessRevised { .. } => (13, true),
        SandboxEventKind::RuntimeRecoveryAdmitted { .. } => (14, true),
        SandboxEventKind::RuntimeRecoveryQuiesced { .. } => (15, true),
        SandboxEventKind::PauseCancellationRequested { .. } => (16, false),
        SandboxEventKind::RecoveryPauseCancelled { .. } => (17, false),
        SandboxEventKind::Revived => (18, true),
        SandboxEventKind::HomeRestored { .. } => (19, true),
        SandboxEventKind::Rotated { .. } => (20, true),
        SandboxEventKind::Failed { .. } => (21, true),
        SandboxEventKind::Historical(_) => (22, false),
        SandboxEventKind::CredentialRenewalApprovalRequired { .. } => (23, true),
    }
}

fn every_form() -> Vec<SandboxEventKind> {
    let workspace_id = || WorkspaceId("workspace".into());
    let worktree_id = || WorktreeId("worktree".into());
    let agent_id = || AgentId("agent".into());
    let failure = || TypedFailure {
        class: "runtime_unavailable".into(),
        detail: "no answer".into(),
    };
    vec![
        SandboxEventKind::Created,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        },
        SandboxEventKind::WorkspaceCreated {
            workspace_id: workspace_id(),
        },
        SandboxEventKind::WorkspaceReady {
            workspace_id: workspace_id(),
            resolved_commit: "a".repeat(40),
        },
        SandboxEventKind::WorkspaceFailed {
            workspace_id: workspace_id(),
            failure: failure(),
        },
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: workspace_id(),
        },
        SandboxEventKind::WorktreeCreated {
            workspace_id: workspace_id(),
            worktree_id: worktree_id(),
        },
        SandboxEventKind::WorktreeRemoved {
            workspace_id: workspace_id(),
            worktree_id: worktree_id(),
        },
        SandboxEventKind::AgentCreated {
            workspace_id: workspace_id(),
            worktree_id: worktree_id(),
            agent_id: agent_id(),
        },
        SandboxEventKind::AgentStatusChanged {
            agent_id: agent_id(),
            from: AgentStatus::Ready,
            to: AgentStatus::Paused,
        },
        SandboxEventKind::AgentDeleted {
            agent_id: agent_id(),
        },
        SandboxEventKind::CredentialChanged { key_generation: 2 },
        SandboxEventKind::ServiceAccessGranted {
            grant: SandboxServiceGrant {
                services: vec![],
                authorized_by: SubjectId("owner".into()),
                authorized_at: NOW.into(),
                credential_generation_floor: 1,
            },
        },
        SandboxEventKind::ServiceAccessRevised {
            scope: Box::new(SandboxServiceScopeRevision {
                revision: 1,
                services: vec![],
                connection: None,
                authorized_by: SubjectId("owner".into()),
                authorized_at: NOW.into(),
                credential_generation_floor: 1,
                runtime: RuntimeBinding {
                    runtime_id: "runtime".into(),
                    runtime_version: "image-1".into(),
                    provision_generation: Some(1),
                    boot_id: None,
                    bound_at: NOW.into(),
                },
                runtime_services: vec![],
            }),
        },
        SandboxEventKind::RuntimeRecoveryAdmitted {
            previous_status: SandboxStatus::Active,
            target_runtime_version: "image-2".into(),
            proof: Box::new(SandboxUnpublishedRecoveryProof {
                sandbox_id: SandboxId("sandbox".into()),
                runtime_id: "runtime".into(),
                runtime_generation: 1,
                reserved_provision: None,
                observed_provision_generation: None,
                home_identity: "home".into(),
                boot_id: None,
                runtime_process_absent: true,
                requires_native_quiescence: true,
                provider_plan: json!({}),
                provider_plan_sha256: "a".repeat(64),
                conversations: vec![],
            }),
        },
        SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(SandboxUnpublishedRecoveryQuiescence {
                operation_id: "operation".into(),
                runtime_id: "runtime".into(),
                runtime_generation: 1,
                home_identity: "home".into(),
                boot_id: None,
                provider_plan_sha256: "a".repeat(64),
                runtime_process_absent: true,
                conversations: vec![],
                completed_at: NOW.into(),
            }),
        },
        SandboxEventKind::PauseCancellationRequested {
            op_id: "operation".into(),
            op_fence: 1,
        },
        SandboxEventKind::RecoveryPauseCancelled {
            op_id: "operation".into(),
            op_fence: 1,
        },
        SandboxEventKind::Revived,
        SandboxEventKind::HomeRestored {
            restore_id: "restore".into(),
            backup_id: "backup".into(),
            restored_to: "home".into(),
        },
        SandboxEventKind::Rotated {
            runtime_version: "image-2".into(),
        },
        SandboxEventKind::Failed { failure: failure() },
        SandboxEventKind::Historical(json!({"type": "checkpoint_sealed"})),
        SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 27 },
    ]
}

#[test]
fn only_three_forms_stay_out_of_the_replay() {
    let forms = every_form();
    assert_eq!(forms.len(), 24);
    let renewal = SandboxEventKind::CredentialRenewalApprovalRequired { key_generation: 27 };
    let wire = json!({"type": "credential_renewal_approval_required", "key_generation": 27});
    assert_eq!(serde_json::to_value(&renewal).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<SandboxEventKind>(wire).unwrap(),
        renewal
    );
    for (number, kind) in forms.iter().enumerate() {
        assert_eq!((number, kind.is_public_replay_event()), expected(kind));
    }
}
