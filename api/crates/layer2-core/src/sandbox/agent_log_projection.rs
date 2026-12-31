//! Incremental semantic facts. Text remains in the original immutable events;
//! neither a long turn nor a long history grows this current-state record.
use cma_conversation_domain::agent_usage::UsageFold;
use cma_conversation_domain::log_projection::{
    final_turn_answer, plan_agent_message_projection, plan_gap_projection, plan_native_retirement,
    plan_owner_projection, plan_queued_origin_effects, plan_response_evidence,
    plan_terminal_projection, plan_turn_title, select_native_projection, select_response_turn,
    select_usage_target, valid_completed_projection, valid_generation_projection,
    valid_issued_steering, valid_metadata_count, valid_metadata_pair, valid_native_open_generation,
    valid_observed_source, valid_pending_prewrite_source, valid_projection_followups,
    valid_projection_head, valid_publication_head, valid_publication_stamps, valid_retained_model,
    valid_retained_native_id, valid_steering_successor, valid_turn_metadata_target,
    validate_turn_fact_evidence, FirstMessageProjection, GapProjection, NativeProjection,
    NativeRetirement, OwnerProjection, PrewriteEvidence, ProjectionHead, PublicationHead,
    QueuedOriginEffect, ResponseEvidenceEffect, ResponseEvidenceEvent, ResponseTurn,
    TerminalLogKind, TerminalProjectionOutcome, TurnFactEvidence, TurnFactOutcome,
    TurnFactPositions, TurnFactValidation, UsageTarget, MAX_PUBLICATION_ROWS,
};
use cma_conversation_domain::log_replay::{turn_start, TurnStart};
use serde::{Deserialize, Serialize};

use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    AgentTranscriptRole, AgentTurnOutcome, AgentTurnUsage, AgentUsage,
};

mod legacy;
mod observe;
mod publication;
mod response;
pub use legacy::BoundedAgentLogFold;

