//! Transaction-local proof for ordinary admission after gated v2 adoption.
//! Read only bounded active state and indexed original evidence, never lifetime text.
use super::{
    capture_legacy::reply_text,
    command_evidence::rules::approval_row_proves,
    corrupt,
    event_views::{completed_turn, owner_text, requested_approval, turn_start},
    evidence::EvidenceRecord,
    projection::{
        stored::{evidence, read},
        validate_projection,
    },
    read_format,
    read_observation::ReadPort,
    reads::{
        certified::{read_head_with_prefetched, visit_range, visit_range_with_agent},
        metadata::PrefetchedHead,
        LogRange, PrefetchedTail,
    },
    transcript_materialize::header::Start,
    writer_commit::{captured_turn, rules::stored_exactly},
    Head, TransactionLogError,
};
use crate::agent_log_segments::log_store::AgentLogs;
use layer2_core::sandbox::{
    agent_io::AnswerContext, Agent, AgentLogEntry, AgentLogProjectionState, AgentLogTurnFacts,
    AgentTitleTranscript, AgentTranscriptRole,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    answer_proved, approval_point, point_range, title_points, title_proved, ApprovalPoint,
    StoredApproval, TitleFacts, TitlePoints,
};

type Result<T> = std::result::Result<T, TransactionLogError>;

pub struct PrefetchedSource {
    pub head: Option<Document>,
    pub projection: Option<Document>,
    pub corrupt_audit: Option<Document>,
    pub active_proof: Option<Option<Document>>,
    pub unexpected_seal: Option<Option<Document>>,
    pub prev_seal: Option<Option<Document>>,
    pub creation: Option<Option<Document>>,
    pub outside: Option<bool>,
    pub tail_witness: Option<Option<RawDocumentBuf>>,
}

// formal: core — Read the source without prefetched rows. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<(Head, AgentLogProjectionState)>> {
    source_with_prefetched(store, agent, row, None, session).await
}

// formal: core — Certify the source of exactly the expected Agent, and only of a segmented one. | BSON and MongoDB driver | Decode the supplied row, then read the head, the projection and the active tail on the caller's transaction. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn source_with_prefetched<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    prefetched: Option<PrefetchedSource>,
    session: &mut ClientSession,
) -> Result<Option<(Head, AgentLogProjectionState)>> {
    let stored = P::read_agent(row)?;
    if !stored_exactly(Some(&stored), agent, <Agent as PartialEq>::eq) {
        return Err(corrupt().into());
    }
    if read_format(row)?.is_none() {
        return Ok(None);
    }
    store.segments.note_observed();
    let (prefetched_head, prefetched_projection, prefetched_tail) = match prefetched {
        Some(prefetched) => (
            Some(PrefetchedHead {
                head: prefetched.head,
                corrupt_audit: prefetched.corrupt_audit,
                unexpected_seal: prefetched.unexpected_seal,
                creation: prefetched.creation,
                outside: prefetched.outside,
                segments_empty: false,
            }),
            Some(prefetched.projection),
            PrefetchedTail {
                active_proof: prefetched.active_proof,
                prev_seal: prefetched.prev_seal,
                witness: prefetched.tail_witness,
                source_keys_proved: true,
            },
        ),
        None => (
            None,
            None,
            PrefetchedTail {
                active_proof: None,
                prev_seal: None,
                witness: None,
                source_keys_proved: true,
            },
        ),
    };
    let head = read_head_with_prefetched(store, row, session, false, prefetched_head).await?;
    let state = match prefetched_projection {
        Some(row) => validate_projection::<P>(row.ok_or_else(corrupt)?, agent, &head)?,
        None => read(store, agent, &head, session).await?,
    };
    // An empty requested interval still certifies the bounded active tail and
    // its predecessor seal, and rejects unpublished rows beyond the head.
    visit_range_with_agent(
        store,
        &head,
        row,
        prefetched_tail,
        LogRange {
            after: head.last_seq as u64,
            through: head.last_seq as u64,
            limit: 1,
        },
        session,
        false,
        |_| Ok(()),
    )
    .await?;
    Ok(Some((head, state)))
}

// formal: core — Read exactly one position of the certified log. | MongoDB driver | Read the certified range of the one position on the caller's transaction and require its row. | agent_log_segments::ordinary::rules::point_range
pub async fn point<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<AgentLogEntry> {
    let (after, through) = point_range(sequence, head.last_seq as u64).ok_or_else(corrupt)?;
    let mut found = None;
    visit_range(
        store,
        head,
        LogRange {
            after,
            through,
            limit: 1,
        },
        session,
        false,
        |entry| {
            found = Some(entry);
            Ok(())
        },
    )
    .await?;
    found.ok_or_else(|| corrupt().into())
}

#[doc(hidden)]
// formal: blocked — Read the facts of a turn record and of no other. | Stored evidence of Layer 2 types | Another record is corrupt for the callers. | agent_log_ordinary::only_a_turn_and_an_approval_record_are_read
pub fn turn_facts(record: Option<EvidenceRecord>) -> Option<Box<AgentLogTurnFacts>> {
    match record {
        Some(EvidenceRecord::Turn { facts }) => Some(facts),
        _ => None,
    }
}

