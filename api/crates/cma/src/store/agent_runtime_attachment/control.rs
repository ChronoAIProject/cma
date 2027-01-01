//! Capture an exact queued control and the active prompt’s output journal.
use cma_runtime_wire::hosted::acp_inbound::{
    permission_id, valid_call, HostedPermissionLocator, PERMISSION_LOCATOR_VERSION,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentOwner, AgentResponseStatus};
use layer2_core::sandbox::AgentLogKind;
use layer3_adapter::{hosted::RetainedControlOutput, PermissionLocator};

use super::*;
use crate::sandbox::{active_control_handoff, ControlHandoffKind};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RetainedControlHandoff {
    pub(crate) turn: u64,
    pub(crate) output: RetainedControlOutput,
    command: AgentCommandId,
    revision: u64,
    approval: Option<(String, String)>,
}

impl MongoSandboxStore {
    // formal: blocked — Astra, MongoDB snapshot. Capture the actual queued control, journal and pending approval for the checked same-prompt handoff. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    pub(crate) async fn read_retained_control_handoff(
        &self,
        owner: &OwnershipToken,
        expected: &Agent,
    ) -> Result<Option<RetainedControlHandoff>, SandboxStoreError> {
        let Some(turn) = expected.conversation.active_turn else {
            return Ok(None);
        };
        let Some(ownership) = &self.agent_ownership else {
            return Ok(None);
        };
        if owner.agent_id != expected.id || !current_owner(ownership.as_ref(), owner).await? {
            return Ok(None);
        }
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(row) = self
            .agents
            .find_one(doc! {"_id": expected.id.as_str()})
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        if super::super::agents::read_agent(&row)? != *expected {
            return Ok(None);
        }
        let Some(conversation) = expected.conversation.conversation_id.as_deref() else {
            return Ok(None);
        };
        let checkpoint = super::super::agent_conversation_store::checkpoint::read(&row)?;
        if checkpoint
            .as_ref()
            .is_some_and(|checkpoint| !checkpoint.matches(expected))
        {
            return Ok(None);
        }
        let output = match checkpoint.and_then(|checkpoint| checkpoint.output) {
            Some(output) => RetainedControlOutput::Committed(output),
            None => {
                let Some(attachment) = row.get(FIELD).and_then(Bson::as_document) else {
                    return Ok(None);
                };
                let attachment = decode(attachment)?;
                if expected.conversation.runtime_generation
                    != Some(attachment.conversation_generation)
                    || attachment.conversation_id != conversation
                {
                    return Ok(None);
                }
                RetainedControlOutput::Uncommitted {
                    stream_id: attachment.stream_id.map(|stream| stream.to_string()),
                }
            }
        };
        let (journal_conversation, cursor) = match &output {
            RetainedControlOutput::Committed(output) => {
                (output.native_conversation_id.as_str(), output.cursor)
            }
            RetainedControlOutput::Uncommitted { .. } => (conversation, 0),
        };
        let turn_key = i64::try_from(turn).map_err(|_| invalid())?;
        let commands = doc! {
            "agent_id": expected.id.as_str(),
            "status": "queued",
            "record.target_turn": turn_key,
            "record.receipt.envelope.command.type": {"$in": ["interrupt", "answer_approval"]},
            "queue_deadline": {"$gt": layer2_core::now_rfc3339(), "$not": {"$type": "array"}},
            "record.work.dispatch": null,
        };
        let Some(row) = self
            .agent_commands
            .find_one(commands)
            .sort(doc! {"agent_order": 1})
            .max_time(crate::worker_supervision::DISCOVERY_DEADLINE)
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let command = super::super::agent_commands::records::read(&row).map_err(|_| invalid())?;
        let envelope = &command.receipt.envelope;
        if envelope.agent_id != expected.id
            || envelope.owner
                != (AgentOwner::Person {
                    subject: expected.owner.clone(),
                })
            || command.status != AgentResponseStatus::Queued
            || command.work.dispatch.is_some()
            || command.queue_expired(&layer2_core::now_rfc3339())
        {
            return Ok(None);
        }
        let approval = match &envelope.command {
            AgentCommand::Interrupt => None,
            AgentCommand::AnswerApproval { approval_id, .. } => {
                let approvals =
                    super::super::agent_conversation_store::reads::pending_approvals_snapshot(
                        self,
                        &expected.id,
                        &mut session,
                    )
                    .await?;
                approvals.into_iter().find_map(|entry| match entry.kind {
                    AgentLogKind::ApprovalRequested {
                        approval_id: pending,
                        runtime_locator: Some(locator),
                        ..
                    } if pending == *approval_id => Some((pending, locator)),
                    _ => None,
                })
            }
            _ => return Ok(None),
        };
        let decoded = approval.as_ref().and_then(|(_, locator)| {
            serde_json::from_str::<HostedPermissionLocator>(locator)
                .ok()
                .filter(|decoded| {
                    decoded.version == PERMISSION_LOCATOR_VERSION && valid_call(&decoded.call)
                })
        });
        let digest = approval
            .as_ref()
            .map(|(_, locator)| permission_id(&PermissionLocator::new(locator.as_str())));
        let control = match &envelope.command {
            AgentCommand::Interrupt => ControlHandoffKind::Interrupt,
            AgentCommand::AnswerApproval { approval_id, .. } => ControlHandoffKind::Answer {
                approval_id,
                pending: match (&approval, &decoded, &digest) {
                    (Some((pending, _)), Some(decoded), Some(digest)) => {
                        Some((pending.as_str(), decoded.session.as_str(), digest.as_str()))
                    }
                    _ => None,
                },
            },
            _ => return Ok(None),
        };
        if !active_control_handoff(
            turn,
            command.target_turn,
            conversation,
            journal_conversation,
            cursor,
            expected.status == AgentStatus::WaitingApproval,
            control,
        ) || !current_owner(ownership.as_ref(), owner).await?
        {
            return Ok(None);
        }
        Ok(Some(RetainedControlHandoff {
            turn,
            output,
            command: envelope.command_id.clone(),
            revision: command.revision,
            approval,
        }))
    }
}
