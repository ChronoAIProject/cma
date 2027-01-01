//! Complete bounded scan of the original legacy Agent log collection.

use super::{
    legacy_source_rows,
    metadata::hash_raw,
    scan_options::{cursor_mode, CursorMode, ScanOptions, COMPLETE_SCAN_BATCH},
    scan_telemetry::{
        execution_sections::MonotonicClock, rules::scan_batch, Counters, Scan, ScanCaller,
    },
    summary::LogSummary,
    INTEGRITY_HASH_BYTES,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{bounded_read_bytes, legacy_scan_limit, next_legacy_row},
    agent_log_segments::{
        capture_legacy::{rules::admits_full_capture, LegacyScan},
        read_observation::{ReadObservation, ReadPort},
        transcript_materialize::header::metadata_matches,
        TransactionLogError,
    },
    task_audit::{measure_evidence_read, EvidenceRead},
};
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry},
};
use mongodb::{
    bson::{Document, RawDocumentBuf},
    ClientSession, Collection,
};
use std::{
    future::{Future, IntoFuture},
    sync::Arc,
};

#[doc(hidden)]
#[path = "scan_rules.rs"]
pub mod rules;
use rules::{batch_row, BatchRefusal};

// The complete scanner yields between successive decoded rows while its
// caller supplies the existing observation and any cooperative clock.
pub trait CompleteScan: LegacyScan {
    fn checkpoint(&mut self) -> impl Future<Output = ()> + Send;
}

// formal: core — Scan the original collection through the exact physical bounds. | Raw BSON, MongoDB driver and cooperative observer | Admit the head before the query, then check each row's sequence and byte total before the visitor and hash only the row at the head. | agent_log_reader_rules::next_legacy_row
#[allow(clippy::too_many_arguments)]
pub async fn scan_rows<F, S: CompleteScan, P: ReadPort>(
    collection: &Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut ClientSession,
    options: ScanOptions,
    batch_size: Option<u32>,
    known_corrupt: bool,
    mut observation: S,
    hash_head: fn(&[u8]) -> [u8; INTEGRITY_HASH_BYTES],
    mut visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let (max_entries, max_bytes) = options.limits;
    if !admits_full_capture(last_seq, max_entries) {
        tracing::warn!(
            target: "cma::store::agent_log_integrity::scan",
            limit_kind = "physical_entries",
            existing_entries = last_seq,
            max_entries,
            "Agent log capacity rejected"
        );
        return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
    }
    let mut read = P::find(collection.name());
    let raw_log = collection.clone_with_type::<RawDocumentBuf>();
    let find = legacy_source_rows(
        &raw_log,
        agent_id.as_str(),
        legacy_scan_limit(max_entries),
        batch_size,
        options.snapshot,
    );
    let mut entry_count = 0_u64;
    let mut encoded_bytes = 0_usize;
    let mut head_hash = [0_u8; INTEGRITY_HASH_BYTES];
    // Keep row validation independent of cursor delivery so every path retains
    // the same sequence, capacity, hash and visitor failure boundaries.
    let mut consume = |raw: &mongodb::bson::RawDocument,
                       observation: &mut S|
     -> Result<(), TransactionLogError> {
        let document_bytes = raw.as_bytes().len();
        observation.document(document_bytes);
        read.document(document_bytes);
        let document = Document::try_from(raw).map_err(|error| {
            TransactionLogError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        })?;
        let entry = read_entry(&document).map_err(TransactionLogError::Domain)?;
        if !next_legacy_row(entry_count, entry.seq, last_seq) {
            return Err(TransactionLogError::Domain(
                SandboxStoreError::SequenceConflict,
            ));
        }
        encoded_bytes = bounded_read_bytes(encoded_bytes, document_bytes, max_bytes)
            .ok_or_else(|| {
                tracing::warn!(
                    target: "cma::store::agent_log_integrity::scan",
                    limit_kind = "physical_bytes",
                    scanned_entries = entry_count,
                    scanned_bytes = encoded_bytes,
                    document_bytes,
                    max_bytes,
                    "Agent log capacity rejected"
                );
                SandboxStoreError::AgentLogCapacityExceeded
            })
            .map_err(TransactionLogError::Domain)?;
        let sequence = entry.seq;
        visit(entry).map_err(TransactionLogError::Domain)?;
        entry_count = sequence;
        if metadata_matches(entry_count, last_seq) {
            head_hash = hash_head(raw.as_bytes());
        }
        Ok(())
    };
    // Both paths observe initial-find suspension, but only cursor advancement
    // contributes to driver-poll timing. Keep the session and query unchanged.
    if cursor_mode(options.raw_batches) == CursorMode::BorrowedBatch {
        let mut cursor = observation
            .observe(find.session(&mut *session).batch(), false)
            .await
            .map_err(TransactionLogError::Driver)?;
        while let Some(batch) = observation
            .observe(cursor.stream(session).try_next(), true)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            // The ordinary cursor copies every document in a ready batch before
            // returning a row. Borrowing lets checkpoints separate that work;
            // it needs neither smaller server batches nor additional checkouts.
            for item in batch.doc_slices().map_err(TransactionLogError::Driver)? {
                consume(batch_document(item)?, &mut observation)?;
                observation.checkpoint().await;
            }
        }
    } else {
        let mut cursor = observation
            .observe(find.session(&mut *session).into_future(), false)
            .await
            .map_err(TransactionLogError::Driver)?;
        while let Some(raw) = observation
            .observe(cursor.stream(session).try_next(), true)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            consume(raw.as_ref(), &mut observation)?;
            observation.checkpoint().await;
        }
    }
    if !metadata_matches(entry_count, last_seq) {
        return Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict,
        ));
    }
    // A known hash/identity conflict stays a failed complete validation even
    // when the structural traversal alone accepts the changed payload.
    if !known_corrupt {
        observation.complete();
    }
    read.complete();
    Ok(LogSummary {
        entry_count,
        encoded_bytes,
        head_hash,
        semantic: None,
    })
}