#[doc(hidden)]
// formal: blocked — Read the stored approval and no other record. | Stored evidence of Layer 2 types | Decided by approval_point from this view. | agent_log_ordinary::only_a_turn_and_an_approval_record_are_read
pub fn stored_approval(record: &Option<EvidenceRecord>) -> Option<StoredApproval<'_>> {
    match record {
        Some(EvidenceRecord::Approval {
            approval_id,
            request_sequence,
            turn_sequence,
            epoch,
        }) => Some(StoredApproval {
            id: approval_id,
            epoch: *epoch,
            request: *request_sequence,
            turn: *turn_sequence,
        }),
        _ => None,
    }
}

#[doc(hidden)]
// formal: blocked — Read what a title needs from the facts of its turn. | Layer 2 turn facts | The last message counts only when the Agent wrote it. Decided by title_points from this view. | agent_log_ordinary::a_title_needs_a_completed_turn
pub fn title_facts(facts: &AgentLogTurnFacts) -> TitleFacts {
    TitleFacts {
        turn: facts.turn_sequence,
        eligible: facts.title_eligible,
        completed: facts.source_completed,
        owner: facts.owner_sequence,
        answer: match facts.last_message {
            Some((sequence, AgentTranscriptRole::Agent, _)) => Some(sequence),
            _ => None,
        },
        end: facts.end_sequence,
    }
}

// formal: core — Name the final answer of the latest turn only from its own three rows. | Layer 2 turn facts and MongoDB driver | Compare the stored facts with the captured ones, then read start, answer and end on the caller's transaction. | agent_log_segments::ordinary::rules::answer_proved
pub async fn answer<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    head: &Head,
    state: &AgentLogProjectionState,
    session: &mut ClientSession,
) -> Result<Option<AnswerContext>> {
    let Some(turn) = state.latest_turn else {
        return Ok(None);
    };
    let record = evidence(store, head, "turn", &turn.to_string(), session).await?;
    let facts = turn_facts(record).ok_or_else(corrupt)?;
    if !stored_exactly(
        captured_turn(state, turn),
        facts.as_ref(),
        <AgentLogTurnFacts as PartialEq>::eq,
    ) {
        return Err(corrupt().into());
    }
    let Some(sequence) = facts.final_answer_sequence() else {
        return Ok(None);
    };
    let start = point(store, head, turn, session).await?;
    let message = point(store, head, sequence, session).await?;
    let end = facts.end_sequence.ok_or_else(corrupt)?;
    let end = point(store, head, end, session).await?;
    if !answer_proved(
        turn,
        turn_start(&start).map(|start| start.sequence),
        reply_text(&message.kind).map(|text| text.trim().as_bytes()),
        completed_turn(&end).map(|(turn, _)| turn),
    ) {
        return Err(corrupt().into());
    }
    Ok(Some(AnswerContext {
        turn_sequence: turn,
        answer_sequence: sequence,
    }))
}

// formal: core — Return a requested approval only while it is current in the active turn. | MongoDB driver | Certify the source on the caller's transaction, then read the approval record and its own request row. | agent_log_segments::ordinary::rules::approval_point
pub async fn approval<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    approval_id: &str,
    session: &mut ClientSession,
) -> Result<Option<Option<AgentLogEntry>>> {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
    let Some((head, state)) = source(store, agent, &row, session).await? else {
        return Ok(None);
    };
    let record = evidence(store, &head, "approval", approval_id, session).await?;
    let Some(stored) = stored_approval(&record) else {
        return Ok(Some(None));
    };
    let active = agent.conversation.active_turn;
    let sequence = match approval_point(&stored, approval_id, state.approval_epoch, active) {
        ApprovalPoint::Read(sequence) => sequence,
        ApprovalPoint::Absent => return Ok(Some(None)),
        ApprovalPoint::Corrupt => return Err(corrupt().into()),
    };
    let entry = point(store, &head, sequence, session).await?;
    if !approval_row_proves(Some(approval_id), requested_approval(&entry.kind)) {
        return Err(corrupt().into());
    }
    Ok(Some(Some(entry)))
}

/// Claim discovery runs in its caller's transaction and never retains a proof
/// for a later write. Only the four original title inputs are materialized.
// formal: core — Give a title its four inputs only from the recorded rows of its own turn. | Layer 2 turn facts and MongoDB driver | Certify the source, validate the stored facts and read the four rows in order on the caller's transaction. | agent_log_segments::ordinary::rules::title_proved
pub async fn title<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<Option<AgentTitleTranscript>>> {
    let Some((head, state)) = source(store, agent, row, session).await? else {
        return Ok(None);
    };
    let Some(turn) = state.title_turn else {
        return Ok(Some(None));
    };
    let record = evidence(store, &head, "turn", &turn.to_string(), session).await?;
    let facts = turn_facts(record).ok_or_else(corrupt)?;
    facts
        .validate(agent.conversation.last_seq)
        .map_err(|_| corrupt())?;
    let sequences = match title_points(turn, &title_facts(&facts)) {
        TitlePoints::Read(sequences) => sequences,
        TitlePoints::Absent => return Ok(Some(None)),
        TitlePoints::Corrupt => return Err(corrupt().into()),
    };
    let mut rows = Vec::with_capacity(sequences.len());
    for sequence in sequences {
        rows.push(point(store, &head, sequence, session).await?);
    }
    if !title_proved(
        Start {
            sequence: turn,
            at: &facts.started_at,
            origin: facts.origin_key.as_deref(),
            model: facts.model.as_deref(),
        },
        turn_start(&rows[0]),
        (owner_text(&rows[1].kind), reply_text(&rows[2].kind)),
        completed_turn(&rows[3]).map(|(turn, _)| turn),
    ) {
        return Err(corrupt().into());
    }
    Ok(Some(AgentTitleTranscript::from_complete_log(&rows)))
}
