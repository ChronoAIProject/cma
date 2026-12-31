use std::collections::BTreeMap;

#[path = "agent_reads_identity.rs"]
mod identity;

use crate::seconds_from_rfc3339;

use super::queued_message::queued_message_origin_sequence;

use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    AgentTranscript, AgentTranscriptMessage, AgentTranscriptRole, AgentTranscriptTurn,
    AgentTurnOutcome, AgentUsage, AgentUsageReading, TypedFailure,
};
use cma_conversation_domain::agent_usage::UsageFold;
use cma_conversation_domain::log_projection::{
    plan_native_retirement, valid_issued_steering, valid_metadata_count, valid_metadata_pair,
    valid_native_open_generation, valid_retained_model, valid_retained_native_id,
    valid_steering_successor, valid_turn_metadata_target, NativeRetirement,
};
use cma_conversation_domain::log_replay::{
    log_origin, queued_row_agrees, turn_start, LogOrigin, TurnStart,
};
use cma_conversation_domain::transcript_rows::{valid_transcript_owner, valid_transcript_turn};

pub(super) struct AgentLogProjection {
    pub(super) transcript: AgentTranscript,
    pub(super) usage: AgentUsageReading,
}

/// Reuse the native identity validator for the bounded unpublished-open proof.
pub(super) fn validate_projection_identity(
    agent: &Agent,
    entries: &[AgentLogEntry],
) -> Result<(), String> {
    identity::validate(agent, None, entries)
}

pub(super) fn fold_agent_log(
    agent: &Agent,
    entries: &[AgentLogEntry],
) -> Result<AgentLogProjection, String> {
    agent
        .validate_worktree_recoveries()
        .map_err(|error| error.to_string())?;
    let Some(first) = entries.first() else {
        return Err("agent log has no creation record".into());
    };
    let creation = match &first.kind {
        AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } => {
            Some(workspace_id == &agent.workspace_id && worktree_id == agent.creation_worktree_id())
        }
        _ => None,
    };
    match log_origin(creation) {
        LogOrigin::Accept => {}
        LogOrigin::Foreign => return Err("agent creation log lineage does not match".into()),
        LogOrigin::Missing => return Err("agent log does not begin with creation".into()),
    }

    let mut transcript = TranscriptFold::default();
    let mut usage = UsageFold::default();
    let mut latest_conversation: Option<(String, u64)> = None;
    for (index, entry) in entries.iter().enumerate() {
        if entry.agent_id != agent.id || entry.seq == 0 {
            return Err("agent log identity or sequence is invalid".into());
        }
        if seconds_from_rfc3339(&entry.appended_at).is_none() {
            return Err("agent log timestamp is invalid".into());
        }
        match &entry.kind {
            AgentLogKind::Created { .. } if entry.seq != 1 => {
                return Err("agent log contains duplicate creation".into());
            }
            AgentLogKind::ConversationOpened {
                conversation_id,
                runtime_generation,
            } => {
                let previous = latest_conversation
                    .as_ref()
                    .map(|(_, generation)| *generation);
                if !valid_native_open_generation(
                    transcript.open_turn(),
                    previous,
                    *runtime_generation,
                ) || !valid_retained_native_id(conversation_id)
                {
                    return Err("agent conversation boundary is invalid".into());
                }
                latest_conversation = Some((conversation_id.clone(), *runtime_generation));
                usage.open_generation(*runtime_generation)?;
            }
            AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            } => {
                let current = latest_conversation
                    .as_ref()
                    .map(|(_, generation)| *generation);
                match plan_native_retirement(
                    transcript.open_turn(),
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
                        if let Some((_, current)) = latest_conversation.as_mut() {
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
                    latest_conversation.is_some(),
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
                transcript.start(*turn_sequence, origin_key.clone(), &entry.appended_at)?;
            }
            AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            } => {
                let turn = transcript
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
            } if !valid_issued_steering(
                *operation_sequence,
                entry.seq,
                transcript.active.as_ref().map(|turn| {
                    let owner = turn.owner_message.as_ref().map(|_| turn.turn_sequence);
                    (turn.turn_sequence, owner)
                }),
            ) || !entries.get(index + 1).is_some_and(|next| {
                valid_steering_successor(
                    Some((entry.seq, &entry.appended_at)),
                    next.seq,
                    &next.appended_at,
                    matches!(next.kind, AgentLogKind::OwnerMessage { .. }),
                )
            }) =>
            {
                return Err("agent steering fence has no matching active-turn input".into());
            }
            AgentLogKind::OwnerMessage { .. } => {
                let steering = index.checked_sub(1).is_some_and(|previous| {
                    matches!(
                        entries[previous].kind,
                        AgentLogKind::OperationDeliveryChanged {
                            operation: AgentOperationKind::Steer,
                            state: AgentOperationDelivery::DispatchFenced,
                            ..
                        }
                    )
                });
                transcript.owner_message(transcript_message(entry), steering)?
            }
            AgentLogKind::AgentMessage { .. } => {
                transcript.agent_message(transcript_message(entry))?
            }
            AgentLogKind::TurnCompleted { turn_sequence } => transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Completed {
                    at: entry.appended_at.clone(),
                },
            )?,
            AgentLogKind::TurnFailed {
                turn_sequence,
                failure,
            } => transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Failed {
                    at: entry.appended_at.clone(),
                    failure: failure.clone(),
                },
            )?,
            AgentLogKind::TurnInterrupted { turn_sequence } => transcript.finish(
                *turn_sequence,
                AgentTurnOutcome::Interrupted {
                    at: entry.appended_at.clone(),
                },
            )?,
            AgentLogKind::UsageUpdated {
                input_tokens,
                output_tokens,
                context_used,
                context_window,
                turn_sequence,
                turn_input_tokens,
                turn_output_tokens,
            } => {
                usage.observed = Some(AgentUsage {
                    input_tokens: *input_tokens,
                    output_tokens: *output_tokens,
                    context_used: *context_used,
                    context_window: *context_window,
                    current_turn: turn_sequence.map(|turn_sequence| super::AgentTurnUsage {
                        turn_sequence,
                        input_tokens: *turn_input_tokens,
                        output_tokens: *turn_output_tokens,
                    }),
                });
            }
            AgentLogKind::Usage {
                input_tokens,
                output_tokens,
                context_used,
                context_window,
            } => usage.observe(
                *input_tokens,
                *output_tokens,
                *context_used,
                *context_window,
            )?,
            AgentLogKind::ConversationGap { frames } => {
                if latest_conversation.is_none() || *frames == 0 {
                    return Err("agent conversation gap is invalid".into());
                }
                transcript.gap(*frames)?;
            }
            _ => {}
        }
    }

    identity::validate(agent, latest_conversation.as_ref(), entries)?;
    if transcript.open_turn() != agent.conversation.active_turn {
        return Err("agent active turn disagrees with its log".into());
    }
    transcript.validate_queued_messages(agent)?;
    transcript.finish_active()?;

    Ok(AgentLogProjection {
        transcript: AgentTranscript {
            agent_id: agent.id.clone(),
            through_seq: agent.conversation.last_seq,
            turns: transcript.turns,
        },
        usage: AgentUsageReading {
            agent_id: agent.id.clone(),
            through_seq: agent.conversation.last_seq,
            usage: usage.reading(),
        },
    })
}

