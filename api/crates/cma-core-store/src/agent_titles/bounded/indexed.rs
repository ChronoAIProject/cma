//! A title needs four immutable source points, independent of first-turn length.
use super::*;
use layer2_core::sandbox::AgentTranscriptRole;

// formal: open — Prove the eligible turn's exact point request and source witness.
pub(super) async fn read(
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
    if facts.turn_sequence != turn {
        return Err(AgentTitleStoreError::Corrupt);
    }
    if !facts.title_eligible || !facts.source_completed {
        return Ok(None);
    }
    let (Some(owner), Some((answer, AgentTranscriptRole::Agent, _)), Some(end)) = (
        facts.owner_sequence,
        facts.last_message.as_ref(),
        facts.end_sequence,
    ) else {
        return Ok(None);
    };
    let rows = port
        .points(&source, &[turn, owner, *answer, end], session)
        .await?;
    if !matches!(&rows[0].kind, AgentLogKind::TurnStarted {turn_sequence, origin_key, model}
        if *turn_sequence == turn && origin_key == &facts.origin_key && model == &facts.model)
        || rows[0].appended_at != facts.started_at
        || !matches!(rows[1].kind, AgentLogKind::OwnerMessage { .. })
        || !matches!(rows[2].kind, AgentLogKind::AgentMessage { .. })
        || !matches!(rows[3].kind, AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn)
    {
        return Err(AgentTitleStoreError::Corrupt);
    }
    // Eligibility is certified by the exact writer fold. The original title
    // fold still owns truncation and the selected owner/last-answer semantics.
    Ok(AgentTitleTranscript::from_complete_log(&rows))
}
