use super::super::{InputTokenDetails, OutputTokenDetails, ResponseError, ResponseUsage};
use crate::replay_rules::{
    deferred_projection, indexed_kind, projected_failure, projected_guidance, projected_status,
    projected_terminal, projection_origin, projection_turn, turn_effect, turn_loss,
    DeferredEvidence, IndexedStatus, ProjectedFailure, RecordedStatus, TurnEffect, TurnEvidence,
};
use layer2_core::sandbox::{
    agent_io::{AgentResponseReading, AgentResponseStatus, CommandFailureCode},
    AgentEventStreamSnapshot, AgentLogKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use utoipa::ToSchema;

pub(in crate::responses) mod indexed;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum V2ResponseStatus {
    Queued,
    InProgress,
    Completed,
    Failed,
    Incomplete,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ResponseConversation {
    pub id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct V2ResponseObject {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained_output: Option<crate::rest::agent_retained_output::RetainedOutputAvailability>,
    /// Browser page for the actual CMA Agent behind this response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_url: Option<String>,
    pub id: String,
    pub object: &'static str,
    pub created_at: u64,
    pub completed_at: Option<u64>,
    pub conversation: ResponseConversation,
    pub status: V2ResponseStatus,
    pub background: bool,
    pub error: Option<ResponseError>,
    pub incomplete_details: Option<Value>,
    pub instructions: Option<String>,
    pub max_output_tokens: Option<u64>,
    pub model: String,
    /// Preserve the legacy response.created model hint on deterministic replay.
    #[serde(skip)]
    pub(super) creation_model: String,
    pub output: Vec<super::V2OutputItem>,
    /// Internal deterministic log projection, absent from the public response.
    #[serde(skip)]
    pub(super) output_events: Vec<Value>,
    pub parallel_tool_calls: bool,
    pub previous_response_id: Option<String>,
    pub reasoning: Value,
    pub store: bool,
    pub temperature: Option<f64>,
    pub text: Value,
    pub tool_choice: &'static str,
    pub tools: Vec<Value>,
    pub top_p: Option<f64>,
    pub truncation: &'static str,
    pub usage: Option<ResponseUsage>,
    pub metadata: BTreeMap<String, String>,
}
impl V2ResponseObject {
    // formal: core — Publish a terminal event only for a final response state. | replay_rules::projected_terminal
    pub(super) fn terminal(&self) -> bool {
        projected_terminal(self.status.into())
    }
}
impl From<V2ResponseStatus> for IndexedStatus {
    // formal: no decision — Keep the original response status for each projection.
    fn from(value: V2ResponseStatus) -> Self {
        match value {
            V2ResponseStatus::Queued => Self::Queued,
            V2ResponseStatus::InProgress => Self::InProgress,
            V2ResponseStatus::Completed => Self::Completed,
            V2ResponseStatus::Failed => Self::Failed,
            V2ResponseStatus::Incomplete => Self::Incomplete,
        }
    }
}

impl From<AgentResponseStatus> for RecordedStatus {
    // formal: no decision — Project the original command status without merging any variants.
    fn from(value: AgentResponseStatus) -> Self {
        match value {
            AgentResponseStatus::Queued => Self::Queued,
            AgentResponseStatus::InProgress => Self::InProgress,
            AgentResponseStatus::WaitingAction => Self::WaitingAction,
            AgentResponseStatus::Completed => Self::Completed,
            AgentResponseStatus::Failed => Self::Failed,
            AgentResponseStatus::Cancelled => Self::Cancelled,
        }
    }
}

// formal: core — Preserve Agent and turn custody, deferred failure, terminal evidence and exact accumulated loss. | replay_rules::turn_effect
pub(super) fn project(
    origin: &crate::agent_page::AgentPageOrigin,
    reading: AgentResponseReading,
    snapshot: &AgentEventStreamSnapshot,
) -> Option<V2ResponseObject> {
    let deferred_failure_detail = reading.deferred_failure_detail;
    let command = reading.command;
    let (id, created_at) = projection_origin(
        command.receipt.agent_id.as_str(),
        snapshot.id.as_str(),
        command.receipt.response_id.as_ref(),
        layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at),
    )?;
    let status = projected_status(command.status.into());
    let mut response = V2ResponseObject {
        retained_output: None,
        callback_url: origin.agent_url(snapshot.id.as_str()),
        id: id.to_string(),
        object: "response",
        created_at,
        completed_at: None,
        conversation: ResponseConversation {
            id: snapshot.id.to_string(),
        },
        status: match status {
            IndexedStatus::Queued => V2ResponseStatus::Queued,
            IndexedStatus::InProgress => V2ResponseStatus::InProgress,
            IndexedStatus::Completed => V2ResponseStatus::Completed,
            IndexedStatus::Failed => V2ResponseStatus::Failed,
            IndexedStatus::Incomplete => V2ResponseStatus::Incomplete,
        },
        background: false,
        error: command.failure.map(|code| ResponseError {
            code: failure_code(code).into(),
            message: projected_guidance(
                failure_kind(code),
                layer2_core::admission::CapacityKind::ActiveSessions.guidance(),
                code.budget_error().map(|reason| reason.guidance()),
            )
            .into(),
        }),
        incomplete_details: matches!(status, IndexedStatus::Incomplete)
            .then(|| json!({"reason":"interrupted"})),
        instructions: None,
        max_output_tokens: None,
        // Before dispatch, retain the original creation-model hint and queued
        // GET/created-event equivalence. It is not evidence of execution.
        model: super::super::model::named_or_default(snapshot.initial_model.as_deref()),
        creation_model: super::super::model::named_or_default(snapshot.initial_model.as_deref()),
        output: vec![],
        output_events: vec![],
        parallel_tool_calls: false,
        previous_response_id: None,
        reasoning: json!({"effort":null,"summary":null}),
        store: true,
        temperature: None,
        text: json!({"format":{"type":"text"},"verbosity":"medium"}),
        tool_choice: "none",
        tools: vec![],
        top_p: None,
        truncation: "disabled",
        usage: None,
        metadata: reading.metadata,
    };
    let Some(turn) = command.turn_sequence else {
        return Some(response);
    };
    response.model = super::super::model::for_turn(
        snapshot.initial_model.as_deref(),
        turn,
        snapshot
            .history
            .iter()
            .map(|entry| (entry.seq, entry.kind.as_ref())),
    )?;
    let start = snapshot.history.iter().position(|entry| {
        let declared = match &entry.kind {
            Some(AgentLogKind::TurnStarted { turn_sequence, .. }) => Some(*turn_sequence),
            _ => None,
        };
        projection_turn(turn, entry.seq, declared)
    })?;
    let mut output = super::output::OutputProjection::default();
    let mut lost_frames = 0_u64;
    let mut turn_active = true;
    let mut prewrite_failed = None;
    for entry in snapshot.history.iter().skip(start + 1) {
        if let Some(kind) = &entry.kind {
            output.observe(kind, &snapshot.id, turn);
        }
        let evidence = match &entry.kind {
            Some(AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                state: layer2_core::sandbox::AgentOperationDelivery::PreWriteFailed,
                operation: layer2_core::sandbox::AgentOperationKind::SendMessage,
            }) => TurnEvidence::PreWrite(*operation_sequence),
            Some(AgentLogKind::TurnStarted { .. }) => TurnEvidence::Started,
            Some(AgentLogKind::Usage {
                input_tokens,
                output_tokens,
                ..
            }) => TurnEvidence::Usage(*input_tokens, *output_tokens),
            Some(AgentLogKind::UsageUpdated {
                turn_sequence,
                turn_input_tokens,
                turn_output_tokens,
                ..
            }) => TurnEvidence::Updated(*turn_sequence, *turn_input_tokens, *turn_output_tokens),
            Some(AgentLogKind::ConversationGap { frames }) => TurnEvidence::Gap(*frames),
            Some(AgentLogKind::TurnCompleted { turn_sequence }) => {
                TurnEvidence::Completed(*turn_sequence)
            }
            Some(AgentLogKind::TurnFailed { turn_sequence, .. }) => {
                TurnEvidence::Failed(*turn_sequence)
            }
            Some(AgentLogKind::TurnInterrupted { turn_sequence, .. }) => {
                TurnEvidence::Interrupted(*turn_sequence)
            }
            _ => TurnEvidence::Other,
        };
        match turn_effect(turn, turn_active, lost_frames, evidence) {
            TurnEffect::Stop => break,
            TurnEffect::Remember => prewrite_failed = Some((entry.seq, entry.appended_at.as_str())),
            TurnEffect::Usage {
                input,
                output,
                total,
            } => {
                response.usage = Some(ResponseUsage {
                    input_tokens: input,
                    output_tokens: output,
                    total_tokens: total,
                    input_tokens_details: InputTokenDetails::default(),
                    output_tokens_details: OutputTokenDetails::default(),
                })
            }
            TurnEffect::Gap(frames) => lost_frames = frames,
            TurnEffect::Completed => {
                turn_active = false;
                response.status = V2ResponseStatus::Completed;
                response.completed_at = layer2_core::seconds_from_rfc3339(&entry.appended_at);
                response.error = None;
                response.incomplete_details = None;
            }
            TurnEffect::Failed => {
                let Some(AgentLogKind::TurnFailed { failure, .. }) = &entry.kind else {
                    return None;
                };
                turn_active = false;
                if deferred_projection(
                    deferred_failure_detail.as_deref(),
                    command.status.is_terminal(),
                    DeferredEvidence {
                        detail: entry.deferred_failure_detail.as_deref(),
                        prewrite: prewrite_failed,
                        at: &entry.appended_at,
                        sequence: entry.seq,
                        class: &failure.class,
                    },
                ) {
                    response.status = V2ResponseStatus::Queued;
                    response.error = None;
                    continue;
                }
                response.retained_output = entry.retained_output.map(Into::into);
                response.status = V2ResponseStatus::Failed;
                let failure = layer2_core::sandbox::public_agent_turn_failure(failure);
                response.error = Some(ResponseError {
                    code: failure.class,
                    message: failure.detail,
                });
            }
            TurnEffect::Interrupted => {
                turn_active = false;
                response.status = V2ResponseStatus::Incomplete;
                response.incomplete_details = Some(json!({"reason":"interrupted"}));
            }
            TurnEffect::Ignore => {}
        }
    }
    response.output = output.items;
    response.output_events = output.events;
    if let Some(frames) = turn_loss(turn_active, lost_frames) {
        response.status = V2ResponseStatus::Incomplete;
        response.incomplete_details =
            Some(json!({"reason":"conversation_output_gap","frames":frames}));
    }
    Some(response)
}
// formal: no decision — Project each stored command failure without discarding its original variant.
pub(super) fn failure_kind(code: CommandFailureCode) -> ProjectedFailure {
    match code {
        CommandFailureCode::OwnerBudgetExhausted => ProjectedFailure::OwnerBudgetExhausted,
        CommandFailureCode::TurnBudgetExhausted => ProjectedFailure::TurnBudgetExhausted,
        CommandFailureCode::BudgetUnavailable => ProjectedFailure::BudgetUnavailable,
        CommandFailureCode::PlatformBudgetExhausted => ProjectedFailure::PlatformBudgetExhausted,
        CommandFailureCode::SessionCapacityUnavailable => {
            ProjectedFailure::SessionCapacityUnavailable
        }
        CommandFailureCode::QueueTimeout => ProjectedFailure::QueueTimeout,
        CommandFailureCode::SandboxReviveTimeout => ProjectedFailure::SandboxReviveTimeout,
        CommandFailureCode::AuthorityRevoked => ProjectedFailure::AuthorityRevoked,
        CommandFailureCode::AuthorityUnavailable => ProjectedFailure::AuthorityUnavailable,
        CommandFailureCode::AgentUnavailable => ProjectedFailure::AgentUnavailable,
        CommandFailureCode::TargetTurnChanged => ProjectedFailure::TargetTurnChanged,
        CommandFailureCode::RuntimeUnavailable => ProjectedFailure::RuntimeUnavailable,
        CommandFailureCode::RuntimeLost => ProjectedFailure::RuntimeLost,
        CommandFailureCode::CredentialSetupRequired => ProjectedFailure::CredentialSetupRequired,
        CommandFailureCode::ConnectionsRequired => ProjectedFailure::ConnectionsRequired,
        CommandFailureCode::ExecutionFailed => ProjectedFailure::ExecutionFailed,
    }
}

// formal: core — Keep public failure codes and conceal retained prerequisite details. | replay_rules::projected_failure
fn failure_code(code: CommandFailureCode) -> &'static str {
    projected_failure(failure_kind(code))
}

