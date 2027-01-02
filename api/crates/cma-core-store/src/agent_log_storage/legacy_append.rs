//! Legacy Agent log appends and the stored proof that follows them.
use super::{
    legacy_proof::trusted_summary_and_tail_at_head,
    metadata::{hash_raw, history_identity},
    parse_integrity, semantic_audit,
    summary::LogSummary,
    LogIntegrity, INTEGRITY_FIELD, INTEGRITY_HASH_BYTES,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::{
    agent_log_codec::turn_log_document,
    agent_log_reader_rules::bounded_read_bytes,
    agent_log_segments::{
        writer_plan::{ensure_append_batch_size, AppendCapacity},
        TransactionLogError,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry, ConversationState,
};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    admits_append, append_digest, append_row, append_tip, carries_proof, carry_source,
    charge_append, integrity_record, reopen_fits, AppendTip, CarriedAgent, CarriedProof,
    MeasuredLog, RowCharge,
};

pub const MAX_AGENT_LOG_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

type History = [u8; INTEGRITY_HASH_BYTES];

// formal: core — Audit the caller's completed history with its original collection and session. | agent_log_storage::semantic_audit::rules::audit_step
pub async fn audit_checkpoint<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    entries: &[AgentLogEntry],
    session: &mut ClientSession,
) -> Result<AgentLogCheckpoint, TransactionLogError> {
    semantic_audit::audit_observed(store, agent, entries, session, None).await
}

// formal: core — Return the summary of the proved head without its last row. | agent_log_storage::legacy_proof::rules::anchor_current
pub async fn trusted_summary_at_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<LogSummary>, TransactionLogError> {
    Ok(trusted_summary_and_tail_at_head(store, agent, row, session)
        .await?
        .map(|(summary, _)| summary))
}

// formal: no decision — Name the summary of a log without a row.
pub fn empty_summary() -> LogSummary {
    LogSummary::default()
}

// formal: core — Store the caller's summary, revision and checkpoint in their original fields. | BSON and SHA-2 | Digest the history of the same Agent and copy the record. Also decided by agent_log_storage::metadata::rules::history_digest_input. | agent_log_storage::legacy_append::rules::integrity_record
pub fn integrity_document(
    agent: &Agent,
    summary: &LogSummary,
    bound_agent_revision: u64,
    semantic: AgentLogCheckpoint,
) -> Result<Document, SandboxStoreError> {
    let measured = MeasuredLog {
        entries: summary.entry_count,
        bytes: summary.encoded_bytes,
        hash: summary.head_hash,
    };
    let record = integrity_record(measured, bound_agent_revision, history_identity(agent));
    LogIntegrity {
        head_seq: record.head_seq,
        entry_count: record.entry_count,
        encoded_bytes: record.encoded_bytes,
        head_hash: record.head_hash,
        bound_agent_revision: record.revision,
        history_identity: record.history,
        semantic,
    }
    .to_document()
}

/// Carry a validated integrity summary across an Agent revision-only mutation.
/// The caller must still CAS the old revision/head; a changed log head is not
/// eligible for carry and will be repaired by the next append fallback.
// formal: core — Bind the stored proof to the next revision of the same history and conversation. | BSON and Layer 2 equality | Pass both complete conversations and all three history digests to the rule. | agent_log_storage::legacy_append::rules::carries_proof
pub fn carry_integrity_for_revision(
    current_row: &Document,
    current: &Agent,
    next: &Agent,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    let (head, next_head) = (current.conversation.last_seq, next.conversation.last_seq);
    let Some(mut integrity) = carry_source(head, next_head, || parse_integrity(current_row))?
    else {
        return Ok(());
    };
    let (history, next_history) = (history_identity(current), history_identity(next));
    let proof = CarriedProof {
        revision: integrity.bound_agent_revision,
        head: integrity.head_seq,
        through: integrity.semantic.through_seq,
        history: &integrity.history_identity,
    };
    if !carries_proof(
        proof,
        carried(current, &history),
        carried(next, &next_history),
        <History as PartialEq>::eq,
        <ConversationState as PartialEq>::eq,
    ) {
        return Ok(());
    }
    integrity.bound_agent_revision = next.revision;
    fields.insert(INTEGRITY_FIELD, integrity.to_document()?);
    Ok(())
}

// formal: no decision — Name the compared fields of one Agent.
fn carried<'a>(
    agent: &'a Agent,
    history: &'a History,
) -> CarriedAgent<'a, History, ConversationState> {
    CarriedAgent {
        revision: agent.revision,
        head: agent.conversation.last_seq,
        history,
        conversation: &agent.conversation,
    }
}

pub struct PreparedAppend {
    pub integrity: Document,
    pub documents: Vec<RawDocumentBuf>,
}

