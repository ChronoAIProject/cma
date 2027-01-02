//! Append-only finalized measured batches, derived from one source snapshot.
use super::{
    backfill::IndexedBackfillTransactions,
    preview::{custody_samples, Positions, MAX_ROWS},
    reader::IndexedReader,
    root_store::{store_error, TransactionError},
    CaptureError,
};
use crate::{
    measured_index_backfill_rules::measured_index_backfill_epoch,
    measured_index_reader_rules::measured_index_support_window,
    measured_ledger_rules::{
        measured_ledger_append_admission, measured_ledger_correction_key,
        measured_ledger_event_predecessor, measured_ledger_event_reaches,
        measured_ledger_exact_coordinate, measured_ledger_history_bytes,
        measured_ledger_history_row, measured_ledger_interval_bounds,
        measured_ledger_lifecycle_identity, measured_ledger_lifecycle_tip,
        measured_ledger_scan_start, measured_ledger_schema, measured_ledger_scope,
        measured_ledger_search_next, measured_ledger_search_probe, measured_ledger_window_seconds,
        CorrectionKey, LedgerBatchSchema, LedgerEventSearch, LedgerPosition, LedgerSubject,
    },
    sandbox_metrics::measured_evidence::batch::{
        CorrectionReference, EvidenceScope, FrozenEvidence,
    },
    sandbox_usage::{SandboxUsage, UsageEvent},
};
use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const MAX_HISTORY: usize = 4096;
const MAX_REVISIONS: usize = 128;
pub const MAX_BATCH_PAYLOAD: usize = 8 * 1024 * 1024;
pub const MAX_HISTORY_BYTES: usize = 16 * 1024 * 1024;
#[path = "ledger/interval_admission.rs"]
mod interval_admission;
#[path = "ledger/period.rs"]
mod period;
pub use period::{ExactPeriodReadRequest, PeriodReadRequest, SelectedWindow};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreezeRequest {
    pub scope: EvidenceScope,
    pub source_cutoff_ms: u64,
    pub correction_of: Option<CorrectionReference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub scope: EvidenceScope,
    pub revision: u64,
}

pub type ReadLegacyPositions = for<'a> fn(
    &'a Database,
    &'a mut ClientSession,
    usize,
) -> BoxFuture<'a, Result<Positions, CaptureError>>;

pub struct LedgerSources<'a> {
    pub database: &'a Database,
    pub rows: &'a Collection<Document>,
    pub indexed_batches: fn(&Database) -> Collection<Document>,
    pub manifests: &'static str,
    pub usage_states: &'static str,
    pub usage_events: &'static str,
    pub decode_state: fn(&Document) -> Result<SandboxUsage, CaptureError>,
    pub decode_event: fn(&Document) -> Result<UsageEvent, CaptureError>,
    pub legacy_positions: ReadLegacyPositions,
    pub confirmed_retry: fn(&mongodb::error::Error) -> bool,
}

pub struct MeasuredLedger<'a, T> {
    pub sources: LedgerSources<'a>,
    pub indexed: Option<IndexedReader<'a>>,
    pub transactions: T,
}

