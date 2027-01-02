use super::*;
use layer2_core::ids::{AgentCommandId, AgentResponseId};
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use layer2_core::sandbox::{
    AgentLogKind, AgentOperationDelivery, AgentOperationIntent, AgentOperationKind,
    AgentOperationRecord, AgentStatus, TypedFailure,
};
pub(super) async fn prepare_pair(
    store: &MongoSandboxStore,
    agent: &Agent,
    parent: &Sandbox,
) -> InterruptingMessageReservation {
    let source = record(
        store
            .reserve_command(live_request(agent, parent, "original-message"))
            .await
            .unwrap(),
    );
    let now = std::time::SystemTime::now();
    let claimed = store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "pair-fixture".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
        })
        .await
        .unwrap()
        .unwrap();
    let claim = claimed.work.lease.as_ref().unwrap().claim.clone();
    let at = layer2_core::now_rfc3339();
    let mut working = agent.clone();
    let sequence = working.conversation.last_seq + 1;
    let turn = sequence + 1;
    working
        .transition(AgentStatus::Working, at.clone(), None)
        .unwrap();
    working.conversation.active_turn = Some(turn);
    working.conversation.operation = Some(
        AgentOperationRecord::new(
            sequence,
            1,
            turn,
            AgentOperationIntent::send_message("Inspect this."),
            at.clone(),
        )
        .unwrap(),
    );
    working.conversation.last_seq += 4;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: Some(claim.clone()),
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(parent)),
            expected_agent_revision: agent.revision,
            expected_last_seq: agent.conversation.last_seq,
            runtime_generation: 1,
            agent: working,
            appended_at: at,
            agent_logs: vec![
                AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: sequence,
                    operation: AgentOperationKind::SendMessage,
                    state: AgentOperationDelivery::DispatchFenced,
                },
                AgentLogKind::TurnStarted {
                    model: Some(agent.settings().model),
                    turn_sequence: turn,
                    origin_key: Some(format!("command:{}", claim.command_id.as_str())),
                },
                AgentLogKind::OwnerMessage {
                    content: "Inspect this.".into(),
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Ready,
                    to: AgentStatus::Working,
                },
            ],
        })
        .await
        .unwrap();
    store
        .release_command_claim(&claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let mut command = live_request(&current, parent, "paired-message");
    command.envelope.command = AgentCommand::Interrupt;
    command.envelope.request_fingerprint = command.envelope.command.fingerprint().unwrap();
    command.response_id = None;
    command.queue_capacity = 8;
    let mut message = command.clone();
    message.envelope.command_id = AgentCommandId::generate();
    message.response_id = Some(AgentResponseId::generate());
    message.envelope.command = AgentCommand::Message {
        input: AgentInput::text("Replacement input"),
        order: AgentInputOrder::InterruptAfterTurn {
            turn_sequence: turn,
        },
        metadata: Default::default(),
    };
    message.envelope.request_fingerprint = message.envelope.command.fingerprint().unwrap();
    let request = InterruptingMessageReservation {
        control: TargetedControlReservation {
            command,
            target: TargetedResponse {
                response_id: source.receipt.response_id.unwrap(),
                turn_sequence: turn,
            },
            observed_agent_revision: current.revision,
            revision_policy: Default::default(),
            agent_created_at: current.created_at,
            retry_deadline: None,
        },
        message,
    };
    request.validate().unwrap();
    request
}

pub(super) async fn confirm_operation_write(store: &MongoSandboxStore, current: Agent) -> Agent {
    let at = layer2_core::now_rfc3339();
    let mut next = current.clone();
    let operation = next.conversation.operation.as_mut().unwrap();
    operation.mark_write_confirmed(at.clone()).unwrap();
    let delivery = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: operation.sequence,
        operation: operation.intent.kind(),
        state: operation.state,
    };
    next.revision += 1;
    next.updated_at = at.clone();
    next.conversation.last_seq += 1;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation: current.conversation.runtime_generation.unwrap(),
            agent: next.clone(),
            appended_at: at,
            agent_logs: vec![delivery],
        })
        .await
        .unwrap();
    next
}

