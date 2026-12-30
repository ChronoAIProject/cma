//! Bounded staged Agent log evidence, written in original key order.

use std::collections::BTreeMap;

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::agent_log_segments::corrupt;

pub const BATCH_ROWS: usize = 64;
const BATCH_BYTES: usize = 1024 * 1024;
pub const RECORD_BYTES: usize = 256 * 1024;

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
    // formal: no decision — Borrow the existing keyed document.
    pub fn get(&self, id: &str) -> Option<&Document> {
        self.rows.get(id).map(|(row, _)| row)
    }

    pub fn fits(&self, row: &Document, size: usize) -> Result<bool, SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        let old_size = self.rows.get(id).map_or(0, |(_, size)| *size);
        Ok(size <= RECORD_BYTES
            && (self.rows.contains_key(id) || self.rows.len() < BATCH_ROWS)
            && self.bytes - old_size + size <= BATCH_BYTES)
    }

    pub fn insert(&mut self, row: Document, size: usize) -> Result<(), SandboxStoreError> {
        if !self.fits(&row, size)? {
            return Err(budget());
        }
        let id = row.get_str("_id").map_err(|_| corrupt())?.to_owned();
        if let Some((_, old_size)) = self.rows.insert(id, (row, size)) {
            self.bytes -= old_size;
        }
        self.bytes += size;
        Ok(())
    }
}

/// Keep changes insert-only and upsert other evidence in key order.
pub async fn write_batch_rows(
    evidence: Collection<Document>,
    batch: Batch,
    session: &mut ClientSession,
) -> Result<(), BatchWriteError> {
    for (id, (row, _)) in batch.rows {
        if row
            .get_str("kind")
            .map_err(|_| BatchWriteError::Domain(corrupt()))?
            == "output_change"
        {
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

pub fn budget() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "Agent log staged evidence exceeds its bounded write budget".into(),
    )
}

#[cfg(test)]
#[path = "staged_evidence_tests.rs"]
mod tests;
