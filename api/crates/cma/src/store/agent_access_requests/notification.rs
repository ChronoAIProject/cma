//! Persist notification intent before dispatch and fence definitely unwritten retries.
use super::*;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    command_key_digest, AdmittedAgentCommand, AgentCommand, AgentInput, AgentOwner,
    AgentResponseStatus, CommandFailureCode,
};
use layer2_core::sandbox::{
    store::AgentProvenanceSnapshot, Agent, AgentOperationDelivery, AgentStatus, Sandbox,
    SandboxStatus,
};

const MAX_NOTIFICATION_ATTEMPT: u32 = 64;
const MAX_NOTIFICATION_PRE_WRITE_RETRIES: usize = 2;

impl AgentAccessRecord {
    pub(crate) fn notification_text(&self) -> Result<String, AgentAccessError> {
        let services = self
            .approved_services()?
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!("The owner approved service access request {}. The updated agent key has been delivered to this Sandbox with access to: {}. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.", self.id, services))
    }

    pub(crate) fn notification_key(&self) -> String {
        match self
            .progress
            .notification_intent
            .as_ref()
            .map(|intent| intent.attempt)
        {
            Some(attempt) if attempt > 0 => format!("agent-access:{}:ready:{attempt}", self.id),
            _ => format!("agent-access:{}:ready", self.id),
        }
    }

    pub(crate) fn notification_command(&self) -> Result<AgentCommand, AgentAccessError> {
        let text = self.notification_text()?;
        Ok(
            if self
                .progress
                .notification_intent
                .as_ref()
                .is_some_and(|intent| intent.target_turn.is_some())
            {
                AgentCommand::Steer {
                    input: AgentInput::text(text),
                }
            } else {
                AgentCommand::message(text)
            },
        )
    }
}

impl MongoSandboxStore {
    pub(crate) async fn prepare_access_notification(
        &self,
        lease: &AgentAccessLease,
    ) -> Result<AgentAccessRecord, AgentAccessError> {
        let at = layer2_core::now_rfc3339();
        transaction!(self, session, {
            prepare(self, lease, &at, None, session).await
        })
    }

    pub(crate) async fn settle_access_notification(
        &self,
        lease: &AgentAccessLease,
        observed: &AgentAccessRecord,
        command: &AgentCommandId,
    ) -> Result<AgentAccessRecord, AgentAccessError> {
        let at = layer2_core::now_rfc3339();
        transaction!(self, session, {
            prepare(self, lease, &at, Some((observed, command)), session).await
        })
    }
}

