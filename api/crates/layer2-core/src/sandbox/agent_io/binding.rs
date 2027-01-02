use cma_operation_runner::fenced_timeout::turn_dispatch_rules::{
    turn_dispatch_action, turn_dispatch_claim, turn_dispatch_log, turn_dispatch_pending,
    turn_dispatch_records, turn_dispatch_task, turn_first_permission, turn_latest_started,
    DispatchAction, DispatchCommand, DispatchDelivery, DispatchLog, DispatchOrder, DispatchTask,
    FirstPermission,
};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_bind_gate, turn_bind_input, turn_bind_write, turn_lease_matches, turn_payload_matches,
    BindDecision, BindEvidence, BindGate, BindGateStep, BindInput, BindInputStep, BindLog,
    BindPayload, BindWrite, IntentFields, MetadataFields, ObservedOperation, ProposedBind,
    TurnOwner,
};

use crate::sandbox::store::AgentConversationMutation;
use crate::sandbox::{
    Agent, AgentLogKind, AgentOperationDelivery, AgentOperationIntent, AgentStatus,
};

use super::{
    AdmittedAgentCommand, AgentCommand, AgentInputOrder, AgentOwner, AgentResponseStatus,
    CommandDispatch, CommandLane, CommandLedgerError, InterruptBindReject,
};

