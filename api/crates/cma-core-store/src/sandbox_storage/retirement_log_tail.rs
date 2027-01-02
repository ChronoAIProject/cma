//! Raw-BSON legacy `agent_log` tail verification and fast terminal append preparation.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::bson::{Document, RawDocumentBuf};

use crate::agent_log_codec::{log_id, read_entry, turn_log_document};
use crate::agent_log_segments::writer_plan::{rollover::append_batch_size_allowed, AppendCapacity};
use crate::agent_log_storage::metadata::hash_raw;
pub use crate::agent_log_storage::INTEGRITY_HASH_BYTES as HASH_BYTES;
use crate::retained_agent_reads::{observed_retirement_header, RetirementTailHeaderRead};
use crate::stored_value::{text, StoredNull};

pub mod rules;
use rules::{
    retirement_append_bytes, retirement_append_entry, retirement_append_totals,
    retirement_tail_digest, retirement_tail_entry, retirement_tail_read, retirement_tail_row,
    AppendRefusal, TailRead,
};

pub struct FastDeleteAppend {
    pub head_seq: u64,
    pub encoded_bytes: usize,
    pub head_hash: [u8; HASH_BYTES],
    pub documents: Vec<RawDocumentBuf>,
}

// formal: core — Verify the exact raw tail before reading its mirrors and propagate malformed evidence. | BSON decoder | A missing or different tail keeps the legacy path. | retained_agent_reads::observed_retirement_header
pub fn verify_prefetched_tail(
    agent_id: &AgentId,
    head_seq: u64,
    head_hash: &[u8; HASH_BYTES],
    rows: &[RawDocumentBuf],
) -> Result<bool, SandboxStoreError> {
    match retirement_tail_read(head_seq, rows.len()) {
        TailRead::Empty => return Ok(true),
        TailRead::Refuse => return Ok(false),
        TailRead::Single => {}
    }
    let raw = &rows[0];
    if !retirement_tail_digest(head_hash, &hash_raw(raw.as_bytes())) {
        return Ok(false);
    }
    let doc =
        Document::try_from(raw).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let header = match observed_retirement_header(
        text(doc.get("_id"), StoredNull::IsMalformed),
        text(doc.get("agent_id"), StoredNull::IsMalformed),
        &log_id(agent_id, head_seq),
        agent_id.as_str(),
    ) {
        RetirementTailHeaderRead::UseLegacy => return Ok(false),
        RetirementTailHeaderRead::ReadEntry(header) => header,
        RetirementTailHeaderRead::MalformedRowId => {
            return Err(SandboxStoreError::Corrupt(
                "invalid retained Agent log _id".into(),
            ));
        }
        RetirementTailHeaderRead::MalformedAgentId => {
            return Err(SandboxStoreError::Corrupt(
                "invalid retained Agent log agent_id".into(),
            ));
        }
    };
    let entry = read_entry(&doc)?;
    let entry = retirement_tail_entry(
        entry.agent_id.as_str(),
        entry.seq,
        agent_id.as_str(),
        head_seq,
    );
    Ok(retirement_tail_row(header, Some(entry)))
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

#[cfg(test)]
mod prefetched_read_tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn malformed_prefetched_tail_refuses_instead_of_reading_legacy() {
        let agent = AgentId("retained-agent".into());
        let malformed = RawDocumentBuf::try_from(&doc! {
            "_id": 3_i64,
            "agent_id": agent.as_str(),
        })
        .unwrap();
        let malformed_digest = hash_raw(malformed.as_bytes());
        assert!(matches!(
            verify_prefetched_tail(&agent, 3, &malformed_digest, &[malformed]),
            Err(SandboxStoreError::Corrupt(detail)) if detail == "invalid retained Agent log _id"
        ));

        let invalid_payload = RawDocumentBuf::try_from(&doc! {
            "_id": log_id(&agent, 3),
            "agent_id": agent.as_str(),
            "document_schema_version": crate::DOCUMENT_SCHEMA_VERSION,
            "record": "malformed payload",
        })
        .unwrap();
        let invalid_digest = hash_raw(invalid_payload.as_bytes());
        assert!(matches!(
            verify_prefetched_tail(&agent, 3, &invalid_digest, &[invalid_payload]),
            Err(SandboxStoreError::Corrupt(_)),
        ));

        let missing = RawDocumentBuf::try_from(&doc! { "agent_id": agent.as_str() }).unwrap();
        let missing_digest = hash_raw(missing.as_bytes());
        assert!(!verify_prefetched_tail(&agent, 3, &missing_digest, &[missing]).unwrap());
        assert!(verify_prefetched_tail(&agent, 0, &[0; HASH_BYTES], &[]).unwrap());
    }
}
