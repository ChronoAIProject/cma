use super::{
    corrupt, digest, read_format,
    read_observation::{ReadObservation, ReadPort},
    source_keys, Head, Seal, TransactionLogError, MAX_BYTES, MAX_ENTRIES, MAX_SEQUENCE,
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_reader_rules::{
        charge_segment_row, permits_segment_scan, requested_row, retained_turn_in_range, SourceRow,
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

pub mod metadata;
pub mod range;
pub mod source;

use metadata::{containing_from, read_head_inner, seal_at_from, validate_unsealed_creation};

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

// formal: open — Preserve exact source range, seal order and original active-tail readback.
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
    mut visit: F,
) -> Result<()>
where
    F: FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
{
    let (after, end) = match range::segment_page(
        range.after,
        range.through,
        range.limit,
        head.last_seq,
        MAX_SEQUENCE,
    ) {
        range::SegmentPage::Overflow => return Err(corrupt().into()),
        range::SegmentPage::Conflict => return Err(SandboxStoreError::SequenceConflict.into()),
        range::SegmentPage::Read { after, end } => (after, end),
    };
    // A retained head can outlive source writes in the same transaction.
    if !source_keys_proved {
        source_keys::prove::<P>(db, index_cache, head, session, snapshot, None, None).await?;
    }
    let mut next = after + 1;
    while next <= end && next < head.active_start_seq {
        let seal = containing_from::<P>(db, head, next, session, snapshot, None).await?;
        let stop = end.min(seal.end_seq);
        scan_rows::<P, _>(
            db,
            head,
            next..=stop,
            Some((&seal.leaf_digests, seal.start_seq)),
            session,
            snapshot,
            &mut visit,
        )
        .await?;
        next = stop + 1;
    }
    if next <= end || after == end {
        if head.active_ordinal > 0 {
            let previous = match prefetched_prev_seal {
                Some(row) => {
                    let seal = Seal::read(row.ok_or_else(corrupt)?)?;
                    if seal.agent_id != head.agent_id
                        || seal.incarnation != head.incarnation
                        || seal.ordinal != head.active_ordinal - 1
                    {
                        return Err(corrupt().into());
                    }
                    seal
                }
                None => {
                    seal_at_from::<P>(db, head, head.active_ordinal - 1, session, snapshot, None)
                        .await?
                }
            };
            previous.precedes(head)?;
        }
        let mut selected = |entry: AgentLogEntry| {
            if requested_row(after as u64, end as u64, entry.seq) {
                visit(entry)?;
            }
            Ok(())
        };
        if let Some(leaves) = active_leaves {
            if head.active_count > 0 {
                if next > end {
                    if let Some(Some(raw)) = prefetched_witness {
                        if verify_tail_witness(head, leaves, &raw).is_ok() {
                            return Ok(());
                        }
                    }
                }
                // An empty page still witnesses the current original tail row.
                let selected_range = if next <= end {
                    next..=end
                } else {
                    head.last_seq..=head.last_seq
                };
                scan_rows::<P, _>(
                    db,
                    head,
                    selected_range,
                    Some((leaves, head.active_start_seq)),
                    session,
                    snapshot,
                    &mut selected,
                )
                .await?;
            }
            return Ok(());
        }
        let bytes = if head.active_count == 0 {
            0
        } else {
            scan_rows::<P, _>(
                db,
                head,
                head.active_start_seq..=head.last_seq,
                None,
                session,
                snapshot,
                &mut selected,
            )
            .await?
        };
        if bytes != head.active_bytes {
            return Err(corrupt().into());
        }
    }
    Ok(())
}

// formal: open — Check the exact original tail leaf at the stored offset.
fn verify_tail_witness(head: &Head, leaves: &Binary, raw: &RawDocumentBuf) -> Result<()> {
    let entry = read_entry(&Document::try_from(raw).map_err(|_| corrupt())?)?;
    validate_source_row(head, &entry, head.last_seq, head.last_seq)?;
    let size = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
    charge_segment_row(0, size, MAX_BYTES).ok_or_else(corrupt)?;
    let actual = digest::leaf(
        &head.agent_id,
        &head.incarnation,
        head.last_seq,
        raw.as_bytes(),
    );
    digest::check_leaf(leaves, head.last_seq - head.active_start_seq, &actual)?;
    Ok(())
}

// formal: core — Preserve the original source-position and creation refusal mapping. | layer2_core AgentLogEntry | reads::source::check_source_row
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

// formal: core — Supply the exact decoded source and the event fields used for custody. | layer2_core AgentLogEntry | reads::source::check_source_row, reads::source::turn_witness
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

// formal: open — Bind bounded driver scans to original source rows, leaf offsets and completion.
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
    let mut read = P::find(collection.name());
    let find = segment_source_rows(&collection, &head.agent_id, start, end, snapshot);
    let mut cursor = find
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let mut expected = start;
    let mut bytes = 0_i64;
    while let Some(raw) = read
        .next_in_session(&mut cursor, session)
        .await
        .map_err(TransactionLogError::Driver)?
    {
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        validate_source_row(head, &entry, expected, end)?;
        let size = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, size, MAX_BYTES).ok_or_else(corrupt)?;
        if let Some((leaves, first)) = proof {
            let actual = digest::leaf(&head.agent_id, &head.incarnation, expected, raw.as_bytes());
            digest::check_leaf(leaves, expected - first, &actual)?;
        }
        visit(entry)?;
        expected += 1;
    }
    if expected != end + 1 {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    read.complete();
    Ok(bytes)
}

/// Verify just the durable turn's original start in the caller's snapshot.
/// No projection output, observation lease, or execution store is opened.
// formal: core — Keep the certified Head and exact original turn-start witness on this snapshot. | MongoDB driver and layer2_core Agent | retained_turn_in_range, reads::source::turn_witness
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

// formal: core — Qualify the optional original decoded witness for this Agent and turn. | layer2_core AgentLogEntry | reads::source::turn_witness
pub fn validate_turn_witness(agent: &str, turn: u64, entry: Option<&AgentLogEntry>) -> bool {
    source::turn_witness(agent, turn, entry.map(source_observation))
}
