use crate::store::agent_log_telemetry::ScanCaller;
use crate::telemetry::command_reconcile::Outcome;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandEvidence, CommandLedgerError};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::doc;
use mongodb::ClientSession;

use super::super::agent_log_integrity::{
    scan_complete_log_with_policy, IntegrityFailurePolicy, TransactionLogError,
};
use super::super::agent_log_segments::command_evidence::{self, ReadError};
use super::super::agents::read_agent;
use super::super::sandbox_mongo::MongoSandboxStore;
use super::reconcile_park::{self, Reason};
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
    let Some(first) = &current.conversation.first_message else {
        return Ok(());
    };
    let Some(binding) = first.common_binding.as_ref() else {
        return Ok(());
    };
    if first.is_terminal()
        || !logs.iter().any(|entry| {
            matches!(
                entry.kind,
                AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::Failed,
                    ..
                }
            )
        })
    {
        return Ok(());
    }
    use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
    let (command, outcome) =
        apply_observed(store, &binding.receipt().envelope.command_id, session).await?;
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
        let (evidence, _) = load_evidence(store, &agent, &row, &command, session)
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
    let mut command = records::read(&document)?;
    if command.work.dispatch.is_none()
        || command.status.is_terminal()
        || reconcile_park::blocked(&document)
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
        Err(CommandLedgerError::Corrupt) => {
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
    let evidence = load_evidence(store, &agent, &agent_row, &command, session).await;
    let (evidence, legacy) = match evidence {
        Ok(evidence) => evidence,
        Err(EvidenceError::LegacyContradiction(sequence)) => {
            reconcile_park::fence_legacy_evidence(store, &agent.id, sequence, session).await?;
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
            .map_err(ApplyError::from)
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
    let written = match evidence.apply_with_continuation_retry(
        &mut command,
        &mut lane,
        &agent,
        retry_proof.is_some(),
    ) {
        Err(CommandLedgerError::Corrupt) => {
            let reason = if source_deferred {
                Reason::ContinuationFold
            } else if legacy {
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
    // A fenced Stop Response completes when its cutoff is published atomically.
    if document.contains_key("turn_cancel")
        && command.status == layer2_core::sandbox::agent_io::AgentResponseStatus::Completed
    {
        return Ok((records::read(&document)?, Outcome::Unchanged));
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
            .await?;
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
        worker_apply::write(store, &command, revision, &lane, session).await?;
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

async fn legacy_evidence(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    agent_row: &mongodb::bson::Document,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<CommandEvidence, EvidenceError> {
    let agent_id = &agent.id;
    let dispatch = command
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    let suffix_length = agent
        .conversation
        .last_seq
        .checked_sub(dispatch.operation_sequence)
        .and_then(|value| value.checked_add(1));
    let bounded = matches!(
        command.receipt.envelope.command,
        layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
    ) && !command.receipt.envelope.is_first_message()
        && dispatch.operation_sequence.checked_add(1) == Some(dispatch.turn_sequence)
        && suffix_length.is_some_and(|length| length <= 16)
        && super::super::agent_log_integrity::trusted_summary(
            store,
            agent,
            agent_row,
            ScanCaller::CommandReconciliation,
            session,
            false,
        )
        .await
        .map_err(evidence_error)?
        .is_some();
    let mut fold = legacy::Fold::new(command, dispatch, bounded)?;
    if bounded {
        use futures_util::TryStreamExt;
        let mut observation =
            crate::store::mongo_read_telemetry::Read::find(store.agent_log.name());
        let collection = store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>();
        let mut rows = collection
            .find(doc! { "agent_id": agent_id.as_str(),
            "seq": { "$gte": dispatch.operation_sequence as i64 } })
            .sort(doc! { "seq": 1 })
            .limit(17)
            .session(&mut *session)
            .await?;
        let mut expected = dispatch.operation_sequence..=agent.conversation.last_seq;
        while let Some(raw) = rows.stream(&mut *session).try_next().await? {
            observation.document(raw.as_bytes().len());
            let row =
                mongodb::bson::Document::try_from(&raw).map_err(|_| CommandLedgerError::Corrupt)?;
            let entry = super::super::agent_log::read_entry(&row)
                .map_err(|_| EvidenceError::Block(Reason::EvidenceRead))?;
            if expected.next() != Some(entry.seq) {
                return Err(EvidenceError::Block(Reason::MissingEvidence));
            }
            fold.observe(&entry);
        }
        observation.complete();
        if expected.next().is_some() {
            return Err(EvidenceError::Block(Reason::MissingEvidence));
        }
    } else {
        scan_complete_log_with_policy(
            ScanCaller::CommandReconciliation,
            store,
            agent_id,
            agent.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            |entry| {
                fold.observe(&entry);
                Ok(())
            },
        )
        .await
        .map_err(|error| match error {
            // The scan checked supported rows against a fixed snapshot head.
            // A gap here is incomplete history, unlike a concurrent CAS loss.
            TransactionLogError::Domain(SandboxStoreError::SequenceConflict) => {
                EvidenceError::Block(Reason::MissingEvidence)
            }
            error => evidence_error(error),
        })?;
    }
    fold.finish()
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
    session: &mut ClientSession,
) -> Result<(CommandEvidence, bool), EvidenceError> {
    match command_evidence::read_transaction(store, agent, row, command, session).await {
        Ok(Some(evidence)) => Ok((evidence, false)),
        // The segmented reader returns None exclusively for legacy roots.
        Ok(None) => legacy_evidence(store, agent, row, command, session)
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

fn domain_error(error: SandboxStoreError) -> CommandLedgerError {
    match error {
        SandboxStoreError::Conflict
        | SandboxStoreError::SequenceConflict
        | SandboxStoreError::CaptureAdvanced => CommandLedgerError::Conflict,
        SandboxStoreError::Corrupt(_) => CommandLedgerError::Corrupt,
        _ => CommandLedgerError::Unavailable,
    }
}
