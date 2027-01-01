//! Raw-BSON legacy `agent_log` tail verification and fast terminal append preparation.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::bson::{Document, RawDocumentBuf};

use crate::agent_log_codec::{log_id, read_entry, turn_log_document};
use crate::agent_log_segments::writer_plan::{rollover::append_batch_size_allowed, AppendCapacity};
use crate::agent_log_storage::metadata::hash_raw;
pub use crate::agent_log_storage::INTEGRITY_HASH_BYTES as HASH_BYTES;

pub mod rules;
use rules::{
    retirement_append_bytes, retirement_append_entry, retirement_append_totals,
    retirement_tail_digest, retirement_tail_entry, retirement_tail_header, retirement_tail_read,
    retirement_tail_row, AppendRefusal, TailRead,
};

pub struct FastDeleteAppend {
    pub head_seq: u64,
    pub encoded_bytes: usize,
    pub head_hash: [u8; HASH_BYTES],
    pub documents: Vec<RawDocumentBuf>,
}

// formal: core — Verify the same retained singleton raw BSON before qualifying its decoded row. | BSON decoder | A row that cannot be decoded proves nothing. Also decided by sandbox_storage::retirement_log_tail::rules::retirement_tail_read, sandbox_storage::retirement_log_tail::rules::retirement_tail_digest, sandbox_storage::retirement_log_tail::rules::retirement_tail_header, sandbox_storage::retirement_log_tail::rules::retirement_tail_entry. | sandbox_storage::retirement_log_tail::rules::retirement_tail_row
pub fn verify_prefetched_tail(
    agent_id: &AgentId,
    head_seq: u64,
    head_hash: &[u8; HASH_BYTES],
    rows: &[RawDocumentBuf],
) -> bool {
    match retirement_tail_read(head_seq, rows.len()) {
        TailRead::Empty => return true,
        TailRead::Refuse => return false,
        TailRead::Single => {}
    }
    let raw = &rows[0];
    if !retirement_tail_digest(head_hash, &hash_raw(raw.as_bytes())) {
        return false;
    }
    let Ok(doc) = Document::try_from(raw) else {
        return false;
    };
    let header = retirement_tail_header(
        doc.get_str("_id").ok(),
        doc.get_str("agent_id").ok(),
        &log_id(agent_id, head_seq),
        agent_id.as_str(),
    );
    let entry = read_entry(&doc).ok().map(|entry| {
        retirement_tail_entry(
            entry.agent_id.as_str(),
            entry.seq,
            agent_id.as_str(),
            head_seq,
        )
    });
    retirement_tail_row(header, entry)
}

// formal: core — Encode the original entries and apply the checked legacy terminal budgets and checkpoint. | sandbox_storage::retirement_log_tail::rules::retirement_append_totals
pub fn prepare_fast_delete_append(
    agent: &Agent,
    entry_count: u64,
    encoded_bytes: usize,
    head_hash: [u8; HASH_BYTES],
    appended: &[AgentLogEntry],
    semantic_through_seq: u64,
) -> Result<FastDeleteAppend, SandboxStoreError> {
    if !append_batch_size_allowed(appended.len()) {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let mut documents = Vec::with_capacity(appended.len());
    let mut active_turn = agent.conversation.active_turn;
    let mut pending_bytes = 0_usize;
    for (offset, entry) in appended.iter().enumerate() {
        if !retirement_append_entry(
            entry.agent_id.as_str(),
            agent.id.as_str(),
            entry_count,
            offset as u64,
            entry.seq,
        ) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let raw = RawDocumentBuf::try_from(&turn_log_document(entry, &mut active_turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        pending_bytes = retirement_append_bytes(pending_bytes, raw.as_bytes().len())
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        documents.push(raw);
    }
    let pending_count =
        u64::try_from(documents.len()).map_err(|_| SandboxStoreError::AgentLogCapacityExceeded)?;
    let (max_entries, max_bytes) = AppendCapacity::Delete.limits();
    let totals = retirement_append_totals(
        entry_count,
        pending_count,
        encoded_bytes,
        pending_bytes,
        max_entries,
        max_bytes,
        semantic_through_seq,
    )
    .map_err(|refusal| match refusal {
        AppendRefusal::Sequence => SandboxStoreError::SequenceConflict,
        AppendRefusal::Capacity => SandboxStoreError::AgentLogCapacityExceeded,
        AppendRefusal::Checkpoint => {
            SandboxStoreError::Corrupt("append checkpoint does not cover the final log head".into())
        }
    })?;
    let next_hash = documents
        .last()
        .map_or(head_hash, |raw| hash_raw(raw.as_bytes()));
    Ok(FastDeleteAppend {
        head_seq: totals.head,
        encoded_bytes: totals.bytes,
        head_hash: next_hash,
        documents,
    })
}
