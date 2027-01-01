use serde::{Deserialize, Serialize};

use cma_types::{AgentId, SandboxId, WorkspaceId, WorktreeId};

use crate::credential::{SandboxServiceGrant, SandboxServiceScopeRevision};
use crate::status::{AgentStatus, SandboxStatus};
use crate::typed_failure::TypedFailure;
use crate::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryQuiescence,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxEventKind {
    Created,
    StatusChanged {
        from: SandboxStatus,
        to: SandboxStatus,
    },
    WorkspaceCreated {
        workspace_id: WorkspaceId,
    },
    WorkspaceReady {
        workspace_id: WorkspaceId,
        resolved_commit: String,
    },
    WorkspaceFailed {
        workspace_id: WorkspaceId,
        failure: TypedFailure,
    },
    WorkspaceRemoved {
        workspace_id: WorkspaceId,
    },
    WorktreeCreated {
        workspace_id: WorkspaceId,
        worktree_id: WorktreeId,
    },
    WorktreeRemoved {
        workspace_id: WorkspaceId,
        worktree_id: WorktreeId,
    },
    AgentCreated {
        workspace_id: WorkspaceId,
        worktree_id: WorktreeId,
        agent_id: AgentId,
    },
    AgentStatusChanged {
        agent_id: AgentId,
        from: AgentStatus,
        to: AgentStatus,
    },
    AgentDeleted {
        agent_id: AgentId,
    },
    CredentialChanged {
        key_generation: u64,
    },
    CredentialRenewalApprovalRequired {
        key_generation: u64,
    },
    ServiceAccessGranted {
        grant: SandboxServiceGrant,
    },
    ServiceAccessRevised {
        scope: Box<SandboxServiceScopeRevision>,
    },
    RuntimeRecoveryAdmitted {
        previous_status: SandboxStatus,
        target_runtime_version: String,
        proof: Box<SandboxUnpublishedRecoveryProof>,
    },
    RuntimeRecoveryQuiesced {
        receipt: Box<SandboxUnpublishedRecoveryQuiescence>,
    },
    PauseCancellationRequested {
        op_id: String,
        op_fence: u64,
    },
    RecoveryPauseCancelled {
        op_id: String,
        op_fence: u64,
    },
    Revived,
    HomeRestored {
        restore_id: String,
        backup_id: String,
        restored_to: String,
    },
    Rotated {
        runtime_version: String,
    },
    Failed {
        failure: TypedFailure,
    },
    /// Retained wire evidence validated by the persistence reader.
    #[serde(untagged, skip_deserializing)]
    Historical(serde_json::Value),
}

impl SandboxEventKind {
    /// Whether an event belongs to the owner-facing lifecycle replay.
    // formal: blocked — Leave out historical records and the two notes about a cancelled pause. | Serde, serde_json | The verifier cannot see a type whose codec is derived, and it has no model of a JSON value. | sandbox_events::only_three_forms_stay_out_of_the_replay
    pub fn is_public_replay_event(&self) -> bool {
        !matches!(
            self,
            Self::Historical(_)
                | Self::PauseCancellationRequested { .. }
                | Self::RecoveryPauseCancelled { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxEvent {
    pub sandbox_id: SandboxId,
    pub seq: u64,
    pub appended_at: String,
    pub kind: SandboxEventKind,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::SandboxEventKind;

    #[test]
    fn historical_sandbox_events_preserve_their_original_payloads() {
        for document in [
            json!({"type": "status_changed", "from": "provisioning", "to": "installing"}),
            json!({"type": "status_changed", "from": "credential_rotating", "to": "active"}),
            json!({
                "type": "work_step_completed",
                "step": {"kind": "create_profile_workspace", "index": 2}
            }),
            json!({
                "type": "work_step_failed",
                "step": {"kind": "teardown_runtime"},
                "failure": {"class": "runtime_unavailable", "detail": "runtime did not stop"}
            }),
            json!({"type": "checkpoint_sealed", "object_reference": "historical-checkpoint"}),
        ] {
            assert!(serde_json::from_value::<SandboxEventKind>(document.clone()).is_err());
            let kind = SandboxEventKind::Historical(document.clone());
            assert!(!kind.is_public_replay_event());
            assert_eq!(serde_json::to_value(kind).unwrap(), document);
        }
        for document in [
            json!({"type": "status_changed", "from": "provisioning", "to": "active"}),
            json!({
                "type": "failed",
                "failure": {"class": "runtime_unavailable", "detail": "runtime did not respond"}
            }),
            json!({
                "type": "home_restored",
                "restore_id": "restore-1",
                "backup_id": "backup-1",
                "restored_to": "home"
            }),
        ] {
            let kind: SandboxEventKind = serde_json::from_value(document.clone()).unwrap();
            assert!(kind.is_public_replay_event());
            assert_eq!(serde_json::to_value(kind).unwrap(), document);
        }
    }
}
