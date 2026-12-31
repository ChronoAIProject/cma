//! Exact final-answer evidence; work is independent of the turn's length.
use super::{
    capture_legacy::reply_text,
    event_views::{completed_at, completed_turn, message_evidence, turn_start},
    evidence::EvidenceRecord,
    transcript_materialize::header::{metadata_matches, start_matches, Start},
};
use layer2_core::sandbox::{
    store::{AgentLogFinalAnswer, SandboxStoreError},
    Agent, AgentLogEntry, AgentTranscriptMessage, AgentTranscriptRole,
};
use mongodb::ClientSession;
use std::future::Future;

#[doc(hidden)]
#[path = "answer_rules.rs"]
pub mod rules;

pub trait FinalAnswerRead: Sync {
    type Source: Send + Sync;

    fn output_source<'a>(
        &'a self,
        expected: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(Agent, bool), SandboxStoreError>> + Send + 'a;

    fn capture<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Self::Source, SandboxStoreError>> + Send + 'a;

    fn through(source: &Self::Source) -> u64;

    fn points<'a>(
        &'a self,
        source: &'a Self::Source,
        sequences: &'a [u64],
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Vec<AgentLogEntry>, SandboxStoreError>> + Send + 'a;

    fn evidence<'a>(
        &'a self,
        source: &'a Self::Source,
        kind: &'a str,
        key: &'a str,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<EvidenceRecord>, SandboxStoreError>> + Send + 'a;
}

// formal: core — Resolve a final answer in its original snapshot. | MongoDB driver and Layer 2 events | Verify the indexed message and turn, select the start and terminal positions, then validate the original source rows and the answer text. | agent_log_segments::answer::rules::answer_points
pub async fn read<P: FinalAnswerRead>(
    store: &P,
    agent: &Agent,
    sequence: u64,
    session: &mut ClientSession,
) -> Result<Option<AgentLogFinalAnswer>, SandboxStoreError> {
    let (current, segmented) = store.output_source(agent, session).await?;
    if !segmented {
        return Ok(None);
    }
    let source = store.capture(&current, session).await?;
    if !rules::in_snapshot(sequence, P::through(&source)) {
        return Err(SandboxStoreError::NotFound);
    }
    let message = store
        .points(&source, &[sequence], session)
        .await?
        .pop()
        .ok_or_else(corrupt)?;
    let content = reply_text(&message.kind).ok_or(SandboxStoreError::NotFound)?;
    let evidence = store
        .evidence(&source, "message", &sequence.to_string(), session)
        .await?;
    let turn_sequence =
        rules::message_turn(sequence, message_evidence(evidence)).ok_or_else(corrupt)?;
    let Some(EvidenceRecord::Turn { facts }) = store
        .evidence(&source, "turn", &turn_sequence.to_string(), session)
        .await?
    else {
        return Err(corrupt());
    };
    facts.validate(P::through(&source)).map_err(|_| corrupt())?;
    if !metadata_matches(turn_sequence, facts.turn_sequence) {
        return Err(corrupt());
    }
    let points = match rules::answer_points(
        sequence,
        turn_sequence,
        facts.final_answer_sequence(),
        facts.end_sequence,
    ) {
        rules::AnswerPoints::Corrupt => return Err(corrupt()),
        rules::AnswerPoints::NotFound => return Err(SandboxStoreError::NotFound),
        rules::AnswerPoints::Read(points) => points,
    };
    let rows = store.points(&source, &points, session).await?;
    let [start, terminal] = rows.as_slice() else {
        return Err(corrupt());
    };
    let started = turn_start(start).ok_or_else(corrupt)?;
    if !start_matches(
        Start {
            sequence: turn_sequence,
            at: &facts.started_at,
            origin: facts.origin_key.as_deref(),
            model: facts.model.as_deref(),
        },
        started,
    ) {
        return Err(corrupt());
    }
    if !rules::terminal_matches(
        turn_sequence,
        completed_at(&facts.outcome),
        completed_turn(terminal),
    ) || !rules::has_answer_text(content.trim().as_bytes())
    {
        return Err(corrupt());
    }
    Ok(Some(AgentLogFinalAnswer {
        turn_sequence,
        message: AgentTranscriptMessage {
            sequence,
            role: AgentTranscriptRole::Agent,
            content: content.to_owned(),
            appended_at: message.appended_at,
        },
    }))
}

// formal: no decision — Return the fixed final-answer corruption diagnostic.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("final answer evidence does not match its certified source".into())
}