async fn dispatch_interrupt(
    store: &MongoSandboxStore,
    current: Agent,
    control: &AdmittedTargetedControl,
) -> Agent {
    let now = std::time::SystemTime::now();
    let claimed = store
        .claim_next_command(CommandClaimRequest {
            agent_id: current.id.clone(),
            holder: "cutoff-fixture".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
        })
        .await
        .unwrap()
        .unwrap();
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    assert_eq!(claim.command_id, control.binding.command_id);
    let parent = store
        .get_sandbox(&current.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let sequence = current.conversation.last_seq + 1;
    let generation = current.conversation.runtime_generation.unwrap();
    let operation = AgentOperationRecord::new(
        sequence,
        generation,
        control.binding.turn_sequence,
        AgentOperationIntent::Interrupt,
        at.clone(),
    )
    .unwrap();
    let mut next = current.clone();
    next.revision += 1;
    next.updated_at = at.clone();
    next.conversation.operation = Some(operation);
    next.conversation.last_seq = sequence;
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: Some(claim.clone()),
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: Some(SandboxMutationGuard::capture(&parent)),
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation: generation,
            agent: next.clone(),
            appended_at: at,
            agent_logs: vec![AgentLogKind::OperationDeliveryChanged {
                operation_sequence: sequence,
                operation: AgentOperationKind::Interrupt,
                state: AgentOperationDelivery::DispatchFenced,
            }],
        })
        .await
        .unwrap();
    next
}

pub(super) async fn acknowledge_targeted_interrupt(
    store: &MongoSandboxStore,
) -> (Agent, AdmittedTargetedControl) {
    let (dispatched, control) = dispatch_targeted_interrupt(store).await;
    (confirm_operation_write(store, dispatched).await, control)
}

pub(super) async fn dispatch_targeted_interrupt(
    store: &MongoSandboxStore,
) -> (Agent, AdmittedTargetedControl) {
    use super::scenarios::{Kind, Request};
    let (id, Request::Targeted(mut intent)) = Request::prepare(store, Kind::Targeted).await else {
        unreachable!();
    };
    let current = store.get_agent(&id).await.unwrap().unwrap();
    let current = confirm_operation_write(store, current).await;
    intent.command.expected_agent_revision = current.revision;
    intent.observed_agent_revision = current.revision;
    let control = store.reserve_targeted_control(*intent).await.unwrap();
    let dispatched = dispatch_interrupt(store, current, &control).await;
    (dispatched, control)
}

pub(super) async fn exercise_invalid_cancel_authority() {
    let f = Fixture::new().await;
    let (_, control) = acknowledge_targeted_interrupt(&f.store).await;
    let id = &control.binding.command_id;
    let filter = doc! {"_id": id.as_str()};
    let original = f
        .store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let pending = f.store.get_command(id).await.unwrap().unwrap();
    let mut wrong_generation = original.get_document("turn_cancel").unwrap().clone();
    wrong_generation.insert("runtime_generation", 2_i64);
    for bad in [
        mongodb::bson::Bson::Null,
        doc! {}.into(),
        wrong_generation.into(),
    ] {
        f.store
            .agent_commands
            .update_one(filter.clone(), doc! {"$set": {"turn_cancel": bad}})
            .await
            .unwrap();
        let saved = f
            .store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap();
        assert_eq!(
            f.store.reconcile_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            f.store
                .agent_commands
                .find_one(filter.clone())
                .await
                .unwrap(),
            saved
        );
    }
    for fields in [
        doc! {"turn_cancel.runtime_generation": 2_i64},
        doc! {"status": "running"},
    ] {
        f.store
            .agent_commands
            .replace_one(filter.clone(), &original)
            .await
            .unwrap();
        super::fixture::assert_corrupt_predecessor_is_parked(&f, &pending, &original, fields).await;
    }
    f.cleanup().await;
}

pub(super) async fn finish_naturally(
    store: &MongoSandboxStore,
    prior: &Agent,
    failed: bool,
    cancel_delivery: Option<AgentOperationDelivery>,
) {
    finish_turn(store, prior, failed, cancel_delivery, false).await;
}

pub(super) async fn finish_turn(
    store: &MongoSandboxStore,
    prior: &Agent,
    failed: bool,
    cancel_delivery: Option<AgentOperationDelivery>,
    retain_interrupt: bool,
) {
    let turn_sequence = prior.conversation.active_turn.unwrap();
    let at = layer2_core::now_rfc3339();
    let mut next = prior.clone();
    next.transition(AgentStatus::Ready, at.clone(), None)
        .unwrap();
    next.conversation.active_turn = None;
    if !retain_interrupt {
        next.conversation.operation = None;
    }
    next.conversation.last_seq += 2 + u64::from(cancel_delivery.is_some());
    let end = if failed {
        AgentLogKind::TurnFailed {
            turn_sequence,
            failure: TypedFailure {
                class: "fixture_failure".into(),
                detail: "Turn failed".into(),
            },
        }
    } else {
        AgentLogKind::TurnCompleted { turn_sequence }
    };
    let mut logs = Vec::new();
    if let Some(state) = cancel_delivery {
        logs.push(AgentLogKind::OperationDeliveryChanged {
            operation_sequence: prior.conversation.operation.as_ref().unwrap().sequence,
            operation: AgentOperationKind::Interrupt,
            state,
        });
    }
    logs.extend([
        end,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        },
    ]);
    store
        .commit_agent_conversation(AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: prior.revision,
            expected_last_seq: prior.conversation.last_seq,
            runtime_generation: prior.conversation.runtime_generation.unwrap(),
            agent: next,
            appended_at: at,
            agent_logs: logs,
        })
        .await
        .unwrap();
}