/// Called only inside the Agent/log transaction, with the same snapshot's lane,
/// command and latest turn. A persisted binding is never eligible for dispatch again.
// formal: open — Bind a claimed operation under the exact Agent, lane and runtime. The retained claim, model validation, task construction and trigger helpers still decide eligibility. | cma_operation_runner::fenced_timeout::turn_rules::turn_bind_write
pub fn bind_command_dispatch(
    command: &mut AdmittedAgentCommand,
    lane: &CommandLane,
    current: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    now: &str,
) -> Result<CommandDispatch, CommandLedgerError> {
    let envelope = &command.receipt.envelope;
    match turn_dispatch_claim(
        envelope.authorization.authority_id.as_bytes(),
        mutation.execution_fence.is_some(),
        mutation.command_claim.is_some(),
    ) {
        BindGateStep::Authorization => {
            InterruptBindReject::Authorization.record();
            return Err(CommandLedgerError::Conflict);
        }
        BindGateStep::ValidateClaim => {}
        _ => return Err(CommandLedgerError::Invalid),
    }
    let claim = mutation
        .command_claim
        .as_ref()
        .ok_or(CommandLedgerError::Invalid)?;
    lane.require_claim(claim, now)?;
    command.require_claim(claim, now)?;
    let gate = BindGate::Lane {
        same_lease: turn_lease_matches(
            lane.lease.as_ref().map(super::CommandLease::turn_lease),
            command
                .work
                .lease
                .as_ref()
                .map(super::CommandLease::turn_lease),
        ),
        order: command.receipt.agent_order,
        last_order: lane.last_order,
        execution: mutation.execution_fence.is_some(),
        trigger: mutation.trigger_execution_fence.is_some(),
    };
    match turn_bind_gate(gate) {
        BindGateStep::Execution => {
            let fence = mutation
                .execution_fence
                .as_ref()
                .ok_or(CommandLedgerError::Conflict)?;
            fence
                .require_envelope(envelope)
                .inspect_err(|_| InterruptBindReject::Authorization.record())
                .map_err(|_| CommandLedgerError::Conflict)?;
        }
        BindGateStep::Trigger => {
            let fence = mutation
                .trigger_execution_fence
                .as_ref()
                .ok_or(CommandLedgerError::Conflict)?;
            fence
                .require_dispatch(command)
                .map_err(|_| CommandLedgerError::Conflict)?;
            if !super::is_bound_trigger_first(command, current) {
                return Err(CommandLedgerError::Conflict);
            }
        }
        BindGateStep::Personal => {
            let personal = BindGate::Personal {
                first: envelope.is_first_message(),
                channel_actor: matches!(envelope.actor, super::AgentActor::Channel { .. }),
                channel_source: envelope.source.kind == super::AgentSourceKind::Channel,
                owner: match &envelope.owner {
                    AgentOwner::Person { subject } => TurnOwner::Person(subject.as_str()),
                    AgentOwner::Organization { subject } => {
                        TurnOwner::Organization(subject.as_str())
                    }
                },
                subject: current.owner.as_str(),
            };
            if turn_bind_gate(personal) != BindGateStep::Personal {
                return Err(CommandLedgerError::Conflict);
            }
        }
        _ => return Err(CommandLedgerError::Corrupt),
    }
    let gate = BindGate::Queue {
        guarded: mutation.admission_guard.is_some(),
        before_restart: command.predates_owner_restart(current),
        restarting: current.status == AgentStatus::Restarting,
        queued: command.status == AgentResponseStatus::Queued,
        dispatched: command.work.dispatch.is_some(),
        expired: command.queue_expired(now),
        agent: current.id.as_str(),
        proposed: mutation.agent.id.as_str(),
        command: envelope.agent_id.as_str(),
        stopping: current.requested_stop_reason.is_some(),
        blocked: current
            .conversation
            .operation
            .as_ref()
            .is_some_and(|op| op.blocks_dispatch()),
    };
    match turn_bind_gate(gate) {
        BindGateStep::InspectOperation => {}
        BindGateStep::Expired => {
            InterruptBindReject::QueueExpired.record();
            return Err(CommandLedgerError::Conflict);
        }
        _ => return Err(CommandLedgerError::Conflict),
    }
    let operation = mutation
        .agent
        .conversation
        .operation
        .as_ref()
        .ok_or(CommandLedgerError::Conflict)?;
    operation
        .validate()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let observed = ObservedOperation {
        sequence: operation.sequence,
        turn: operation.turn_sequence,
        generation: operation.runtime_generation,
        dispatch_fenced: operation.state == AgentOperationDelivery::DispatchFenced,
    };
    let evidence = BindEvidence::Header {
        last: current.conversation.last_seq,
        generation: mutation.runtime_generation,
        operation: observed,
        fenced_at: &operation.dispatch_fenced_at,
        appended_at: &mutation.appended_at,
        active: mutation.agent.conversation.active_turn,
        first_log: turn_dispatch_log(DispatchLog::Fence(mutation.agent_logs.first().and_then(
            |entry| {
                let AgentLogKind::OperationDeliveryChanged {
                    operation_sequence,
                    operation: kind,
                    state,
                } = entry
                else {
                    return None;
                };
                Some(BindLog::Fence {
                    sequence: *operation_sequence,
                    expected: operation.sequence,
                    kind: kind.wire_tag(),
                    expected_kind: operation.intent.kind().wire_tag(),
                    fenced: *state == AgentOperationDelivery::DispatchFenced,
                })
            },
        ))),
    };
    match turn_bind_write(evidence) {
        BindWrite::CheckTask => {}
        BindWrite::Corrupt => return Err(CommandLedgerError::Corrupt),
        BindWrite::WrongGeneration => {
            InterruptBindReject::RuntimeGeneration.record();
            return Err(CommandLedgerError::Conflict);
        }
        _ => return Err(CommandLedgerError::Conflict),
    }
    let mut expected_metadata = None;
    let effective = command.effective_command()?;
    let previous_task = &current.conversation.observations.task_acceptance;
    let task = match turn_dispatch_task(previous_task, effective.task_acceptance()) {
        DispatchTask::Bind(intent) => Some(
            crate::sandbox::task_acceptance::TaskAcceptance::bind(
                previous_task.as_ref(),
                intent,
                &claim.command_id,
                operation.turn_sequence,
            )
            .map_err(|_| CommandLedgerError::Conflict)?,
        ),
        DispatchTask::Keep(previous) => previous.clone(),
    };
    let evidence = BindEvidence::Task {
        matches: crate::sandbox::task_acceptance::TaskAcceptance::binding_matches(
            task.as_ref(),
            mutation
                .agent
                .conversation
                .observations
                .task_acceptance
                .as_ref(),
        ),
    };
    if turn_bind_write(evidence) != BindWrite::CheckTarget {
        return Err(CommandLedgerError::Conflict);
    }
    let convert = |input| {
        let result = super::input::into_text(input);
        let step = turn_bind_input(BindInput::Text {
            converted: result.is_ok(),
        });
        match step {
            BindInputStep::Text => result.map_err(|_| CommandLedgerError::NotAdmissible),
            _ => Err(CommandLedgerError::NotAdmissible),
        }
    };
    let selected = match &effective {
        AgentCommand::Message {
            input,
            order,
            metadata,
        } => {
            let order = match order {
                AgentInputOrder::Append => DispatchOrder::Append,
                AgentInputOrder::AfterTurn { turn_sequence } => {
                    DispatchOrder::AfterTurn(*turn_sequence)
                }
                AgentInputOrder::AfterLatestTurn { turn_sequence } => {
                    DispatchOrder::AfterLatestTurn(*turn_sequence)
                }
                AgentInputOrder::InterruptAfterTurn { turn_sequence } => {
                    DispatchOrder::InterruptAfterTurn(*turn_sequence)
                }
            };
            DispatchCommand::Message(input, order, metadata)
        }
        AgentCommand::Steer { input } => DispatchCommand::Steer(input),
        AgentCommand::Interrupt => DispatchCommand::Interrupt,
        AgentCommand::AnswerApproval {
            approval_id,
            decision,
        } => DispatchCommand::Answer(approval_id, decision),
    };
    let starts: Vec<_> = mutation
        .agent_logs
        .iter()
        .map(|entry| match entry {
            AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
            _ => None,
        })
        .collect();
    let proposed = ProposedBind {
        last_sequence: current.conversation.last_seq,
        mutation_generation: mutation.runtime_generation,
        appended_at: &mutation.appended_at,
        current_turn: current.conversation.active_turn,
        next_turn: mutation.agent.conversation.active_turn,
        target: command.target_turn,
        operation: observed,
        fenced_at: &operation.dispatch_fenced_at,
        starts_turn: turn_latest_started(&starts).is_some(),
    };
    let (intent, text) = match turn_dispatch_action(selected, proposed) {
        DispatchAction::Message(input, after, metadata) => {
            let queue: Vec<_> = current
                .conversation
                .queued_messages
                .iter()
                .map(|message| {
                    use crate::sandbox::QueuedMessageState;
                    match message.state {
                        QueuedMessageState::Queued => DispatchDelivery::Queued,
                        QueuedMessageState::DispatchFenced => DispatchDelivery::Fenced,
                        QueuedMessageState::Delivered => DispatchDelivery::Delivered,
                        QueuedMessageState::RecoveryRequired => DispatchDelivery::RecoveryRequired,
                    }
                })
                .collect();
            let mut evidence = BindInput::Message {
                ready: current.status == AgentStatus::Ready,
                has_turn: current.conversation.active_turn.is_some(),
                undelivered: turn_dispatch_pending(&queue),
                first_permits: None,
                targeted: command.target_turn.is_some(),
                sequence: operation.sequence,
                turn: operation.turn_sequence,
                after,
                latest: latest_turn,
                second_log: None,
                metadata: !metadata.is_empty(),
            };
            let mut step = turn_bind_input(evidence);
            if step == BindInputStep::CheckFirst {
                let terminal = current
                    .conversation
                    .first_message
                    .as_ref()
                    .map(|first| first.is_terminal());
                let trigger = mutation.trigger_execution_fence.is_some();
                let mut permission = turn_first_permission(terminal, trigger, None);
                if permission == FirstPermission::VerifyTrigger {
                    permission = turn_first_permission(
                        terminal,
                        trigger,
                        Some(super::is_bound_trigger_first(command, current)),
                    );
                }
                let permits = permission == FirstPermission::Admit;
                if let BindInput::Message { first_permits, .. } = &mut evidence {
                    *first_permits = Some(permits);
                }
                step = turn_bind_input(evidence);
            }
            if step == BindInputStep::CheckSecond {
                let settings = current.settings();
                let origin = format!("command:{}", claim.command_id.as_str());
                let exact = turn_dispatch_log(DispatchLog::Start(
                    mutation.agent_logs.get(1).and_then(|entry| {
                        let AgentLogKind::TurnStarted {
                            model,
                            turn_sequence,
                            origin_key,
                        } = entry
                        else {
                            return None;
                        };
                        Some(BindLog::Start {
                            turn: *turn_sequence,
                            expected: operation.turn_sequence,
                            model: model.as_deref(),
                            expected_model: &settings.model,
                            origin: origin_key.as_deref(),
                            expected_origin: &origin,
                        })
                    }),
                ));
                if let BindInput::Message { second_log, .. } = &mut evidence {
                    *second_log = Some(exact);
                }
                step = turn_bind_input(evidence);
            }
            match step {
                BindInputStep::Message | BindInputStep::MessageWithMetadata => {}
                BindInputStep::Corrupt => return Err(CommandLedgerError::Corrupt),
                _ => return Err(CommandLedgerError::Conflict),
            }
            if step == BindInputStep::MessageWithMetadata {
                expected_metadata = Some(metadata);
            }
            let text = convert(input.clone())?;
            (AgentOperationIntent::send_message(&text), Some(text))
        }
        DispatchAction::Refuse(BindDecision::Corrupt) => return Err(CommandLedgerError::Corrupt),
        DispatchAction::Refuse(BindDecision::WrongTurn) => {
            InterruptBindReject::TargetTurn.record();
            return Err(CommandLedgerError::Conflict);
        }
        DispatchAction::Refuse(BindDecision::WrongGeneration) => {
            InterruptBindReject::RuntimeGeneration.record();
            return Err(CommandLedgerError::Conflict);
        }
        DispatchAction::Refuse(_) => return Err(CommandLedgerError::Conflict),
        DispatchAction::Steer(input) => {
            let text = convert(input.clone())?;
            (AgentOperationIntent::steer(&text), Some(text))
        }
        DispatchAction::Interrupt => (AgentOperationIntent::Interrupt, None),
        DispatchAction::Answer(approval_id, decision) => {
            let answers: Vec<_> = mutation
                .agent_logs
                .iter()
                .map(|entry| match entry {
                    AgentLogKind::ApprovalResolved {
                        approval_id: id,
                        decision: recorded,
                    } => Some(BindLog::Answer {
                        approval: id,
                        expected: approval_id,
                        decision: recorded,
                        expected_decision: decision.as_str(),
                    }),
                    _ => None,
                })
                .collect();
            let evidence = BindInput::Answer {
                resolved: turn_dispatch_log(DispatchLog::Answer(&answers)),
            };
            if turn_bind_input(evidence) != BindInputStep::Answer {
                return Err(CommandLedgerError::Conflict);
            }
            (
                AgentOperationIntent::answer_approval(approval_id.to_owned(), *decision)
                    .map_err(|_| CommandLedgerError::Corrupt)?,
                None,
            )
        }
    };
    let texts: Vec<_> = mutation
        .agent_logs
        .iter()
        .map(|kind| match kind {
            AgentLogKind::OwnerMessage { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    let actual_text = turn_dispatch_records(&texts);
    let expected_items = expected_metadata.map(|metadata| {
        metadata
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>()
    });
    let expected = expected_items.as_ref().map(|items| MetadataFields {
        turn: operation.turn_sequence,
        items,
    });
    let actual_rows: Vec<_> = mutation
        .agent_logs
        .iter()
        .map(|kind| match kind {
            AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            } => {
                let items = metadata
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect::<Vec<_>>();
                Some((*turn_sequence, items))
            }
            _ => None,
        })
        .collect();
    let metadata: Vec<_> = actual_rows
        .iter()
        .map(|row| {
            row.as_ref()
                .map(|(turn, items)| MetadataFields { turn: *turn, items })
        })
        .collect();
    let actual_metadata = turn_dispatch_records(&metadata);
    let evidence = BindEvidence::Payload {
        intent: turn_payload_matches(BindPayload::Intent {
            expected: intent_fields(&intent),
            observed: intent_fields(&operation.intent),
        }),
        text: turn_payload_matches(BindPayload::Text {
            expected: text.as_deref(),
            observed: &actual_text,
        }),
        metadata: turn_payload_matches(BindPayload::Metadata {
            expected,
            observed: &actual_metadata,
        }),
        revision: command.revision,
    };
    let revision = match turn_bind_write(evidence) {
        BindWrite::Write(revision) => revision,
        BindWrite::Corrupt => return Err(CommandLedgerError::Corrupt),
        _ => return Err(CommandLedgerError::Conflict),
    };
    let dispatch = CommandDispatch {
        claim: claim.clone(),
        operation_sequence: operation.sequence,
        turn_sequence: operation.turn_sequence,
        runtime_generation: operation.runtime_generation,
        fenced_at: operation.dispatch_fenced_at.clone(),
        delivery: operation.state,
    };
    command.revision = revision;
    command.status = AgentResponseStatus::InProgress;
    command.work.dispatch = Some(dispatch.clone());
    command.validate()?;
    Ok(dispatch)
}

// formal: no decision — Borrow the command intent's tag and exact typed payload fields.
fn intent_fields(intent: &AgentOperationIntent) -> IntentFields<'_> {
    let (value, decision) = match intent {
        AgentOperationIntent::SendMessage { payload_sha256 }
        | AgentOperationIntent::Steer { payload_sha256 } => (Some(payload_sha256.as_str()), None),
        AgentOperationIntent::AnswerApproval { approval_id, decision } => {
            (Some(approval_id.as_str()), Some(decision.as_str()))
        }
        AgentOperationIntent::Interrupt
        | AgentOperationIntent::UpdateSettings { .. }
        | AgentOperationIntent::RefreshContext { .. } => (None, None),
    };
    IntentFields {
        kind: intent.kind().wire_tag(),
        value,
        decision,
    }
}