#[derive(Default)]
pub(super) struct TranscriptFold {
    pub(super) turns: Vec<AgentTranscriptTurn>,
    pub(super) active: Option<ActiveTurn>,
    pub(super) queued_owner_messages: BTreeMap<u64, QueuedOwnerMessage>,
}

pub(super) struct QueuedOwnerMessage {
    pub(super) message: AgentTranscriptMessage,
    pub(super) used: bool,
}

impl TranscriptFold {
    pub(super) fn open_turn(&self) -> Option<u64> {
        self.active.as_ref().map(|turn| turn.turn_sequence)
    }

    pub(super) fn start(
        &mut self,
        turn_sequence: u64,
        origin_key: Option<String>,
        started_at: &str,
    ) -> Result<(), String> {
        let last = self.turns.last().map(|turn| turn.turn_sequence);
        if !valid_transcript_turn(self.active.is_some(), last, turn_sequence) {
            return Err("agent turns are nested or out of order".into());
        }
        let owner_message = match origin_key
            .as_deref()
            .and_then(queued_message_origin_sequence)
        {
            Some(sequence) => {
                let queued = self
                    .queued_owner_messages
                    .get_mut(&sequence)
                    .ok_or_else(|| {
                        "queued turn has no matching admitted owner message".to_string()
                    })?;
                queued.used = true;
                Some(queued.message.clone())
            }
            None => None,
        };
        self.active = Some(ActiveTurn {
            turn_sequence,
            started_at: started_at.into(),
            origin_key,
            owner_message: owner_message
                .as_ref()
                .map(|message| message.content.clone()),
            messages: owner_message.into_iter().collect(),
            agent_messages: Vec::new(),
            metadata: None,
            lost_frames: 0,
        });
        Ok(())
    }

    pub(super) fn owner_message(
        &mut self,
        message: AgentTranscriptMessage,
        steering: bool,
    ) -> Result<(), String> {
        if let Some(turn) = self.active.as_mut() {
            if !valid_transcript_owner(
                steering,
                turn.owner_message.is_some(),
                !turn.agent_messages.is_empty(),
            ) {
                return Err("agent turn has an invalid owner message".into());
            }
            if !steering {
                turn.owner_message = Some(message.content.clone());
            }
            turn.messages.push(message);
            return Ok(());
        }
        self.queued_owner_messages
            .insert(
                message.sequence,
                QueuedOwnerMessage {
                    message,
                    used: false,
                },
            )
            .is_none()
            .then_some(())
            .ok_or_else(|| "agent log contains a duplicate queued owner message".into())
    }