async fn prepare(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    at: &str,
    terminal: Option<(&AgentAccessRecord, &AgentCommandId)>,
    session: &mut ClientSession,
) -> TxResult<AgentAccessRecord> {
    let mut record = super::worker::leased(store, lease, session).await?;
    if record.phase != AgentAccessPhase::Notifying {
        return Err(AgentAccessError::Conflict.into());
    }
    if terminal.is_some_and(|(observed, command_id)| {
        record.revision != observed.revision
            || record.progress.notification_intent != observed.progress.notification_intent
            || record.progress.notification_command_id.as_ref() != Some(command_id)
            || observed.progress.notification_command_id.as_ref() != Some(command_id)
    }) {
        return Ok(record);
    }
    let snapshot = validate_lineage_transaction(store, &record.requester, session, false).await?;
    let sandbox = &snapshot.resource.lineage.sandbox;
    let previous = record.progress.clone();
    if previous.hot_update.is_none() {
        // Revive notifications keep the original Message key and never select
        // another turn after an ambiguous admission.
        if let Some(command) = admitted(store, &record, session).await? {
            retain_admitted(&mut record, command, terminal.is_some());
        } else if previous.notification_command_id.is_some() {
            return Err(AgentAccessError::Unavailable.into());
        } else if !captured_fence_matches(store, &record, sandbox, session).await? {
            let code = if previous.sandbox_operation_fence.is_some() {
                "agent_notification_runtime_changed"
            } else {
                "agent_notification_authority_unproved"
            };
            fail_unadmitted(&mut record, code);
        } else if !delivered_incarnation_matches(store, &record, &snapshot, session).await? {
            fail_unadmitted(&mut record, "agent_notification_runtime_changed");
        }
    } else if let Some(intent) = previous.notification_intent.as_ref() {
        if let Some(command) = admitted(store, &record, session).await? {
            if retryable_turn_change(&command)
                || (proved_runtime_pre_write_failure(&command)
                    && intent.attempt < MAX_NOTIFICATION_ATTEMPT
                    && pre_write_budget_available(store, &record, intent, session).await?)
            {
                select_unadmitted(
                    store,
                    &mut record,
                    &snapshot,
                    Some(intent),
                    Some(command.receipt.envelope.command_id),
                    session,
                )
                .await?;
            } else {
                // A lost admission reply is pinned even when its turn ended.
                // Unknown delivery never changes kind, target or key.
                retain_admitted(&mut record, command, terminal.is_some());
            }
        } else {
            if previous.notification_command_id.is_some() {
                return Err(AgentAccessError::Unavailable.into());
            }
            select_unadmitted(store, &mut record, &snapshot, Some(intent), None, session).await?;
        }
    } else {
        // Historical grants can have used the original Message key before
        // intent was persisted. Recover that receipt before checking custody.
        if let Some(command) = admitted(store, &record, session).await? {
            retain_admitted(&mut record, command, terminal.is_some());
        } else if previous.notification_command_id.is_some() {
            return Err(AgentAccessError::Invalid.into());
        } else {
            select_unadmitted(store, &mut record, &snapshot, None, None, session).await?;
        }
    }
    if record.phase == AgentAccessPhase::Notifying && record.progress == previous {
        return Ok(record);
    }
    // The command admission transaction writes this same Agent document. An
    // old observation cannot commit between the absent-command read and this
    // persisted replacement; a later old admission also fails its revision.
    // Terminal drift is committed with this proof too, so an obsolete callback
    // cannot retain the Sandbox's scope-update lock indefinitely.
    fence(store, &snapshot, session).await?;
    let revision = record.revision;
    record.revision += 1;
    record.updated_at = at.to_owned();
    replace_leased(store, lease, revision, &record, session).await?;
    Ok(record)
}

fn retain_admitted(record: &mut AgentAccessRecord, command: AdmittedAgentCommand, settling: bool) {
    if settling
        && command.status.is_terminal()
        && !matches!(
            command_delivery(&command),
            Some(
                AgentOperationDelivery::WriteConfirmed | AgentOperationDelivery::ExecutionObserved
            )
        )
    {
        record.phase = AgentAccessPhase::Failed;
        record.error = Some("agent_notification_not_delivered".into());
        record.lease = None;
    }
    record.progress.notification_command_id = Some(command.receipt.envelope.command_id);
}

async fn select_unadmitted(
    store: &MongoSandboxStore,
    record: &mut AgentAccessRecord,
    snapshot: &AgentProvenanceSnapshot,
    previous: Option<&AgentAccessNotificationIntent>,
    failed_command: Option<layer2_core::ids::AgentCommandId>,
    session: &mut ClientSession,
) -> TxResult<()> {
    let lineage = &snapshot.resource.lineage;
    let sandbox = &lineage.sandbox;
    let agent = lineage.agent.as_ref().ok_or(AgentAccessError::NotFound)?;
    let hot = record
        .progress
        .hot_update
        .as_ref()
        .ok_or(AgentAccessError::Invalid)?;
    if !captured_fence_matches(store, record, sandbox, session).await?
        || (sandbox.status == SandboxStatus::Active
            && !delivered_incarnation_matches(store, record, snapshot, session).await?)
        || sandbox.lifecycle.next_authority != hot.lifecycle_next_authority
        || sandbox
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime != &hot.runtime)
        || matches!(
            sandbox.status,
            SandboxStatus::Pausing | SandboxStatus::Paused | SandboxStatus::Retiring
        )
    {
        // The command lookup precedes this check. Only an absent command or a
        // proved pre-write failure can reach it; uncertain delivery stays
        // pinned to its existing receipt even after the runtime changes.
        fail_unadmitted(record, "agent_notification_runtime_changed");
        record.progress.notification_command_id = failed_command;
        return Ok(());
    }
    if sandbox.status != SandboxStatus::Active
        || sandbox.runtime.is_none()
        || !sandbox.credential.delivered
        || sandbox.needs_service_access_credential()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
    {
        // Credential delivery and revocation can settle on the same runtime.
        return Err(AgentAccessError::Conflict.into());
    }
    let mut next = choose(agent, previous, failed_command.is_some())?;
    if let Some(command) = failed_command {
        next.previous_commands.push(command);
    }
    record.progress.notification_intent = Some(next);
    record.progress.notification_command_id = None;
    Ok(())
}

