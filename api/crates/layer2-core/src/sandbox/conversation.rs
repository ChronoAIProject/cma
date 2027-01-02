pub use cma_conversation_domain::agent_output_index::MAX_DURABLE_AGENT_MESSAGE_BYTES;
use cma_conversation_domain::agent_output_index::{AgentOutputEvent, AgentOutputRecord};
use cma_conversation_domain::output_change_rules::output_call;
use cma_conversation_domain::published_text::published_text;
use cma_operation_runner::fenced_timeout::turn_rules::turn_completed_entry;
use layer3_adapter::ConversationUpdate;

use crate::ids::AgentId;

use super::{AgentLogEntry, AgentLogKind};

/// Live message fragments for one runtime generation.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMessageAssembly {
    pub(crate) message_id: Option<String>,
    pub(crate) content: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) text_published: bool,
    pub(crate) prompt_evidence: bool,
    pub(crate) live_message: Option<super::conversation_recorder::live::AgentLiveMessageIdentity>,
    pub(crate) live_thought: Option<super::conversation_recorder::live::AgentLiveMessageIdentity>,
    #[serde(skip)]
    pub(crate) pending_update: Option<Box<PendingAgentUpdate>>,
    #[serde(skip)]
    pub(crate) output_state: Option<Box<super::conversation_recorder::coalesce::OutputState>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingAgentUpdate {
    pub id: String,
    pub fingerprint: String,
    pub native_conversation_id: String,
    pub runtime_generation: u64,
    pub active_turn: Option<u64>,
    pub after_seq: u64,
    pub may_have_committed: bool,
}

impl AgentMessageAssembly {
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn published_text(&self) -> Option<&str> {
        published_text(self.text_published, &self.content)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentUpdateOutcome {
    pub appended: Vec<AgentLogEntry>,
    pub turn_closed: bool,
}

impl AgentOutputRecord for AgentLogEntry {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn sequence(&self) -> u64 {
        self.seq
    }

    fn output(&self) -> AgentOutputEvent<'_> {
        match &self.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => AgentOutputEvent::TurnStarted {
                turn_sequence: *turn_sequence,
            },
            AgentLogKind::AgentMessageDelta { offset, content } => AgentOutputEvent::Text {
                offset: *offset,
                bytes: content.len(),
            },
            AgentLogKind::AgentMessage { content } => AgentOutputEvent::Message {
                bytes: content.len(),
            },
            AgentLogKind::ToolCallStarted {
                call_id, status, ..
            } => AgentOutputEvent::ToolStarted { call_id, status },
            AgentLogKind::ToolCallUpdated {
                call_id,
                status,
                output,
                ..
            } => AgentOutputEvent::ToolUpdated {
                call_id,
                status,
                output: output.is_some(),
            },
            AgentLogKind::ToolOutputReported { call_id, .. } => {
                AgentOutputEvent::ToolOutput { call_id }
            }
            _ => AgentOutputEvent::Other,
        }
    }
}

impl AgentLogEntry {
    /// The tool call that this row starts, updates or reports output for.
    pub fn output_call(&self) -> Option<&str> {
        output_call(self.output())
    }

    pub fn originating_command(&self) -> Option<crate::ids::AgentCommandId> {
        match &self.kind {
            super::AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key: Some(key),
                ..
            } if *turn_sequence == self.seq => key
                .strip_prefix("command:")
                .map(|id| crate::ids::AgentCommandId(id.to_owned())),
            _ => None,
        }
    }
}

impl super::agent_io::AdmittedAgentCommand {
    /// A live output publication may reconcile only the message that started its Turn.
    pub fn is_published_response(&self, previous: &super::Agent, turn: u64) -> bool {
        self.receipt.response_id.is_some()
            && !self.receipt.envelope.is_first_message()
            && matches!(
                self.receipt.envelope.command,
                super::agent_io::AgentCommand::Message { .. }
            )
            && self.receipt.envelope.agent_id == previous.id
            && self.work.dispatch.as_ref().is_some_and(|dispatch| {
                dispatch.turn_sequence == turn
                    && Some(dispatch.runtime_generation) == previous.conversation.runtime_generation
            })
    }
}

impl AgentUpdateOutcome {
    // formal: core — An exact completion anywhere in a closed outcome completes its active turn. | Rust enum projection | The public checkpoint_turn::only_the_exact_active_turn_completion_counts_anywhere_in_the_append fixture checks the event projection. | sandbox::completed_turn_rules::completed_turn
    pub fn completed_turn(&self, previous: &super::Agent) -> Option<u64> {
        super::completed_turn_rules::completed_turn(
            previous.conversation.active_turn,
            self.turn_closed,
            previous.id.as_str(),
            &self.appended,
            completed_entry,
        )
    }

