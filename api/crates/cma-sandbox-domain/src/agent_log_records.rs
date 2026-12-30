use serde::{Deserialize, Serialize};

use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::ids::{AgentCommandId, AgentId, WorkspaceId, WorktreeId};

use crate::agent_operation_delivery::AgentOperationDelivery;
use crate::agent_runtime_metadata::AgentRuntimeMetadata;
use crate::agent_skill_status::AgentSkillInstallStatus;
use crate::first_message_shape::FirstMessageDelivery;
use crate::lease::MajorOpKind;
use crate::status::AgentStatus;
use crate::typed_failure::TypedFailure;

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
        status: AgentSkillInstallStatus,
    },
    InitialPreparationFailed {
        stage: AgentPreparationStage,
        failure: TypedFailure,
    },
    LifecycleCapacityExhausted {
        failure: TypedFailure,
    },
    /// Private history of a failed numbered Agent control operation.
    ControlOperationFailed {
        op_kind: MajorOpKind,
        op_id: String,
        originating_fence: u64,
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
        metadata: AgentRuntimeMetadata,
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
        state: FirstMessageDelivery,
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
    /// Retained wire evidence validated by the persistence reader.
    #[serde(untagged, skip_deserializing)]
    Historical {
        #[serde(flatten)]
        payload: serde_json::Value,
        #[serde(skip)]
        preparation_failure: Option<(AgentPreparationStage, TypedFailure)>,
    },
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
    /// Recover the original failure from admitted or retained lifecycle evidence.
    pub fn capacity_recovery_failure(&self) -> Option<std::borrow::Cow<'_, TypedFailure>> {
        use std::borrow::Cow;

        match self {
            Self::LifecycleCapacityExhausted { failure } => Some(Cow::Borrowed(failure)),
            Self::Historical { payload, .. }
                if payload["type"].as_str() == Some("work_step_failed")
                    && matches!(
                        payload["step"].as_str(),
                        Some("publish_connection" | "dispatch_first_message")
                    ) =>
            {
                serde_json::from_value(payload["failure"].clone())
                    .ok()
                    .map(Cow::Owned)
            }
            _ => self
                .initial_preparation_failure()
                .map(|(_, failure)| Cow::Borrowed(failure)),
        }
    }

    /// Project recorded initial preparation evidence for the owner diagnostic.
    pub fn initial_preparation_failure(&self) -> Option<(AgentPreparationStage, &TypedFailure)> {
        match self {
            Self::InitialPreparationFailed { stage, failure } => Some((*stage, failure)),
            Self::Historical {
                preparation_failure: Some((stage, failure)),
                ..
            } => Some((*stage, failure)),
            _ => None,
        }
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

impl AgentLogEntry {
    pub fn originating_command(&self) -> Option<AgentCommandId> {
        match &self.kind {
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key: Some(key),
                ..
            } if *turn_sequence == self.seq => key
                .strip_prefix("command:")
                .map(|id| AgentCommandId(id.to_owned())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AgentLogKind, AgentPreparationStage, TypedFailure};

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
            let entry = AgentLogKind::Historical {
                payload: document.clone(),
                preparation_failure: expected.map(|stage| (stage, failure.clone())),
            };
            assert_eq!(serde_json::to_value(&entry).unwrap(), document);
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