    pub(super) fn validate_queued_messages(&self, agent: &Agent) -> Result<(), String> {
        let queued = agent
            .conversation
            .queued_messages
            .iter()
            .filter(|message| message.state == super::QueuedMessageState::Queued)
            .map(|message| (message.sequence, message.content.as_str()))
            .collect::<BTreeMap<_, _>>();
        let logged = &self.queued_owner_messages;
        let agrees = |sequence: &u64| {
            let content = logged
                .get(sequence)
                .map(|message| message.message.content.as_str());
            queued_row_agrees(
                logged.get(sequence).map(|message| message.used),
                queued.get(sequence).map(|queued| content == Some(*queued)),
            )
        };
        (logged.keys().all(agrees) && queued.keys().all(agrees))
            .then_some(())
            .ok_or_else(|| "queued owner messages disagree with durable queue state".into())
    }

    pub(super) fn agent_message(&mut self, message: AgentTranscriptMessage) -> Result<(), String> {
        let turn = self
            .active
            .as_mut()
            .ok_or_else(|| "agent message is outside a turn".to_string())?;
        if turn.owner_message.is_none() {
            return Err("agent message precedes its owner message".into());
        }
        turn.agent_messages.push(message.content.clone());
        turn.messages.push(message);
        Ok(())
    }

    pub(super) fn gap(&mut self, frames: u64) -> Result<(), String> {
        // A declared transport gap does not invalidate the surrounding durable
        // log. Preserve it for event readers and scope incomplete output to the
        // active turn; an idle gap cannot fail a later, independent turn.
        if let Some(turn) = self.active.as_mut() {
            turn.lost_frames = turn
                .lost_frames
                .checked_add(frames)
                .ok_or_else(|| "agent conversation gap count overflowed".to_string())?;
        }
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        turn_sequence: u64,
        outcome: AgentTurnOutcome,
    ) -> Result<(), String> {
        let turn = self
            .active
            .take()
            .ok_or_else(|| "agent turn outcome is outside a turn".to_string())?;
        if turn.turn_sequence != turn_sequence {
            return Err("agent turn outcome sequence does not match".into());
        }
        self.turns.push(turn.into_transcript(outcome)?);
        Ok(())
    }

    pub(super) fn finish_active(&mut self) -> Result<(), String> {
        if let Some(turn) = self.active.take() {
            self.turns
                .push(turn.into_transcript(AgentTurnOutcome::Active)?);
        }
        Ok(())
    }
}

pub(super) struct ActiveTurn {
    pub(super) turn_sequence: u64,
    pub(super) started_at: String,
    pub(super) origin_key: Option<String>,
    pub(super) owner_message: Option<String>,
    pub(super) agent_messages: Vec<String>,
    pub(super) messages: Vec<AgentTranscriptMessage>,
    pub(super) metadata: Option<BTreeMap<String, String>>,
    pub(super) lost_frames: u64,
}

impl ActiveTurn {
    fn into_transcript(self, outcome: AgentTurnOutcome) -> Result<AgentTranscriptTurn, String> {
        let outcome = match outcome {
            AgentTurnOutcome::Completed { at } if self.lost_frames > 0 => {
                AgentTurnOutcome::Failed {
                    at,
                    failure: TypedFailure {
                        class: "conversation_output_gap".into(),
                        detail: format!(
                            "{} runtime output frames were lost. Recorded messages are preserved, but this output is incomplete.",
                            self.lost_frames
                        ),
                    },
                }
            }
            outcome => outcome,
        };
        Ok(AgentTranscriptTurn {
            retained_output: super::AgentRetainedOutputAvailability::from_outcome(&outcome),
            turn_sequence: self.turn_sequence,
            started_at: self.started_at,
            origin_key: self.origin_key,
            owner_message: self
                .owner_message
                .ok_or_else(|| "agent turn has no owner message".to_string())?,
            agent_messages: self.agent_messages,
            messages: self.messages,
            metadata: self.metadata.unwrap_or_default(),
            outcome,
        })
    }
}

pub(super) fn transcript_message(entry: &AgentLogEntry) -> AgentTranscriptMessage {
    let (role, content) = match &entry.kind {
        AgentLogKind::OwnerMessage { content } => (AgentTranscriptRole::Owner, content),
        AgentLogKind::AgentMessage { content } => (AgentTranscriptRole::Agent, content),
        _ => unreachable!("only message entries become transcript messages"),
    };
    AgentTranscriptMessage {
        sequence: entry.seq,
        role,
        content: content.clone(),
        appended_at: entry.appended_at.clone(),
    }
}
