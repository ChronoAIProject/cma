use super::*;
use crate::resource_access::CallerContext;
use crate::sandbox::{
    store::AgentLogFinalAnswer, AgentLogKind, AgentTranscriptMessage, AgentTranscriptRole,
};

const LEGACY_ANSWER_FORWARD_ROWS: u64 = 128;
const LEGACY_ANSWER_TURN_SPAN: u64 = 2048;
const LEGACY_ANSWER_BYTES: usize = 4 * 1024 * 1024;

pub struct AgentFinalAnswer {
    pub turn_sequence: u64,
    pub message: AgentTranscriptMessage,
    authority: AnswerAuthority,
}

enum AnswerAuthority {
    Shared(Box<AgentEventStreamAuthorization>),
    Personal(Caller, Box<AgentLineage>),
}

impl AgentReadService {
    pub(in crate::sandbox) async fn require_owned_final_answer(
        &self,
        caller: &Caller,
        id: &AgentId,
        sequence: u64,
    ) -> Result<(), AgentReadError> {
        let (lineage, held) = self
            .owner_projection_authority(caller, id, crate::RuntimeCapability::Conversation)
            .await?;
        if self
            .store
            .agent_log_final_answer(&lineage.agent, sequence)
            .await
            .map_err(store_error)?
            .is_some()
        {
            return self
                .finish_owner_projection(
                    caller,
                    id,
                    &lineage,
                    held,
                    crate::RuntimeCapability::Conversation,
                )
                .await;
        }
        let transcript = self.transcript(caller, id).await?;
        if transcript.turns.iter().any(|turn| {
            turn.final_answer()
                .is_some_and(|answer| answer.sequence == sequence)
        }) {
            Ok(())
        } else {
            Err(AgentReadError::NotFound)
        }
    }

    pub async fn final_answer(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        id: &AgentId,
        sequence: u64,
    ) -> Result<AgentFinalAnswer, AgentReadError> {
        tokio::time::timeout(
            std::time::Duration::from_secs(15),
            Box::pin(async {
                let (authority, agent) = if let Some(context) = context {
                    if &context.caller != caller {
                        return Err(AgentReadError::NotFound);
                    }
                    let held =
                        Box::pin(self.authorize_event_stream(context, credential, id)).await?;
                    let agent = Box::pin(self.current_event_stream_snapshot(&held))
                        .await?
                        .lineage
                        .agent
                        .ok_or(AgentReadError::NotFound)?;
                    (AnswerAuthority::Shared(Box::new(held)), agent)
                } else {
                    require(caller)?;
                    let lineage = self.owned_lineage(caller, id).await?;
                    (
                        AnswerAuthority::Personal(caller.clone(), Box::new(lineage.clone())),
                        lineage.agent,
                    )
                };
                require_granted(&agent, crate::RuntimeCapability::Conversation)?;
                let evidence = match self
                    .store
                    .agent_log_final_answer(&agent, sequence)
                    .await
                    .map_err(store_error)?
                {
                    Some(evidence) => evidence,
                    None => self.legacy_final_answer(&agent, sequence).await?,
                };
                let answer = AgentFinalAnswer {
                    turn_sequence: evidence.turn_sequence,
                    message: evidence.message,
                    authority,
                };
                Box::pin(self.validate_final_answer(&answer)).await?;
                Ok(answer)
            }),
        )
        .await
        .map_err(|_| AgentReadError::Unavailable("answer read timed out".into()))?
    }

    pub async fn validate_final_answer(
        &self,
        answer: &AgentFinalAnswer,
    ) -> Result<(), AgentReadError> {
        match &answer.authority {
            AnswerAuthority::Shared(held) => Box::pin(self.validate_event_stream(held)).await,
            AnswerAuthority::Personal(caller, original) => {
                let current = self.owned_lineage(caller, &original.agent.id).await?;
                require_granted(&current.agent, crate::RuntimeCapability::Conversation)?;
                if current.agent.created_at != original.agent.created_at
                    || current.sandbox.id != original.sandbox.id
                    || current.sandbox.created_at != original.sandbox.created_at
                    || current.workspace.id != original.workspace.id
                    || current.workspace.created_at != original.workspace.created_at
                    || current.worktree.id != original.worktree.id
                {
                    return Err(AgentReadError::NotFound);
                }
                Ok(())
            }
        }
    }

