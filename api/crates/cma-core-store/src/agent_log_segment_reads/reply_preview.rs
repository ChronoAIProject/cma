//! The latest visible Agent reply of one certified source, within one read budget.
use super::{
    is_capacity_refusal,
    rules::{
        preview_end, preview_message, preview_outcome, preview_rows, preview_turn, PreviewEnd,
        TurnEnd,
    },
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reads::{snapshot_session, transaction_error},
    agent_log_segments::{
        capture::{self, CapturedLog, PreviewSource},
        capture_legacy::reply_text,
        event_views::{message_evidence, recorded_end, turn_end, turn_start},
        evidence::EvidenceRecord,
        preview_budget::{PreviewBudget, READ_DEADLINE},
        projection,
        transcript_materialize::header::{start_matches, End, Start},
    },
};
use layer2_core::sandbox::{
    normalize_reply_preview, store::SandboxStoreError, Agent, AgentLogEntry, AgentLogTurnFacts,
    AgentReplyPreview, AssistantReplyPreview,
};
use mongodb::ClientSession;

// formal: core — Report an expired or full read as an unavailable preview. | Tokio clock and MongoDB driver | One budget covers the complete read, and every other refusal keeps its error. | agent_log_segment_reads::rules::preview_end
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
) -> Result<AgentReplyPreview, SandboxStoreError> {
    let mut budget = PreviewBudget::new();
    let result = tokio::time::timeout(READ_DEADLINE, bounded(store, agent, &mut budget)).await;
    preview_result(result.ok())
}

#[doc(hidden)]
// formal: core — Name the reason of an unavailable preview and keep every other result. | Layer 2 store error | An absent result is an expired read. | agent_log_segment_reads::rules::preview_end
pub fn preview_result(
    result: Option<Result<AgentReplyPreview, SandboxStoreError>>,
) -> Result<AgentReplyPreview, SandboxStoreError> {
    let exceeded = |result: &Result<AgentReplyPreview, SandboxStoreError>| {
        result.as_ref().is_err_and(is_capacity_refusal)
    };
    match preview_end(result, exceeded) {
        PreviewEnd::Expired => unavailable("deadline"),
        PreviewEnd::Exceeded => unavailable("source_budget"),
        PreviewEnd::Answered(result) => result,
    }
}

// formal: blocked — Log the reason and return the unavailable preview. | tracing | No choice here. Decided by agent_log_segment_reads::rules::preview_end. | agent_log_segment_reads::a_full_or_expired_preview_is_unavailable
fn unavailable(reason: &'static str) -> Result<AgentReplyPreview, SandboxStoreError> {
    tracing::debug!(
        target: "cma::store::agent_log_segment_reads::reply_preview",
        reason,
        "Agent reply preview unavailable"
    );
    Ok(AgentReplyPreview::Unavailable)
}

// formal: core — Search the newest rows for the last visible reply, at most four windows of them. | MongoDB driver and the domain's text normalization | Search each window from its last row, and report a longer silent tail as unavailable. | agent_log_segment_reads::rules::preview_rows
async fn bounded<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    budget: &mut PreviewBudget<P>,
) -> Result<AgentReplyPreview, SandboxStoreError> {
    let mut session = snapshot_session(store).await?;
    let source = match capture::preview(store, agent, &mut session, budget)
        .await
        .map_err(transaction_error)?
    {
        PreviewSource::Legacy(result) => return Ok(result),
        PreviewSource::Segmented(source) => source,
    };
    let mut through = source.through();
    for _ in 0..4 {
        let Some(first) = preview_rows(through) else {
            return Ok(AgentReplyPreview::None {
                source_through_seq: source.through(),
            });
        };
        let sequences = (first..=through).collect::<Vec<_>>();
        let rows = capture::preview_points(store, &source, &sequences, &mut session, budget)
            .await
            .map_err(transaction_error)?;
        for entry in rows.into_iter().rev() {
            let Some(content) = reply_text(&entry.kind) else {
                continue;
            };
            let Some((text, truncated)) = normalize_reply_preview(content) else {
                continue;
            };
            let turn_sequence =
                verify_message(store, &source, &entry, &mut session, budget).await?;
            budget.check().map_err(transaction_error)?;
            return Ok(AgentReplyPreview::Ready {
                source_through_seq: source.through(),
                reply: AssistantReplyPreview {
                    text,
                    truncated,
                    message_sequence: entry.seq,
                    turn_sequence,
                    appended_at: entry.appended_at,
                },
            });
        }
        through = first - 1;
    }
    if through == 0 {
        Ok(AgentReplyPreview::None {
            source_through_seq: source.through(),
        })
    } else {
        unavailable("segmented_tail_limit")
    }
}

