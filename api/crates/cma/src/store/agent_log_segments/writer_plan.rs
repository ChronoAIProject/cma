//! Pure bounded publication planning. The caller supplies the active source
//! proof and persists this plan with its existing aggregate/lease transaction.
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};
use mongodb::bson::{self, Binary, RawDocumentBuf};

#[cfg(test)]
use super::digest;
use super::{corrupt, Head, MAX_BYTES, MAX_SEQUENCE};
#[cfg(test)]
use crate::store::agent_log::log_document;
use crate::store::agent_log_codec::turn_log_document;
use crate::store::agent_log_integrity::{ensure_append_batch_size, AppendCapacity};

const STOP_COUNT: i64 = NORMAL_COUNT + 64;
const STOP_BYTES: i64 = NORMAL_BYTES + crate::store::agent_log_integrity::STOP_RESERVE_BYTES as i64;
const DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

use cma_core_store::agent_log_storage::publication_plan::{
    fits_capacity, plan_publication, PublicationBatch, PublicationCapacity,
    NORMAL_PUBLICATION_BYTES as NORMAL_BYTES, NORMAL_PUBLICATION_COUNT as NORMAL_COUNT,
};
pub(super) use cma_core_store::agent_log_storage::publication_plan::{
    PublicationPlan, RolloverPermission, SourceFormat,
};

pub(super) struct EncodedBatch {
    rows: Vec<RawDocumentBuf>,
    encoded_bytes: i64,
    agent_id: String,
    incarnation: String,
    expected_seq: i64,
}

impl EncodedBatch {
    /// Encode exactly the documents that will be inserted, including query
    /// fields and IDs. Never estimate JSON text or rewrite retained source BSON.
    pub fn for_turn(
        head: &Head,
        entries: &[AgentLogEntry],
        mut active_turn: Option<u64>,
    ) -> Result<Self, SandboxStoreError> {
        ensure_append_batch_size(entries.len())?;
        let mut rows = Vec::with_capacity(entries.len());
        let mut encoded_bytes = 0_i64;
        for (offset, entry) in entries.iter().enumerate() {
            let seq = head
                .last_seq
                .checked_add(offset as i64 + 1)
                .filter(|seq| *seq <= MAX_SEQUENCE)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            if entry.agent_id.as_str() != head.agent_id
                || i64::try_from(entry.seq).ok() != Some(seq)
                || (seq == 1) != matches!(entry.kind, AgentLogKind::Created { .. })
            {
                return Err(SandboxStoreError::SequenceConflict);
            }
            let document = turn_log_document(entry, &mut active_turn)?;
            let bytes = bson::serialize_to_vec(&document).map_err(|_| corrupt())?;
            if bytes.len() > DOCUMENT_BYTES {
                return Err(capacity());
            }
            encoded_bytes = encoded_bytes
                .checked_add(bytes.len() as i64)
                .filter(|size| *size <= MAX_BYTES)
                .ok_or_else(capacity)?;
            rows.push(RawDocumentBuf::from_bytes(bytes).map_err(|_| corrupt())?);
        }
        Ok(Self {
            rows,
            encoded_bytes,
            agent_id: head.agent_id.clone(),
            incarnation: head.incarnation.clone(),
            expected_seq: head.last_seq,
        })
    }

    #[cfg(test)]
    pub fn new(head: &Head, entries: &[AgentLogEntry]) -> Result<Self, SandboxStoreError> {
        Self::for_turn(head, entries, None)
    }

    pub fn rows(&self) -> &[RawDocumentBuf] {
        &self.rows
    }

    fn count(&self) -> i64 {
        self.rows.len() as i64
    }
}

pub(super) fn plan(
    current: &Head,
    leaves: Binary,
    batch: &EncodedBatch,
    capacity_class: AppendCapacity,
    permission: RolloverPermission,
    source: SourceFormat,
    operation_key: &str,
) -> Result<PublicationPlan, SandboxStoreError> {
    plan_publication(
        current,
        leaves,
        PublicationBatch {
            agent_id: &batch.agent_id,
            incarnation: &batch.incarnation,
            expected_seq: batch.expected_seq,
            count: batch.count(),
            encoded_bytes: batch.encoded_bytes,
        },
        PublicationCapacity {
            limits: limits(capacity_class),
            terminal: capacity_class != AppendCapacity::Normal,
        },
        permission,
        source,
        operation_key,
    )
}

/// Read-only admission hint. Final publication recaptures and validates source.
pub(in crate::store) fn needs_normal_rollover(
    head: &Head,
    entries: &[AgentLogEntry],
    active_turn: Option<u64>,
) -> Result<bool, SandboxStoreError> {
    head.validate()?;
    let batch = EncodedBatch::for_turn(head, entries, active_turn)?;
    if !fits(0, 0, &batch, AppendCapacity::Normal) {
        return Err(capacity());
    }
    Ok(!entries.is_empty()
        && !fits(
            head.active_count,
            head.active_bytes,
            &batch,
            AppendCapacity::Normal,
        ))
}

fn fits(count: i64, bytes: i64, batch: &EncodedBatch, class: AppendCapacity) -> bool {
    fits_capacity(
        (count, bytes),
        (batch.count(), batch.encoded_bytes),
        limits(class),
    )
}

fn limits(class: AppendCapacity) -> (i64, i64) {
    match class {
        AppendCapacity::Normal => (NORMAL_COUNT, NORMAL_BYTES),
        AppendCapacity::StopOrFailure => (STOP_COUNT, STOP_BYTES),
        AppendCapacity::Delete => (super::MAX_ENTRIES, MAX_BYTES),
    }
}

fn capacity() -> SandboxStoreError {
    SandboxStoreError::AgentLogCapacityExceeded
}

#[cfg(test)]
#[path = "writer_plan_tests.rs"]
mod tests;
