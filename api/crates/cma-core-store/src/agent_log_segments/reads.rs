use super::{
    corrupt, read_format,
    read_observation::{ReadObservation, ReadPort},
    source_keys, Head, Seal, TransactionLogError, MAX_BYTES, MAX_ENTRIES,
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_reader_rules::{
        charge_segment_row, permits_segment_scan, retained_turn_in_range, SourceRow,
    },
    agent_log_storage::{agent_log_document, segment_source_rows, QUARANTINE_FIELD},
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{doc, Binary, Document, RawDocumentBuf},
    ClientSession, Database,
};
use std::sync::atomic::AtomicBool;

type Result<T> = std::result::Result<T, TransactionLogError>;

const AGENT_LOG: &str = "agent_log";

pub mod certified;
pub mod metadata;
pub mod range;
pub mod routing;
pub mod scan;
pub mod source;

use metadata::{
    containing_from, read_head_inner, seal_at_from, validate_seal_metadata_row,
    validate_unsealed_creation,
};
use std::marker::PhantomData;
use std::ops::RangeInclusive;

pub struct LogRange {
    pub after: u64,
    pub through: u64,
    pub limit: u16,
}

pub struct PrefetchedTail {
    pub active_proof: Option<Option<Document>>,
    pub prev_seal: Option<Option<Document>>,
    pub witness: Option<Option<RawDocumentBuf>>,
    pub source_keys_proved: bool,
}

// formal: core — Read the certified page with the original storage and prefetch values. | MongoDB driver | Supply the original handles and prefetched rows to the certified page plan. | agent_log_segments::reads::range::segment_page
#[allow(clippy::too_many_arguments)]
pub async fn visit_range_from<P: ReadPort, F>(
    db: &Database,
    index_cache: Option<&AtomicBool>,
    head: &Head,
    range: LogRange,
    session: &mut ClientSession,
    snapshot: bool,
    active_leaves: Option<&Binary>,
    prefetched_prev_seal: Option<Option<Document>>,
    prefetched_witness: Option<Option<RawDocumentBuf>>,
    source_keys_proved: bool,
    visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let mut reader = MongoRangeReads::<P> {
        db,
        index_cache,
        head,
        session,
        snapshot,
        previous_seal: prefetched_prev_seal,
        witness: prefetched_witness,
        port: PhantomData,
    };
    routing::visit_with_reader(
        &mut reader,
        head,
        range,
        active_leaves,
        source_keys_proved,
        visit,
    )
    .await
}

struct MongoRangeReads<'a, P> {
    db: &'a Database,
    index_cache: Option<&'a AtomicBool>,
    head: &'a Head,
    session: &'a mut ClientSession,
    snapshot: bool,
    previous_seal: Option<Option<Document>>,
    witness: Option<Option<RawDocumentBuf>>,
    port: PhantomData<P>,
}

impl<P: ReadPort> routing::RangeReads for MongoRangeReads<'_, P> {
    // formal: core — Prove the original source keys on the caller's snapshot. | MongoDB driver | Qualify the index and prove that no source row lies outside the captured range. | agent_log_segments::source_keys::rules::source_index_plan
    async fn prove_source_keys(&mut self) -> Result<()> {
        source_keys::prove::<P>(
            self.db,
            self.index_cache,
            self.head,
            self.session,
            self.snapshot,
            None,
            None,
        )
        .await
    }

    // formal: core — Read the original seal containing the selected position. | MongoDB driver | Select the seal by its range and check both of its neighbors. | agent_log_segments::reads::metadata::seals::containing_neighbors
    async fn containing_seal(&mut self, position: i64) -> Result<Seal> {
        containing_from::<P>(
            self.db,
            self.head,
            position,
            self.session,
            self.snapshot,
            None,
        )
        .await
    }

    // formal: core — Check the prefetched or stored predecessor against the same captured head. | BSON and MongoDB driver | Validate the predecessor's own row, then require that it ends where the active segment starts. | rules::segment_link
    async fn check_predecessor(&mut self, ordinal: i64) -> Result<()> {
        let previous = match self.previous_seal.take() {
            Some(row) => validate_seal_metadata_row(self.head, ordinal, row.ok_or_else(corrupt)?)?,
            None => {
                seal_at_from::<P>(
                    self.db,
                    self.head,
                    ordinal,
                    self.session,
                    self.snapshot,
                    None,
                )
                .await?
            }
        };
        previous.precedes(self.head)?;
        Ok(())
    }

    // formal: core — Reuse only a successful validation of the original tail witness. | raw BSON | Treat a missing or refused witness as absent, so the row is read again. | agent_log_segments::reads::source::check_source_row
    fn prefetched_tail_matches(&self, proof: &Binary) -> bool {
        self.witness
            .as_ref()
            .and_then(Option::as_ref)
            .is_some_and(|raw| verify_tail_witness(self.head, proof, raw).is_ok())
    }

    // formal: core — Forward the selected range and proof on the original caller session. | MongoDB driver | Pass the selected range and its proof unchanged. | agent_log_reader_rules::permits_segment_scan
    async fn scan<F>(
        &mut self,
        range: RangeInclusive<i64>,
        proof: Option<(&Binary, i64)>,
        visit: &mut F,
    ) -> Result<i64>
    where
        F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
    {
        scan_rows::<P, _>(
            self.db,
            self.head,
            range,
            proof,
            self.session,
            self.snapshot,
            visit,
        )
        .await
    }
}