// formal: core — Bind the message to its stored turn before the turn's own rows are read. | MongoDB driver and Layer 2 turn facts | Validate the facts against the captured end, then read the start and end rows within the same budget. | agent_log_segment_reads::rules::preview_message
async fn verify_message<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    message: &AgentLogEntry,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
) -> Result<u64, SandboxStoreError> {
    let head = source.active_head();
    let evidence = projection::stored::evidence_budgeted(
        store,
        head,
        "message",
        &message.seq.to_string(),
        session,
        Some(budget),
    )
    .await
    .map_err(transaction_error)?;
    let turn_sequence = preview_message(
        message.agent_id.as_str(),
        source.agent().id.as_str(),
        message.seq,
        message_evidence(evidence),
    )
    .ok_or_else(corrupt)?;
    let Some(EvidenceRecord::Turn { facts }) = projection::stored::evidence_budgeted(
        store,
        head,
        "turn",
        &turn_sequence.to_string(),
        session,
        Some(budget),
    )
    .await
    .map_err(transaction_error)?
    else {
        return Err(corrupt());
    };
    facts.validate(source.through()).map_err(|_| corrupt())?;
    if !preview_turn(
        turn_sequence,
        message.seq,
        facts.turn_sequence,
        facts.first_assistant_sequence,
        facts.end_sequence,
    ) {
        return Err(corrupt());
    }
    let mut sequences = vec![turn_sequence];
    if let Some(end) = facts.end_sequence {
        sequences.push(end);
    }
    let entries = capture::preview_points(store, source, &sequences, session, budget)
        .await
        .map_err(transaction_error)?;
    let active = source
        .projection()
        .active
        .as_ref()
        .map(|active| active.turn_sequence);
    if !turn_rows_match(&facts, turn_sequence, active, &entries) {
        return Err(corrupt());
    }
    Ok(turn_sequence)
}

#[doc(hidden)]
// formal: core — Match the turn's start and end rows with its stored facts. | Layer 2 events and outcomes | Compare the start row with start_matches before the outcome. | agent_log_segment_reads::rules::preview_outcome
pub fn turn_rows_match(
    facts: &AgentLogTurnFacts,
    turn: u64,
    active: Option<u64>,
    entries: &[AgentLogEntry],
) -> bool {
    let Some(start) = entries.first() else {
        return false;
    };
    let Some(started) = turn_start(start) else {
        return false;
    };
    if !start_matches(
        Start {
            sequence: turn,
            at: &facts.started_at,
            origin: facts.origin_key.as_deref(),
            model: facts.model.as_deref(),
        },
        started,
    ) {
        return false;
    }
    let observed = match entries.get(1) {
        None => None,
        Some(row) => match turn_end(row) {
            None => return false,
            Some((turn, end)) => Some(ended(turn, end)),
        },
    };
    preview_outcome(
        turn,
        active,
        recorded_end(&facts.outcome).map(|end| ended(turn, end)),
        observed,
        facts.source_completed,
        facts.lost_frames,
    )
}

// formal: no decision — Put the turn beside its end.
fn ended(turn: u64, end: End<'_>) -> TurnEnd<'_> {
    TurnEnd {
        turn,
        at: end.at,
        ending: end.ending,
    }
}

// formal: no decision — Return the original refusal of a mismatched preview.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("reply preview evidence does not match its certified source".into())
}