/// Allocate/validate sequences before encoding. Capacity, hash and Mongo insert
/// all use these same immutable BSON buffers, including the padded `_id`.
// formal: core — Accept only the next rows of this Agent and end the new proof at the last one. | BSON and SHA-2 | Check every position before its row is encoded, then the capacity, then the checkpoint. | agent_log_storage::legacy_append::rules::append_tip
pub fn prepare_append(
    agent: &Agent,
    summary: &LogSummary,
    appended: &[AgentLogEntry],
    bound_agent_revision: u64,
    semantic: AgentLogCheckpoint,
    capacity: AppendCapacity,
) -> Result<PreparedAppend, SandboxStoreError> {
    ensure_append_batch_size(appended.len())?;
    let documents = append_documents(agent, summary, appended)?;
    ensure_append_capacity(summary, &documents, capacity)?;
    let total_bytes = documents
        .iter()
        .try_fold(summary.encoded_bytes, |total, raw| {
            bounded_read_bytes(total, raw.as_bytes().len(), usize::MAX)
                .ok_or(SandboxStoreError::AgentLogCapacityExceeded)
        })?;
    let head_seq = match append_tip(
        summary.entry_count,
        documents.len() as u64,
        semantic.through_seq,
    ) {
        AppendTip::Head(head) => head,
        AppendTip::Overflow => return Err(SandboxStoreError::SequenceConflict),
        AppendTip::Uncovered => {
            return Err(SandboxStoreError::Corrupt(
                "append checkpoint does not cover the final log head".into(),
            ))
        }
    };
    let integrity = LogIntegrity {
        head_seq,
        entry_count: head_seq,
        encoded_bytes: total_bytes,
        head_hash: append_digest(documents.last(), summary.head_hash, |raw| {
            hash_raw(raw.as_bytes())
        }),
        bound_agent_revision,
        history_identity: history_identity(agent),
        semantic,
    }
    .to_document()?;
    Ok(PreparedAppend {
        integrity,
        documents,
    })
}

// formal: core — Encode each row only after its owner and position are checked. | BSON | Keep the active turn of the original order between two rows. | agent_log_storage::legacy_append::rules::append_row
fn append_documents(
    agent: &Agent,
    summary: &LogSummary,
    appended: &[AgentLogEntry],
) -> Result<Vec<RawDocumentBuf>, SandboxStoreError> {
    let mut documents = Vec::with_capacity(appended.len());
    let mut active_turn = agent.conversation.active_turn;
    for (offset, entry) in appended.iter().enumerate() {
        let (owner, head) = (entry.agent_id.as_str(), summary.entry_count);
        if !append_row(owner, agent.id.as_str(), entry.seq, head, offset as u64) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let raw = RawDocumentBuf::try_from(&turn_log_document(entry, &mut active_turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        documents.push(raw);
    }
    Ok(documents)
}

// formal: core — Admit an append that fits both limits with the retained log. | BSON | Measure every encoded row in its order and report the first refusal. | agent_log_storage::legacy_append::rules::admits_append
pub fn ensure_append_capacity(
    complete: &LogSummary,
    appended: &[RawDocumentBuf],
    capacity: AppendCapacity,
) -> Result<(), SandboxStoreError> {
    if appended.is_empty() {
        return Ok(());
    }
    ensure_append_batch_size(appended.len())?;
    let pending_entries = u64::try_from(appended.len()).map_err(|_| capacity_error())?;
    let pending_bytes = pending_bytes(appended)?;
    let retained = (complete.entry_count, complete.encoded_bytes);
    if admits_append(
        retained,
        (pending_entries, pending_bytes),
        capacity.limits(),
    ) {
        return Ok(());
    }
    let (max_entries, max_bytes) = capacity.limits();
    tracing::warn!(
        target: "cma::store::agent_log_integrity",
        ?capacity,
        limit_kind = "retained_log",
        existing_entries = complete.entry_count,
        existing_bytes = complete.encoded_bytes,
        pending_entries,
        pending_bytes,
        max_entries,
        max_bytes,
        "Agent log capacity rejected"
    );
    Err(capacity_error())
}

// formal: core — Refuse a row above the stored document bound before its sum. | BSON | Add the encoded lengths in their original order. | agent_log_storage::legacy_append::rules::charge_append
fn pending_bytes(appended: &[RawDocumentBuf]) -> Result<usize, SandboxStoreError> {
    let mut pending = 0_usize;
    for document in appended {
        let document_bytes = document.as_bytes().len();
        pending = match charge_append(pending, document_bytes, MAX_AGENT_LOG_DOCUMENT_BYTES) {
            RowCharge::Charged(total) => total,
            RowCharge::Overflow => return Err(capacity_error()),
            RowCharge::Oversized => {
                tracing::warn!(
                    target: "cma::store::agent_log_integrity",
                    limit_kind = "document_bytes",
                    document_bytes,
                    max_document_bytes = MAX_AGENT_LOG_DOCUMENT_BYTES,
                    "Agent log capacity rejected"
                );
                return Err(capacity_error());
            }
        };
    }
    Ok(pending)
}

// formal: core — Pass the summary of the retained log to the reopen check. | agent_log_storage::legacy_append::rules::reopen_fits
pub fn ensure_reopen_capacity(summary: &LogSummary) -> Result<(), SandboxStoreError> {
    ensure_reopen_capacity_for(summary.entry_count, summary.encoded_bytes)
}

// formal: core — Keep room for the rows of a reopened conversation below the normal limits. | Layer 2 capacity error | Pass the retained rows and bytes to the rule. | agent_log_storage::legacy_append::rules::reopen_fits
pub fn ensure_reopen_capacity_for(
    entry_count: u64,
    encoded_bytes: usize,
) -> Result<(), SandboxStoreError> {
    if reopen_fits(
        (entry_count, encoded_bytes),
        AppendCapacity::Normal.limits(),
    ) {
        Ok(())
    } else {
        Err(capacity_error())
    }
}

// formal: no decision — Name the original capacity refusal.
fn capacity_error() -> SandboxStoreError {
    SandboxStoreError::AgentLogCapacityExceeded
}
