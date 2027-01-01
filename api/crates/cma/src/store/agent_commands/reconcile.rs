use cma_core_store::agent_commands::ended_interrupt::{self, Collections, EndedInterruptEffects};
use cma_core_store::agent_commands::reconcile_telemetry::Outcome;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandAuthorizationAudit, CommandEvidence,
    CommandLane, CommandLedgerError, TargetedControlBinding,
};
use layer2_core::sandbox::store::{AgentConversationMutation, SandboxStoreError};
use layer2_core::sandbox::AgentOperationDelivery;
use mongodb::bson::doc;
use mongodb::ClientSession;

use super::super::agent_conversation_store::ConversationReceipt;
use super::super::agent_log_integrity::TransactionLogError;
use super::super::agent_log_segments::command_evidence::{self, ReadError};
use super::super::agents::read_agent;
use super::super::sandbox_mongo::MongoSandboxStore;
use super::reconcile_park::{self, Reason};
use super::targeted_control;
use super::{lane_records, records, worker_apply, ApplyError};

#[path = "reconcile_legacy.rs"]
mod legacy;

#[cfg(test)]
pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    id: &AgentCommandId,
    session: &mut ClientSession,
) -> Result<AdmittedAgentCommand, ApplyError> {
    apply_observed(store, id, session)
        .await
        .map(|(command, _)| command)
}

/// Fold the existing command ledger against the terminal event just published in this transaction.
pub(in crate::store) async fn settle_interrupted_first_message(
    store: &MongoSandboxStore,
    current: &layer2_core::sandbox::Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry],
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use layer2_core::sandbox::{AgentLogKind, FirstMessageDelivery};
    if !logs.iter().any(|entry| {
        matches!(
            entry.kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                ..
            }
        )
    }) {
        return Ok(());
    }
    settle_bound_interruption(store, current, &[], session).await
}

