use super::agent_reads_fold::{transcript_message, TranscriptFold};
use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    AgentTranscript, AgentTurnOutcome,
};
use crate::seconds_from_rfc3339;
use cma_conversation_domain::log_projection::{
    plan_native_retirement, valid_issued_steering, valid_metadata_count, valid_metadata_pair,
    valid_native_open_generation, valid_retained_model, valid_retained_native_id,
    valid_steering_successor, valid_turn_metadata_target, NativeRetirement,
};
use cma_conversation_domain::log_replay::{turn_start, TurnStart};
use cma_conversation_domain::transcript_page::{
    transcript_page_end, transcript_page_includes_message, transcript_page_matches_head,
    transcript_page_successor, valid_transcript_page,
};
use cma_conversation_domain::transcript_rows::{
    transcript_creation, transcript_matches_conversation, valid_transcript_row, TranscriptCreation,
};

/// Incremental form of the exact transcript fold. Durable stores use this
/// when a trusted reader visits selected source rows page by page; the fold
/// retains only the public transcript being built and never a second copy of
/// the complete Agent log.
#[derive(Default)]
pub struct AgentTranscriptFold {
    transcript: TranscriptFold,
    latest_conversation: Option<(String, u64)>,
    previous_seq: u64,
    pending_steering: Option<(u64, String)>,
    saw_creation: bool,
}

impl AgentTranscriptFold {
    pub fn push(&mut self, agent: &Agent, entry: AgentLogEntry) -> Result<(), String> {
        if !valid_transcript_row(
            entry.agent_id == agent.id,
            seconds_from_rfc3339(&entry.appended_at).is_some(),
            self.previous_seq,
            entry.seq,
            None,
        ) {
            return Err("agent transcript row identity or sequence is invalid".into());
        }
        self.previous_seq = entry.seq;
        match &entry.kind {
            AgentLogKind::Created {
                workspace_id,
                worktree_id,
            } => {
                let same_lineage = workspace_id == &agent.workspace_id
                    && worktree_id == agent.creation_worktree_id();
                match transcript_creation(entry.seq, same_lineage, self.saw_creation) {
                    TranscriptCreation::Accept => self.saw_creation = true,
                    TranscriptCreation::Duplicate => {
                        return Err("agent log contains duplicate creation".into());
                    }
                    TranscriptCreation::Foreign => {
                        return Err("agent creation log lineage does not match".into());
                    }
                }
            }
            AgentLogKind::ConversationOpened {
                conversation_id,
                runtime_generation,
            } => {
                let previous = self
                    .latest_conversation
                    .as_ref()
                    .map(|(_, generation)| *generation);
                if !valid_native_open_generation(
                    self.transcript.open_turn(),
                    previous,
                    *runtime_generation,
                ) || !valid_retained_native_id(conversation_id)
                {
                    return Err("agent conversation boundary is invalid".into());
                }
                self.latest_conversation = Some((conversation_id.clone(), *runtime_generation));
            }
            AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            } => {
                let current = self
                    .latest_conversation
                    .as_ref()
                    .map(|(_, generation)| *generation);
                match plan_native_retirement(
                    self.transcript.open_turn(),
                    current,
                    *previous_generation,
                    *runtime_generation,
                ) {
                    NativeRetirement::MissingIdentity => {
                        return Err("agent runtime retirement has no conversation".into());
                    }
                    NativeRetirement::Refused => {
                        return Err("agent runtime retirement boundary is invalid".into());
                    }
                    NativeRetirement::Advance { generation } => {
                        if let Some((_, current)) = self.latest_conversation.as_mut() {
                            *current = generation;
                        }
                    }
                }
            }
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                model,
            } => {
                // The transcript itself refuses a nested turn.
                match turn_start(
                    self.latest_conversation.is_some(),
                    *turn_sequence,
                    entry.seq,
                    false,
                    valid_retained_model(model.as_deref()),
                ) {
                    TurnStart::Accept => {}
                    TurnStart::InvalidModel => return Err("agent turn model is invalid".into()),
                    TurnStart::NoConversation | TurnStart::Misplaced | TurnStart::Nested => {
                        return Err("agent turn start is invalid".into());
                    }
                }
                self.transcript
                    .start(*turn_sequence, origin_key.clone(), &entry.appended_at)?;
            }
            AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            } => {
                let turn = self
                    .transcript
                    .active
                    .as_mut()
                    .filter(|turn| {
                        let assigned = turn.metadata.as_ref().map(|_| entry.seq);
                        valid_turn_metadata_target(
                            Some((turn.turn_sequence, assigned)),
                            *turn_sequence,
                        )
                    })
                    .ok_or_else(|| {
                        "agent turn metadata has no unassigned active turn".to_string()
                    })?;
                if !valid_metadata_count(metadata.len())
                    || !metadata
                        .iter()
                        .all(|(key, value)| valid_metadata_pair(key, value))
                {
                    return Err("agent turn metadata is invalid".into());
                }
                turn.metadata = Some(metadata.clone());
            }
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation: AgentOperationKind::Steer,
                state: AgentOperationDelivery::DispatchFenced,
            } => {
                let active = self.transcript.active.as_ref().map(|turn| {
                    let owner = turn.owner_message.as_ref().map(|_| turn.turn_sequence);
                    (turn.turn_sequence, owner)
                });
                if !valid_issued_steering(*operation_sequence, entry.seq, active) {
                    return Err("agent steering fence has no matching active turn".into());
                }
                self.pending_steering = Some((entry.seq, entry.appended_at.clone()));
            }
            AgentLogKind::OwnerMessage { .. } => {
                let fence = self.pending_steering.take();
                let fenced = fence
                    .as_ref()
                    .map(|(sequence, at)| (*sequence, at.as_str()));
                if !valid_steering_successor(fenced, entry.seq, &entry.appended_at, true) {
                    return Err("agent steering fence has no adjacent owner message".into());
                }
                let steering = fence.is_some();
                self.transcript
                    .owner_message(transcript_message(&entry), steering)?;
            }
            AgentLogKind::AgentMessage { .. } => {
                if self.pending_steering.is_some() {
                    return Err("agent steering fence has no adjacent owner message".into());
                }
                self.transcript.agent_message(transcript_message(&entry))?;
            }
            AgentLogKind::TurnCompleted { turn_sequence } => self.transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Completed {
                    at: entry.appended_at.clone(),
                },
            )?,
            AgentLogKind::TurnFailed {
                turn_sequence,
                failure,
            } => self.transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Failed {
                    at: entry.appended_at.clone(),
                    failure: failure.clone(),
                },
            )?,
            AgentLogKind::TurnInterrupted { turn_sequence } => self.transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Interrupted {
                    at: entry.appended_at.clone(),
                },
            )?,
            AgentLogKind::ConversationGap { frames } => {
                if self.latest_conversation.is_none() || *frames == 0 {
                    return Err("agent conversation gap is invalid".into());
                }
                self.transcript.gap(*frames)?;
            }
            _ => return Ok(()),
        }
        Ok(())
    }

    pub fn finish(self, agent: &Agent) -> Result<AgentTranscript, String> {
        if !self.saw_creation || self.pending_steering.is_some() {
            return Err("agent transcript projection is incomplete".into());
        }
        let logged = self
            .latest_conversation
            .as_ref()
            .map(|(id, generation)| (id.as_str(), *generation));
        if !transcript_matches_conversation(
            agent.conversation.conversation_id.as_deref(),
            agent.conversation.runtime_generation,
            logged,
        ) {
            return Err("agent conversation identity disagrees with its projection".into());
        }
        if self.transcript.open_turn() != agent.conversation.active_turn {
            return Err("agent active turn disagrees with its projection".into());
        }
        self.transcript.validate_queued_messages(agent)?;
        self.finish_prefix(agent, agent.conversation.last_seq)
    }

    pub(super) fn finish_prefix(
        mut self,
        agent: &Agent,
        through: u64,
    ) -> Result<AgentTranscript, String> {
        self.transcript.finish_active()?;
        Ok(AgentTranscript {
            agent_id: agent.id.clone(),
            through_seq: through,
            turns: self.transcript.turns,
        })
    }
}