pub(super) fn retained_work_event(kind: &AgentLogKind, event: &str, action: &str) -> bool {
    let AgentLogKind::Historical { payload, .. } = kind else {
        return false;
    };
    payload.get("type").and_then(serde_json::Value::as_str) == Some(event)
        && payload.get("step").and_then(serde_json::Value::as_str) == Some(action)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLogProjectionState {
    pub through_seq: u64,
    /// Whether any settings operation precedes the next turn.
    pub settings_changed: bool,
    #[serde(deserialize_with = "required_nullable")]
    pending_prewrite_failure: Option<(u64, u64, String)>,
    /// Max event.runtime_generation, independently for each native boundary kind.
    /// Zero is a certified absence only when this state covers the captured head.
    pub max_opened_generation: u64,
    pub max_retired_generation: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_conversation: Option<(String, u64)>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_turn: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_task_status: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub title_turn: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_commands: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_plan: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_metadata: Option<u64>,
    pub has_owner_input: bool,
    pub approval_epoch: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub active: Option<AgentLogTurnFacts>,
    #[serde(deserialize_with = "required_nullable")]
    pub latest_completed: Option<AgentLogTurnFacts>,
    #[serde(deserialize_with = "required_nullable")]
    pub open_completion: Option<(u64, String)>,
    pub duplicate_open_completion: bool,
    #[serde(deserialize_with = "required_nullable")]
    pub steering: Option<(u64, String)>,
    pub unconsumed_queue: Vec<AgentLogQueuedReference>,
    usage: UsageFold<AgentUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLogQueuedReference {
    pub sequence: u64,
    pub payload_sha256: String,
}

/// Original immutable references from one certified source snapshot. A store
/// reads all three together so an active segment is validated only once.
pub struct AgentLogAnswerEvidence {
    pub facts: AgentLogTurnFacts,
    pub start: AgentLogEntry,
    pub message: AgentLogEntry,
    pub terminal: AgentLogEntry,
}

pub enum AgentLogTurnLookup {
    Legacy,
    Inactive,
    Active {
        start: Box<AgentLogEntry>,
        gap: Option<Box<AgentLogEntry>>,
    },
}

pub enum AgentLogAnswerLookup {
    Legacy,
    NotFinal,
    Answer(Box<AgentLogAnswerEvidence>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLogTurnFacts {
    pub turn_sequence: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub previous_turn: Option<u64>,
    pub started_at: String,
    #[serde(deserialize_with = "required_nullable")]
    pub origin_key: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    pub model: Option<String>,
    /// A model-less turn may use the immutable creation profile only if true.
    pub legacy_model_known: bool,
    /// Last response usage in [turn start, next turn start), including after terminal.
    #[serde(deserialize_with = "required_nullable")]
    pub response_usage: Option<AgentTurnUsage>,
    #[serde(deserialize_with = "required_nullable")]
    pub response_usage_sequence: Option<u64>,
    /// Exact adjacent SendMessage PreWriteFailed before the original failed terminal.
    /// The reader still verifies source failure detail and current command authority.
    #[serde(deserialize_with = "required_nullable")]
    pub prewrite_failure_sequence: Option<u64>,
    /// Last approval change before this turn's terminal. Together with the
    /// indexed pending set this preserves command delivery/approval ordering.
    #[serde(deserialize_with = "required_nullable")]
    pub approval_change_sequence: Option<u64>,
    pub conversation_id: String,
    pub runtime_generation: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub usage: Option<AgentTurnUsage>,
    #[serde(deserialize_with = "required_nullable")]
    pub usage_sequence: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub owner_sequence: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub first_assistant_sequence: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub last_message: Option<(u64, AgentTranscriptRole, bool)>,
    #[serde(deserialize_with = "required_nullable")]
    pub metadata_sequence: Option<u64>,
    pub lost_frames: u64,
    #[serde(deserialize_with = "required_nullable")]
    pub first_gap_sequence: Option<u64>,
    #[serde(deserialize_with = "required_nullable")]
    pub end_sequence: Option<u64>,
    pub source_completed: bool,
    pub title_eligible: bool,
    pub outcome: AgentTurnOutcome,
}

impl AgentLogTurnFacts {
    pub fn validate(&self, through_seq: u64) -> Result<(), String> {
        let decision = validate_turn_fact_evidence(TurnFactEvidence {
            positions: TurnFactPositions {
                turn: self.turn_sequence,
                through: through_seq,
                generation: self.runtime_generation,
                usage_turn: self.usage.map(|usage| usage.turn_sequence),
                usage: self.usage_sequence,
                previous: self.previous_turn,
                owner: self.owner_sequence,
                first_assistant: self.first_assistant_sequence,
                last_message: self
                    .last_message
                    .as_ref()
                    .map(|(sequence, role, _)| (*sequence, *role == AgentTranscriptRole::Agent)),
                metadata: self.metadata_sequence,
                terminal: self.end_sequence,
                first_gap: self.first_gap_sequence,
                lost_frames: self.lost_frames,
                source_completed: self.source_completed,
                outcome: match &self.outcome {
                    AgentTurnOutcome::Active => TurnFactOutcome::Active,
                    AgentTurnOutcome::Completed { .. } => TurnFactOutcome::Completed,
                    AgentTurnOutcome::Failed { .. } => TurnFactOutcome::Failed,
                    AgentTurnOutcome::Interrupted { .. } => TurnFactOutcome::Interrupted,
                },
            },
            response_usage_turn: self.response_usage.map(|usage| usage.turn_sequence),
            response_usage_sequence: self.response_usage_sequence,
            approval_change_sequence: self.approval_change_sequence,
            prewrite_failure_sequence: self.prewrite_failure_sequence,
            conversation_id: &self.conversation_id,
            model: self.model.as_deref(),
            start_dated: crate::seconds_from_rfc3339(&self.started_at).is_some(),
        });
        match decision {
            TurnFactValidation::Valid => Ok(()),
            TurnFactValidation::ResponseOutOfInterval => {
                Err("Agent response facts are outside their original interval".into())
            }
            TurnFactValidation::TurnOutOfInterval => {
                Err("Agent turn evidence is outside its certified source interval".into())
            }
        }
    }

    pub fn final_answer_sequence(&self) -> Option<u64> {
        final_turn_answer(
            matches!(self.outcome, AgentTurnOutcome::Completed { .. }),
            self.lost_frames,
            self.last_message
                .as_ref()
                .map(|(sequence, role, nonempty)| {
                    (*sequence, *role == AgentTranscriptRole::Agent, *nonempty)
                }),
        )
    }
}

/// At most a fixed number of evidence upserts per source event. Sets that grow
/// with history live in indexed rows, never arrays in the current-state record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentLogEvidenceChange {
    Turn(Box<AgentLogTurnFacts>),
    Message {
        sequence: u64,
        turn_sequence: u64,
        role: AgentTranscriptRole,
    },
    Queued {
        sequence: u64,
        consumed_by: Option<u64>,
    },
    Approval {
        approval_id: String,
        request_sequence: Option<u64>,
        turn_sequence: Option<u64>,
        epoch: u64,
    },
    Operation {
        operation_sequence: u64,
        sequence: u64,
    },
}

impl AgentLogProjectionState {
    pub fn usage(&self) -> AgentUsage {
        self.usage.reading()
    }

    /// A queued owner reference must be loaded from the exact indexed evidence
    /// and original source event before passing it here.
    pub fn queued_owner(entry: &AgentLogEntry) -> Option<u64> {
        match &entry.kind {
            AgentLogKind::TurnStarted {
                origin_key: Some(key),
                ..
            } => super::queued_message::queued_message_origin_sequence(key),
            _ => None,
        }
    }

    pub fn observe(
        &mut self,
        agent: &Agent,
        entry: &AgentLogEntry,
        queued_owner: Option<u64>,
    ) -> Result<Vec<AgentLogEvidenceChange>, String> {
        if !valid_observed_source(
            agent.id.as_str(),
            entry.agent_id.as_str(),
            self.through_seq,
            entry.seq,
            crate::seconds_from_rfc3339(&entry.appended_at).is_some(),
        ) || queued_owner != Self::queued_owner(entry)
        {
            return Err("Agent log projection source identity is invalid".into());
        }
        if !valid_steering_successor(
            self.steering
                .as_ref()
                .map(|(position, at)| (*position, at.as_str())),
            entry.seq,
            &entry.appended_at,
            matches!(entry.kind, AgentLogKind::OwnerMessage { .. }),
        ) {
            return Err("Agent steering fence has no adjacent owner message".into());
        }
        if queued_owner.is_some_and(|sequence| {
            sequence >= entry.seq
                || !self
                    .unconsumed_queue
                    .iter()
                    .any(|source| source.sequence == sequence)
        }) {
            return Err("queued turn has no unconsumed original owner message".into());
        }
        let changes = self.apply(agent, entry, queued_owner)?;
        self.through_seq = entry.seq;
        Ok(changes)
    }

    /// Verify a point-proved original queued input before publishing its turn.
    pub fn validate_queued_source(&self, entry: &AgentLogEntry) -> Result<(), String> {
        let AgentLogKind::OwnerMessage { content } = &entry.kind else {
            return Err("queued source is not an original owner message".into());
        };
        let hash = legacy::payload_digest(content);
        if entry.seq == 0
            || entry.seq > self.through_seq
            || !self
                .unconsumed_queue
                .iter()
                .any(|source| source.sequence == entry.seq && source.payload_sha256 == hash)
        {
            return Err("queued source differs from certified owner input".into());
        }
        Ok(())
    }

    pub fn validate_aggregate(&self, agent: &Agent) -> Result<(), String> {
        agent
            .validate_worktree_recoveries()
            .map_err(|e| e.to_string())?;
        let active = self.active.as_ref().map(|turn| turn.turn_sequence);
        if !valid_pending_prewrite_source(
            self.pending_prewrite_failure
                .as_ref()
                .map(|(operation, sequence, at)| PrewriteEvidence {
                    operation: *operation,
                    source: *sequence,
                    stamp: at,
                }),
            self.pending_prewrite_failure
                .as_ref()
                .is_some_and(|(_, _, at)| crate::seconds_from_rfc3339(at).is_some()),
            self.through_seq,
            active,
        ) {
            return Err("Agent pending pre-write failure is outside its source interval".into());
        }
        if !valid_generation_projection(
            self.max_opened_generation,
            self.max_retired_generation,
            self.latest_conversation
                .as_ref()
                .map(|(_, generation)| *generation),
        ) {
            return Err("Agent generation maxima disagree with the certified projection".into());
        }
        if !valid_projection_head(ProjectionHead {
            through: self.through_seq,
            source_head: agent.conversation.last_seq,
            source_active: agent.conversation.active_turn,
            active,
            completed: self
                .latest_completed
                .as_ref()
                .map(|turn| turn.turn_sequence),
            latest: self.latest_turn,
            title: self.title_turn,
            task_status: self.latest_task_status,
            steering: self.steering.as_ref().map(|(position, _)| *position),
        }) || !valid_projection_followups(
            self.through_seq,
            active,
            self.latest_commands,
            self.latest_plan,
            self.latest_metadata,
        ) || self.unconsumed_queue.len() > super::MAX_QUEUED_AGENT_MESSAGES
            || self.unconsumed_queue.len()
                != agent
                    .conversation
                    .queued_messages
                    .iter()
                    .filter(|queued| queued.state == super::QueuedMessageState::Queued)
                    .count()
            || self
                .unconsumed_queue
                .windows(2)
                .any(|pair| pair[0].sequence >= pair[1].sequence)
            || self
                .unconsumed_queue
                .iter()
                .any(|source| source.sequence == 0 || source.sequence > self.through_seq)
            || self.unconsumed_queue.iter().any(|source| {
                !agent.conversation.queued_messages.iter().any(|queued| {
                    queued.state == super::QueuedMessageState::Queued
                        && queued.sequence == source.sequence
                        && queued.payload_sha256 == source.payload_sha256
                })
            })
        {
            return Err("Agent log projection does not cover the aggregate".into());
        }
        if let Some(turn) = &self.active {
            turn.validate(self.through_seq)?;
        }
        if let Some(turn) = &self.latest_completed {
            turn.validate(self.through_seq)?;
            if !valid_completed_projection(
                turn.turn_sequence,
                turn.end_sequence,
                self.latest_turn,
                active,
            ) {
                return Err("Agent completed turn projection is inconsistent".into());
            }
        }
        match select_native_projection(
            agent.conversation.conversation_id.as_deref(),
            agent.conversation.runtime_generation,
            self.latest_conversation
                .as_ref()
                .map(|(id, generation)| (id.as_str(), *generation)),
            self.duplicate_open_completion,
        ) {
            NativeProjection::Confirmed => Ok(()),
            NativeProjection::Duplicate => Err("Agent initial native open is duplicated".into()),
            NativeProjection::ValidateUnpublished => {
                let entries = self
                    .open_completion
                    .iter()
                    .map(|(seq, at)| AgentLogEntry {
                        agent_id: agent.id.clone(),
                        seq: *seq,
                        appended_at: at.clone(),
                        kind: AgentLogKind::Historical {
                            payload: serde_json::json!({
                                "type": "work_step_completed", "step": "open_conversation"
                            }),
                            preparation_failure: None,
                        },
                    })
                    .collect::<Vec<_>>();
                // Reuse the existing unpublished-native identity proof.
                super::agent_reads_fold::validate_projection_identity(agent, &entries)
            }
            NativeProjection::Mismatch => {
                Err("Agent conversation identity disagrees with its projection".into())
            }
        }
    }
}

fn first_message_projection(agent: &Agent) -> Option<FirstMessageProjection> {
    let first = agent.conversation.first_message.as_ref()?;
    Some(FirstMessageProjection {
        is_task: first.purpose == Some(super::FirstMessagePurpose::Task),
        turn_sequence: first.turn_sequence,
    })
}

// Nullable durable fields are required; omission must not silently become None.
fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[cfg(test)]
mod tests;