impl<T: IndexedBackfillTransactions> MeasuredLedger<'_, T> {
    // formal: core — MongoDB snapshot creation and guarded publication use the freeze admission rules with the original history limit. | measured_ledger_rules::measured_ledger_append_admission
    pub async fn freeze(&self, request: FreezeRequest) -> Result<FrozenEvidence, CaptureError> {
        self.freeze_with_history_limit(request, MAX_HISTORY_BYTES)
            .await
    }

    // formal: core — MongoDB snapshot reads and writes call measured_ledger_correction_key and measured_ledger_append_admission before publication. | measured_ledger_rules::measured_ledger_append_admission
    pub async fn freeze_with_history_limit(
        &self,
        request: FreezeRequest,
        history_limit: usize,
    ) -> Result<FrozenEvidence, CaptureError> {
        let stream_id = request
            .scope
            .stream_id()
            .map_err(|_| CaptureError::Corrupt)?;
        let mut session = self
            .sources
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let (history, history_bytes) = self
            .history(&stream_id, &request.scope, &mut session)
            .await?;
        let target = match &request.correction_of {
            None => 1,
            Some(reference) => {
                let retained = history
                    .iter()
                    .find(|entry| {
                        measured_ledger_correction_key(
                            Some(reference.ledger_key()),
                            Some(CorrectionKey {
                                evidence_id: entry.evidence_id(),
                                digest: entry.evidence_sha256(),
                            }),
                        )
                    })
                    .ok_or(CaptureError::Unavailable)?;
                measured_index_backfill_epoch(Some(retained.revision()))
                    .ok_or(CaptureError::Unavailable)?
            }
        };
        if let Some(stored) = history
            .iter()
            .find(|entry| measured_ledger_exact_coordinate(entry.revision(), target))
        {
            if stored.matches_request(
                &request.scope,
                request.source_cutoff_ms,
                request.correction_of.as_ref(),
            ) {
                return Ok(stored.clone());
            }
            return Err(CaptureError::Unavailable);
        }
        let previous = history.last();
        if !measured_ledger_append_admission(
            previous.map(FrozenEvidence::revision),
            target,
            history.len(),
            MAX_REVISIONS,
        ) {
            return Err(CaptureError::Unavailable);
        }
        let positions = match &self.indexed {
            Some(indexed) => {
                indexed
                    .read_scope(&request.scope, request.source_cutoff_ms, &mut session)
                    .await?
            }
            None => {
                (self.sources.legacy_positions)(self.sources.database, &mut session, MAX_ROWS)
                    .await?
            }
        };
        let samples = custody_samples(&positions)?;
        let events = self
            .allocation(&request.scope, request.source_cutoff_ms, &mut session)
            .await?;
        if session.snapshot_time().is_none() {
            return Err(CaptureError::Unavailable);
        }
        let evidence = FrozenEvidence::freeze(
            request.scope,
            request.source_cutoff_ms,
            &samples,
            &events,
            previous,
        )
        .map_err(|_| CaptureError::Unavailable)?;
        if self.indexed.is_some() {
            return self.publish_interval(evidence, history_limit).await;
        }
        let expected = encode(&evidence)?;
        // Preserve replay of every retained revision even after this append.
        checked_history_bytes(
            history_bytes,
            expected
                .get_str("payload")
                .map_err(|_| CaptureError::Corrupt)?
                .len(),
            history_limit,
        )?;
        // The unique immutable stream/revision key serializes concurrent writers.
        // A failed acknowledgement never permits a successor or replaces bytes.
        match self.sources.rows.insert_one(expected.clone()).await {
            Ok(_) => Ok(evidence),
            Err(_) => {
                let retained = self
                    .sources
                    .rows
                    .find_one(doc! {"_id":evidence.evidence_id()})
                    .await
                    .map_err(|_| CaptureError::Unavailable)?;
                if retained.as_ref() == Some(&expected) {
                    Ok(evidence)
                } else {
                    Err(CaptureError::Unavailable)
                }
            }
        }
    }

    // formal: core — MongoDB snapshot history supplies the retained revisions to measured_ledger_exact_coordinate. | measured_ledger_rules::measured_ledger_exact_coordinate
    pub async fn read(&self, request: ReadRequest) -> Result<FrozenEvidence, CaptureError> {
        let stream_id = request
            .scope
            .stream_id()
            .map_err(|_| CaptureError::Corrupt)?;
        let mut session = self
            .sources
            .database
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CaptureError::Unavailable)?;
        let (history, _) = self
            .history(&stream_id, &request.scope, &mut session)
            .await?;
        history
            .into_iter()
            .find(|entry| measured_ledger_exact_coordinate(entry.revision(), request.revision))
            .ok_or(CaptureError::Unavailable)
    }

    // formal: core — MongoDB snapshot history applies measured_ledger_history_row to enabled retained collections. | measured_ledger_rules::measured_ledger_history_row
    async fn history(
        &self,
        stream_id: &str,
        scope: &EvidenceScope,
        session: &mut ClientSession,
    ) -> Result<(Vec<FrozenEvidence>, usize), CaptureError> {
        self.history_at(stream_id, scope, session, true, self.indexed.is_some())
            .await
            .map_err(store_error)
    }

    // formal: core — MongoDB sessions supply retained scope, version, bytes and lineage to measured_ledger_history_row and measured_ledger_scope. | measured_ledger_rules::measured_ledger_history_row
    pub async fn history_at(
        &self,
        stream_id: &str,
        scope: &EvidenceScope,
        session: &mut ClientSession,
        snapshot: bool,
        include_indexed: bool,
    ) -> Result<(Vec<FrozenEvidence>, usize), TransactionError> {
        let mut history = Vec::new();
        let mut bytes = 0;
        let mut collections = vec![(self.sources.rows, 1_i64)];
        let indexed = (self.sources.indexed_batches)(self.sources.database);
        if include_indexed {
            collections.push((&indexed, 2));
        }
        for (rows, version) in collections {
            let mut query = rows
                .find(doc! {"stream_id":stream_id})
                .sort(doc! {"revision":1})
                .limit((MAX_REVISIONS + 1) as i64)
                .max_time(Duration::from_secs(10));
            if snapshot {
                query = query.read_concern(ReadConcern::snapshot());
            }
            let mut cursor = query.session(&mut *session).await?;
            while let Some(row) = cursor.next(&mut *session).await.transpose()? {
                bytes = checked_history_bytes(
                    bytes,
                    row.get_str("payload")
                        .map_err(|_| CaptureError::Corrupt)?
                        .len(),
                    MAX_HISTORY_BYTES,
                )?;
                if !measured_ledger_history_row(
                    row.get_i64("schema_version").ok(),
                    version,
                    history.len(),
                    MAX_REVISIONS,
                ) {
                    return Err(CaptureError::Corrupt.into());
                }
                let entry = decode(&row)?;
                if !measured_ledger_scope(&scope.ledger_scope(), &entry.scope().ledger_scope()) {
                    return Err(CaptureError::Corrupt.into());
                }
                history.push(entry);
            }
        }
        history.sort_by_key(FrozenEvidence::revision);
        let mut previous = None;
        for entry in &history {
            if let Some(prior) = previous {
                entry
                    .validate_successor(prior)
                    .map_err(|_| CaptureError::Corrupt)?;
            } else if !measured_ledger_exact_coordinate(entry.revision(), 1) {
                return Err(CaptureError::Corrupt.into());
            }
            previous = Some(entry);
        }
        Ok((history, bytes))
    }

    // formal: core — MongoDB immutable event observations reach measured_ledger_lifecycle_tip and measured_ledger_search_next on one snapshot. | measured_ledger_rules::measured_ledger_lifecycle_tip
    async fn allocation(
        &self,
        scope: &EvidenceScope,
        cutoff_ms: u64,
        session: &mut ClientSession,
    ) -> Result<Vec<UsageEvent>, CaptureError> {
        use crate::sandbox_metrics::measured_evidence::coverage::SUPPORT_WINDOW_MS;
        let state = self
            .sources
            .database
            .collection::<Document>(self.sources.usage_states)
            .find_one(doc! {"_id":&scope.sandbox_id})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|_| CaptureError::Unavailable)?
            .ok_or(CaptureError::Unavailable)?;
        let state = (self.sources.decode_state)(&state)?;
        let subject = LedgerSubject {
            owner: &scope.owner_id,
            sandbox: &scope.sandbox_id,
        };
        if !measured_ledger_lifecycle_identity(
            &subject,
            &LedgerSubject {
                owner: state.owner.as_str(),
                sandbox: state.sandbox_id.as_str(),
            },
            None,
            state.revision,
        ) {
            return Err(CaptureError::Unavailable);
        }
        let last = self.event(scope, state.revision, session).await?;
        if !measured_ledger_lifecycle_tip(
            &LedgerPosition {
                seconds: state.last_observed_at,
                source_sequence: state.source_seq,
            },
            &LedgerPosition {
                seconds: last.ended_at,
                source_sequence: last.source_seq,
            },
        ) {
            return Err(CaptureError::Corrupt);
        }
        let (start_ms, end_ms) =
            measured_index_support_window(scope.from_ms, scope.to_ms, cutoff_ms, SUPPORT_WINDOW_MS);
        if measured_ledger_event_reaches(
            last.ended_at,
            start_ms,
            LedgerEventSearch::LocatePredecessor,
        )
        .ok_or(CaptureError::Corrupt)?
        {
            return Ok(Vec::new());
        }
        // Lifecycle revisions are contiguous, with monotonic ended_at. Locate a
        // bounded range by exact immutable event IDs, independently of secondary
        // query fields. Include the predecessor to prove the left boundary.
        let mut low = 1;
        let mut high = state.revision;
        while let Some(middle) = measured_ledger_search_probe(low, high) {
            let row = self.event(scope, middle, session).await?;
            (low, high) = measured_ledger_search_next(low, middle, high, row.ended_at, start_ms)
                .ok_or(CaptureError::Corrupt)?;
        }
        let start = measured_ledger_scan_start(low);
        let mut events = Vec::new();
        for revision in start..=state.revision {
            if measured_ledger_history_bytes(events.len(), 1, MAX_HISTORY).is_none() {
                return Err(CaptureError::Unavailable);
            }
            let row = self.event(scope, revision, session).await?;
            let reached =
                measured_ledger_event_reaches(row.ended_at, end_ms, LedgerEventSearch::ReachEnd)
                    .ok_or(CaptureError::Corrupt)?;
            events.push(row);
            if reached {
                break;
            }
        }
        if !measured_ledger_event_predecessor(
            events.first().map(|row| (row.revision, row.ended_at)),
            start_ms,
        ) {
            return Err(CaptureError::Corrupt);
        }
        Ok(events)
    }

    // formal: core — MongoDB BSON lookup and decoding supply the original owner, Sandbox and revision to measured_ledger_lifecycle_identity. | measured_ledger_rules::measured_ledger_lifecycle_identity
    async fn event(
        &self,
        scope: &EvidenceScope,
        revision: u64,
        session: &mut ClientSession,
    ) -> Result<UsageEvent, CaptureError> {
        let id = format!("cma-usage:{}:{}", scope.sandbox_id, revision);
        let row = self
            .sources
            .database
            .collection::<Document>(self.sources.usage_events)
            .find_one(doc! {"_id":id})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(|_| CaptureError::Unavailable)?
            .ok_or(CaptureError::Unavailable)?;
        let event = (self.sources.decode_event)(&row)?;
        if !measured_ledger_lifecycle_identity(
            &LedgerSubject {
                owner: &scope.owner_id,
                sandbox: &scope.sandbox_id,
            },
            &LedgerSubject {
                owner: event.owner.as_str(),
                sandbox: event.sandbox_id.as_str(),
            },
            Some(revision),
            event.revision,
        ) {
            return Err(CaptureError::Corrupt);
        }
        Ok(event)
    }
}

