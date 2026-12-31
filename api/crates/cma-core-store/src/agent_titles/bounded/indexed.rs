//! A title needs four immutable source points, independent of first-turn length.
//!
//! Format-2 titles consume the same certified transcript rows as the public
//! transcript reader. The exact title fold stops at the first completed turn;
//! no legacy physical-prefix limit is applied to a segmented source.
use super::*;
use crate::agent_titles::title_evidence::{
    indexed_title_plan, indexed_title_source, IndexedTitleFacts, IndexedTitlePlan, TitleMessage,
    TitleSourceRow, TitleStart,
};
use layer2_core::sandbox::AgentTranscriptRole;

// formal: core — Read the four certified source rows that the title evidence names. The Conversation Domain title fold selects the text. | Layer 2 log entry and turn facts | Project the certified turn and each source row, then pass the rows to the title fold. | agent_titles::title_evidence::indexed_title_source
pub(in crate::agent_titles) async fn read(
    port: &impl TitleReadPort,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    let (source, turn) = port.capture(agent, session).await?;
    let Some(turn) = turn else {
        return Ok(None);
    };
    let facts = port
        .turn_evidence(&source, turn, session)
        .await?
        .ok_or(AgentTitleStoreError::Corrupt)?;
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
                .map(|(sequence, role, _)| match role {
                    AgentTranscriptRole::Owner => TitleMessage::Owner,
                    AgentTranscriptRole::Agent => TitleMessage::Agent(*sequence),
                }),
            end: facts.end_sequence,
        },
    );
    let points = match request {
        IndexedTitlePlan::Corrupt => return Err(AgentTitleStoreError::Corrupt),
        IndexedTitlePlan::Skip => return Ok(None),
        IndexedTitlePlan::Read(points) => points,
    };
    let rows = port.points(&source, &points, session).await?;
    let projected: Vec<_> = rows
        .iter()
        .map(|entry| match &entry.kind {
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                model,
            } => TitleSourceRow::Started(TitleStart {
                turn: *turn_sequence,
                origin: origin_key.as_deref(),
                model: model.as_deref(),
                appended_at: &entry.appended_at,
            }),
            AgentLogKind::OwnerMessage { .. } => TitleSourceRow::Owner,
            AgentLogKind::AgentMessage { .. } => TitleSourceRow::Agent,
            AgentLogKind::TurnCompleted { turn_sequence } => {
                TitleSourceRow::Completed(*turn_sequence)
            }
            _ => TitleSourceRow::Other,
        })
        .collect();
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
