use super::super::AgentInputPolicy as _;
use super::super::{
    AdmittedAgentCommand, AgentActor, AgentCommand, AgentInput, CommandLedgerError,
    CommandStatusView, CommandWorkState, QueuedCancellationTarget,
};
use cma_conversation_domain::queued_input_rules::{QueuedInput, permits_queued_edit};
use cma_conversation_domain::retained_queued_input::{
    RetainedEdit, effective_queued_command, queued_command_tag, queued_status_tag,
    validate_retained_edit,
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
    // formal: no decision — Borrow the complete retained edit for cma_conversation_domain::retained_queued_input::validate_retained_edit.
    fn retained(&self) -> RetainedEdit<'_> {
        RetainedEdit {
            schema_version: self.schema_version,
            command_id: &self.command_id,
            command_revision: self.command_revision,
            text: &self.text,
        }
    }

    // formal: no decision — Forward the actual edit and canonical result to cma_conversation_domain::retained_queued_input::validate_retained_edit and map its sole refusal to Corrupt.
    pub fn validate(&self, source: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
        validate_retained_edit(
            self.retained(),
            &source.receipt.envelope.command_id,
            source.revision,
            || queued_input(source),
            |text| AgentInput::text(text).canonical().map(|_| ()).map_err(|_| ()),
        )
        .map_err(|()| CommandLedgerError::Corrupt)
    }
}
// formal: no decision — Return cma_conversation_domain::queued_input_rules::permits_queued_edit on the original stored facts.
pub fn queued_input_editable_actor(record: &AdmittedAgentCommand) -> bool {
    // Input admitted for Guild stays as Guild sent it.
    permits_queued_edit(queued_input(record))
}

