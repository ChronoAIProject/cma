//! Bounded turn seeks and source pages. No request walks from sequence zero.
use super::{
    page,
    rules::{
        last_turn, page_agent, page_next, page_span, page_watermark, turn_allowance, turn_follows,
        turn_rows, visible_turn, PageAgent, PageNext, TurnRows,
    },
    snapshot_format, transcript_format, LegacyPages,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reader_rules::{authorized_end, bounded_read_bytes},
    agent_log_reads::{integrity::validate_prefix, transaction_error},
    agent_log_segments::{
        capture::{self, CaptureMode, CapturedLog},
        evidence::{read_evidence, EvidenceRecord},
        projection,
        transcript_materialize::{append, header::metadata_matches, TranscriptHeaderRequest},
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogTurnFacts, AgentTranscript,
    AgentTranscriptPage, AgentTranscriptPageRequest, AgentTranscriptTurn,
};
use mongodb::{
    bson::doc,
    options::{Hint, ReadConcern},
    ClientSession,
};

const MAX_PAGE: u16 = 32;
const MAX_COMPATIBILITY_ROWS: u64 = 200;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

// formal: core — Load the header request's selected points on the original session. | MongoDB driver and Layer 2 turn facts | Validate the facts before their rows are read, and project them at the watermark. | agent_log_segments::transcript_materialize::rules::header_points
async fn read_header<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    session: &mut ClientSession,
    facts: &AgentLogTurnFacts,
    watermark: u64,
) -> Result<AgentTranscriptTurn, SandboxStoreError> {
    let header = TranscriptHeaderRequest::new(facts, source.through())?;
    let rows = points(store, source, session, header.source_points()).await?;
    header.materialize(&rows, watermark)
}

// formal: core — Read every visible turn whole, within the compatibility rows and bytes. | JSON serialization and MongoDB driver | Count the rows before the header is read, and give each turn only the bytes that remain. | agent_log_segment_reads::rules::turn_rows
pub async fn complete<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTranscript>, SandboxStoreError> {
    let (current, segmented) = transcript_format(store, agent, session).await?;
    if !segmented {
        return Ok(None);
    }
    let watermark = agent.conversation.last_seq;
    let source = capture::capture(store, &current, session, CaptureMode::Snapshot)
        .await
        .map_err(transaction_error)?;
    let mut result = AgentTranscript {
        agent_id: agent.id.clone(),
        through_seq: watermark,
        turns: vec![],
    };
    let mut turn = next_turn(store, &source, session, 0).await?;
    let mut rows = 0;
    let mut bytes = encoded(&result)?;
    while let Some(facts) = turn.filter(|facts| visible_turn(facts.turn_sequence, watermark)) {
        let end;
        (end, rows) = match turn_rows(
            rows,
            facts.turn_sequence,
            facts.owner_sequence,
            facts.end_sequence,
            watermark,
            MAX_COMPATIBILITY_ROWS,
        ) {
            TurnRows::Corrupt => return Err(corrupt()),
            TurnRows::Exceeded => return Err(SandboxStoreError::InvalidPage),
            TurnRows::Read { end, rows } => (end, rows),
        };
        let mut after = facts.turn_sequence - 1;
        let mut value = read_header(store, &source, session, &facts, watermark).await?;
        let available = turn_allowance(bytes, result.turns.len(), MAX_BYTES)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        if bounded_read_bytes(0, encoded(&value)?, available).is_none() {
            return Err(SandboxStoreError::AgentLogCapacityExceeded);
        }
        while after < end {
            let through = authorized_end(after, end, MAX_PAGE);
            let entries = points(
                store,
                &source,
                session,
                &(after + 1..=through).collect::<Vec<_>>(),
            )
            .await?;
            let count = entries.len();
            if append(&facts, &mut value, entries, available)? != count {
                return Err(SandboxStoreError::AgentLogCapacityExceeded);
            }
            after = through;
        }
        let used = bounded_read_bytes(0, encoded(&value)?, available)
            .ok_or(SandboxStoreError::InvalidPage)?;
        bytes = MAX_BYTES - (available - used);
        let sequence = facts.turn_sequence;
        result.turns.push(value);
        turn = next_turn(store, &source, session, sequence).await?;
    }
    Ok(Some(result))
}

#[doc(hidden)]
// formal: blocked — Measure the encoded value. | serde_json | No choice here. Decided by agent_log_reader_rules::bounded_read_bytes from this size. | agent_log_segment_reads::a_page_measures_the_bytes_of_its_encoded_value
pub fn encoded(value: &impl serde::Serialize) -> Result<usize, SandboxStoreError> {
    Ok(serde_json::to_vec(value).map_err(|_| corrupt())?.len())
}