    pub(crate) fn quiet() -> Self {
        Self {
            appended: Vec::new(),
            turn_closed: false,
        }
    }
}

// formal: open — Read the actual event discriminant and its original turn coordinates, then return the rule's answer. | cma_operation_runner::fenced_timeout::turn_rules::turn_completed_entry | checkpoint_turn::only_the_exact_active_turn_completion_counts_anywhere_in_the_append
fn completed_entry(entry: &AgentLogEntry) -> Option<(&str, u64)> {
    let observed = std::mem::discriminant(&entry.kind);
    let completed = std::mem::discriminant(&AgentLogKind::TurnCompleted { turn_sequence: 0 });
    turn_completed_entry(
        entry.agent_id.as_str(),
        event_turn(&entry.kind),
        &observed,
        &completed,
        |observed, completed| observed == completed,
    )
}

// formal: open — Project the stored Turn sequence independently of completion.
fn event_turn(kind: &AgentLogKind) -> Option<u64> {
    match kind {
        AgentLogKind::TurnStarted { turn_sequence, .. }
        | AgentLogKind::TurnMetadataSet { turn_sequence, .. }
        | AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. }
        | AgentLogKind::TurnInterrupted { turn_sequence }
        | AgentLogKind::ExternalApprovalRequested { turn_sequence, .. }
        | AgentLogKind::ExternalApprovalResolved { turn_sequence, .. } => Some(*turn_sequence),
        AgentLogKind::UsageUpdated { turn_sequence, .. } => *turn_sequence,
        _ => None,
    }
}

/// Runtime-only commit receipt: only this source is eligible for cumulative ACK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOutputCommit {
    pub outcome: AgentUpdateOutcome,
    pub committed: Option<layer3_adapter::RuntimeOutputSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentConversationError {
    #[error("agent not found")]
    NotFound,
    #[error("agent runtime generation is stale")]
    StaleGeneration,
    #[error("agent is not in a valid conversation state: {0}")]
    InvalidState(&'static str),
    #[error("agent conversation data is not usable: {0}")]
    Corrupt(String),
    #[error("agent conversation data is not usable: runtime output receipt is not contiguous with its conversation")]
    ReopenOutputDiscontinuity,
    #[error("agent conversation log capacity exceeded")]
    CapacityExceeded,
    #[error("agent conversation store is unavailable: {0}")]
    Unavailable(String),
}

#[async_trait::async_trait]
pub trait AgentUpdateRecorder: Send + Sync {
    async fn budget_stop(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
    ) -> Result<Option<crate::budget::BudgetStop>, AgentConversationError> {
        Ok(None)
    }
    async fn record_reopen_update(
        &self,
        _id: &AgentId,
        _guard: &super::store::AgentReopenGuard,
        _assembly: &mut AgentMessageAssembly,
        _update: &ConversationUpdate,
        _appended_at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        Err(AgentConversationError::InvalidState(
            "durable reopen recording is unsupported",
        ))
    }

    fn subscribe_live(&self, _id: &AgentId) -> Option<super::AgentLiveSubscription> {
        None
    }

    async fn admit_live(
        &self,
        id: &AgentId,
    ) -> Result<Option<super::AgentLiveSubscription>, super::AgentLiveError> {
        let mut subscription = self.subscribe_live(id);
        if let Some(subscription) = subscription.as_mut() {
            subscription.admit().await?;
        }
        Ok(subscription)
    }

    /// A local hint only. Subscribers must read and authorize durable state.
    fn subscribe_head(&self, _id: &AgentId) -> Option<super::AgentHeadSubscription> {
        None
    }

    async fn restore_assembly(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
        _assembly: &mut AgentMessageAssembly,
    ) -> Result<(), AgentConversationError> {
        Ok(())
    }

    /// Ordered live consumer entry point; implementations may defer only quiet receipts.
    async fn record_output(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentOutputCommit, AgentConversationError> {
        let source = update
            .delivery_receipt()
            .map(|receipt| receipt.source.clone());
        let outcome = self
            .record_update(id, runtime_generation, assembly, update, appended_at)
            .await?;
        Ok(AgentOutputCommit {
            outcome,
            committed: source,
        })
    }

    async fn flush_output(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
        _assembly: &mut AgentMessageAssembly,
        _appended_at: String,
    ) -> Result<Option<layer3_adapter::RuntimeOutputSource>, AgentConversationError> {
        Ok(None)
    }

    async fn record_update(
        &self,
        id: &AgentId,
        runtime_generation: u64,
        assembly: &mut AgentMessageAssembly,
        update: &ConversationUpdate,
        appended_at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError>;
}