    async fn legacy_final_answer(
        &self,
        agent: &Agent,
        sequence: u64,
    ) -> Result<AgentLogFinalAnswer, AgentReadError> {
        let mut budget = LEGACY_ANSWER_BYTES;
        let entry = self.answer_entry(agent, sequence, &mut budget).await?;
        let AgentLogKind::AgentMessage { content } = entry.kind else {
            return Err(AgentReadError::NotFound);
        };
        if content.trim().is_empty() {
            return Err(AgentReadError::NotFound);
        }
        let (turn_sequence, end) = self
            .legacy_answer_completion(agent, sequence, &mut budget)
            .await?;
        if turn_sequence == 0 || turn_sequence >= sequence {
            return Err(AgentReadError::NotFound);
        }
        let span = end - turn_sequence;
        if span > LEGACY_ANSWER_TURN_SPAN {
            tracing::debug!(span, "legacy final answer exceeds the turn read bound");
            return Err(AgentReadError::Unavailable(
                "answer exceeds the turn read bound".into(),
            ));
        }
        let start = self.answer_entry(agent, turn_sequence, &mut budget).await?;
        if !matches!(start.kind, AgentLogKind::TurnStarted { turn_sequence: declared, .. }
            if declared == turn_sequence)
        {
            return Err(AgentReadError::NotFound);
        }

        // The answer and its suffix have already been verified. The prefix
        // only needs consecutive rows and proof that no boundary split the turn.
        let mut after = turn_sequence;
        let through = sequence - 1;
        while after < through {
            let limit = (through - after).min(u64::from(MAX_PAGE_SIZE)) as u16;
            let rows = self
                .store
                .agent_log_answer_range(agent, after, limit, budget)
                .await
                .map_err(log_store_error)?
                .ok_or_else(answer_byte_bound)?;
            if rows.len() != usize::from(limit) {
                return Err(corrupt("answer log contains a gap"));
            }
            for row in rows {
                after += 1;
                validate_answer_entry(agent, after, &row, &mut budget)?;
                if breaks_answer_turn(&row.kind) {
                    return Err(AgentReadError::NotFound);
                }
            }
        }
        Ok(AgentLogFinalAnswer {
            turn_sequence,
            message: AgentTranscriptMessage {
                sequence,
                role: AgentTranscriptRole::Agent,
                content,
                appended_at: entry.appended_at,
            },
        })
    }

    async fn legacy_answer_completion(
        &self,
        agent: &Agent,
        sequence: u64,
        budget: &mut usize,
    ) -> Result<(u64, u64), AgentReadError> {
        let forward = sequence.saturating_add(LEGACY_ANSWER_FORWARD_ROWS);
        let mut later_message = false;
        for next in sequence.saturating_add(1)..=agent.conversation.last_seq.min(forward) {
            let entry = self.answer_entry(agent, next, budget).await?;
            match entry.kind {
                AgentLogKind::TurnCompleted { turn_sequence } if !later_message => {
                    return Ok((turn_sequence, next));
                }
                AgentLogKind::OwnerMessage { .. } | AgentLogKind::AgentMessage { .. } => {
                    later_message = true;
                }
                kind if breaks_answer_turn(&kind) => return Err(AgentReadError::NotFound),
                _ => {}
            }
        }
        if agent.conversation.last_seq > forward {
            return Err(AgentReadError::Unavailable(
                "answer exceeds the forward read bound".into(),
            ));
        }
        Err(AgentReadError::NotFound)
    }

    async fn answer_entry(
        &self,
        agent: &Agent,
        sequence: u64,
        budget: &mut usize,
    ) -> Result<AgentLogEntry, AgentReadError> {
        if sequence == 0 || sequence > agent.conversation.last_seq {
            return Err(AgentReadError::NotFound);
        }
        let entry = self
            .store
            .agent_log_entry(&agent.id, sequence)
            .await
            .map_err(log_store_error)?
            .ok_or_else(|| corrupt("answer log contains a gap"))?;
        validate_answer_entry(agent, sequence, &entry, budget)?;
        Ok(entry)
    }
}

fn validate_answer_entry(
    agent: &Agent,
    sequence: u64,
    entry: &AgentLogEntry,
    budget: &mut usize,
) -> Result<(), AgentReadError> {
    if entry.seq != sequence
        || entry.agent_id != agent.id
        || crate::seconds_from_rfc3339(&entry.appended_at).is_none()
    {
        return Err(corrupt("answer log identity is invalid"));
    }
    let size = serde_json::to_vec(entry)
        .map_err(|_| corrupt("invalid answer log"))?
        .len();
    *budget = budget.checked_sub(size).ok_or_else(answer_byte_bound)?;
    Ok(())
}

fn answer_byte_bound() -> AgentReadError {
    AgentReadError::Unavailable("answer exceeds the read byte bound".into())
}

fn breaks_answer_turn(kind: &AgentLogKind) -> bool {
    matches!(
        kind,
        AgentLogKind::TurnStarted { .. }
            | AgentLogKind::ConversationGap { .. }
            | AgentLogKind::TurnCompleted { .. }
            | AgentLogKind::TurnFailed { .. }
            | AgentLogKind::TurnInterrupted { .. }
            | AgentLogKind::ConversationOpened { .. }
            | AgentLogKind::RuntimeGenerationRetired { .. }
            | AgentLogKind::Created { .. }
    )
}
