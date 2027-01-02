//! Capture an exact queued control and the active prompt’s output journal.
use cma_core_store::agent_runtime_attachment::rules::owner_current;
use layer2_core::agent_ownership::{OwnershipStore, OwnershipToken};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentOwner, AgentResponseStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus};
use layer3_adapter::{
    hosted::{
        permission_id, valid_call, HostedPermissionLocator, RetainedControlCheck,
        RetainedControlOutput, PERMISSION_LOCATOR_VERSION,
    },
    AdapterError, PermissionLocator,
};
use mongodb::bson::{doc, Bson};
use std::sync::Arc;

use super::{decode, MongoSandboxStore, FIELD};
use crate::sandbox::{
    active_control_handoff, control_command_eligible, initial_control_attachment_matches,
    retained_control_progress, same_recovery_observation, scoped_owner_applies,
    ControlApprovalLocator, ControlHandoffKind,
};

// formal: blocked — Ask the ownership store whether this token is still current. | Ownership store | Decided by cma_core_store::agent_runtime_attachment::rules::owner_current. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
async fn current_owner(
    ownership: &impl OwnershipStore,
    owner: &OwnershipToken,
) -> Result<bool, SandboxStoreError> {
    owner_current(Some(ownership.check(owner).await)).map_err(unavailable)
}

// formal: no decision — Keep the message of an unreadable store in the existing unavailable error.
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Name an unreadable attachment or command in the existing corrupt error.
fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid persisted Agent runtime attachment".into())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedControlHandoff {
    pub(crate) turn: u64,
    pub(crate) output: RetainedControlOutput,
    command: AgentCommandId,
    request_fingerprint: String,
    approval: Option<(String, String)>,
}

impl RetainedControlHandoff {
    // formal: blocked — Astra, durable command identity. Reapply the original command and journal comparison to a fresh owner-scoped snapshot. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    pub(crate) async fn recheck(
        &self,
        store: &MongoSandboxStore,
        owner: &OwnershipToken,
        observed: &Agent,
    ) -> Result<Option<Self>, SandboxStoreError> {
        let Some(current) = store
            .read_control(owner, observed, Some(&self.command))
            .await?
        else {
            return Ok(None);
        };
        let (old_stream, old_cursor, old_digest) = self.output.position();
        let (new_stream, new_cursor, new_digest) = current.output.position();
        Ok(retained_control_progress(
            self.turn,
            current.turn,
            self.request_fingerprint.as_str(),
            current.request_fingerprint.as_str(),
            self.approval
                .as_ref()
                .map(|(id, locator)| (id.as_str(), locator.as_str())),
            current
                .approval
                .as_ref()
                .map(|(id, locator)| (id.as_str(), locator.as_str())),
            (old_stream, old_cursor, old_digest),
            (new_stream, new_cursor, new_digest),
        )
        .then_some(current))
    }

    // formal: blocked — Astra, native readback. Give the Runtime attach the real pending approval and an exact owner-scoped read after Ready. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    pub(crate) fn native_check(
        &self,
        store: &MongoSandboxStore,
        owner: &OwnershipToken,
        observed: &Agent,
    ) -> Arc<RetainedControlCheck> {
        let original = self.clone();
        let store = store.clone();
        let owner = owner.clone();
        let observed = observed.clone();
        Arc::new(RetainedControlCheck::new(
            self.output.clone(),
            self.approval.as_ref().map(|(id, _)| id.clone()),
            move || {
                let original = original.clone();
                let store = store.clone();
                let owner = owner.clone();
                let observed = observed.clone();
                async move {
                    original
                        .recheck(&store, &owner, &observed)
                        .await
                        .map_err(|error| AdapterError::Unavailable(error.to_string()))?
                        .map(|current| current.output)
                        .ok_or_else(|| {
                            AdapterError::OperationIdentityConflict(
                                "queued control or active output changed while reopening input"
                                    .into(),
                            )
                        })
                }
            },
        ))
    }
}

impl MongoSandboxStore {
    // formal: blocked — Astra, MongoDB snapshot. Capture the actual queued control, journal and pending approval for the checked same-prompt handoff. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    pub(crate) async fn read_retained_control_handoff(
        &self,
        owner: &OwnershipToken,
        expected: &Agent,
    ) -> Result<Option<RetainedControlHandoff>, SandboxStoreError> {
        self.read_control(owner, expected, None).await
    }

    // formal: blocked — Astra, MongoDB snapshot. Read the current Agent under the same retained observation and carry the actual queued command and approval. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    async fn read_control(
        &self,
        owner: &OwnershipToken,
        expected: &Agent,
        command_id: Option<&AgentCommandId>,
    ) -> Result<Option<RetainedControlHandoff>, SandboxStoreError> {
        let Some(turn) = expected.conversation.active_turn else {
            return Ok(None);
        };
        let Some(ownership) = &self.agent_ownership else {
            return Ok(None);
        };
        if !scoped_owner_applies(owner.agent_id.as_str(), expected.id.as_str())
            || !current_owner(ownership.as_ref(), owner).await? {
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
        let agent = super::super::agents::read_agent(&row)?;
        if !same_recovery_observation(expected, &agent) {
            return Ok(None);
        }
        let Some(conversation) = agent.conversation.conversation_id.as_deref() else {
            return Ok(None);
        };
        let checkpoint = super::super::agent_conversation_store::checkpoint::read(&row)?;
        if checkpoint
            .as_ref()
            .is_some_and(|checkpoint| !checkpoint.matches(&agent))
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
                if !initial_control_attachment_matches(
                    agent.conversation.runtime_generation, attachment.conversation_generation,
                    conversation, &attachment.conversation_id,
                ) {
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
        let mut commands = doc! {
            "agent_id": expected.id.as_str(),
            "status": "queued",
            "record.target_turn": turn_key,
            "record.receipt.envelope.command.type": {"$in": ["interrupt", "answer_approval"]},
            "queue_deadline": {"$gt": layer2_core::now_rfc3339(), "$not": {"$type": "array"}},
            "record.work.dispatch": null,
        };
        if let Some(command_id) = command_id {
            commands.insert("_id", command_id.as_str());
        }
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
        let owner_subject = match &envelope.owner {
            AgentOwner::Person { subject } => Some(subject.as_str()),
            AgentOwner::Organization { .. } => None,
        };
        if !control_command_eligible(
            agent.id.as_str(),
            envelope.agent_id.as_str(),
            agent.owner.as_str(),
            owner_subject,
            command.status == AgentResponseStatus::Queued,
            command.work.dispatch.is_some(),
            command.queue_expired(&layer2_core::now_rfc3339()),
        ) {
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
                        true,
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
            serde_json::from_str::<HostedPermissionLocator>(locator).ok()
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
                        Some(ControlApprovalLocator {
                            approval_id: pending.as_str(),
                            session: decoded.session.as_str(),
                            digest: digest.as_str(),
                            version: decoded.version,
                            expected_version: PERMISSION_LOCATOR_VERSION,
                            call_valid: valid_call(&decoded.call),
                        })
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
            agent.status == AgentStatus::WaitingApproval,
            control,
        ) || !current_owner(ownership.as_ref(), owner).await?
        {
            return Ok(None);
        }
        Ok(Some(RetainedControlHandoff {
            turn,
            output,
            command: envelope.command_id.clone(),
            request_fingerprint: envelope.request_fingerprint.clone(),
            approval,
        }))
    }
}
