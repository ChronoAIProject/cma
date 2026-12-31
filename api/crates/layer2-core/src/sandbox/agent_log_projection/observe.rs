use super::*;
use AgentLogEvidenceChange as Change;

impl AgentLogProjectionState {
    pub(super) fn apply(
        &mut self,
        agent: &Agent,
        entry: &AgentLogEntry,
        queued_owner: Option<u64>,
    ) -> Result<Vec<Change>, String> {
        let mut changes = Vec::new();
        self.observe_response(entry, &mut changes);
        if matches!(
            entry.kind,
            AgentLogKind::TurnStarted { .. }
                | AgentLogKind::TurnCompleted { .. }
                | AgentLogKind::TurnFailed { .. }
                | AgentLogKind::TurnInterrupted { .. }
                | AgentLogKind::Stopped { .. }
                | AgentLogKind::Deleted
        ) {
            self.approval_epoch = entry.seq;
            self.latest_plan = None;
        }
        if entry.seq == 1 && !matches!(entry.kind, AgentLogKind::Created { .. }) {
            return Err("Agent log must begin with creation".into());
        }
        if super::super::AgentTaskStatus::relevant(&entry.kind) {
            self.latest_task_status = Some(entry.seq);
        }
        match &entry.kind {
            AgentLogKind::AvailableCommandsSet { .. } => self.latest_commands = Some(entry.seq),
            AgentLogKind::RuntimeMetadataChanged { .. } => self.latest_metadata = Some(entry.seq),
            AgentLogKind::PlanSet { .. } if self.active.is_some() => {
                self.latest_plan = Some(entry.seq)
            }
            AgentLogKind::Created {
                workspace_id,
                worktree_id,
            } if entry.seq != 1
                || workspace_id != &agent.workspace_id
                || worktree_id != agent.creation_worktree_id() =>
            {
                return Err("Agent creation lineage is invalid".into());
            }
            AgentLogKind::ConversationOpened {
                conversation_id,
                runtime_generation,
            } => {
                if !valid_native_open_generation(
                    self.active.as_ref().map(|turn| turn.turn_sequence),
                    self.latest_conversation
                        .as_ref()
                        .map(|(_, generation)| *generation),
                    *runtime_generation,
                ) || !valid_retained_native_id(conversation_id)
                {
                    return Err("Agent conversation boundary is invalid".into());
                }
                self.latest_conversation = Some((conversation_id.clone(), *runtime_generation));
                self.max_opened_generation = self.max_opened_generation.max(*runtime_generation);
                self.usage.open_generation(*runtime_generation)?;
            }
            AgentLogKind::RuntimeGenerationRetired {
                previous_generation,
                runtime_generation,
            } => {
                self.latest_commands = None;
                match plan_native_retirement(
                    self.active.as_ref().map(|turn| turn.turn_sequence),
                    self.latest_conversation
                        .as_ref()
                        .map(|(_, current)| *current),
                    *previous_generation,
                    *runtime_generation,
                ) {
                    NativeRetirement::MissingIdentity => {
                        return Err("Agent retirement has no native identity".into());
                    }
                    NativeRetirement::Refused => {
                        return Err("Agent retirement boundary is invalid".into());
                    }
                    NativeRetirement::Advance { generation } => {
                        self.latest_conversation
                            .as_mut()
                            .expect("validated native identity")
                            .1 = generation;
                        self.max_retired_generation = self.max_retired_generation.max(generation);
                    }
                }
            }
            kind if super::retained_work_event(
                kind,
                "work_step_completed",
                "open_conversation",
            ) =>
            {
                if self.open_completion.is_some() {
                    self.duplicate_open_completion = true;
                } else {
                    self.open_completion = Some((entry.seq, entry.appended_at.clone()));
                }
            }
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key,
                model,
            } => {
                match turn_start(
                    self.latest_conversation.is_some(),
                    *turn_sequence,
                    entry.seq,
                    self.active.is_some(),
                    valid_retained_model(model.as_deref()),
                ) {
                    TurnStart::Accept => {}
                    TurnStart::NoConversation => {
                        tracing::warn!(
                            agent_id = %agent.id,
                            sequence = entry.seq,
                            check = "missing_conversation_open",
                            "Agent log rejected TurnStarted"
                        );
                        return Err("Agent turn has no preceding ConversationOpened".into());
                    }
                    TurnStart::Misplaced | TurnStart::Nested | TurnStart::InvalidModel => {
                        return Err("Agent turn start is invalid".into());
                    }
                }
                let title = plan_turn_title(
                    self.title_turn,
                    *turn_sequence,
                    first_message_projection(agent),
                    queued_owner,
                    self.has_owner_input,
                );
                self.title_turn = title.title_turn;
                let previous_turn = self.latest_turn;
                self.latest_turn = Some(*turn_sequence);
                self.active = Some(AgentLogTurnFacts {
                    turn_sequence: *turn_sequence,
                    previous_turn,
                    started_at: entry.appended_at.clone(),
                    origin_key: origin_key.clone(),
                    model: model.clone(),
                    legacy_model_known: !self.settings_changed,
                    response_usage: None,
                    response_usage_sequence: None,
                    prewrite_failure_sequence: None,
                    approval_change_sequence: None,
                    conversation_id: self
                        .latest_conversation
                        .as_ref()
                        .expect("validated native identity")
                        .0
                        .clone(),
                    runtime_generation: self
                        .latest_conversation
                        .as_ref()
                        .expect("validated native identity")
                        .1,
                    usage: None,
                    usage_sequence: None,
                    owner_sequence: queued_owner,
                    first_assistant_sequence: None,
                    last_message: queued_owner.map(|seq| (seq, AgentTranscriptRole::Owner, true)),
                    metadata_sequence: None,
                    lost_frames: 0,
                    first_gap_sequence: None,
                    end_sequence: None,
                    source_completed: false,
                    title_eligible: title.eligible,
                    outcome: AgentTurnOutcome::Active,
                });
                if let Some(effects) = plan_queued_origin_effects(queued_owner, *turn_sequence) {
                    for effect in effects {
                        match effect {
                            QueuedOriginEffect::ConsumeReference { sequence, turn } => {
                                self.unconsumed_queue
                                    .retain(|reference| reference.sequence != sequence);
                                changes.push(Change::Queued {
                                    sequence,
                                    consumed_by: Some(turn),
                                });
                            }
                            QueuedOriginEffect::RecordOwnerMessage { sequence, turn } => {
                                changes.push(Change::Message {
                                    sequence,
                                    turn_sequence: turn,
                                    role: AgentTranscriptRole::Owner,
                                });
                            }
                        }
                    }
                }
            }
            AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            } => {
                let turn = self
                    .active
                    .as_mut()
                    .filter(|turn| {
                        valid_turn_metadata_target(
                            Some((turn.turn_sequence, turn.metadata_sequence)),
                            *turn_sequence,
                        )
                    })
                    .ok_or("Agent turn metadata has no unassigned active turn")?;
                if !valid_metadata_count(metadata.len())
                    || metadata
                        .iter()
                        .any(|(key, value)| !valid_metadata_pair(key, value))
                {
                    return Err("Agent turn metadata is invalid".into());
                }
                turn.metadata_sequence = Some(entry.seq);
            }
            AgentLogKind::OwnerMessage { content } => {
                self.has_owner_input = true;
                match plan_owner_projection(
                    self.active
                        .as_ref()
                        .map(|turn| (turn.turn_sequence, turn.owner_sequence)),
                    self.steering.is_some(),
                    self.unconsumed_queue.len(),
                    super::super::MAX_QUEUED_AGENT_MESSAGES,
                    entry.seq,
                ) {
                    OwnerProjection::QueueFull => {
                        return Err("Agent queued input exceeds its bounded capacity".into());
                    }
                    OwnerProjection::Queue { sequence } => {
                        self.unconsumed_queue.push(AgentLogQueuedReference {
                            sequence,
                            payload_sha256: legacy::payload_digest(content),
                        });
                        changes.push(Change::Queued {
                            sequence,
                            consumed_by: None,
                        });
                    }
                    OwnerProjection::Duplicate => {
                        return Err("Agent owner message is duplicated".into());
                    }
                    plan @ (OwnerProjection::Initial { turn, sequence }
                    | OwnerProjection::Steering { turn, sequence }) => {
                        let active = self.active.as_mut().expect("planned active owner turn");
                        if matches!(plan, OwnerProjection::Steering { .. }) {
                            self.steering = None;
                            active.title_eligible = false;
                        } else {
                            active.owner_sequence = Some(sequence);
                        }
                        active.last_message = Some((
                            sequence,
                            AgentTranscriptRole::Owner,
                            !content.trim().is_empty(),
                        ));
                        changes.push(Change::Message {
                            sequence,
                            turn_sequence: turn,
                            role: AgentTranscriptRole::Owner,
                        });
                    }
                }
            }
            AgentLogKind::AgentMessage { content } => {
                let plan = plan_agent_message_projection(
                    self.active.as_ref().map(|turn| {
                        (
                            turn.turn_sequence,
                            turn.owner_sequence,
                            turn.first_assistant_sequence,
                        )
                    }),
                    entry.seq,
                    content,
                )
                .ok_or("Agent message has no active owner input")?;
                let turn = self.active.as_mut().expect("planned active agent turn");
                turn.first_assistant_sequence = Some(plan.first_assistant);
                turn.last_message =
                    Some((plan.sequence, AgentTranscriptRole::Agent, plan.nonempty));
                changes.push(Change::Message {
                    sequence: plan.sequence,
                    turn_sequence: plan.turn,
                    role: AgentTranscriptRole::Agent,
                });
            }
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. }
            | AgentLogKind::TurnInterrupted { turn_sequence } => {
                let active = self.active.take();
                let kind = match &entry.kind {
                    AgentLogKind::TurnCompleted { .. } => TerminalLogKind::Completed,
                    AgentLogKind::TurnFailed { failure, .. } => TerminalLogKind::Failed {
                        class: &failure.class,
                        detail: &failure.detail,
                    },
                    AgentLogKind::TurnInterrupted { .. } => TerminalLogKind::Interrupted,
                    _ => unreachable!("selected terminal event"),
                };
                let plan = plan_terminal_projection(
                    active
                        .as_ref()
                        .map(|turn| (turn.turn_sequence, turn.owner_sequence, turn.lost_frames)),
                    *turn_sequence,
                    entry.seq,
                    &entry.appended_at,
                    kind,
                )
                .ok_or("Agent terminal turn does not match")?;
                let mut turn = active.expect("planned active terminal turn");
                turn.end_sequence = Some(plan.end);
                turn.source_completed = plan.source_completed;
                turn.outcome = match plan.outcome {
                    TerminalProjectionOutcome::Completed => AgentTurnOutcome::Completed {
                        at: plan.stamp.to_owned(),
                    },
                    TerminalProjectionOutcome::Failed { class, detail } => AgentTurnOutcome::Failed {
                        at: plan.stamp.to_owned(),
                        failure: super::super::TypedFailure {
                            class: class.to_owned(),
                            detail: detail.to_owned(),
                        },
                    },
                    TerminalProjectionOutcome::Interrupted => AgentTurnOutcome::Interrupted {
                        at: plan.stamp.to_owned(),
                    },
                    TerminalProjectionOutcome::IncompleteOutput { lost_frames } => AgentTurnOutcome::Failed {
                        at: plan.stamp.to_owned(),
                        failure: super::super::TypedFailure {
                            class: "conversation_output_gap".into(),
                            detail: format!(
                                "{} runtime output frames were lost. Recorded messages are preserved, but this output is incomplete.",
                                lost_frames
                            ),
                        },
                    },
                };
                self.latest_completed = Some(turn.clone());
                changes.push(Change::Turn(Box::new(turn)));
            }
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation,
                state,
            } => {
                if *operation == AgentOperationKind::Steer
                    && *state == AgentOperationDelivery::DispatchFenced
                {
                    if !valid_issued_steering(
                        *operation_sequence,
                        entry.seq,
                        self.active
                            .as_ref()
                            .map(|turn| (turn.turn_sequence, turn.owner_sequence)),
                    ) {
                        return Err("Agent steering fence has no active owner input".into());
                    }
                    self.steering = Some((entry.seq, entry.appended_at.clone()));
                }
                changes.push(Change::Operation {
                    operation_sequence: *operation_sequence,
                    sequence: entry.seq,
                });
            }
            AgentLogKind::ApprovalRequested { approval_id, .. } => changes.push(Change::Approval {
                approval_id: approval_id.clone(),
                request_sequence: Some(entry.seq),
                turn_sequence: self.active.as_ref().map(|t| t.turn_sequence),
                epoch: self.approval_epoch,
            }),
            AgentLogKind::ApprovalResolved { approval_id, .. } => changes.push(Change::Approval {
                approval_id: approval_id.clone(),
                request_sequence: None,
                turn_sequence: self.active.as_ref().map(|t| t.turn_sequence),
                epoch: self.approval_epoch,
            }),
            AgentLogKind::Usage {
                input_tokens,
                output_tokens,
                context_used,
                context_window,
            } => self.usage.observe(
                *input_tokens,
                *output_tokens,
                *context_used,
                *context_window,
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
                let target = select_usage_target(
                    self.active.as_ref().map(|turn| turn.turn_sequence),
                    self.latest_completed
                        .as_ref()
                        .map(|turn| turn.turn_sequence),
                    *turn_sequence,
                    *turn_input_tokens,
                    *turn_output_tokens,
                );
                let turn = match target {
                    UsageTarget::Active => self.active.as_mut(),
                    UsageTarget::Completed => self.latest_completed.as_mut(),
                    UsageTarget::TotalOnly => None,
                    UsageTarget::TurnMissing => {
                        return Err("Agent usage has no matching retained turn".into());
                    }
                    UsageTarget::TurnTokensWithoutTurn => {
                        return Err("Agent usage has tokens without a turn".into());
                    }
                };
                if let Some(turn) = turn {
                    turn.usage = Some(AgentTurnUsage {
                        turn_sequence: turn.turn_sequence,
                        input_tokens: *turn_input_tokens,
                        output_tokens: *turn_output_tokens,
                    });
                    turn.usage_sequence = Some(entry.seq);
                    changes.push(Change::Turn(Box::new(turn.clone())));
                }
                self.usage.observed = Some(AgentUsage {
                    input_tokens: *input_tokens,
                    output_tokens: *output_tokens,
                    context_used: *context_used,
                    context_window: *context_window,
                    current_turn: turn_sequence.map(|turn_sequence| AgentTurnUsage {
                        turn_sequence,
                        input_tokens: *turn_input_tokens,
                        output_tokens: *turn_output_tokens,
                    }),
                });
            }
            AgentLogKind::ConversationGap { frames } => {
                match plan_gap_projection(
                    self.latest_conversation
                        .as_ref()
                        .map(|(_, generation)| *generation),
                    self.active
                        .as_ref()
                        .map(|turn| (turn.first_gap_sequence, turn.lost_frames)),
                    entry.seq,
                    *frames,
                ) {
                    GapProjection::InvalidSource => {
                        return Err("Agent conversation gap is invalid".into());
                    }
                    GapProjection::Idle => {}
                    GapProjection::Add { first, lost } => {
                        let turn = self.active.as_mut().expect("planned active turn gap");
                        turn.first_gap_sequence = Some(first);
                        turn.lost_frames = lost;
                    }
                    GapProjection::Overflow { first } => {
                        let turn = self.active.as_mut().expect("planned active turn gap");
                        turn.first_gap_sequence = Some(first);
                        return Err("Agent gap count overflowed".into());
                    }
                }
            }
            _ => {}
        }
        if let Some(turn) = &self.active {
            changes.push(Change::Turn(Box::new(turn.clone())));
        }
        Ok(changes)
    }
}
