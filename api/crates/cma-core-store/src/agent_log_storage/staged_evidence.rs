//! Bounded staged Agent log evidence, written in original key order.

use std::collections::BTreeMap;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::agent_log_segments::corrupt;

#[doc(hidden)]
pub mod rules;
use rules::{BatchInsertion, BatchRow, BatchStep, BatchWrite};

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
    // formal: blocked — Return the retained row of the key. | standard map | The map finds the exact key. | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
    pub fn get(&self, id: &str) -> Option<&Document> {
        self.rows.get(id).map(|(row, _)| row)
    }

    // formal: core — Accept a row only while the batch with it stays within its limits. | BSON and BTreeMap | A row without a text identity is corrupt. | agent_log_storage::staged_evidence::rules::insertion
    pub fn fits(&self, row: &Document, size: usize) -> Result<bool, SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        Ok(self.insertion(id, size).is_some())
    }

    // formal: core — Commit the verified batch size with the exact BSON row keyed by its ID. | BSON and BTreeMap | Apply the planned insertion only after acceptance. | agent_log_storage::staged_evidence::rules::insertion
    pub fn insert(&mut self, row: Document, size: usize) -> Result<(), SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        let plan = self.insertion(id, size).ok_or_else(budget)?;
        let BatchInsertion {
            row_key,
            row_bytes,
            batch_bytes,
        } = plan;
        let id = row_key.to_owned();
        self.rows.insert(id, (row, row_bytes));
        self.bytes = batch_bytes;
        Ok(())
    }

    // formal: core — Project the BTreeMap entry's old size and count for the verified insertion. | BTreeMap | Use the exact observed key and size. | agent_log_storage::staged_evidence::rules::insertion
    fn insertion<'a>(&self, id: &'a str, size: usize) -> Option<BatchInsertion<'a>> {
        let previous = self.rows.get(id).map(|(_, bytes)| *bytes);
        rules::insertion(self.rows.len(), self.bytes, previous, id, size)
    }
}

/// Keep changes insert-only and upsert other evidence in key order.
// formal: core — Preserve all writes in order in the caller's session. | BTreeMap, BSON and MongoDB driver | Project the ordered map once and execute its plan until the first error. | agent_log_storage::staged_evidence::rules::batch_steps
pub async fn write_batch_rows(
    evidence: Collection<Document>,
    batch: Batch,
    session: &mut ClientSession,
) -> Result<(), BatchWriteError> {
    let rows = batch
        .rows
        .iter()
        .map(|(key, (row, _))| BatchRow {
            key,
            kind: row.get_str("kind").ok(),
            row,
        })
        .collect::<Vec<_>>();
    for step in rules::batch_steps(&rows) {
        let BatchStep::Write { row, write } = step else {
            return Err(BatchWriteError::Domain(corrupt()));
        };
        match write {
            BatchWrite::Insert => {
                evidence
                    .insert_one(row)
                    .session(&mut *session)
                    .await
                    .map_err(BatchWriteError::Driver)?;
            }
            BatchWrite::Replace {
                filter: (field, id),
                upsert,
            } => {
                evidence
                    .replace_one(doc! { field: id }, row)
                    .upsert(upsert)
                    .session(&mut *session)
                    .await
                    .map_err(BatchWriteError::Driver)?;
            }
        }
    }
    Ok(())
}

// formal: blocked — Return the fixed limit error. | standard text | The error type holds an owned text. | agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
pub fn budget() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Agent log staged evidence exceeds its bounded write budget".into(),
    )
}

#[cfg(test)]
#[path = "staged_evidence_tests.rs"]
mod tests;