// formal: core — Return the count bounded by the original remaining custody bytes. | measured_ledger_rules::measured_ledger_history_bytes
pub fn checked_history_bytes(
    retained: usize,
    incoming: usize,
    limit: usize,
) -> Result<usize, CaptureError> {
    measured_ledger_history_bytes(retained, incoming, limit).ok_or(CaptureError::Unavailable)
}

// formal: core — Apply the checked payload limit before building the original BSON retention row. | measured_ledger_rules::measured_ledger_history_bytes
fn encode(evidence: &FrozenEvidence) -> Result<Document, CaptureError> {
    let payload = serde_json::to_string(evidence).map_err(|_| CaptureError::Corrupt)?;
    if measured_ledger_history_bytes(0, payload.len(), MAX_BATCH_PAYLOAD).is_none() {
        return Err(CaptureError::Unavailable);
    }
    let scope = evidence.scope();
    let mut document = doc! {
        "_id": evidence.evidence_id(),
        "schema_version": 1_i64,
        "stream_id": scope.stream_id().map_err(|_| CaptureError::Corrupt)?,
        "revision": i64::try_from(evidence.revision()).map_err(|_| CaptureError::Corrupt)?,
        "evidence_sha256": evidence.evidence_sha256(),
        "payload": payload,
    };
    if measured_ledger_exact_coordinate(evidence.revision(), 1) {
        // One immutable initial row claims every allocation second. The unique
        // multikey index rejects overlapping windows atomically, even when two
        // clients independently compute their batches at different snapshots.
        let (first_second, end_second) = measured_ledger_window_seconds(scope.from_ms, scope.to_ms);
        let seconds: Vec<_> = (first_second..end_second).collect();
        document.insert("sandbox_id", &scope.sandbox_id);
        document.insert("window_id", &scope.window_id);
        document.insert("window_seconds", seconds);
    }
    Ok(document)
}
// formal: core — Use the initial revision boundary to decide when BSON needs the interval claim. | measured_ledger_rules::measured_ledger_exact_coordinate
fn encode_interval(evidence: &FrozenEvidence) -> Result<Document, CaptureError> {
    let mut document = encode(evidence)?;
    document.insert("schema_version", 2_i64);
    if measured_ledger_exact_coordinate(evidence.revision(), 1) {
        document.remove("window_seconds");
        let (from_ms, to_ms, _, _) =
            measured_ledger_interval_bounds(evidence.scope().from_ms, evidence.scope().to_ms)
                .ok_or(CaptureError::Corrupt)?;
        document.insert("from_ms", from_ms);
        document.insert("to_ms", to_ms);
    }
    Ok(document)
}

// formal: core — Apply the original version rule to the BSON row before verifying the exact canonical document. | measured_ledger_rules::measured_ledger_schema
pub fn decode(row: &Document) -> Result<FrozenEvidence, CaptureError> {
    let payload = row.get_str("payload").map_err(|_| CaptureError::Corrupt)?;
    if measured_ledger_history_bytes(0, payload.len(), MAX_BATCH_PAYLOAD).is_none() {
        return Err(CaptureError::Corrupt);
    }
    let evidence = FrozenEvidence::decode(payload.as_bytes()).map_err(|_| CaptureError::Corrupt)?;
    let expected = match measured_ledger_schema(row.get_i64("schema_version").ok())
        .ok_or(CaptureError::Corrupt)?
    {
        LedgerBatchSchema::Fixed => encode(&evidence)?,
        LedgerBatchSchema::Interval => encode_interval(&evidence)?,
    };
    if expected != *row {
        return Err(CaptureError::Corrupt);
    }
    Ok(evidence)
}