/// Cursor is (turn sequence, last source sequence). A fixed high-water mark is
/// required on continuations; later appends cannot extend the returned prefix.
// formal: core — Read one page of one visible turn from the authorized prefix. | MongoDB driver and Layer 2 page request | Fix the watermark before any read, bind the stored Agent before its format, and leave a legacy log to its own reader. | agent_log_segment_reads::rules::page_span
pub async fn page_with_capture<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
    request: &AgentTranscriptPageRequest,
    capture_mode: CaptureMode,
    legacy: LegacyPages<A>,
) -> Result<Option<AgentTranscriptPage>, SandboxStoreError> {
    request
        .validate()
        .map_err(|_| SandboxStoreError::InvalidPage)?;
    let export = capture_mode == CaptureMode::PrivacyExport;
    let watermark = page_watermark(request.through, agent.conversation.last_seq, export)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let (current, segmented) = snapshot_format(store, agent, session).await?;
    match page_agent(
        &current,
        agent,
        <Agent as PartialEq>::eq,
        |agent: &Agent| agent.conversation.last_seq,
        export,
    ) {
        PageAgent::Conflict => return Err(SandboxStoreError::SequenceConflict),
        PageAgent::Later => validate_prefix(&current, agent)?,
        PageAgent::Unchanged => {}
    }
    if !segmented {
        return if export {
            (legacy.export)(store.application, agent, session, request).await
        } else {
            (legacy.page)(store.application, &current, session, request, watermark).await
        };
    }
    let source = capture::capture(store, &current, session, capture_mode)
        .await
        .map_err(transaction_error)?;
    let facts = if let Some(turn) = request.turn {
        Some(turn_at(store, &source, session, turn).await?)
    } else {
        next_turn(store, &source, session, 0)
            .await?
            .filter(|turn| visible_turn(turn.turn_sequence, watermark))
    };
    let mut transcript = AgentTranscript {
        agent_id: agent.id.clone(),
        through_seq: watermark,
        turns: vec![],
    };
    let Some(facts) = facts else {
        return Ok(Some(AgentTranscriptPage {
            transcript,
            next: None,
        }));
    };
    let span = page_span(
        facts.turn_sequence,
        facts.owner_sequence,
        facts.end_sequence,
        watermark,
        request.after,
        request.limit,
    )
    .ok_or(SandboxStoreError::InvalidPage)?;
    let mut value = read_header(store, &source, session, &facts, watermark).await?;
    if span.continued {
        value.messages.clear();
    }
    let entries = page::points(store, &source, session, span.after, span.through).await?;
    let admitted = append(&facts, &mut value, entries, MAX_BYTES)?;
    let next = match page_next(span.after, admitted as u64, span.end) {
        PageNext::Exceeded => return Err(SandboxStoreError::AgentLogCapacityExceeded),
        PageNext::Rows(through) => Some((facts.turn_sequence, through)),
        PageNext::Turn => next_turn(store, &source, session, facts.turn_sequence)
            .await?
            .filter(|next| visible_turn(next.turn_sequence, watermark))
            .map(|next| (next.turn_sequence, next.turn_sequence - 1)),
    }
    .map(|(turn, after)| AgentTranscriptPageRequest {
        turn: Some(turn),
        after: Some(after),
        through: Some(watermark),
        limit: request.limit,
    });
    transcript.turns.push(value);
    Ok(Some(AgentTranscriptPage { transcript, next }))
}

// formal: core — Seek the next stored turn through its own index. | BSON and MongoDB driver | Read the first turn after the position on this snapshot, and refuse a missing one that the projection knows. | agent_log_segment_reads::rules::turn_follows
async fn next_turn<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    session: &mut ClientSession,
    after: u64,
) -> Result<Option<AgentLogTurnFacts>, SandboxStoreError> {
    let head = source.active_head();
    let row = store
        .segments
        .evidence
        .find_one(doc! {
            "agent_id":&head.agent_id,"incarnation":&head.incarnation,
            "evidence_generation":&head.evidence_generation,"kind":"turn",
            "record.facts.turn_sequence":{"$gt":after as i64},
        })
        .sort(doc! {"record.facts.turn_sequence":1,"entity_key":1})
        .hint(Hint::Name("agent_log_evidence_turn".into()))
        .max_time(std::time::Duration::from_secs(2))
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(row) = row else {
        if !last_turn(source.projection().latest_turn, after) {
            return Err(corrupt());
        }
        return Ok(None);
    };
    let key = row.get_str("entity_key").map_err(|_| corrupt())?.to_owned();
    let EvidenceRecord::Turn { facts } = read_evidence(head, "turn", &key, row)? else {
        return Err(corrupt());
    };
    if !turn_follows(facts.turn_sequence, facts.previous_turn, after) {
        return Err(corrupt());
    }
    Ok(Some(*facts))
}

// formal: core — Read exactly the requested turn. | MongoDB driver | An absent or different turn is damage, because the cursor came from this log. | agent_log_segments::transcript_materialize::header::metadata_matches
async fn turn_at<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    session: &mut ClientSession,
    turn: u64,
) -> Result<AgentLogTurnFacts, SandboxStoreError> {
    let Some(EvidenceRecord::Turn { facts }) = projection::stored::evidence(
        store,
        source.active_head(),
        "turn",
        &turn.to_string(),
        session,
    )
    .await
    .map_err(transaction_error)?
    else {
        return Err(corrupt());
    };
    if !metadata_matches(turn, facts.turn_sequence) {
        return Err(corrupt());
    }
    Ok(*facts)
}

// formal: core — Read the captured points on the same snapshot. | agent_log_segments::capture::rules::snapshot_matches
async fn points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    session: &mut ClientSession,
    sequences: &[u64],
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    capture::points(store, source, sequences, session, CaptureMode::Snapshot)
        .await
        .map_err(transaction_error)
}

// formal: no decision — Return the original refusal of mismatched transcript evidence.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("transcript evidence does not match its certified source".into())
}