/// Deterministic events over durable messages. Polling, reconnect and HTTP aliases
/// cannot alter event numbering or introduce provider-private event shapes.
// formal: core — Preserve the original opening and terminal frame order. | replay_rules::indexed_kind
pub(super) fn events(response: &V2ResponseObject, bound: bool) -> Vec<Value> {
    let mut events = Vec::new();
    let mut push = |kind: &str, mut body: Value| {
        body["type"] = kind.into();
        body["sequence_number"] = events.len().into();
        events.push(body);
    };
    let mut opening = response.clone();
    opening.status = V2ResponseStatus::Queued;
    // This frame also exists before dispatch. Its replay bytes must not change
    // once a turn has selected its model or later settings have changed.
    opening.model.clone_from(&response.creation_model);
    opening.output.clear();
    opening.error = None;
    opening.retained_output = None;
    opening.incomplete_details = None;
    opening.completed_at = None;
    opening.usage = None;
    push("response.created", json!({"response":opening}));
    if bound {
        opening.status = V2ResponseStatus::InProgress;
        opening.model.clone_from(&response.model);
        push("response.in_progress", json!({"response":opening}));
    }
    for event in &response.output_events {
        push(
            event["type"].as_str().expect("projected event type"),
            event.clone(),
        );
    }
    if response.terminal() {
        push(
            indexed_kind(response.status.into()),
            json!({"response":response}),
        );
    }
    events
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;

    #[test]
    fn revive_timeout_has_its_own_response_failure_code() {
        assert_eq!(
            failure_code(CommandFailureCode::SandboxReviveTimeout),
            "sandbox_revive_timeout",
        );
    }

    #[test]
    fn retained_prerequisite_response_errors_use_the_legacy_code() {
        for code in [
            CommandFailureCode::CredentialSetupRequired,
            CommandFailureCode::ConnectionsRequired,
        ] {
            assert_eq!(failure_code(code), "agent_command_execution_failed");
        }
    }
}
