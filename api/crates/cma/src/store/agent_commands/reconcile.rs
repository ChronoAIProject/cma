use crate::telemetry::command_reconcile::Outcome;
use cma_core_store::agent_commands::command_custody_rules::reconciliation_unchanged;
use cma_core_store::credit_standing::owner_pause::source_terminal::{
    credit_source_custody_matches, credit_source_dispatch_matches, credit_source_terminal_result,
    CreditSourceCustody, CreditSourceEvidenceError,
};
use cma_operation_runner::fenced_timeout::turn_binding_authority::{
    turn_binding_reconcile, DeferredBinding, DeferredBindingStep,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandEvidence, CommandLedgerError,
};
use layer2_core::sandbox::store::SandboxStoreError;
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

mod ended_interrupt;
#[path = "reconcile_legacy.rs"]
mod legacy;
mod published_response;
pub(super) use ended_interrupt::retire_ended_interrupt;
pub(in crate::store) use published_response::settle_published_response;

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

// formal: blocked — Leave a command alone that needs no reconciliation. | cross-crate call | Core Store proves reconciliation_unchanged. The park of the stored row is read late. The reads and writes stay here in their order. | store::sandbox_mongo_integration_tests::command_ledger_tests::reconcile_disposition_tests::park_survives_restart_and_exact_repair_preserves_dispatch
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
    if reconciliation_unchanged(
        command.work.dispatch.is_some(),
        command.status.is_terminal(),
        || reconcile_park::blocked(&document),
        || reconcile_park::unchecked_predecessor_park(&document),
    ) {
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
                if lane_records::invalid_counters(&lane_row)? {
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
    if cancel.is_some() {
        if let Some(cutoff) = evidence.verified_missed_interrupt(&command, &agent)? {
            if let Some(settled) =
                targeted_control::recover_missed_interrupt(store, &agent, cutoff, &command, session)
                    .await?
            {
                return Ok((settled, Outcome::Settled));
            }
        }
    }
    let source_deferred = evidence.has_source_deferred();
    let ownership = store.agent_ownership.is_some();
    let retry_route = turn_binding_reconcile(DeferredBinding::Observe {
        deferred: source_deferred,
        ownership,
        owner: source_deferred && ownership
            && layer2_core::agent_ownership::execution_owner().is_some(),
    });
    let retry_proof = match retry_route {
        DeferredBindingStep::Skip => None,
        DeferredBindingStep::StaleClaim => return Err(CommandLedgerError::StaleClaim.into()),
        DeferredBindingStep::ReadProof => match store
            .bindings
            .continuation_retry_proof(&command.receipt.envelope, session)
            .await
            .map_err(crate::store::bindings::command_fence_error)
        {
            Ok(proof) => proof,
            Err(error) => {
                if turn_binding_reconcile(DeferredBinding::ReadFailure {
                    corrupt: matches!(&error, ApplyError::Domain(CommandLedgerError::Corrupt)),
                }) != DeferredBindingStep::ParkCorrupt
                {
                    return Err(error);
                }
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
        },
        _ => unreachable!("the deferred observation only selects a proof read or refusal"),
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
            turn_binding_reconcile(DeferredBinding::Proof { present: retry_proof.is_some() })
                == DeferredBindingStep::Retry,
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
            reconcile_park::confirm_stop_response_checked(store, &document, session).await?;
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
    if retry_route == DeferredBindingStep::ReadProof {
        let parent_matched = worker_apply::write_parent_fence(store, &agent, session).await?;
        if turn_binding_reconcile(DeferredBinding::ParentFence { matched: parent_matched })
            != DeferredBindingStep::FenceOwner
        {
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
        if turn_binding_reconcile(DeferredBinding::AgentFence(fenced.matched_count))
            != DeferredBindingStep::Publish
        {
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

// formal: blocked — Read the original response's verified terminal after a credit Interrupt closes without a cancel outcome. | MongoDB driver | Apply custody and generation checks, then pass the reader and verifier results to credit_source_terminal_result. | credit_pause_verifies_exact_settled_interrupt
pub(super) async fn credit_source_drained(
    store: &MongoSandboxStore,
    interrupt: &AdmittedAgentCommand,
    binding: &layer2_core::sandbox::agent_io::TargetedControlBinding,
    authority: &crate::store::credit_stop::CreditInterruptAuthority,
    generation: u64,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let Some(source_row) = store
        .agent_commands
        .find_one(doc! { "_id": binding.response_command_id.as_str() })
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let source = records::read(&source_row)?;
    binding.validate_response(interrupt, &source)?;
    if !credit_source_dispatch_matches(
        source.status.is_terminal(),
        source
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation),
        generation,
    ) {
        return Ok(false);
    }
    let Some(row) = store
        .agents
        .find_one(doc! { "_id": source.receipt.envelope.agent_id.as_str() })
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let agent = read_agent(&row).map_err(domain_error)?;
    if !credit_source_custody_matches(
        CreditSourceCustody {
            payer: authority.payer.as_str(),
            sandbox: authority.target.sandbox.as_str(),
            agent_created_at: &binding.agent_created_at,
        },
        CreditSourceCustody {
            payer: agent.owner.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            agent_created_at: &agent.created_at,
        },
        binding.turn_sequence,
        agent.conversation.active_turn,
    ) {
        return Ok(false);
    }
    let verified = load_evidence(store, &agent, &row, &source, None, session)
        .await
        .map(|(evidence, _)| {
            evidence
                .matches_terminal_observation(&source, &agent)
                .map_err(ApplyError::from)
        })
        .map_err(|error| match error {
            EvidenceError::Apply(error) => CreditSourceEvidenceError::Apply(error),
            EvidenceError::Block(reason) => CreditSourceEvidenceError::Block(reason),
            EvidenceError::LegacyContradiction(sequence) => {
                CreditSourceEvidenceError::LegacyContradiction(sequence)
            }
        });
    credit_source_terminal_result(verified)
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
