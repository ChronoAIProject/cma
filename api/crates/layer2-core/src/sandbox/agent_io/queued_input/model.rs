use super::super::AgentInputPolicy as _;
use super::super::{
    AdmittedAgentCommand, AgentActor, AgentCommand, AgentInput, AgentResponseStatus,
    CommandLedgerError, CommandStatusView, CommandWorkState, QueuedCancellationTarget,
};
use cma_conversation_domain::queued_input_rules::{
    permits_queued_edit, QueuedInput, QueuedInputCommand, QueuedInputStatus,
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

// formal: blocked — Give each stored command its own name for the queued input rules. | AgentCommand carries the input, its metadata and Serde | The rules select the command by that name. | queued_input_facts::every_stored_command_actor_and_status_keeps_its_own_name
fn queued_command(command: &AgentCommand) -> QueuedInputCommand {
    match command {
        AgentCommand::Message { .. } => QueuedInputCommand::Message,
        AgentCommand::Steer { .. } => QueuedInputCommand::Steer,
        AgentCommand::Interrupt => QueuedInputCommand::Interrupt,
        AgentCommand::AnswerApproval { .. } => QueuedInputCommand::AnswerApproval,
    }
}

// formal: blocked — Give each stored status its own name for the queued input rules. | AgentResponseStatus belongs to cma-conversation-types, which the rules do not import | The rules select the status by that name. | queued_input_facts::every_stored_command_actor_and_status_keeps_its_own_name
fn queued_status(status: AgentResponseStatus) -> QueuedInputStatus {
    match status {
        AgentResponseStatus::Queued => QueuedInputStatus::Queued,
        AgentResponseStatus::InProgress => QueuedInputStatus::InProgress,
        AgentResponseStatus::WaitingAction => QueuedInputStatus::WaitingAction,
        AgentResponseStatus::Completed => QueuedInputStatus::Completed,
        AgentResponseStatus::Failed => QueuedInputStatus::Failed,
        AgentResponseStatus::Cancelled => QueuedInputStatus::Cancelled,
    }
}

/// Read the stored facts that decide cancellation and editing before dispatch.
// formal: blocked — Read the stored facts of one admitted command and pass its actor unchanged. | AdmittedAgentCommand carries Serde records | The rules decide from these facts. | queued_input_facts::each_stored_fact_reaches_its_own_field
pub fn queued_input(record: &AdmittedAgentCommand) -> QueuedInput<'_> {
    let envelope = &record.receipt.envelope;
    QueuedInput {
        command: queued_command(&envelope.command),
        actor: &envelope.actor,
        status: queued_status(record.status),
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
            text: super::super::input::into_text(input).map_err(|_| CommandLedgerError::Corrupt)?,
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
