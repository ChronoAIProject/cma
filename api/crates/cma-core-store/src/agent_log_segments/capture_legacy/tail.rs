//! Recover a recent legacy reply from a contiguous suffix in the caller's snapshot.
use super::*;
use crate::agent_log_codec::log_id;

// formal: open — Bind a suffix reply to contiguous original rows and the exact turn membership.
pub(super) async fn preview<P: ReadPort>(
    source: &Collection<Document>,
    agent: &Agent,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
    proof_reads: usize,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let through = agent.conversation.last_seq;
    // One indexed creation point and at most 127 consecutive log rows. The
    // sibling complete-fold reader retains the original short-history contract.
    let creation = budget
        .document(
            source,
            doc! {"_id":log_id(&agent.id,1), "agent_id":agent.id.as_str()},
            None,
            session,
        )
        .await?
        .ok_or_else(corrupt)?;
    let creation = read_entry(&creation)?;
    if creation.agent_id != agent.id
        || creation.seq != 1
        || layer2_core::seconds_from_rfc3339(&creation.appended_at).is_none()
        || !matches!(&creation.kind,
        AgentLogKind::Created { workspace_id, worktree_id } if workspace_id == &agent.workspace_id && worktree_id == agent.creation_worktree_id())
    {
        return Err(corrupt().into());
    }
    let mut turn = agent.conversation.active_turn;
    let mut candidate = None;
    let mut filter = doc! {"agent_id":agent.id.as_str()};
    let mut turn_rows = Vec::new();
    let mut verified_start = false;
    let suffix_rows = (MAX_PREVIEW_ROWS as usize - 1).saturating_sub(proof_reads);
    for expected in (1..=through).rev().take(suffix_rows) {
        let raw = budget
            .preceding_log_row(source, filter, session)
            .await?
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let row = Document::try_from(&raw).map_err(|_| corrupt())?;
        let entry = read_entry(&row)?;
        if entry.seq != expected
            || entry.agent_id != agent.id
            || layer2_core::seconds_from_rfc3339(&entry.appended_at).is_none()
        {
            return Err(SandboxStoreError::SequenceConflict.into());
        }
        if row
            .get("seq_no")
            .is_some_and(|v| !matches!(v, mongodb::bson::Bson::Null))
        {
            // The codec checks the ordinal against its recorded Turn. The suffix
            // must independently agree with that membership.
            let recorded = row
                .get_str("turn_id")
                .map_err(|_| corrupt())?
                .parse::<u64>()
                .map_err(|_| corrupt())?;
            let enclosing = match entry.kind {
                AgentLogKind::TurnCompleted { turn_sequence }
                | AgentLogKind::TurnFailed { turn_sequence, .. }
                | AgentLogKind::TurnInterrupted { turn_sequence } => Some(turn_sequence),
                _ => turn,
            };
            if enclosing != Some(recorded) {
                return Err(corrupt().into());
            }
        }
        // The preceding idle boundary rules out a nested or overlapping start.
        if verified_start {
            let boundary = match &entry.kind {
                AgentLogKind::TurnCompleted { turn_sequence }
                | AgentLogKind::TurnFailed { turn_sequence, .. }
                | AgentLogKind::TurnInterrupted { turn_sequence } => {
                    *turn_sequence > 0 && *turn_sequence < entry.seq
                }
                AgentLogKind::ConversationOpened {
                    conversation_id,
                    runtime_generation,
                } => !conversation_id.trim().is_empty() && *runtime_generation > 0,
                _ => false,
            };
            if boundary {
                budget.check()?;
                return Ok(AgentReplyPreview::Ready {
                    source_through_seq: through,
                    reply: candidate.ok_or_else(corrupt)?,
                });
            }
        }
        match &entry.kind {
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. }
            | AgentLogKind::TurnInterrupted { turn_sequence } => {
                if turn.is_some() || *turn_sequence == 0 || *turn_sequence >= entry.seq {
                    return Err(corrupt().into());
                }
                turn = Some(*turn_sequence);
            }
            AgentLogKind::AgentMessage { content } => {
                let turn_sequence = turn.filter(|seq| *seq < entry.seq).ok_or_else(corrupt)?;
                if candidate.is_none() {
                    candidate = normalize_reply_preview(content).map(|(text, truncated)| {
                        AssistantReplyPreview {
                            text,
                            truncated,
                            turn_sequence,
                            message_sequence: entry.seq,
                            appended_at: entry.appended_at.clone(),
                        }
                    });
                }
            }
            AgentLogKind::TurnStarted { turn_sequence, .. } => {
                if turn != Some(entry.seq) || *turn_sequence != entry.seq {
                    return Err(corrupt().into());
                }
                // A queued Turn can inherit an input earlier than its start.
                // A suffix without that original input cannot certify it.
                if AgentLogProjectionState::queued_owner(&entry).is_some() {
                    return Ok(AgentReplyPreview::Unavailable);
                }
                let mut fold = AgentLogProjectionState::default();
                fold.through_seq = entry.seq - 1;
                fold.latest_conversation = agent
                    .conversation
                    .conversation_id
                    .clone()
                    .zip(agent.conversation.runtime_generation);
                for source in std::iter::once(&entry).chain(turn_rows.iter().rev()) {
                    fold.observe(agent, source, None)
                        .map_err(SandboxStoreError::Corrupt)?;
                }
                if fold.steering.is_some() {
                    return Err(corrupt().into());
                }
                verified_start = candidate.is_some();
                turn_rows.clear();
                turn = None;
            }
            AgentLogKind::ConversationOpened { .. }
            | AgentLogKind::RuntimeGenerationRetired { .. }
            | AgentLogKind::Stopped { .. }
            | AgentLogKind::Deleted
                if turn.is_some() =>
            {
                return Err(corrupt().into())
            }
            AgentLogKind::Created { .. } => return Err(corrupt().into()),
            _ => {}
        }
        if turn.is_some() {
            turn_rows.push(entry);
        }
        filter = doc! {"agent_id":agent.id.as_str(), "seq":{"$lt":expected as i64}};
    }
    Ok(AgentReplyPreview::Unavailable)
}