/// A bounded source page may split a turn. Merge messages by durable sequence;
/// scalar turn metadata repeats as observed through the original high-water mark.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTranscriptPageRequest {
    pub turn: Option<u64>,
    pub after: Option<u64>,
    pub through: Option<u64>,
    pub limit: u16,
}
impl AgentTranscriptPageRequest {
    pub fn validate(&self) -> Result<(), super::AgentReadError> {
        if !valid_transcript_page(self.turn, self.after, self.through, self.limit) {
            return Err(super::AgentReadError::InvalidPage);
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentTranscriptPage {
    pub transcript: AgentTranscript,
    pub next: Option<AgentTranscriptPageRequest>,
}

impl AgentTranscript {
    /// Page a materialized transcript from one verified source snapshot.
    pub fn into_page(
        mut self,
        request: &AgentTranscriptPageRequest,
    ) -> Result<AgentTranscriptPage, super::AgentReadError> {
        request.validate()?;
        if !transcript_page_matches_head(request.through, self.through_seq) {
            return Err(super::AgentReadError::InvalidPage);
        }
        let index = match request.turn {
            Some(sequence) => self
                .turns
                .iter()
                .position(|turn| turn.turn_sequence == sequence)
                .ok_or(super::AgentReadError::InvalidPage)?,
            None if self.turns.is_empty() => {
                return Ok(AgentTranscriptPage {
                    transcript: self,
                    next: None,
                })
            }
            None => 0,
        };
        let mut turn = self.turns[index].clone();
        let before_turn = turn.turn_sequence - 1;
        let after = request.after.unwrap_or(before_turn);
        let next_turn = self.turns.get(index + 1).map(|turn| turn.turn_sequence);
        let end = next_turn.map_or(self.through_seq, |sequence| sequence - 1);
        let through = transcript_page_end(before_turn, after, end, request.limit)
            .ok_or(super::AgentReadError::InvalidPage)?;
        turn.messages.retain(|message| {
            transcript_page_includes_message(before_turn, after, through, message.sequence)
        });
        turn.agent_messages = turn
            .messages
            .iter()
            .filter(|message| message.role == crate::sandbox::AgentTranscriptRole::Agent)
            .map(|message| message.content.clone())
            .collect();
        let next = transcript_page_successor(turn.turn_sequence, through, end, next_turn).map(
            |(turn, after)| AgentTranscriptPageRequest {
                turn: Some(turn),
                after: Some(after),
                through: Some(self.through_seq),
                limit: request.limit,
            },
        );
        self.turns = vec![turn];
        Ok(AgentTranscriptPage {
            transcript: self,
            next,
        })
    }
}
