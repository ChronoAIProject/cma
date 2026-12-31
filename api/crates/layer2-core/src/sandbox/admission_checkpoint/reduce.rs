//! Apply only this append batch to the persisted working state.
use super::*;
use crate::sandbox::queued_message::queued_message_origin_sequence;
use cma_conversation_domain::checkpoint::{
    finish_checkpoint_turn, CheckpointTurn, CheckpointTurnMismatch,
};
use cma_conversation_domain::checkpoint_log::{
    accept_checkpoint_row, answers_checkpoint_turn, checkpoint_fence, checkpoint_owner_step,
    CheckpointFenceRefusal, CheckpointOwnerStep, CheckpointRowRefusal,
};
use cma_conversation_domain::log_projection::{
    plan_gap_projection, plan_native_retirement, valid_metadata_count, valid_metadata_pair,
    valid_native_open_generation, valid_retained_model, valid_retained_native_id,
    valid_turn_metadata_target, GapProjection, NativeRetirement,
};
use cma_conversation_domain::transcript_rows::{
    transcript_creation, valid_transcript_turn, TranscriptCreation,
};

impl AgentLogCheckpoint {
    pub(super) fn apply_entry(&mut self, entry: &AgentLogEntry) -> Result<(), SandboxStoreError> {
        use crate::sandbox::{AgentLogKind, AgentOperationDelivery, AgentOperationKind};
        let dated = seconds_from_rfc3339(&entry.appended_at).is_some();
        accept_checkpoint_row(dated, self.steering_expected_sequence, entry.seq).map_err(
            |refusal| {
                SandboxStoreError::Corrupt(match refusal {
                    CheckpointRowRefusal::Undated => "agent log timestamp is invalid".into(),
                    CheckpointRowRefusal::FenceWithoutMessage => {
                        "steering fence has no adjacent owner message".into()
                    }
                })
            },
        )?;
        match &entry.kind {
            AgentLogKind::Created { .. } => {
                let creation = transcript_creation(entry.seq, true, self.creation_seen);
                if creation != TranscriptCreation::Accept {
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
                if !valid_retained_native_id(conversation_id)
                    || !valid_native_open_generation(
                        self.active_turn_sequence,
                        self.runtime_generation,
                        *runtime_generation,
                    )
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
                let retirement = plan_native_retirement(
                    self.active_turn_sequence,
                    self.runtime_generation,
                    *previous_generation,
                    *runtime_generation,
                );
                if !matches!(retirement, NativeRetirement::Advance { .. }) {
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
                    || *turn_sequence != entry.seq
                    || !valid_transcript_turn(
                        self.active_turn_sequence.is_some(),
                        self.latest_started_turn_sequence,
                        *turn_sequence,
                    )
                    || !valid_retained_model(model.as_deref())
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
                    let queued = self
                        .queued_owner_messages
                        .iter()
                        .find(|message| message.sequence == sequence)
                        .cloned()
                        .ok_or_else(|| {
                            SandboxStoreError::Corrupt("queued turn has no owner message".into())
                        })?;
                    self.active_owner_message = true;
                    self.latest_message_sequence = Some(queued.sequence);
                    self.latest_message_role = Some(MessageRole::Owner);
                    self.latest_message_nonempty = queued.nonempty;
                    self.queued_owner_messages
                        .retain(|message| message.sequence != sequence);
                }
            }
            AgentLogKind::TurnMetadataSet { turn_sequence, .. } => {
                let assigned = self.turn_metadata_set.then_some(entry.seq);
                let active = self.active_turn_sequence.map(|turn| (turn, assigned));
                if !valid_turn_metadata_target(active, *turn_sequence) {
                    return Err(SandboxStoreError::Corrupt(
                        "invalid turn metadata transition".into(),
                    ));
                }
                let AgentLogKind::TurnMetadataSet { metadata, .. } = &entry.kind else {
                    unreachable!()
                };
                if !valid_metadata_count(metadata.len())
                    || metadata
                        .iter()
                        .any(|(key, value)| !valid_metadata_pair(key, value))
                {
                    return Err(SandboxStoreError::Corrupt("invalid turn metadata".into()));
                }
                self.turn_metadata_set = true;
            }
            AgentLogKind::OwnerMessage { content } => {
                let steering = self.steering_expected_sequence == Some(entry.seq);
                if steering
                    && self.steering_fence_appended_at.as_deref()
                        != Some(entry.appended_at.as_str())
                {
                    return Err(SandboxStoreError::Corrupt(
                        "steering owner message timestamp disagrees with its fence".into(),
                    ));
                }
                self.steering_expected_sequence = None;
                self.steering_fence_appended_at = None;
                let queued = self
                    .queued_owner_messages
                    .iter()
                    .any(|message| message.sequence == entry.seq);
                let nonempty = !content.trim().is_empty();
                match checkpoint_owner_step(
                    self.active_turn_sequence.is_some(),
                    steering,
                    queued,
                    self.active_owner_message,
                    self.active_agent_message_count > 0,
                ) {
                    CheckpointOwnerStep::DuplicateQueued => {
                        return Err(SandboxStoreError::Corrupt(
                            "duplicate queued owner message".into(),
                        ));
                    }
                    CheckpointOwnerStep::Unexpected => {
                        return Err(SandboxStoreError::Corrupt(
                            "invalid owner message transition".into(),
                        ));
                    }
                    CheckpointOwnerStep::Queue => {
                        self.queued_owner_messages.push(QueuedOwnerMessage {
                            sequence: entry.seq,
                            content_sha256: format!("{:x}", Sha256::digest(content.as_bytes())),
                            nonempty,
                        });
                    }
                    step @ (CheckpointOwnerStep::Open | CheckpointOwnerStep::Steer) => {
                        if step == CheckpointOwnerStep::Open {
                            self.active_owner_message = true;
                        }
                        self.latest_message_sequence = Some(entry.seq);
                        self.latest_message_role = Some(MessageRole::Owner);
                        self.latest_message_nonempty = nonempty;
                    }
                }
            }
            AgentLogKind::AgentMessage { content } => {
                if !answers_checkpoint_turn(
                    self.active_turn_sequence.is_some(),
                    self.active_owner_message,
                    self.steering_expected_sequence.is_some(),
                ) {
                    return Err(SandboxStoreError::Corrupt(
                        "agent message has no owner turn".into(),
                    ));
                }
                self.active_agent_message_count = self.active_agent_message_count.saturating_add(1);
                self.latest_message_sequence = Some(entry.seq);
                self.latest_message_role = Some(MessageRole::Agent);
                self.latest_message_nonempty = !content.trim().is_empty();
            }
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation: AgentOperationKind::Steer,
                state: AgentOperationDelivery::DispatchFenced,
            } => {
                let expected =
                    checkpoint_fence(*operation_sequence, entry.seq, self.active_owner_message)
                        .map_err(|refusal| match refusal {
                            CheckpointFenceRefusal::Misplaced => {
                                SandboxStoreError::Corrupt("invalid steering dispatch fence".into())
                            }
                            CheckpointFenceRefusal::NoNextRow => {
                                SandboxStoreError::SequenceConflict
                            }
                        })?;
                self.steering_expected_sequence = Some(expected);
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
                // The rule asks only whether a conversation is open here.
                let opened = self.conversation_id.as_ref().map(|_| entry.seq);
                let active = self
                    .active_turn_sequence
                    .map(|_| (None, self.active_gap_frames));
                match plan_gap_projection(opened, active, entry.seq, *frames) {
                    GapProjection::InvalidSource => {
                        return Err(SandboxStoreError::Corrupt(
                            "invalid conversation gap".into(),
                        ));
                    }
                    GapProjection::Overflow { .. } => {
                        return Err(SandboxStoreError::Corrupt(
                            "agent conversation gap count overflowed".into(),
                        ));
                    }
                    GapProjection::Add { lost, .. } => self.active_gap_frames = lost,
                    GapProjection::Idle => {}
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
