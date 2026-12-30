//! Bounded staged Agent log evidence, written in original key order.

use std::collections::BTreeMap;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{
    agent_log_reader_rules::{staged_batch_bytes, staged_insert_only},
    agent_log_segments::corrupt,
};

pub use crate::agent_log_reader_rules::BATCH_ROWS;

#[derive(Debug)]
pub enum BatchWriteError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

#[derive(Default)]
pub struct Batch {
    rows: BTreeMap<String, (Document, usize)>,
    bytes: usize,
}

impl Batch {
    // formal: blocked — Resolve the exact retained row by its key. | BTreeMap | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
    pub fn get(&self, id: &str) -> Option<&Document> {
        self.rows.get(id).map(|(row, _)| row)
    }

    // formal: blocked — Extract the BSON ID and the existing replacement size for the verified limits. | BSON and BTreeMap | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
    pub fn fits(&self, row: &Document, size: usize) -> Result<bool, SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        Ok(self.next_bytes(id, size).is_some())
    }

    // formal: blocked — Commit the verified batch size with the exact BSON row keyed by its ID. | BSON and BTreeMap | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
    pub fn insert(&mut self, row: Document, size: usize) -> Result<(), SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        let bytes = self.next_bytes(id, size).ok_or_else(budget)?;
        self.rows.insert(id.to_owned(), (row, size));
        self.bytes = bytes;
        Ok(())
    }

    // formal: blocked — Project the BTreeMap entry's old size and count for the verified arithmetic. | BTreeMap | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
    fn next_bytes(&self, id: &str, size: usize) -> Option<usize> {
        let previous = self.rows.get(id).map(|(_, bytes)| *bytes);
        staged_batch_bytes(self.rows.len(), self.bytes, previous, size)
    }
}

/// Keep changes insert-only and upsert other evidence in key order.
// formal: blocked — Preserve write order and error mapping in the caller's session. | MongoDB driver | writer_caller_staged_source_conflict_cannot_adopt_or_replan
pub async fn write_batch_rows(
    evidence: Collection<Document>,
    batch: Batch,
    session: &mut ClientSession,
) -> Result<(), BatchWriteError> {
    for (id, (row, _)) in batch.rows {
        let kind = row
            .get_str("kind")
            .map_err(|_| BatchWriteError::Domain(corrupt()))?;
        if staged_insert_only(kind) {
            evidence
                .insert_one(row)
                .session(&mut *session)
                .await
                .map_err(BatchWriteError::Driver)?;
            continue;
        }
        evidence
            .replace_one(doc! {"_id":id}, row)
            .upsert(true)
            .session(&mut *session)
            .await
            .map_err(BatchWriteError::Driver)?;
    }
    Ok(())
}

// formal: blocked — Construct the original fixed limit error. | Error allocation | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
pub fn budget() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Agent log staged evidence exceeds its bounded write budget".into(),
    )
}

#[cfg(test)]
#[path = "staged_evidence_tests.rs"]
mod tests;