// formal: core — Check the exact original tail leaf at the stored offset. | BSON and SHA-256 | Check the owner, last position and size before comparing the leaf at its offset. | agent_log_segments::reads::source::check_source_row
pub fn verify_tail_witness(head: &Head, leaves: &Binary, raw: &RawDocumentBuf) -> Result<()> {
    let entry = read_entry(&Document::try_from(raw).map_err(|_| corrupt())?)?;
    validate_source_row(head, &entry, head.last_seq, head.last_seq)?;
    let size = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
    charge_segment_row(0, size, MAX_BYTES).ok_or_else(corrupt)?;
    scan::check_original_leaf(head, head.last_seq, raw, leaves, head.active_start_seq)
}

// formal: core — Preserve the original source-position and creation refusal mapping. | layer2_core AgentLogEntry | Report a wrong position as a sequence conflict and a wrong creation row as corrupt. | agent_log_segments::reads::source::check_source_row
pub fn validate_source_row(
    head: &Head,
    entry: &AgentLogEntry,
    expected: i64,
    end: i64,
) -> Result<()> {
    match source::check_source_row(&head.agent_id, source_observation(entry), expected, end) {
        SourceRow::Accepted => Ok(()),
        SourceRow::SequenceConflict => Err(SandboxStoreError::SequenceConflict.into()),
        SourceRow::InvalidCreation => Err(corrupt().into()),
    }
}

// formal: no decision — Project the decoded owner, position and event into the view that the source-row rules read.
fn source_observation(entry: &AgentLogEntry) -> source::DecodedSource<'_> {
    let event = match &entry.kind {
        AgentLogKind::Created { .. } => source::SourceEvent::Created,
        AgentLogKind::TurnStarted { turn_sequence, .. } => {
            source::SourceEvent::TurnStarted(*turn_sequence)
        }
        _ => source::SourceEvent::Other,
    };
    source::DecodedSource {
        agent: entry.agent_id.as_str(),
        sequence: entry.seq,
        event,
    }
}

// formal: core — Bind the original bounded cursor and observation to the exact source-row scan. | MongoDB driver | Refuse a range above the segment limit before the query, then check every returned row. | agent_log_reader_rules::permits_segment_scan
async fn scan_rows<P: ReadPort, F>(
    db: &Database,
    head: &Head,
    range: std::ops::RangeInclusive<i64>,
    proof: Option<(&Binary, i64)>,
    session: &mut ClientSession,
    snapshot: bool,
    visit: &mut F,
) -> Result<i64>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let (start, end) = (*range.start(), *range.end());
    if !permits_segment_scan(start, end, MAX_ENTRIES) {
        return Err(corrupt().into());
    }
    let collection = majority_collection::<RawDocumentBuf>(db, AGENT_LOG);
    let read = P::find(collection.name());
    let find = segment_source_rows(&collection, &head.agent_id, start, end, snapshot);
    let cursor = find
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let mut rows = MongoSegmentRows::<P> {
        cursor,
        session,
        read,
    };
    scan::consume_rows(&mut rows, head, range, proof, visit).await
}

struct MongoSegmentRows<'a, P: ReadPort> {
    cursor: mongodb::SessionCursor<RawDocumentBuf>,
    session: &'a mut ClientSession,
    read: P::Observation,
}

impl<P: ReadPort> scan::SegmentRows for MongoSegmentRows<'_, P> {
    // formal: no decision — Advance the original observed MongoDB cursor on its caller's session.
    async fn next(&mut self) -> Result<Option<RawDocumentBuf>> {
        self.read
            .next_in_session(&mut self.cursor, self.session)
            .await
            .map_err(TransactionLogError::Driver)
    }

    // formal: no decision — Complete the original scan observation.
    fn complete(&mut self) {
        self.read.complete();
    }
}
/// Verify just the durable turn's original start in the caller's snapshot.
/// No projection output, observation lease, or execution store is opened.
// formal: core — Keep the certified Head and exact original turn-start witness on this snapshot. | MongoDB driver and layer2_core Agent | Refuse a quarantined Agent and a Turn outside the log, then require the original start row. | agent_log_reader_rules::retained_turn_in_range
pub async fn retained_turn<P: ReadPort>(
    db: &Database,
    aggregate: &Document,
    turn: u64,
    session: &mut ClientSession,
) -> Result<bool> {
    let agent = P::read_agent(aggregate)?;
    if aggregate.contains_key(QUARANTINE_FIELD) {
        return Err(corrupt().into());
    }
    if !retained_turn_in_range(turn, agent.conversation.last_seq) {
        return Ok(false);
    }
    let entry = if read_format(aggregate)?.is_some() {
        let head =
            read_head_inner::<P>(db, None, aggregate, session, true, None, None, None).await?;
        let mut entry = None;
        visit_range_from::<P, _>(
            db,
            None,
            &head,
            LogRange {
                after: turn - 1,
                through: turn,
                limit: 1,
            },
            session,
            true,
            None,
            None,
            None,
            true,
            |row| {
                entry = Some(row);
                Ok(())
            },
        )
        .await?;
        entry
    } else {
        validate_unsealed_creation::<P>(db, &agent, session, true, None).await?;
        let rows = majority_collection(db, AGENT_LOG);
        agent_log_document(&rows, &log_id(&agent.id, turn), true)
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?
            .as_ref()
            .map(read_entry)
            .transpose()?
    };
    Ok(validate_turn_witness(
        agent.id.as_str(),
        turn,
        entry.as_ref(),
    ))
}

// formal: core — Qualify the optional original decoded witness for this Agent and turn. | layer2_core AgentLogEntry | Accept only the start row of this Agent and Turn. | agent_log_segments::reads::source::turn_witness
pub fn validate_turn_witness(agent: &str, turn: u64, entry: Option<&AgentLogEntry>) -> bool {
    source::turn_witness(agent, turn, entry.map(source_observation))
}