async fn delivered_incarnation_matches(
    store: &MongoSandboxStore,
    record: &AgentAccessRecord,
    snapshot: &AgentProvenanceSnapshot,
    session: &mut ClientSession,
) -> TxResult<bool> {
    let Some(expected) = record.progress.delivered_conversation_generation() else {
        return Ok(false);
    };
    Ok(
        snapshot.resource.lineage.sandbox.runtime == record.progress.delivered_runtime
            && super::lineage::read_current_conversation_generation(store, snapshot, session)
                .await?
                == Some(expected),
    )
}

async fn captured_fence_matches(
    store: &MongoSandboxStore,
    record: &AgentAccessRecord,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> TxResult<bool> {
    let Some(expected) = record.progress.sandbox_operation_fence else {
        return Ok(false);
    };
    Ok(super::grant::read_sandbox_operation_fence(store, &sandbox.id, session).await? == expected)
}

fn fail_unadmitted(record: &mut AgentAccessRecord, code: &str) {
    record.phase = AgentAccessPhase::Failed;
    record.error = Some(code.into());
    record.lease = None;
}

fn choose(
    agent: &Agent,
    previous: Option<&AgentAccessNotificationIntent>,
    retry_failed: bool,
) -> Result<AgentAccessNotificationIntent, AgentAccessError> {
    let target_turn = match (agent.status, agent.conversation.active_turn) {
        (AgentStatus::Ready, None) => None,
        (AgentStatus::Working, Some(turn))
            if agent
                .capabilities
                .supports(layer2_core::RuntimeCapability::Steer) =>
        {
            Some(turn)
        }
        _ => return Err(AgentAccessError::Conflict),
    };
    if previous.is_some_and(|old| {
        agent.revision < old.agent_revision
            || (!retry_failed
                && agent.revision == old.agent_revision
                && target_turn != old.target_turn)
    }) {
        return Err(AgentAccessError::Conflict);
    }
    let attempt = previous.map_or(0, |old| {
        old.attempt + u32::from(retry_failed || old.target_turn != target_turn)
    });
    if attempt > MAX_NOTIFICATION_ATTEMPT {
        return Err(AgentAccessError::Invalid);
    }
    Ok(AgentAccessNotificationIntent {
        attempt,
        agent_revision: agent.revision,
        target_turn,
        previous_commands: previous.map_or_else(Vec::new, |old| old.previous_commands.clone()),
    })
}

async fn admitted(
    store: &MongoSandboxStore,
    record: &AgentAccessRecord,
    session: &mut ClientSession,
) -> TxResult<Option<AdmittedAgentCommand>> {
    let Some(AgentAccessDecision::Approved { authorization, .. }) = &record.decision else {
        return Err(AgentAccessError::Invalid.into());
    };
    // Service consent has a stronger namespace than ordinary command custody.
    // The callback uses the same exact token through normal command admission.
    let mut command_authorization = authorization.clone();
    if let Some(api) = command_authorization
        .authority_id
        .strip_prefix("owner-api:")
    {
        command_authorization.authority_id = format!("api:{api}");
    }
    let expected = record.notification_command()?;
    let scope =
        command_authorization.idempotency_scope(&record.requester.agent_id, expected.kind());
    let key =
        command_key_digest(&record.notification_key()).map_err(|_| AgentAccessError::Invalid)?;
    let Some(value) = store
        .agent_commands
        .find_one(doc! {"scope": &scope,"key_sha256": &key})
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let command = crate::store::agent_commands::read_command(&value)
        .map_err(|_| AgentAccessError::Unavailable)?;
    let envelope = &command.receipt.envelope;
    if envelope.agent_id != record.requester.agent_id
        || command.scope() != scope
        || command.key_sha256 != key
        || envelope.command != expected
        || record
            .progress
            .notification_command_id
            .as_ref()
            .is_some_and(|id| id != &envelope.command_id)
        || record
            .progress
            .notification_intent
            .as_ref()
            .is_some_and(|intent| {
                intent.target_turn.is_some() && command.target_turn != intent.target_turn
            })
    {
        return Err(AgentAccessError::Unavailable.into());
    }
    Ok(Some(command))
}

fn command_delivery(command: &AdmittedAgentCommand) -> Option<AgentOperationDelivery> {
    command
        .work
        .observation
        .as_ref()
        .map(|value| value.delivery)
        .or_else(|| command.work.dispatch.as_ref().map(|value| value.delivery))
}

fn retryable_turn_change(command: &AdmittedAgentCommand) -> bool {
    command.status.is_terminal()
        && command.work.lease.is_none()
        && command
            .work
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == CommandFailureCode::TargetTurnChanged)
        && matches!(
            command_delivery(command),
            None | Some(AgentOperationDelivery::PreWriteFailed)
        )
}

