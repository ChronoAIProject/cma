//! A title needs four immutable source points, independent of first-turn length.
//!
//! Format-2 titles consume the same certified transcript rows as the public
//! transcript reader. The exact title fold stops at the first completed turn;
//! no legacy physical-prefix limit is applied to a segmented source.
use super::*;
use crate::agent_log_segments::{
    capture::{self, CaptureMode},
    ordinary::turn_facts,
    projection::stored::evidence,
};
use crate::agent_titles::title_evidence::{
    indexed_title_plan, indexed_title_source, IndexedTitleFacts, IndexedTitlePlan, TitleMessage,
    TitleSourceRow, TitleStart,
};
use layer2_core::sandbox::AgentTranscriptRole;

// Layer 2 declares the entries and roles, so the verifier cannot see them.
impl<'a> From<&'a AgentLogEntry> for TitleSourceRow<'a> {
    // formal: blocked — Borrow what one log entry witnesses for a title; an entry of any other kind witnesses nothing. | Layer 2 log entry | The verifier does not see the entry; the test names all four kinds and others beside them. | title_evidence::each_log_entry_is_read_as_its_own_row
    fn from(entry: &'a AgentLogEntry) -> Self {
        match &entry.kind {
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                model,
            } => Self::Started(TitleStart {
                turn: *turn_sequence,
                origin: origin_key.as_deref(),
                model: model.as_deref(),
                appended_at: &entry.appended_at,
            }),
            AgentLogKind::OwnerMessage { .. } => Self::Owner,
            AgentLogKind::AgentMessage { .. } => Self::Agent,
            AgentLogKind::TurnCompleted { turn_sequence } => Self::Completed(*turn_sequence),
            _ => Self::Other,
        }
    }
}

impl From<(u64, &AgentTranscriptRole)> for TitleMessage {
    // formal: blocked — Name the author of the last message and keep the position of an answer. | Layer 2 transcript role | The verifier does not see the role; the test names both. | title_evidence::each_log_entry_is_read_as_its_own_row
    fn from((sequence, role): (u64, &AgentTranscriptRole)) -> Self {
        match role {
            AgentTranscriptRole::Owner => Self::Owner,
            AgentTranscriptRole::Agent => Self::Agent(sequence),
        }
    }
}

// formal: core — Read the four certified source rows that the title evidence names. The Conversation Domain title fold selects the text. | Layer 2 log entry and turn facts | Pass the certified turn and each source row, then hand the rows to the title fold. | agent_titles::title_evidence::indexed_title_source
pub(in crate::agent_titles) async fn read(
    port: &impl TitleReadPort,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    let logs = port.logs();
    let source = capture::capture(logs, agent, session, CaptureMode::Snapshot)
        .await
        .map_err(map_reconciliation_log)?;
    let Some(turn) = source.projection().title_turn else {
        return Ok(None);
    };
    let record = evidence(
        logs,
        source.active_head(),
        "turn",
        &turn.to_string(),
        session,
    )
    .await
    .map_err(map_reconciliation_log)?;
    let facts = turn_facts(record).ok_or(AgentTitleStoreError::Corrupt)?;
    let request = indexed_title_plan(
        turn,
        IndexedTitleFacts {
            turn: facts.turn_sequence,
            eligible: facts.title_eligible,
            completed: facts.source_completed,
            owner: facts.owner_sequence,
            answer: facts
                .last_message
                .as_ref()
                .map(|(sequence, role, _)| (*sequence, role).into()),
            end: facts.end_sequence,
        },
    );
    let points = match request {
        IndexedTitlePlan::Corrupt => return Err(AgentTitleStoreError::Corrupt),
        IndexedTitlePlan::Skip => return Ok(None),
        IndexedTitlePlan::Read(points) => points,
    };
    let rows = capture::points(logs, &source, &points, session, CaptureMode::Snapshot)
        .await
        .map_err(map_reconciliation_log)?;
    let projected: Vec<_> = rows.iter().map(TitleSourceRow::from).collect();
    if !indexed_title_source(
        TitleStart {
            turn,
            origin: facts.origin_key.as_deref(),
            model: facts.model.as_deref(),
            appended_at: &facts.started_at,
        },
        &projected,
    ) {
        return Err(AgentTitleStoreError::Corrupt);
    }
    // Eligibility is certified by the exact writer fold. The original title
    // fold still owns truncation and the selected owner/last-answer semantics.
    Ok(AgentTitleTranscript::from_complete_log(&rows))
}
