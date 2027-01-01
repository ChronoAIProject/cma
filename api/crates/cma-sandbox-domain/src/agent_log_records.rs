use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_log_records_spec.rs");

use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::ids::{AgentCommandId, AgentId, WorkspaceId, WorktreeId};

use crate::agent_operation_delivery::AgentOperationDelivery;
use crate::agent_runtime_metadata::AgentRuntimeMetadata;
use crate::agent_skill_status::AgentSkillInstallStatus;
use crate::first_message_shape::FirstMessageDelivery;
use crate::lease::MajorOpKind;
use crate::status::AgentStatus;
use crate::typed_failure::TypedFailure;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RecordedToolOutput {
    pub text: String,
    pub truncated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentPlanStep {
    pub title: String,
    pub status: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentConfigOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentAvailableCommand {
    pub name: String,
    pub description: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ExternalApprovalResolution {
    Approved,
    Denied,
    Expired,
    Disconnected,
    TimedOut,
    Cancelled,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "type", rename_all = "snake_case", deny_unknown_fields))]
pub enum AgentLogKind<HistoricalPayload = serde_json::Value> {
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
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
        model: Option<String>,
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
        title: Option<String>,
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
        action: Option<String>,
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
        detail: Option<String>,
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
        code: Option<String>,
        #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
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
    #[cfg_attr(not(verus_keep_ghost), serde(untagged, skip_deserializing))]
    Historical {
        #[cfg_attr(not(verus_keep_ghost), serde(flatten))]
        payload: HistoricalPayload,
        #[cfg_attr(not(verus_keep_ghost), serde(skip))]
        preparation_failure: Option<(AgentPreparationStage, TypedFailure)>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AgentPreparationStage {
    WaitForWorkspace,
    AddWorktree,
    MaterializeHome,
    InstallSkill,
    OpenConversation,
    PublishReady,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentLogTerminalKind {
    Completed,
    Interrupted,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentLogTerminalTurn {
    pub kind: AgentLogTerminalKind,
    pub sequence: u64,
}

impl<HistoricalPayload> AgentLogKind<HistoricalPayload> {
    // Rule — Only terminal turn rows carry terminal-turn evidence for their original named turn.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_turn_rule(self, result)))]
    pub fn terminal_turn(&self) -> Option<AgentLogTerminalTurn> {
        let (kind, sequence) = match self {
            Self::TurnCompleted { turn_sequence } => (AgentLogTerminalKind::Completed, *turn_sequence),
            Self::TurnInterrupted { turn_sequence } => (AgentLogTerminalKind::Interrupted, *turn_sequence),
            Self::TurnFailed { turn_sequence, .. } => (AgentLogTerminalKind::Failed, *turn_sequence),
            _ => return None,
        };
        Some(AgentLogTerminalTurn { kind, sequence })
    }
}

impl AgentPreparationStage {
    // Rule — Each preparation stage has its own words for the owner.
    #[cfg_attr(verus_keep_ghost, verus_spec(action => ensures preparation_action_rule(self, action)))]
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

/// Borrow the exact evidence used by the retained title transcript and answer readers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationLogEvent<'a> {
    Created,
    ConversationOpened,
    RuntimeGenerationRetired,
    ConversationGap,
    Start(u64),
    Owner(&'a str),
    Assistant(&'a str),
    Complete(u64),
    Failed(u64),
    Interrupted(u64),
    Other,
}

impl<HistoricalPayload> AgentLogKind<HistoricalPayload> {
    // Rule — Identify the exact conversation and turn boundaries and borrow the full original message.
    #[cfg_attr(verus_keep_ghost, verus_spec(event => ensures conversation_log_event_rule(self, event)))]
    pub fn conversation_log_event(&self) -> ConversationLogEvent<'_> {
        match self {
            Self::Created { .. } => ConversationLogEvent::Created,
            Self::ConversationOpened { .. } => ConversationLogEvent::ConversationOpened,
            Self::RuntimeGenerationRetired { .. } => ConversationLogEvent::RuntimeGenerationRetired,
            Self::ConversationGap { .. } => ConversationLogEvent::ConversationGap,
            Self::TurnStarted { turn_sequence, .. } => ConversationLogEvent::Start(*turn_sequence),
            Self::OwnerMessage { content } => ConversationLogEvent::Owner(content.as_str()),
            Self::AgentMessage { content } => ConversationLogEvent::Assistant(content.as_str()),
            Self::TurnCompleted { turn_sequence } => ConversationLogEvent::Complete(*turn_sequence),
            Self::TurnFailed { turn_sequence, .. } => ConversationLogEvent::Failed(*turn_sequence),
            Self::TurnInterrupted { turn_sequence } => ConversationLogEvent::Interrupted(*turn_sequence),
            _ => ConversationLogEvent::Other,
        }
    }

}

impl<HistoricalPayload> AgentLogKind<HistoricalPayload> {
    // Rule — Stop a legacy answer scan at every conversation or turn boundary.
    #[cfg_attr(verus_keep_ghost, verus_spec(boundary => ensures answer_turn_boundary_rule(self, boundary)))]
    pub fn breaks_answer_turn(&self) -> bool {
        matches!(
            self.conversation_log_event(),
            ConversationLogEvent::Created
                | ConversationLogEvent::ConversationOpened
                | ConversationLogEvent::RuntimeGenerationRetired
                | ConversationLogEvent::ConversationGap
                | ConversationLogEvent::Start(_)
                | ConversationLogEvent::Complete(_)
                | ConversationLogEvent::Failed(_)
                | ConversationLogEvent::Interrupted(_)
        )
    }
}

/// Where a row keeps the failure that a capacity recovery starts from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapacityFailure<'a> {
    Recorded(&'a TypedFailure),
    /// The payload of a retained startup step holds it.
    RetainedStep,
    Absent,
}

impl<HistoricalPayload> AgentLogKind<HistoricalPayload> {
    /// Project recorded initial preparation evidence for the owner diagnostic.
    // Rule — Only a failed initial preparation, recorded now or in a retained row, gives its stage and its failure.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_preparation_rule(self, result)))]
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

    // Rule — A capacity failure starts its own recovery, then a retained connection or first message step, then a failed initial preparation.
    #[cfg_attr(verus_keep_ghost, verus_spec(source => ensures capacity_failure_rule(self, event, step, source)))]
    pub fn capacity_failure(&self, event: Option<&str>, step: Option<&str>) -> CapacityFailure<'_> {
        if let Self::LifecycleCapacityExhausted { failure } = self {
            return CapacityFailure::Recorded(failure);
        }
        let failed_step = match event {
            Some(event) => event == "work_step_failed",
            None => false,
        };
        let startup_step = match step {
            Some(step) => step == "publish_connection" || step == "dispatch_first_message",
            None => false,
        };
        if matches!(self, Self::Historical { .. }) && failed_step && startup_step {
            return CapacityFailure::RetainedStep;
        }
        match self.initial_preparation_failure() {
            Some((_, failure)) => CapacityFailure::Recorded(failure),
            None => CapacityFailure::Absent,
        }
    }
}

impl AgentLogKind {
    /// Recover the original failure from admitted or retained lifecycle evidence.
    // formal: core — Pass the row with the event and the step that its payload names. | agent_log_records::AgentLogKind::capacity_failure
    pub fn capacity_recovery_failure(&self) -> Option<std::borrow::Cow<'_, TypedFailure>> {
        use std::borrow::Cow;

        let payload = match self {
            Self::Historical { payload, .. } => payload,
            _ => &serde_json::Value::Null,
        };
        match self.capacity_failure(payload["type"].as_str(), payload["step"].as_str()) {
            CapacityFailure::Recorded(failure) => Some(Cow::Borrowed(failure)),
            CapacityFailure::RetainedStep => serde_json::from_value(payload["failure"].clone())
                .ok()
                .map(Cow::Owned),
            CapacityFailure::Absent => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentLogEntry<Kind = AgentLogKind> {
    pub agent_id: AgentId,
    pub seq: u64,
    pub appended_at: String,
    pub kind: Kind,
}

/// Coordinates of the original log row, borrowed before interpreting its event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentLogRowSource<'a> {
    pub agent_id: &'a AgentId,
    pub sequence: u64,
    pub appended_at: &'a str,
}

impl<Kind> AgentLogEntry<Kind> {
    // Rule — Borrow the original row Agent and stamp and preserve its sequence.
    #[cfg_attr(verus_keep_ghost, verus_spec(source => ensures log_row_source_rule(self, source)))]
    pub fn row_source(&self) -> AgentLogRowSource<'_> {
        AgentLogRowSource {
            agent_id: &self.agent_id,
            sequence: self.seq,
            appended_at: self.appended_at.as_str(),
        }
    }
}

/// The words before the identity of the command that started a turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COMMAND_ORIGIN: &str = "command:";

impl<HistoricalPayload> AgentLogEntry<AgentLogKind<HistoricalPayload>> {
    // Rule — A turn names its command only in its own first row, with an origin that starts with `command:`.
    #[cfg_attr(verus_keep_ghost, verus_spec(origin => ensures command_origin_rule(self, origin)))]
    pub fn command_origin(&self) -> Option<&str> {
        let AgentLogKind::TurnStarted { turn_sequence, origin_key: Some(key), .. } = &self.kind else {
            return None;
        };
        let origin = key.as_str();
        if *turn_sequence == self.seq && origin.as_bytes().starts_with(COMMAND_ORIGIN.as_bytes()) {
            Some(origin)
        } else {
            None
        }
    }
}

impl AgentLogEntry {
    // formal: core — Cut the fixed words from the origin that names a command. | agent_log_records::AgentLogEntry::command_origin
    pub fn originating_command(&self) -> Option<AgentCommandId> {
        let origin = self.command_origin()?;
        Some(AgentCommandId(origin[COMMAND_ORIGIN.len()..].to_owned()))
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
