//! Transaction-local proof for ordinary admission after gated v2 adoption.
//! Read only bounded active state and indexed original evidence, never lifetime text.
use super::{
    corrupt,
    projection::{self, EvidenceRecord},
    read_format,
    reads::{read_head_with_prefetched, visit_range_with_agent, PrefetchedHead, PrefetchedTail},
    visit_range, Head, LogRange,
};
use crate::store::{
    agent_log_integrity::TransactionLogError, agents::read_agent, sandbox_mongo::MongoSandboxStore,
};
use layer2_core::sandbox::{
    agent_io::AnswerContext, Agent, AgentLogEntry, AgentLogKind, AgentLogProjectionState,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

type Result<T> = std::result::Result<T, TransactionLogError>;

pub(in crate::store) struct PrefetchedSource {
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

pub(in crate::store) async fn source(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<(Head, AgentLogProjectionState)>> {
    source_with_prefetched(store, agent, row, None, session).await
}

pub(in crate::store) async fn source_with_prefetched(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    prefetched: Option<PrefetchedSource>,
    session: &mut ClientSession,
) -> Result<Option<(Head, AgentLogProjectionState)>> {
    if read_agent(row)? != *agent {
        return Err(corrupt().into());
    }
    if read_format(row)?.is_none() {
        return Ok(None);
    }
    store.segment_logs.note_observed();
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
        Some(doc) => projection::validate_projection(doc.ok_or_else(corrupt)?, agent, &head)?,
        None => projection::read(store, agent, &head, session).await?,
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

pub(super) async fn point(
    store: &MongoSandboxStore,
    head: &Head,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<AgentLogEntry> {
    if sequence == 0 || sequence > head.last_seq as u64 {
        return Err(corrupt().into());
    }
    let mut found = None;
    visit_range(
        store,
        head,
        LogRange {
            after: sequence - 1,
            through: sequence,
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

pub(in crate::store) async fn answer(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<Option<AnswerContext>>> {
    let Some((head, state)) = source(store, agent, row, session).await? else {
        return Ok(None);
    };
    let Some(turn) = state.latest_turn else {
        return Ok(Some(None));
    };
    let Some(EvidenceRecord::Turn { facts }) =
        projection::evidence(store, &head, "turn", &turn.to_string(), session).await?
    else {
        return Err(corrupt().into());
    };
    let expected = state
        .active
        .as_ref()
        .into_iter()
        .chain(state.latest_completed.as_ref())
        .find(|facts| facts.turn_sequence == turn);
    if facts.turn_sequence != turn || expected != Some(facts.as_ref()) {
        return Err(corrupt().into());
    }
    let Some(sequence) = facts.final_answer_sequence() else {
        return Ok(Some(None));
    };
    let start = point(store, &head, turn, session).await?;
    let message = point(store, &head, sequence, session).await?;
    let end = point(
        store,
        &head,
        facts.end_sequence.ok_or_else(corrupt)?,
        session,
    )
    .await?;
    if !matches!(start.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == turn)
        || !matches!(message.kind, AgentLogKind::AgentMessage { ref content } if !content.trim().is_empty())
        || end.kind
            != (AgentLogKind::TurnCompleted {
                turn_sequence: turn,
            })
    {
        return Err(corrupt().into());
    }
    Ok(Some(Some(AnswerContext {
        turn_sequence: turn,
        answer_sequence: sequence,
    })))
}

pub(in crate::store) async fn approval(
    store: &MongoSandboxStore,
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
    let Some(EvidenceRecord::Approval {
        approval_id: stored,
        request_sequence,
        turn_sequence,
        epoch,
    }) = projection::evidence(store, &head, "approval", approval_id, session).await?
    else {
        return Ok(Some(None));
    };
    if stored != approval_id || epoch > state.approval_epoch {
        return Err(corrupt().into());
    }
    if epoch < state.approval_epoch || request_sequence.is_none() {
        return Ok(Some(None));
    }
    if turn_sequence != agent.conversation.active_turn {
        return Err(corrupt().into());
    }
    let entry = point(store, &head, request_sequence.ok_or_else(corrupt)?, session).await?;
    if !matches!(&entry.kind, AgentLogKind::ApprovalRequested { approval_id: stored, .. } if stored == approval_id)
    {
        return Err(corrupt().into());
    }
    Ok(Some(Some(entry)))
}

/// Claim discovery runs in its caller's transaction and never retains a proof
/// for a later write. Only the four original title inputs are materialized.
pub(in crate::store) async fn title(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<Option<layer2_core::sandbox::AgentTitleTranscript>>> {
    let Some((head, state)) = source(store, agent, row, session).await? else {
        return Ok(None);
    };
    let Some(turn) = state.title_turn else {
        return Ok(Some(None));
    };
    let Some(EvidenceRecord::Turn { facts }) =
        projection::evidence(store, &head, "turn", &turn.to_string(), session).await?
    else {
        return Err(corrupt().into());
    };
    facts
        .validate(agent.conversation.last_seq)
        .map_err(|_| corrupt())?;
    if facts.turn_sequence != turn {
        return Err(corrupt().into());
    }
    if !facts.title_eligible || !facts.source_completed {
        return Ok(Some(None));
    }
    let (
        Some(owner),
        Some((answer, layer2_core::sandbox::AgentTranscriptRole::Agent, _)),
        Some(end),
    ) = (
        facts.owner_sequence,
        facts.last_message.as_ref(),
        facts.end_sequence,
    )
    else {
        return Ok(Some(None));
    };
    let mut rows = Vec::with_capacity(4);
    for sequence in [turn, owner, *answer, end] {
        rows.push(point(store, &head, sequence, session).await?);
    }
    if !matches!(&rows[0].kind, AgentLogKind::TurnStarted {turn_sequence, origin_key, model}
        if *turn_sequence == turn && origin_key == &facts.origin_key && model == &facts.model)
        || rows[0].appended_at != facts.started_at
        || !matches!(rows[1].kind, AgentLogKind::OwnerMessage { .. })
        || !matches!(rows[2].kind, AgentLogKind::AgentMessage { .. })
        || !matches!(rows[3].kind, AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn)
    {
        return Err(corrupt().into());
    }
    Ok(Some(
        layer2_core::sandbox::AgentTitleTranscript::from_complete_log(&rows),
    ))
}
