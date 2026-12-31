use super::*;
use crate::resource_access::CallerContext;
use crate::sandbox::{
    store::{breaks_answer_turn, AgentLogFinalAnswer},
    AgentLogKind, AgentTranscriptMessage, AgentTranscriptRole,
};
use cma_conversation_domain::checkpoint_log::valid_log_positions;
use cma_conversation_domain::read_admission::{held_lineage_is_current, HeldLineage};
use cma_conversation_domain::read_evidence::{
    accept_answer_turn, answer_search_step, evidence_window, remaining_read_budget, valid_read_row,
    AnswerSearchStep, AnswerTurnRefusal,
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
                    None => match self
                        .store
                        .agent_log_prepared_answer(&agent, sequence)
                        .await
                        .map_err(store_error)?
                    {
                        Some(evidence) => evidence,
                        None => self.legacy_final_answer(&agent, sequence).await?,
                    },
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
                let held = HeldLineage {
                    same_agent: current.agent.created_at == original.agent.created_at,
                    same_sandbox: current.sandbox.id == original.sandbox.id
                        && current.sandbox.created_at == original.sandbox.created_at,
                    same_workspace: current.workspace.id == original.workspace.id
                        && current.workspace.created_at == original.workspace.created_at,
                    same_worktree: current.worktree.id == original.worktree.id,
                };
                if !held_lineage_is_current(held) {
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
        accept_answer_turn(turn_sequence, sequence, end, LEGACY_ANSWER_TURN_SPAN).map_err(
            |refusal| match refusal {
                AnswerTurnRefusal::NotFound => AgentReadError::NotFound,
                AnswerTurnRefusal::TooLong => {
                    let span = end - turn_sequence;
                    tracing::debug!(span, "legacy final answer exceeds the turn read bound");
                    AgentReadError::AnswerPreparationRequired
                }
            },
        )?;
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
        let head = agent.conversation.last_seq;
        let (last, continues) = evidence_window(sequence, head, LEGACY_ANSWER_FORWARD_ROWS);
        let mut later_message = false;
        for next in sequence.saturating_add(1)..=last {
            let entry = self.answer_entry(agent, next, budget).await?;
            let completed = match entry.kind {
                AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
                _ => None,
            };
            let message = matches!(
                entry.kind,
                AgentLogKind::OwnerMessage { .. } | AgentLogKind::AgentMessage { .. }
            );
            let breaks = breaks_answer_turn(&entry.kind);
            let step = answer_search_step(completed.is_some(), message, breaks, later_message);
            match (step, completed) {
                (AnswerSearchStep::Completed, Some(turn)) => return Ok((turn, next)),
                (AnswerSearchStep::LaterMessage, _) => later_message = true,
                (AnswerSearchStep::Continue, _) => {}
                _ => return Err(AgentReadError::NotFound),
            }
        }
        if continues {
            return Err(AgentReadError::AnswerPreparationRequired);
        }
        Err(AgentReadError::NotFound)
    }

    async fn answer_entry(
        &self,
        agent: &Agent,
        sequence: u64,
        budget: &mut usize,
    ) -> Result<AgentLogEntry, AgentReadError> {
        if !valid_log_positions(agent.conversation.last_seq, &[Some(sequence)]) {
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
    let same_agent = entry.agent_id == agent.id;
    let dated = crate::seconds_from_rfc3339(&entry.appended_at).is_some();
    if !valid_read_row(sequence, entry.seq, same_agent, dated) {
        return Err(corrupt("answer log identity is invalid"));
    }
    let size = serde_json::to_vec(entry)
        .map_err(|_| corrupt("invalid answer log"))?
        .len();
    *budget = remaining_read_budget(*budget, size).ok_or_else(answer_byte_bound)?;
    Ok(())
}

fn answer_byte_bound() -> AgentReadError {
    AgentReadError::AnswerPreparationRequired
}
