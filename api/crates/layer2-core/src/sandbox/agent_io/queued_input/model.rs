use super::super::{
    AdmittedAgentCommand, AgentActor, AgentCommand, AgentInput, AgentResponseStatus,
    CommandLedgerError, CommandStatusView, CommandWorkState, QueuedCancellationTarget,
};
use cma_conversation_domain::queued_input_rules::{
    permits_queued_edit, QueuedInput, QueuedInputActor, QueuedInputStatus,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedInputRevision {
    pub schema_version: u16,
    pub command_id: crate::ids::AgentCommandId,
    pub command_revision: u64,
    pub text: String,
}
impl QueuedInputRevision {
    pub fn validate(&self, source: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
        if self.schema_version != 1
            || self.command_id != source.receipt.envelope.command_id
            || self.command_revision < 2
            || self.command_revision > source.revision
            || !queued_input_editable_actor(source)
        {
            return Err(CommandLedgerError::Corrupt);
        }
        AgentInput::text(&self.text)
            .canonical()
            .map_err(|_| CommandLedgerError::Corrupt)?;
        Ok(())
    }
}
pub fn queued_input_editable_actor(record: &AdmittedAgentCommand) -> bool {
    // Input admitted for Guild stays as Guild sent it.
    permits_queued_edit(queued_input(record))
}

/// Read the stored facts that decide cancellation and editing before dispatch.
pub(in crate::sandbox::agent_io) fn queued_input(record: &AdmittedAgentCommand) -> QueuedInput {
    let envelope = &record.receipt.envelope;
    QueuedInput {
        message: matches!(envelope.command, AgentCommand::Message { .. }),
        actor: match envelope.actor {
            AgentActor::Human { .. } | AgentActor::Api { .. } => QueuedInputActor::Owner,
            AgentActor::Channel { .. } => QueuedInputActor::Channel,
            _ => QueuedInputActor::Other,
        },
        status: match record.status {
            AgentResponseStatus::Queued => QueuedInputStatus::Queued,
            AgentResponseStatus::WaitingAction => QueuedInputStatus::WaitingAction,
            _ => QueuedInputStatus::Other,
        },
        launch_grant: envelope.has_guild_launch_authority(),
        continuation: envelope.continuation.is_some(),
        external_event: envelope.external_event_key().is_some(),
        dispatched: record.work.dispatch.is_some(),
        observed: record.work.observation.is_some(),
        failed: record.work.failure.is_some(),
        targeted: record.target_turn.is_some(),
        untouched: record.work == CommandWorkState::default(),
    }
}
impl AdmittedAgentCommand {
    pub fn effective_command(&self) -> Result<AgentCommand, CommandLedgerError> {
        let mut command = self.receipt.envelope.command.clone();
        if let Some(revision) = &self.queued_input {
            revision.validate(self)?;
            let AgentCommand::Message { input, .. } = &mut command else {
                return Err(CommandLedgerError::Corrupt);
            };
            input.content = AgentInput::text(&revision.text).content;
        }
        Ok(command)
    }
}
#[derive(Debug, Clone)]
pub struct QueuedInputSubmission {
    pub agent_id: crate::AgentId,
    pub target: QueuedCancellationTarget,
    pub text: String,
    pub idempotency_key: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedInputBinding {
    pub schema_version: u16,
    pub command_id: crate::ids::AgentCommandId,
    pub target: QueuedCancellationTarget,
    pub text: String,
    pub command_revision: u64,
    pub agent_created_at: String,
    pub request_fingerprint: String,
}
pub fn queued_input_fingerprint(
    agent: &crate::AgentId,
    target: &QueuedCancellationTarget,
    text: &str,
) -> Result<String, CommandLedgerError> {
    target.fingerprint(agent)?;
    AgentInput::text(text)
        .canonical()
        .map_err(|_| CommandLedgerError::Invalid)?;
    let bytes = serde_json::to_vec(&("cma.queued-input.v1", agent, target, text))
        .map_err(|_| CommandLedgerError::Invalid)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedQueuedInput {
    pub record: AdmittedAgentCommand,
    pub binding: QueuedInputBinding,
    pub response: AdmittedAgentCommand,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedInputOutcome {
    Applied(Box<AdmittedQueuedInput>),
    NotAdmitted,
    /// A local observation was stale before any edit or receipt could be written.
    StaleObservation,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedInputView {
    pub response: CommandStatusView,
    pub command_revision: u64,
    pub text: String,
    pub editable: bool,
    pub send_now_eligible: bool,
}
impl QueuedInputView {
    pub fn for_actor(
        record: &AdmittedAgentCommand,
        actor: &AgentActor,
        now: &str,
    ) -> Result<Self, CommandLedgerError> {
        record.validate()?;
        let AgentCommand::Message { input, .. } = record.effective_command()? else {
            return Err(CommandLedgerError::Corrupt);
        };
        let queued = super::super::queued_cancellation_eligible(record);
        Ok(Self {
            response: CommandStatusView::from_record(record),
            command_revision: record.revision,
            text: input.into_text().map_err(|_| CommandLedgerError::Corrupt)?,
            editable: queued && queued_input_editable_actor(record),
            send_now_eligible: queued
                && &record.receipt.envelope.actor == actor
                && !record.queue_expired(now)
                && super::super::queued_interrupt::promotable_input(record),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedInputStatusView {
    pub edit: CommandStatusView,
    pub response: CommandStatusView,
    pub binding: QueuedInputBinding,
}
impl From<AdmittedQueuedInput> for QueuedInputStatusView {
    fn from(value: AdmittedQueuedInput) -> Self {
        Self {
            edit: CommandStatusView::from_record(&value.record),
            response: CommandStatusView::from_record(&value.response),
            binding: value.binding,
        }
    }
}
