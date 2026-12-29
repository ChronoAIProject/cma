//! Apply only this append batch to the persisted working state.
use super::*;
use crate::sandbox::queued_message::queued_message_origin_sequence;
use cma_conversation_domain::checkpoint::{
    finish_checkpoint_turn,
    input::{
        agent_message_count, is_adjacent_entry, owner_message_target, owner_steering,
        queued_owner_index, steering_successor, take_queued_owner, InputError, OwnerMessageTarget,
    },
    CheckpointTurn, CheckpointTurnMismatch,
};

impl AgentLogCheckpoint {
    pub(super) fn apply_entry(&mut self, entry: &AgentLogEntry) -> Result<(), SandboxStoreError> {
        use crate::sandbox::{AgentLogKind, AgentOperationDelivery, AgentOperationKind};
        if seconds_from_rfc3339(&entry.appended_at).is_none() {
            return Err(SandboxStoreError::Corrupt(
                "agent log timestamp is invalid".into(),
            ));
        }
        if !is_adjacent_entry(self.steering_expected_sequence, entry.seq) {
            return Err(SandboxStoreError::Corrupt(
                "steering fence has no adjacent owner message".into(),
            ));
        }
        match &entry.kind {
            AgentLogKind::Created { .. } => {
                if self.creation_seen || entry.seq != 1 {
                    return Err(SandboxStoreError::Corrupt(
                        "agent log contains duplicate creation".into(),
                    ));
                }
                self.creation_seen = true;
            }
            AgentLogKind::ConversationOpened {
                conversation_id,
                runtime_generation,
            } => {
                if self.active_turn_sequence.is_some()
                    || conversation_id.trim().is_empty()
                    || conversation_id.len() > 512
                    || *runtime_generation == 0
                    || self
                        .runtime_generation
                        .is_some_and(|previous| *runtime_generation <= previous)
                {
                    return Err(SandboxStoreError::Corrupt(
                        "invalid conversation boundary".into(),
                    ));
                }
                self.conversation_id = Some(conversation_id.clone());
                self.runtime_generation = Some(*runtime_generation);
            }
            AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            } => {
                if self.active_turn_sequence.is_some()
                    || self.runtime_generation != Some(*previous_generation)
                    || previous_generation.checked_add(1) != Some(*runtime_generation)
                {
                    return Err(SandboxStoreError::Corrupt(
                        "invalid runtime generation transition".into(),
                    ));
                }
                self.runtime_generation = Some(*runtime_generation);
            }
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                model,
                ..
            } => {
                if self.conversation_id.is_none()
                    || self.active_turn_sequence.is_some()
                    || *turn_sequence == 0
                    || *turn_sequence != entry.seq
                    || self
                        .latest_started_turn_sequence
                        .is_some_and(|previous| previous >= *turn_sequence)
                    || model.as_ref().is_some_and(|model| {
                        model.len() > 256
                            || model.trim() != model
                            || model.chars().any(char::is_control)
                    })
                {
                    return Err(SandboxStoreError::Corrupt("nested or invalid turn".into()));
                }
                self.latest_started_turn_sequence = Some(*turn_sequence);
                self.active_turn_sequence = Some(*turn_sequence);
                self.latest_message_sequence = None;
                self.latest_message_role = None;
                self.latest_message_nonempty = false;
                self.active_owner_message = false;
                self.active_agent_message_count = 0;
                self.active_gap_frames = 0;
                self.turn_metadata_set = false;
                self.latest_outcome = Some(TurnOutcome::Active);
                self.answer_turn_sequence = None;
                self.answer_sequence = None;
                if let Some(sequence) = origin_key
                    .as_deref()
                    .and_then(queued_message_origin_sequence)
                {
                    let queued = take_queued_owner(&mut self.queued_owner_messages, sequence)
                        .ok_or_else(|| {
                            SandboxStoreError::Corrupt("queued turn has no owner message".into())
                        })?;
                    self.active_owner_message = true;
                    self.latest_message_sequence = Some(queued.sequence);
                    self.latest_message_role = Some(MessageRole::Owner);
                    self.latest_message_nonempty = queued.nonempty;
                }
            }
            AgentLogKind::TurnMetadataSet { turn_sequence, .. } => {
                if self.active_turn_sequence != Some(*turn_sequence) || self.turn_metadata_set {
                    return Err(SandboxStoreError::Corrupt(
                        "invalid turn metadata transition".into(),
                    ));
                }
                let AgentLogKind::TurnMetadataSet { metadata, .. } = &entry.kind else {
                    unreachable!()
                };
                if metadata.is_empty()
                    || metadata.len() > 16
                    || metadata
                        .iter()
                        .any(|(key, value)| key.chars().count() > 64 || value.chars().count() > 512)
                {
                    return Err(SandboxStoreError::Corrupt("invalid turn metadata".into()));
                }
                self.turn_metadata_set = true;
            }
            AgentLogKind::OwnerMessage { content } => {
                let steering = owner_steering(
                    self.steering_expected_sequence,
                    self.steering_fence_appended_at.as_deref(),
                    entry.seq,
                    &entry.appended_at,
                )
                .map_err(input_error)?;
                self.steering_expected_sequence = None;
                self.steering_fence_appended_at = None;
                match owner_message_target(
                    self.active_turn_sequence.is_some(),
                    self.active_owner_message,
                    self.active_agent_message_count,
                    steering,
                )
                .map_err(input_error)?
                {
                    OwnerMessageTarget::Queue => {
                        if queued_owner_index(&self.queued_owner_messages, entry.seq).is_some() {
                            return Err(SandboxStoreError::Corrupt(
                                "duplicate queued owner message".into(),
                            ));
                        }
                        self.queued_owner_messages.push(QueuedOwnerMessage {
                            sequence: entry.seq,
                            content_sha256: format!("{:x}", Sha256::digest(content.as_bytes())),
                            nonempty: !content.trim().is_empty(),
                        });
                    }
                    target @ (OwnerMessageTarget::Initial | OwnerMessageTarget::Steering) => {
                        self.active_owner_message |= target == OwnerMessageTarget::Initial;
                        self.latest_message_sequence = Some(entry.seq);
                        self.latest_message_role = Some(MessageRole::Owner);
                        self.latest_message_nonempty = !content.trim().is_empty();
                    }
                }
            }
            AgentLogKind::AgentMessage { content } => {
                self.active_agent_message_count = agent_message_count(
                    self.active_turn_sequence.is_some(),
                    self.active_owner_message,
                    self.steering_expected_sequence,
                    self.active_agent_message_count,
                )
                .map_err(input_error)?;
                self.latest_message_sequence = Some(entry.seq);
                self.latest_message_role = Some(MessageRole::Agent);
                self.latest_message_nonempty = !content.trim().is_empty();
            }
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation: AgentOperationKind::Steer,
                state: AgentOperationDelivery::DispatchFenced,
            } => {
                self.steering_expected_sequence = Some(
                    steering_successor(*operation_sequence, entry.seq, self.active_owner_message)
                        .map_err(input_error)?,
                );
                self.steering_fence_appended_at = Some(entry.appended_at.clone());
            }
            AgentLogKind::OperationDeliveryChanged { .. } => {}
            AgentLogKind::TurnCompleted { turn_sequence } => {
                self.finish_turn(*turn_sequence, TurnOutcome::Completed)?;
            }
            AgentLogKind::TurnFailed { turn_sequence, .. } => {
                self.finish_turn(*turn_sequence, TurnOutcome::Failed)?;
            }
            AgentLogKind::TurnInterrupted { turn_sequence } => {
                self.finish_turn(*turn_sequence, TurnOutcome::Interrupted)?;
            }
            AgentLogKind::ConversationGap { frames } => {
                if self.conversation_id.is_none() || *frames == 0 {
                    return Err(SandboxStoreError::Corrupt(
                        "invalid conversation gap".into(),
                    ));
                }
                if self.active_turn_sequence.is_some() {
                    self.active_gap_frames =
                        self.active_gap_frames.checked_add(*frames).ok_or_else(|| {
                            SandboxStoreError::Corrupt(
                                "agent conversation gap count overflowed".into(),
                            )
                        })?;
                }
            }
            AgentLogKind::Usage { .. } if self.conversation_id.is_none() => {
                return Err(SandboxStoreError::Corrupt(
                    "agent usage precedes its conversation".into(),
                ));
            }
            AgentLogKind::SkillInstallationChanged { .. }
            | AgentLogKind::AgentMessageDelta { .. }
            | AgentLogKind::Historical { .. }
            | AgentLogKind::InitialPreparationFailed { .. }
            | AgentLogKind::LifecycleCapacityExhausted { .. }
            | AgentLogKind::ControlOperationFailed { .. }
            | AgentLogKind::ToolCallStarted { .. }
            | AgentLogKind::ToolCallUpdated { .. }
            | AgentLogKind::ToolOutputReported { .. }
            | AgentLogKind::ToolExitCodeReported { .. }
            | AgentLogKind::ApprovalRequested { .. }
            | AgentLogKind::ApprovalResolved { .. }
            | AgentLogKind::ExternalApprovalRequested { .. }
            | AgentLogKind::ExternalApprovalResolved { .. }
            | AgentLogKind::Usage { .. }
            | AgentLogKind::RuntimeMetadataChanged { .. }
            | AgentLogKind::UsageUpdated { .. }
            | AgentLogKind::ModeChanged { .. }
            | AgentLogKind::PlanSet { .. }
            | AgentLogKind::ConfigOptionsSet { .. }
            | AgentLogKind::AvailableCommandsSet { .. }
            | AgentLogKind::SignInRequired { .. }
            | AgentLogKind::StatusChanged { .. }
            | AgentLogKind::FirstMessageChanged { .. }
            | AgentLogKind::TitleSet { .. }
            | AgentLogKind::Stopped { .. }
            | AgentLogKind::Deleted => {}
        }
        Ok(())
    }

    // formal: blocked — Project the persisted turn into its domain transition and return the exact store refusal. | cross-crate state update | The typed domain call and store error conversion span different compiled targets. | checkpoint_turn::checkpoint_turn_finish_preserves_semantics
    fn finish_turn(
        &mut self,
        sequence: u64,
        outcome: TurnOutcome,
    ) -> Result<(), SandboxStoreError> {
        let mut turn = CheckpointTurn {
            active_turn_sequence: self.active_turn_sequence,
            latest_message_sequence: self.latest_message_sequence,
            latest_message_role: self.latest_message_role,
            latest_message_nonempty: self.latest_message_nonempty,
            active_owner_message: self.active_owner_message,
            active_agent_message_count: self.active_agent_message_count,
            active_gap_frames: self.active_gap_frames,
            latest_outcome: self.latest_outcome,
            answer_turn_sequence: self.answer_turn_sequence,
            answer_sequence: self.answer_sequence,
            steering_expected_sequence: self.steering_expected_sequence,
            turn_metadata_set: self.turn_metadata_set,
            steering_fence_appended_at: self.steering_fence_appended_at.take(),
        };
        let result = finish_checkpoint_turn(&mut turn, sequence, outcome);
        self.latest_outcome = turn.latest_outcome;
        self.answer_turn_sequence = turn.answer_turn_sequence;
        self.answer_sequence = turn.answer_sequence;
        self.active_turn_sequence = turn.active_turn_sequence;
        self.latest_message_sequence = turn.latest_message_sequence;
        self.latest_message_role = turn.latest_message_role;
        self.latest_message_nonempty = turn.latest_message_nonempty;
        self.active_owner_message = turn.active_owner_message;
        self.active_agent_message_count = turn.active_agent_message_count;
        self.active_gap_frames = turn.active_gap_frames;
        self.steering_expected_sequence = turn.steering_expected_sequence;
        self.steering_fence_appended_at = turn.steering_fence_appended_at;
        self.turn_metadata_set = turn.turn_metadata_set;
        result.map_err(|CheckpointTurnMismatch| {
            SandboxStoreError::Corrupt("turn outcome does not match an owner turn".into())
        })
    }
}

// formal: blocked — Translate each input refusal to its existing store error. | cross-crate error conversion | The domain and store errors are compiled in separate targets. | semantic_checkpoint_rejects_a_steering_timestamp_mismatch
fn input_error(error: InputError) -> SandboxStoreError {
    let message = match error {
        InputError::MissingSteeringOwner => "steering fence has no owner message",
        InputError::SteeringTimestampMismatch => {
            "steering owner message timestamp disagrees with its fence"
        }
        InputError::InvalidOwnerMessage => "invalid owner message transition",
        InputError::MissingOwnerTurn => "agent message has no owner turn",
        InputError::InvalidSteeringFence => "invalid steering dispatch fence",
        InputError::SequenceConflict => return SandboxStoreError::SequenceConflict,
    };
    SandboxStoreError::Corrupt(message.into())
}