pub(super) async fn replace_runtime_generation(store: &MongoSandboxStore, prior: &Agent) {
    let mut replacement = prior.clone();
    replacement.revision += 1;
    replacement.conversation.runtime_generation = Some(2);
    replacement.conversation.operation = None;
    store
        .agents
        .replace_one(
            doc! {"_id": prior.id.as_str()},
            crate::store::agents::agent_document(&replacement).unwrap(),
        )
        .await
        .unwrap();
}

pub(super) async fn exercise_lost_interrupt_target() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    enum Target {
        Completed,
        Failed,
        Replaced,
        SettledSource,
    }
    for target in [
        Target::Completed,
        Target::Failed,
        Target::Replaced,
        Target::SettledSource,
    ] {
        let f = Fixture::new().await;
        let (prior, control) = if matches!(target, Target::Completed) {
            dispatch_targeted_interrupt(&f.store).await
        } else {
            acknowledge_targeted_interrupt(&f.store).await
        };
        let source_filter = doc! {"_id": control.binding.response_command_id.as_str()};
        let agent_filter = doc! {"_id": prior.id.as_str()};
        let budget_filter =
            doc! {"_id": crate::store::budget::turn_key(&prior, control.binding.turn_sequence)};
        let reason = match target {
            Target::Completed | Target::Failed => {
                let failed = matches!(target, Target::Failed);
                finish_naturally(&f.store, &prior, failed, None).await;
                let source = f
                    .store
                    .reconcile_command(&control.binding.response_command_id)
                    .await
                    .unwrap();
                assert_eq!(
                    source.status,
                    if failed {
                        AgentResponseStatus::Failed
                    } else {
                        AgentResponseStatus::Completed
                    }
                );
                "stop_response_turn_changed"
            }
            Target::Replaced => {
                replace_runtime_generation(&f.store, &prior).await;
                "stop_response_runtime_replaced"
            }
            Target::SettledSource => {
                f.store
                    .agent_commands
                    .update_one(
                        source_filter.clone(),
                        doc! {"$set": {"status": "completed", "record.status": "completed"}},
                    )
                    .await
                    .unwrap();
                "stop_response_source_settled"
            }
        };
        let snapshot = async || {
            [
                f.store
                    .agent_commands
                    .find_one(source_filter.clone())
                    .await
                    .unwrap(),
                f.store
                    .agent_command_orders
                    .find_one(agent_filter.clone())
                    .await
                    .unwrap(),
                f.store
                    .model_budget
                    .find_one(budget_filter.clone())
                    .await
                    .unwrap(),
            ]
        };
        let before = snapshot().await;
        let id = &control.binding.command_id;
        let pending = f.store.get_command(id).await.unwrap().unwrap();
        assert_eq!(f.store.reconcile_command(id).await.unwrap(), pending);
        let filter = doc! {"_id": id.as_str()};
        let parked = f
            .store
            .agent_commands
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let marker = parked.get_document(FIELD).unwrap();
        assert_eq!(marker.get_str("reason").unwrap(), reason);
        assert!(marker.get_bool("parked").unwrap());
        assert_eq!(f.store.reconcile_command(id).await.unwrap(), pending);
        assert_eq!(
            f.store.agent_commands.find_one(filter).await.unwrap(),
            Some(parked)
        );
        assert_eq!(snapshot().await, before);
        f.cleanup().await;
    }
}

pub(super) fn assert_attempts<'a>(commands: impl Iterator<Item = &'a Document>, expected: usize) {
    let starts: Vec<_> = commands
        .filter(|c| matches!(c.get_bool("startTransaction"), Ok(true)))
        .collect();
    assert_eq!(
        starts.len(),
        expected,
        "must retry only known-aborted snapshots within the budget"
    );
    for (index, c) in starts.iter().enumerate() {
        for prior in &starts[..index] {
            assert!(
                c.get_document("lsid").unwrap() != prior.get_document("lsid").unwrap()
                    || c.get_i64("txnNumber").unwrap() != prior.get_i64("txnNumber").unwrap(),
                "must use a fresh transaction"
            );
        }
    }
}