fn proved_runtime_pre_write_failure(command: &AdmittedAgentCommand) -> bool {
    command.status == AgentResponseStatus::Failed
        && command.work.lease.is_none()
        && command
            .work
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == CommandFailureCode::RuntimeUnavailable)
        && command.work.dispatch.as_ref().is_some_and(|dispatch| {
            let fence = match &command.receipt.envelope.command {
                AgentCommand::Message { .. }
                    if dispatch.operation_sequence.checked_add(1)
                        == Some(dispatch.turn_sequence) =>
                {
                    dispatch.turn_sequence
                }
                AgentCommand::Steer { .. }
                    if command.target_turn == Some(dispatch.turn_sequence)
                        && dispatch.turn_sequence < dispatch.operation_sequence =>
                {
                    dispatch.operation_sequence
                }
                _ => return false,
            };
            matches!(
                dispatch.delivery,
                AgentOperationDelivery::DispatchFenced
                    | AgentOperationDelivery::RecoveryRequired
                    | AgentOperationDelivery::PreWriteFailed
            ) && command
                .work
                .observation
                .as_ref()
                .is_some_and(|observation| {
                    observation.delivery == AgentOperationDelivery::PreWriteFailed
                        && observation.event_cursor > fence
                })
        })
}

async fn pre_write_budget_available(
    store: &MongoSandboxStore,
    record: &AgentAccessRecord,
    intent: &AgentAccessNotificationIntent,
    session: &mut ClientSession,
) -> TxResult<bool> {
    if intent.previous_commands.is_empty() {
        return Ok(true);
    }
    // Reuse the persisted history so turn changes leave the pre-write budget
    // intact across worker takeover and mixed-version readers.
    let ids: Vec<_> = intent
        .previous_commands
        .iter()
        .map(AgentCommandId::as_str)
        .collect();
    let mut cursor = store
        .agent_commands
        .find(doc! {"_id":{"$in":ids},"agent_id":record.requester.agent_id.as_str()})
        .session(&mut *session)
        .await?;
    let owner = AgentOwner::Person {
        subject: record.requester.owner.clone(),
    };
    let mut observed = 0;
    let mut pre_write = 0;
    while cursor.advance(&mut *session).await? {
        let predecessor =
            crate::store::agent_commands::read_command(&cursor.deserialize_current()?)
                .map_err(|_| AgentAccessError::Unavailable)?;
        if predecessor.receipt.envelope.owner != owner {
            return Err(AgentAccessError::Unavailable.into());
        }
        observed += 1;
        if proved_runtime_pre_write_failure(&predecessor) {
            pre_write += 1;
        } else if !retryable_turn_change(&predecessor) {
            return Ok(false);
        }
    }
    Ok(
        observed == intent.previous_commands.len()
            && pre_write < MAX_NOTIFICATION_PRE_WRITE_RETRIES,
    )
}

#[cfg(test)]
#[path = "notification_tests.rs"]
mod tests;
