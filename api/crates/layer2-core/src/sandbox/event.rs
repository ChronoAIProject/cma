use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, SandboxId, WorkspaceId, WorktreeId};

use super::{
    AgentOperationDelivery, AgentOperationKind, AgentStatus, AgentWorkStep, SandboxStatus,
    SandboxWorkStep, TypedFailure,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedToolOutput {
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanStep {
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfigOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAvailableCommand {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalApprovalResolution {
    Approved,
    Denied,
    Expired,
    Disconnected,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentLogKind {
    Created {
        workspace_id: WorkspaceId,
        worktree_id: WorktreeId,
    },
    ConversationOpened {
        conversation_id: String,
        runtime_generation: u64,
    },
    RuntimeGenerationRetired {
        previous_generation: u64,
        runtime_generation: u64,
    },
    SkillInstallationChanged {
        skill_id: String,
        status: super::AgentSkillInstallStatus,
    },
    WorkStepCompleted {
        step: AgentWorkStep,
    },
    WorkStepFailed {
        step: AgentWorkStep,
        failure: TypedFailure,
    },
    InitialPreparationFailed {
        stage: AgentPreparationStage,
        failure: TypedFailure,
    },
    TurnStarted {
        turn_sequence: u64,
        /// Exact owner-selected runtime model fenced with this turn. Absent on
        /// legacy records; an empty value explicitly delegates to runtime default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin_key: Option<String>,
    },
    TurnMetadataSet {
        turn_sequence: u64,
        metadata: std::collections::BTreeMap<String, String>,
    },
    OwnerMessage {
        content: String,
    },
    AgentMessage {
        content: String,
    },
    /// A committed suffix of the current assistant message. The final message
    /// remains the transcript row.
    AgentMessageDelta {
        offset: u32,
        content: String,
    },
    TurnCompleted {
        turn_sequence: u64,
    },
    TurnFailed {
        turn_sequence: u64,
        failure: TypedFailure,
    },
    TurnInterrupted {
        turn_sequence: u64,
    },
    ToolCallStarted {
        call_id: String,
        title: String,
        kind: String,
        status: String,
    },
    ToolCallUpdated {
        call_id: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<RecordedToolOutput>,
    },
    ToolOutputReported {
        call_id: String,
        output: RecordedToolOutput,
    },
    ToolExitCodeReported {
        call_id: String,
        exit_code: i32,
    },
    ApprovalRequested {
        approval_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime_locator: Option<String>,
    },
    ApprovalResolved {
        approval_id: String,
        decision: String,
    },
    ExternalApprovalRequested {
        approval_id: String,
        provider: String,
        turn_sequence: u64,
        revision: u64,
        waiting_since: String,
        deadline_at: String,
    },
    ExternalApprovalResolved {
        approval_id: String,
        provider: String,
        turn_sequence: u64,
        revision: u64,
        resolution: ExternalApprovalResolution,
    },
    OperationDeliveryChanged {
        operation_sequence: u64,
        operation: AgentOperationKind,
        state: AgentOperationDelivery,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        context_used: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_window: Option<u64>,
    },
    RuntimeMetadataChanged {
        metadata: super::AgentRuntimeMetadata,
    },
    UsageUpdated {
        input_tokens: u64,
        output_tokens: u64,
        context_used: u64,
        context_window: Option<u64>,
        turn_sequence: Option<u64>,
        turn_input_tokens: u64,
        turn_output_tokens: u64,
    },
    ModeChanged {
        mode: String,
    },
    PlanSet {
        entries: Vec<AgentPlanStep>,
    },
    ConfigOptionsSet {
        options: Vec<AgentConfigOption>,
    },
    AvailableCommandsSet {
        commands: Vec<AgentAvailableCommand>,
    },
    ConversationGap {
        frames: u64,
    },
    SignInRequired {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    StatusChanged {
        from: AgentStatus,
        to: AgentStatus,
    },
    FirstMessageChanged {
        state: super::FirstMessageDelivery,
        recovery_generation: u32,
    },
    TitleSet {
        title: String,
        source: String,
    },
    Stopped {
        reason: String,
    },
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPreparationStage {
    WaitForWorkspace,
    AddWorktree,
    MaterializeHome,
    InstallSkill,
    OpenConversation,
    PublishReady,
}

impl AgentPreparationStage {
    pub fn action(self) -> &'static str {
        match self {
            Self::WaitForWorkspace => "waiting for the Workspace",
            Self::AddWorktree => "adding the Worktree",
            Self::MaterializeHome => "preparing the Agent home",
            Self::InstallSkill => "installing an Agent skill",
            Self::OpenConversation => "opening the Agent conversation",
            Self::PublishReady => "publishing Agent readiness",
        }
    }
}

impl AgentLogKind {
    /// Project recorded initial preparation evidence for the owner diagnostic.
    pub fn initial_preparation_failure(&self) -> Option<(AgentPreparationStage, &TypedFailure)> {
        let (step, failure) = match self {
            Self::InitialPreparationFailed { stage, failure } => return Some((*stage, failure)),
            Self::WorkStepFailed { step, failure } => (step, failure),
            _ => return None,
        };
        let stage = match step {
            AgentWorkStep::WaitForWorkspace => AgentPreparationStage::WaitForWorkspace,
            AgentWorkStep::AddWorktree => AgentPreparationStage::AddWorktree,
            AgentWorkStep::MaterializeHome => AgentPreparationStage::MaterializeHome,
            AgentWorkStep::InstallSkill => AgentPreparationStage::InstallSkill,
            AgentWorkStep::OpenConversation => AgentPreparationStage::OpenConversation,
            AgentWorkStep::PublishReady => AgentPreparationStage::PublishReady,
            _ => return None,
        };
        Some((stage, failure))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLogEntry {
    pub agent_id: AgentId,
    pub seq: u64,
    pub appended_at: String,
    pub kind: AgentLogKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SandboxEventKind {
    Created,
    WorkStepCompleted {
        step: SandboxWorkStep,
    },
    WorkStepFailed {
        step: SandboxWorkStep,
        failure: TypedFailure,
    },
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
    ServiceAccessGranted {
        grant: super::SandboxServiceGrant,
    },
    ServiceAccessRevised {
        scope: Box<super::SandboxServiceScopeRevision>,
    },
    CheckpointSealed {
        object_reference: String,
    },
    RuntimeRecoveryAdmitted {
        previous_status: SandboxStatus,
        target_runtime_version: String,
        proof: Box<super::SandboxUnpublishedRecoveryProof>,
    },
    RuntimeRecoveryQuiesced {
        receipt: Box<super::SandboxUnpublishedRecoveryQuiescence>,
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
    pub fn is_public_replay_event(&self) -> bool {
        let retired_status =
            |status: SandboxStatus| matches!(status.name(), "installing" | "credential_rotating");
        match self {
            Self::WorkStepCompleted { .. }
            | Self::WorkStepFailed { .. }
            | Self::CheckpointSealed { .. }
            | Self::Historical(_) => false,
            Self::StatusChanged { from, to } => !retired_status(*from) && !retired_status(*to),
            Self::RuntimeRecoveryAdmitted {
                previous_status, ..
            } => !retired_status(*previous_status),
            _ => true,
        }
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

    use super::{AgentLogKind, AgentPreparationStage, SandboxEventKind, TypedFailure};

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
            let kind: SandboxEventKind = serde_json::from_value(document.clone()).unwrap();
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

    #[test]
    fn historical_agent_log_steps_preserve_their_original_payloads() {
        for document in [
            json!({"type": "work_step_completed", "step": "publish_ready"}),
            json!({
                "type": "work_step_failed",
                "step": "close_process",
                "failure": {"class": "runtime_unavailable", "detail": "agent did not stop"}
            }),
        ] {
            let kind: AgentLogKind = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(serde_json::to_value(kind).unwrap(), document);
        }
    }

    #[test]
    fn initial_preparation_diagnostics_keep_the_stage_and_exclude_cleanup() {
        use AgentPreparationStage::*;

        let failure = TypedFailure {
            class: "runtime_unavailable".into(),
            detail: "runtime did not respond".into(),
        };
        for (step, expected) in [
            ("wait_for_workspace", Some(WaitForWorkspace)),
            ("add_worktree", Some(AddWorktree)),
            ("materialize_home", Some(MaterializeHome)),
            ("install_skill", Some(InstallSkill)),
            ("open_conversation", Some(OpenConversation)),
            ("publish_ready", Some(PublishReady)),
            ("close_process", None),
            ("publish_deleted", None),
        ] {
            let document = json!({"type": "work_step_failed", "step": step, "failure": failure});
            let entry: AgentLogKind = serde_json::from_value(document).unwrap();
            assert_eq!(
                entry.initial_preparation_failure(),
                expected.map(|stage| (stage, &failure)),
                "{step}"
            );
            if let Some(stage) = expected {
                let document = json!({
                    "type": "initial_preparation_failed",
                    "stage": step,
                    "failure": failure
                });
                let entry: AgentLogKind = serde_json::from_value(document.clone()).unwrap();
                assert_eq!(entry.initial_preparation_failure(), Some((stage, &failure)));
                assert_eq!(serde_json::to_value(entry).unwrap(), document);
            }
        }
    }
}
