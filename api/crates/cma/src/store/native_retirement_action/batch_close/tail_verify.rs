//! Raw-BSON legacy `agent_log` tail verification and fast terminal append preparation.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_AGENT_LOG_BATCH_SIZE};
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::bson::{Document, RawDocumentBuf};
use sha2::{Digest, Sha256};

use cma_core_store::agent_log_codec::{log_id, read_entry, turn_log_document};
use crate::store::agent_log_integrity::{NORMAL_AGENT_LOG_ENTRIES, PHYSICAL_AGENT_LOG_BYTES};

pub(super) const HASH_BYTES: usize = 32;
pub(super) const PHYSICAL_AGENT_LOG_ENTRIES: u64 = NORMAL_AGENT_LOG_ENTRIES + 64 + 64;
const MAX_AGENT_LOG_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct FastDeleteAppend {
    pub head_seq: u64,
    pub encoded_bytes: usize,
    pub head_hash: [u8; HASH_BYTES],
    pub documents: Vec<RawDocumentBuf>,
}

pub(super) fn verify_prefetched_tail(
    agent_id: &AgentId,
    head_seq: u64,
    head_hash: &[u8; HASH_BYTES],
    rows: &[RawDocumentBuf],
) -> bool {
    if head_seq == 0 {
        return rows.is_empty();
    }
    if rows.len() != 1 {
        return false;
    }
    let raw = &rows[0];
    if hash_raw(raw.as_bytes()) != *head_hash {
        return false;
    }
    let Ok(doc) = Document::try_from(raw) else {
        return false;
    };
    doc.get_str("_id").ok() == Some(log_id(agent_id, head_seq).as_str())
        && doc.get_str("agent_id").ok() == Some(agent_id.as_str())
        && read_entry(&doc).is_ok_and(|entry| entry.agent_id == *agent_id && entry.seq == head_seq)
}

pub(super) fn prepare_fast_delete_append(
    agent: &Agent,
    entry_count: u64,
    encoded_bytes: usize,
    head_hash: [u8; HASH_BYTES],
    appended: &[AgentLogEntry],
    semantic_through_seq: u64,
) -> Result<FastDeleteAppend, SandboxStoreError> {
    if appended.len() > MAX_AGENT_LOG_BATCH_SIZE {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let mut documents = Vec::with_capacity(appended.len());
    let mut active_turn = agent.conversation.active_turn;
    let mut pending_bytes = 0_usize;
    for (offset, entry) in appended.iter().enumerate() {
        let expected = entry_count
            .checked_add(offset as u64)
            .and_then(|value| value.checked_add(1))
            .ok_or(SandboxStoreError::SequenceConflict)?;
        if entry.agent_id != agent.id || entry.seq != expected {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let raw = RawDocumentBuf::try_from(&turn_log_document(entry, &mut active_turn)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let doc_bytes = raw.as_bytes().len();
        if doc_bytes > MAX_AGENT_LOG_DOCUMENT_BYTES {
            return Err(SandboxStoreError::AgentLogCapacityExceeded);
        }
        pending_bytes = pending_bytes
            .checked_add(doc_bytes)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        documents.push(raw);
    }
    let pending_count =
        u64::try_from(documents.len()).map_err(|_| SandboxStoreError::AgentLogCapacityExceeded)?;
    let head_seq = entry_count
        .checked_add(pending_count)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if head_seq > PHYSICAL_AGENT_LOG_ENTRIES {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let total_bytes = encoded_bytes
        .checked_add(pending_bytes)
        .filter(|total| *total <= PHYSICAL_AGENT_LOG_BYTES)
        .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
    if semantic_through_seq != head_seq {
        return Err(SandboxStoreError::Corrupt(
            "append checkpoint does not cover the final log head".into(),
        ));
    }
    let next_hash = documents
        .last()
        .map_or(head_hash, |raw| hash_raw(raw.as_bytes()));
    Ok(FastDeleteAppend {
        head_seq,
        encoded_bytes: total_bytes,
        head_hash: next_hash,
        documents,
    })
}

pub(super) fn hash_raw(raw: &[u8]) -> [u8; HASH_BYTES] {
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.head.v1\0");
    digest.update(raw);
    digest.finalize().into()
}

fn update_hash_material(digest: &mut Sha256, value: &str) {
    digest.update((value.len() as u64).to_le_bytes());
    digest.update(value.as_bytes());
}

pub(super) fn history_identity(agent: &Agent) -> [u8; HASH_BYTES] {
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.history.v1\0");
    for value in [
        agent.id.as_str(),
        agent.creation_key.as_str(),
        agent.creation_fingerprint.as_str(),
        agent.created_at.as_str(),
        agent.workspace_id.as_str(),
        agent.creation_worktree_id().as_str(),
    ] {
        update_hash_material(&mut digest, value);
    }
    digest.finalize().into()
}