pub(super) async fn settle_bound_interruption(
    store: &MongoSandboxStore,
    current: &layer2_core::sandbox::Agent,
    pending: &[AdmittedAgentCommand],
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
    let Some(first) = current
        .conversation
        .first_message
        .as_ref()
        .filter(|first| !first.is_terminal())
    else {
        return Ok(());
    };
    let Some(binding) = first.common_binding.as_ref() else {
        return Ok(());
    };
    let id = &binding.receipt().envelope.command_id;
    if let Some(command) = pending
        .iter()
        .find(|c| &c.receipt.envelope.command_id == id)
    {
        binding.require_command(command)?;
        if command.work.dispatch.as_ref().map(|d| d.turn_sequence) != first.turn_sequence {
            return Err(CommandLedgerError::Conflict.into());
        }
        return Ok(());
    }
    let (command, outcome) = Box::pin(apply_observed(store, id, session)).await?;
    binding.require_command(&command)?;
    let cancelled =
        command.status == AgentResponseStatus::Cancelled && command.work.failure.is_none();
    let runtime_lost = command.status == AgentResponseStatus::Failed
        && command
            .work
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == CommandFailureCode::RuntimeLost);
    if !(cancelled || runtime_lost)
        || command
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.turn_sequence)
            != first.turn_sequence
    {
        return Err(CommandLedgerError::Conflict.into());
    }
    if !matches!(outcome, Outcome::Settled) {
        // apply_observed leaves an already terminal command unchanged. Re-read
        // its source in this transaction to reject a contradictory receipt.
        let row = store
            .agents
            .find_one(doc! {"_id": current.id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        let agent = read_agent(&row).map_err(domain_error)?;
        let (evidence, _) = load_evidence(store, &agent, &row, &command, None, session)
            .await
            .map_err(|error| match error {
                EvidenceError::Apply(error) => error,
                _ => CommandLedgerError::Conflict.into(),
            })?;
        if !evidence.matches_terminal_observation(&command, &agent)? {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    Ok(())
}

pub(super) async fn apply_observed(
    store: &MongoSandboxStore,
    id: &AgentCommandId,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, Outcome), ApplyError> {
    let document = store
        .agent_commands
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    let command = records::read(&document)?;
    reconcile_record(store, document, command, None, session).await
}

async fn reconcile_record(
    store: &MongoSandboxStore,
    document: mongodb::bson::Document,
    mut command: AdmittedAgentCommand,
    publication: Option<&ConversationReceipt>,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, Outcome), ApplyError> {
    let cancel =
        targeted_control::checked_cancel(store, &document, &command, Some(&mut *session)).await?;
    let recheck_target_loss = reconcile_park::stop_response_recheck(&document);
    if command.work.dispatch.is_none()
        || command.status.is_terminal()
        || (reconcile_park::blocked(&document)
            && !reconcile_park::unchecked_predecessor_park(&document))
    {
        return Ok((command, Outcome::Unchanged));
    }
    let agent_id = &command.receipt.envelope.agent_id;
    let Some(agent_row) = store
        .agents
        .find_one(doc! { "_id": agent_id.as_str() })
        .session(&mut *session)
        .await?
    else {
        let block =
            reconcile_park::block(store, &document, Reason::MissingAgent, None, None, session)
                .await?;
        return Ok((command, Outcome::Blocked(block)));
    };
    if super::super::agent_log_segments::require_agent_version(&agent_row).is_err() {
        let block = reconcile_park::block(
            store,
            &document,
            Reason::UnsupportedAgent,
            Some(&agent_row),
            None,
            session,
        )
        .await?;
        return Ok((command, Outcome::Blocked(block)));
    }
    let agent = match read_agent(&agent_row).map_err(domain_error) {
        Ok(agent) => agent,
        Err(error)
            if error == CommandLedgerError::Corrupt
                || (cancel.is_some() && error == CommandLedgerError::Conflict) =>
        {
            let block = reconcile_park::block(
                store,
                &document,
                Reason::AgentRead,
                Some(&agent_row),
                None,
                session,
            )
            .await?;
            return Ok((command, Outcome::Blocked(block)));
        }
        Err(error) => return Err(error.into()),
    };
    let Some(lane_row) = store
        .agent_command_orders
        .find_one(doc! { "_id": agent_id.as_str() })
        .session(&mut *session)
        .await?
    else {
        let block = reconcile_park::block(
            store,
            &document,
            Reason::MissingLane,
            Some(&agent_row),
            None,
            session,
        )
        .await?;
        return Ok((command, Outcome::Blocked(block)));
    };
    if super::super::sandbox_mongo::require_version(&lane_row).is_err() {
        let block = reconcile_park::block(
            store,
            &document,
            Reason::UnsupportedLane,
            Some(&agent_row),
            None,
            session,
        )
        .await?;
        return Ok((command, Outcome::Blocked(block)));
    }
    let mut lane = match lane_records::read(&lane_row, agent_id.as_str()) {
        Ok(lane) => lane,
        Err(CommandLedgerError::Corrupt) => {
            let block = reconcile_park::block(
                store,
                &document,
                if lane_records::invalid_counters(&lane_row) {
                    Reason::InvalidLane
                } else {
                    Reason::LaneRead
                },
                Some(&agent_row),
                Some(&lane_row),
                session,
            )
            .await?;
            return Ok((command, Outcome::Blocked(block)));
        }
        Err(error) => return Err(error.into()),
    };
    let evidence = load_evidence(store, &agent, &agent_row, &command, publication, session).await;
    let (evidence, legacy) = match evidence {
        Ok(evidence) => evidence,
        Err(EvidenceError::LegacyContradiction(sequence)) => {
            store
                .core()
                .fence_legacy_reconciliation_evidence_in_session(&agent.id, sequence, session)
                .await?;
            let block = reconcile_park::block(
                store,
                &document,
                Reason::InvalidEvidence,
                Some(&agent_row),
                None,
                session,
            )
            .await?;
            return Ok((command, Outcome::Blocked(block)));
        }
        Err(EvidenceError::Block(reason)) => {
            let block =
                reconcile_park::block(store, &document, reason, Some(&agent_row), None, session)
                    .await?;
            return Ok((command, Outcome::Blocked(block)));
        }
        Err(EvidenceError::Apply(error)) => return Err(error),
    };
    if cancel.is_some() {
        if let Some(cutoff) = evidence.verified_missed_interrupt(&command, &agent) {
            if let Some(settled) =
                targeted_control::recover_missed_interrupt(store, &agent, cutoff, &command, session)
                    .await?
            {
                return Ok((settled, Outcome::Settled));
            }
        }
    }
    let source_deferred = evidence.has_source_deferred();
    let retry_proof = if source_deferred {
        // The ledger fold can run anywhere. Only this branch writes the Agent,
        // so tell the scheduler when the durable evidence needs an owner.
        if store.agent_ownership.is_some()
            && layer2_core::agent_ownership::execution_owner().is_none()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        match store
            .bindings
            .continuation_retry_proof(&command.receipt.envelope, session)
            .await
            .map_err(crate::store::bindings::command_fence_error)
        {
            Ok(proof) => proof,
            Err(ApplyError::Domain(CommandLedgerError::Corrupt)) => {
                let block = reconcile_park::block(
                    store,
                    &document,
                    Reason::ContinuationRead,
                    Some(&agent_row),
                    None,
                    session,
                )
                .await?;
                return Ok((command, Outcome::Blocked(block)));
            }
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let revision = command.revision;
    let original_lane = lane.clone();
    let applied = if cancel.is_some() {
        evidence.apply_pending_interrupt(&mut command, &mut lane, &agent)
    } else {
        evidence.apply_with_continuation_retry(
            &mut command,
            &mut lane,
            &agent,
            retry_proof.is_some(),
        )
    };
    let written = match applied {
        Err(CommandLedgerError::Corrupt) => {
            let reason = if source_deferred {
                Reason::ContinuationFold
            } else if legacy && recheck_target_loss.is_none() {
                Reason::EvidenceRead
            } else {
                Reason::InvalidFold
            };
            let block = reconcile_park::block(
                store,
                &document,
                reason,
                Some(&agent_row),
                Some(&lane_row),
                session,
            )
            .await?;
            return Ok((records::read(&document)?, Outcome::Blocked(block)));
        }
        result => result?,
    };
    let definitive_failure = command.status == AgentResponseStatus::Failed
        && command
            .work
            .observation
            .as_ref()
            .is_some_and(|observation| {
                matches!(
                    observation.delivery,
                    AgentOperationDelivery::PreWriteFailed | AgentOperationDelivery::RuntimeLost
                )
            });
    if let Some(original) = recheck_target_loss.filter(|_| !definitive_failure) {
        let outcome = if reconcile_park::unchecked_predecessor_park(&document) {
            store
                .core()
                .confirm_stop_response_checked(&document, session)
                .await?;
            Outcome::Unchanged
        } else {
            Outcome::Blocked(
                reconcile_park::block(store, &document, original, None, None, session).await?,
            )
        };
        return Ok((records::read(&document)?, outcome));
    }
    if cancel.is_some() && !definitive_failure {
        let parked = targeted_control::park_lost_cancel(
            store,
            &document,
            &command,
            &agent,
            cancel.as_ref(),
            session,
        )
        .await?;
        if let Some(block) = parked {
            return Ok((records::read(&document)?, Outcome::Blocked(block)));
        }
    }
    if source_deferred {
        if !worker_apply::write_parent_fence(store, &agent, session).await? {
            return Err(CommandLedgerError::Conflict.into());
        }
        store
            .fence_agent_effect_transaction(&agent.id, session)
            .await
            .map_err(|error| match error {
                crate::store::agent_ownership::FenceError::Driver(error) => {
                    ApplyError::Driver(error)
                }
                crate::store::agent_ownership::FenceError::Domain(error) => {
                    ApplyError::Domain(domain_error(error))
                }
            })?;
        store
            .bindings
            .conversation_authority(retry_proof.as_ref(), session)
            .await
            .map_err(crate::store::bindings::command_fence_error)?;
        let fenced = store.agents.update_one(
            doc! {"_id":agent.id.as_str(),"revision":i64::try_from(agent.revision).map_err(|_|CommandLedgerError::Corrupt)?},
            doc! {"$inc":{"agent_command_admission_fence":1_i64}},
        ).session(&mut *session).await?;
        if fenced.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    if written {
        if !source_deferred && !worker_apply::fence_parent(store, Some(&agent), session).await? {
            return Err(CommandLedgerError::Conflict.into());
        }
        // Cursor progress often leaves an already released lane unchanged.
        // The parent fence and command revision still guard the same transaction.
        if lane == original_lane {
            worker_apply::write_command(store, &command, revision, session).await?;
        } else {
            worker_apply::write(store, &command, revision, &lane, session).await?;
        }
    }
    let outcome = if !written {
        Outcome::Unchanged
    } else if command.status.is_terminal() {
        Outcome::Settled
    } else {
        Outcome::Advanced
    };
    Ok((command, outcome))
}

enum EvidenceError {
    Apply(ApplyError),
    Block(Reason),
    LegacyContradiction(u64),
}

async fn load_evidence(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    row: &mongodb::bson::Document,
    command: &AdmittedAgentCommand,
    publication: Option<&ConversationReceipt>,
    session: &mut ClientSession,
) -> Result<(CommandEvidence, bool), EvidenceError> {
    match command_evidence::read_transaction(store.logs(), agent, row, command, session).await {
        Ok(Some(evidence)) => Ok((evidence, false)),
        // The segmented reader returns None exclusively for legacy roots.
        Ok(None) => legacy::read(store, agent, row, command, publication, session)
            .await
            .map(|evidence| (evidence, true)),
        Err(ReadError::Read(error)) => Err(evidence_error(error)),
        Err(ReadError::Missing) => Err(EvidenceError::Block(Reason::MissingEvidence)),
        Err(ReadError::Contradiction) => Err(EvidenceError::Block(Reason::InvalidEvidence)),
    }
}

impl From<CommandLedgerError> for EvidenceError {
    fn from(error: CommandLedgerError) -> Self {
        if error == CommandLedgerError::Corrupt {
            Self::Block(Reason::EvidenceRead)
        } else {
            Self::Apply(error.into())
        }
    }
}

impl From<mongodb::error::Error> for EvidenceError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Apply(error.into())
    }
}

fn evidence_error(error: TransactionLogError) -> EvidenceError {
    match error {
        TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded) => {
            EvidenceError::Block(Reason::EvidenceCapacity)
        }
        TransactionLogError::Domain(SandboxStoreError::NotFound) => {
            EvidenceError::Block(Reason::MissingEvidence)
        }
        TransactionLogError::Domain(error) => domain_error(error).into(),
        TransactionLogError::Driver(error) => error.into(),
    }
}

pub(super) fn domain_error(error: SandboxStoreError) -> CommandLedgerError {
    match error {
        SandboxStoreError::Conflict
        | SandboxStoreError::SequenceConflict
        | SandboxStoreError::CaptureAdvanced => CommandLedgerError::Conflict,
        SandboxStoreError::Corrupt(_) => CommandLedgerError::Corrupt,
        _ => CommandLedgerError::Unavailable,
    }
}

/// Retire the exact expired Stop on the conversation writer's session.
pub(super) async fn retire_ended_interrupt(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    ended_interrupt::retire(
        Collections {
            commands: &store.agent_commands,
            audits: &store.command_authorization_audits,
            agents: &store.agents,
            lanes: &store.agent_command_orders,
        },
        store,
        store.agent_ownership.is_some(),
        agent,
        latest_turn,
        mutation,
        session,
    )
    .await
}

impl EndedInterruptEffects for MongoSandboxStore {
    fn read_audit(
        &self,
        row: &mongodb::bson::Document,
    ) -> Result<CommandAuthorizationAudit, CommandLedgerError> {
        super::audit::read(row)
    }

    async fn evidence(
        &self,
        agent: &layer2_core::sandbox::Agent,
        row: &mongodb::bson::Document,
        command: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<CommandEvidence, ApplyError> {
        load_evidence(self, agent, row, command, None, session)
            .await
            .map(|(evidence, _)| evidence)
            .map_err(|error| match error {
                EvidenceError::Apply(error) => error,
                _ => CommandLedgerError::Corrupt.into(),
            })
    }

    async fn checked_cancel(
        &self,
        row: &mongodb::bson::Document,
        command: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<Option<TargetedControlBinding>, ApplyError> {
        Ok(
            targeted_control::checked_cancel(self, row, command, Some(session))
                .await?
                .map(|(binding, _)| binding),
        )
    }

    fn retained_target(
        &self,
        row: &mongodb::bson::Document,
    ) -> Result<Option<TargetedControlBinding>, CommandLedgerError> {
        targeted_control::binding(row)
    }

    async fn fence_parent(
        &self,
        agent: &layer2_core::sandbox::Agent,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        worker_apply::write_parent_fence(self, agent, session).await
    }

    async fn write(
        &self,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        lane: &CommandLane,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        worker_apply::write(self, command, expected_revision, lane, session).await
    }
}

/// Read the command that started this turn on the original publication session.
pub(in crate::store) async fn settle_published_response(
    store: &MongoSandboxStore,
    previous: &layer2_core::sandbox::Agent,
    turn: u64,
    publication: &ConversationReceipt,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let candidate = cma_core_store::agent_commands::published_response::read(
        &store.agent_log,
        &store.agent_commands,
        &previous.id,
        turn,
        session,
        domain_error,
    )
    .await?;
    if let Some((document, command)) =
        candidate.filter(|(_, command)| command.is_published_response(previous, turn))
    {
        Box::pin(reconcile_record(
            store,
            document,
            command,
            Some(publication),
            session,
        ))
        .await?;
    }
    Ok(())
}