// formal: core — Preserve the driver error boundary before stored-row validation. | Raw BSON driver result and document discriminant | Read the document discriminant of the borrowed item and report both refusals through the driver error, never as stored corruption. | agent_log_storage::scan::rules::batch_row
fn batch_document(
    item: Result<mongodb::bson::RawBsonRef<'_>, mongodb::bson::error::Error>,
) -> Result<&mongodb::bson::RawDocument, TransactionLogError> {
    // A malformed wire batch is a driver failure, not stored-history corruption
    // eligible for quarantine. Stored row validation still happens in consume.
    batch_row(item.map(|item| item.as_document())).map_err(|refusal| {
        TransactionLogError::Driver(match refusal {
            BatchRefusal::Undecodable(error) => error.into(),
            BatchRefusal::NotADocument => {
                mongodb::error::Error::custom("invalid document in cursor batch")
            }
        })
    })
}

/// Scan every row up to the head in the snapshot of the caller, without pauses.
// formal: core — Scan one log under the physical bounds of a complete scan. | MongoDB driver | Count the whole scan as one evidence read. | agent_log_storage::scan_telemetry::rules::scan_batch
pub async fn scan_collection<P: ReadPort, F>(
    agent_log: &Collection<Document>,
    counters: Arc<Counters>,
    caller: ScanCaller,
    head: (&AgentId, u64),
    session: &mut ClientSession,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let (agent_id, last_seq) = head;
    let rows = scan_rows::<_, _, P>(
        agent_log,
        agent_id,
        last_seq,
        session,
        ScanOptions::new(true, false),
        scan_batch(caller, COMPLETE_SCAN_BATCH),
        false,
        Scan::new(counters, caller),
        hash_raw,
        visit,
    );
    measure_evidence_read(EvidenceRead::LegacyScan, rows).await
}

impl<A: Sync, P: ReadPort> AgentLogs<'_, A, P> {
    // formal: no decision — Start the accounting of a scan that never pauses.
    pub fn begin_scan(self, caller: ScanCaller) -> Scan {
        Scan::new((self.counters)(), caller)
    }

    /// Scan every row up to the head, counted for its caller. `modes` names the
    /// snapshot and a log that is already known to be damaged.
    // formal: core — Scan the log of this store with its own pauses and digest. | MongoDB driver and cooperative observer | Count the whole scan as one evidence read. | agent_log_storage::scan_telemetry::rules::scan_batch
    pub async fn scan<F>(
        self,
        caller: ScanCaller,
        head: (&AgentId, u64),
        session: &mut ClientSession,
        modes: (bool, bool),
        visit: F,
    ) -> Result<LogSummary, TransactionLogError>
    where
        F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
    {
        let (agent_id, last_seq) = head;
        let (snapshot, known_corrupt) = modes;
        let observation =
            Scan::from_parts((self.counters)(), caller, self.cooperation, MonotonicClock);
        let rows = scan_rows::<_, _, P>(
            self.agent_log,
            agent_id,
            last_seq,
            session,
            ScanOptions::new(snapshot, self.cooperation.enabled),
            scan_batch(caller, COMPLETE_SCAN_BATCH),
            known_corrupt,
            observation,
            self.hash_head,
            visit,
        );
        measure_evidence_read(EvidenceRead::LegacyScan, rows).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, RawBsonRef};

    #[test]
    fn batch_documents_borrow_rows_and_classify_invalid_wire_items_as_driver_errors() {
        let raw = RawDocumentBuf::from_bytes(doc! { "seq": 1 }.to_vec().unwrap()).unwrap();
        let borrowed = batch_document(Ok(RawBsonRef::Document(&raw))).unwrap();
        assert!(std::ptr::eq(borrowed, raw.as_ref()));
        let decode_error =
            <mongodb::bson::error::Error as serde::de::Error>::custom("malformed wire item");
        for item in [Ok(RawBsonRef::Null), Err(decode_error)] {
            assert!(matches!(
                batch_document(item),
                Err(TransactionLogError::Driver(_))
            ));
        }
    }
}