/// Read the stored facts that decide cancellation and editing before dispatch.
// formal: no decision — Supply the stored fields and the exact tags from cma_conversation_domain::retained_queued_input::queued_command_tag and cma_conversation_domain::retained_queued_input::queued_status_tag to cma_conversation_domain::queued_input_rules::permits_queued_edit.
pub fn queued_input(record: &AdmittedAgentCommand) -> QueuedInput<'_> {
    let envelope = &record.receipt.envelope;
    QueuedInput {
        command: queued_command_tag(&envelope.command),
        actor: &envelope.actor,
        status: queued_status_tag(record.status),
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
    // formal: no decision — Return the exact cma_conversation_domain::retained_queued_input::effective_queued_command answer and map its sole refusal to Corrupt.
    pub fn effective_command(&self) -> Result<AgentCommand, CommandLedgerError> {
        let envelope = &self.receipt.envelope;
        effective_queued_command(
            envelope.command.clone(),
            self.queued_input
                .as_ref()
                .map(QueuedInputRevision::retained),
            &envelope.command_id,
            self.revision,
            || queued_input(self),
            |text| {
                let input = AgentInput::text(text);
                input.canonical().map(|_| input.content).map_err(|_| ())
            },
        )
        .map_err(|()| CommandLedgerError::Corrupt)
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

#[cfg(test)]
mod retained_edit_tests {
    use super::*;
    use crate::ids::AgentCommandId;
    use crate::sandbox::agent_io::{
        AGENT_IO_SCHEMA_VERSION, AdmissionReceipt, AgentAuthorizationRevision,
        AgentCommandEnvelope, AgentCommandSource, AgentInputOrder, AgentOwner, AgentResponseStatus,
        AgentSourceKind, GUILD_LAUNCH_AUTHORITY_PREFIX,
    };
    use crate::{AgentId, SubjectId};
    use cma_conversation_types::sandbox::task_acceptance::{
        TaskAcceptanceAction, TaskAcceptanceIntent,
    };
    use std::collections::BTreeMap;

    #[test]
    fn retained_edit_uses_exact_receipt_and_only_replaces_message_content() {
        let id = AgentCommandId("original".into());
        let subject = SubjectId::new("owner");
        let order = AgentInputOrder::AfterTurn {
            turn_sequence: Some(7),
        };
        let metadata = BTreeMap::from([("purpose".into(), "review".into())]);
        let task = TaskAcceptanceIntent {
            version: 1,
            action: TaskAcceptanceAction::Retry {
                task_id: AgentCommandId("task".into()),
                after_turn_sequence: 7,
            },
        };
        let command = AgentCommand::Message {
            input: AgentInput {
                task_acceptance: Some(task.clone()),
                ..AgentInput::text("original")
            },
            order,
            metadata: metadata.clone(),
        };
        let mut source = AdmittedAgentCommand {
            queued_input: None,
            receipt: AdmissionReceipt {
                envelope: AgentCommandEnvelope {
                    continuation: None,
                    schema_version: AGENT_IO_SCHEMA_VERSION,
                    command_id: id.clone(),
                    agent_id: AgentId("agent".into()),
                    owner: AgentOwner::Person {
                        subject: subject.clone(),
                    },
                    actor: AgentActor::Human { subject },
                    source: AgentCommandSource {
                        kind: AgentSourceKind::Api,
                        reference: "client".into(),
                    },
                    correlation_id: "correlation".into(),
                    request_fingerprint: "a".repeat(64),
                    authorization: AgentAuthorizationRevision {
                        replay_principal: None,
                        authority_id: "personal-owner".into(),
                        policy_revision: 1,
                        grant_revision: None,
                    },
                    command: command.clone(),
                },
                response_id: None,
                admitted_at: "2027-01-01T00:00:00Z".into(),
                agent_order: 1,
                event_cursor: 1,
            },
            key_sha256: "b".repeat(64),
            queue_deadline: "2027-01-01T00:02:00Z".into(),
            status: AgentResponseStatus::InProgress,
            revision: 6,
            target_turn: Some(8),
            work: CommandWorkState::default(),
        };
        assert_eq!(source.effective_command(), Ok(command));
        let text = " revised é\n";
        let edit = QueuedInputRevision {
            schema_version: 1,
            command_id: id,
            command_revision: 2,
            text: text.into(),
        };
        let receipt = source.receipt.clone();
        source.queued_input = Some(edit.clone());
        assert_eq!(edit.validate(&source), Ok(()));
        assert_eq!(
            source.effective_command(),
            Ok(AgentCommand::Message {
                input: AgentInput {
                    task_acceptance: Some(task),
                    ..AgentInput::text(text)
                },
                order,
                metadata,
            })
        );
        assert_eq!(source.receipt, receipt);
        for invalid in [
            QueuedInputRevision {
                schema_version: 2,
                ..edit.clone()
            },
            QueuedInputRevision {
                command_revision: 1,
                ..edit.clone()
            },
            QueuedInputRevision {
                command_revision: 7,
                ..edit.clone()
            },
            QueuedInputRevision {
                command_id: AgentCommandId("other".into()),
                ..edit.clone()
            },
            QueuedInputRevision {
                text: " \n".into(),
                ..edit.clone()
            },
            QueuedInputRevision {
                text: "x".repeat(crate::sandbox::MAX_AGENT_MESSAGE_BYTES + 1),
                ..edit.clone()
            },
        ] {
            assert_eq!(invalid.validate(&source), Err(CommandLedgerError::Corrupt));
            source.queued_input = Some(invalid);
            assert_eq!(source.effective_command(), Err(CommandLedgerError::Corrupt));
        }
        source.queued_input = Some(edit);
        source.receipt.envelope.authorization.authority_id =
            format!("{GUILD_LAUNCH_AUTHORITY_PREFIX}grant");
        assert_eq!(source.effective_command(), Err(CommandLedgerError::Corrupt));
        source.receipt = receipt;
        source.receipt.envelope.command = AgentCommand::Interrupt;
        assert_eq!(source.effective_command(), Err(CommandLedgerError::Corrupt));
    }
}
