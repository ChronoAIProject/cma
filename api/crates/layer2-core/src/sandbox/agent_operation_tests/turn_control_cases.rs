use super::*;

#[test]
fn runtime_target_uses_original_conversation_before_generation() {
    use crate::sandbox::agent_operation_dispatch::runtime_target;

    let mut agent = test_agent(AgentStatus::Ready, None);
    agent.conversation.conversation_id = Some(" retained ".into());
    agent.conversation.runtime_generation = Some(3);
    let exact = runtime_target(&agent).unwrap();
    assert_eq!(exact.agent_id, agent.id);
    assert_eq!(exact.conversation_id, " retained ");
    assert_eq!(exact.runtime_generation, 3);
    agent.conversation.runtime_generation = Some(0);
    assert!(
        matches!(runtime_target(&agent), Err(AgentOperationError::Corrupt(ref detail))
        if detail == "runtime generation is absent")
    );
    agent.conversation.conversation_id = Some(" ".into());
    assert!(
        matches!(runtime_target(&agent), Err(AgentOperationError::Corrupt(ref detail))
        if detail == "conversation identity is absent")
    );
}

#[tokio::test]
async fn original_first_message_and_operation_refusals_keep_their_state_and_sequence() {
    let mut agent = test_agent(AgentStatus::Working, Some("first"));
    let store = Arc::new(InMemorySandboxStore::default());
    let (sender, _) = recording_sender(Ok(()));
    let service =
        AgentOperationService::new(store, TestRuntimeRegistry::new(full_capabilities(), sender));
    assert_eq!(
        service.require_first_message_dispatch_settled(&agent),
        Err(AgentOperationError::FirstMessageReserved {
            state: FirstMessageDelivery::Queued
        })
    );
    agent.conversation.first_message.as_mut().unwrap().state = FirstMessageDelivery::WriteConfirmed;
    assert_eq!(
        service.require_first_message_dispatch_settled(&agent),
        Ok(())
    );
    assert_eq!(
        service.require_first_message_settled(&agent),
        Err(AgentOperationError::FirstMessageReserved {
            state: FirstMessageDelivery::WriteConfirmed
        })
    );
    agent.conversation.first_message.as_mut().unwrap().state = FirstMessageDelivery::Completed;
    assert_eq!(service.require_first_message_settled(&agent), Ok(()));

    let mut operation = operation_record(AgentOperationIntent::steer("more"));
    let operation_sequence = operation.sequence;
    agent.conversation.operation = Some(operation.clone());
    assert_eq!(
        service.require_dispatch_available(&agent),
        Err(AgentOperationError::DispatchInProgress { operation_sequence })
    );
    operation
        .require_recovery(AgentOperationFailure::new("ambiguous", "receipt lost", LATER).unwrap())
        .unwrap();
    agent.conversation.operation = Some(operation);
    assert_eq!(
        service.require_dispatch_available(&agent),
        Err(AgentOperationError::DispatchRecoveryRequired { operation_sequence })
    );
    agent
        .work
        .live_skills
        .push(AgentSkillInstallation::new(crate::profiles::SkillRef {
            source: crate::profiles::SkillSource::Ornn,
            id: crate::SkillId::new("research"),
            version: Some("1.0".into()),
        }));
    assert_eq!(
        service.require_dispatch_available(&agent),
        Err(AgentOperationError::StatusConflict {
            status: agent.status
        })
    );
}

#[tokio::test]
async fn steer_requires_working_status_an_active_turn_and_capability() {
    for status in ALL_AGENT_STATUSES {
        if status == AgentStatus::Working {
            continue;
        }
        let store = Arc::new(InMemorySandboxStore::default());
        let agent = test_agent(status, None);
        store.create_agent(agent.clone()).await.unwrap();
        let (sender, _) = recording_sender(Ok(()));
        let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
        let service = AgentOperationService::new(store, registry.clone());
        assert_eq!(
            service.steer(&owner(), &agent.id, "more".into()).await,
            Err(AgentOperationError::StatusConflict { status })
        );
        assert_eq!(registry.resolutions(), 0);
    }

    let store = Arc::new(InMemorySandboxStore::default());
    let mut agent = test_agent(AgentStatus::Working, None);
    agent.conversation.active_turn = None;
    store.create_agent(agent.clone()).await.unwrap();
    let (sender, _) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store, registry.clone());
    assert_eq!(
        service.steer(&owner(), &agent.id, "more".into()).await,
        Err(AgentOperationError::NoActiveTurn)
    );
    assert_eq!(registry.resolutions(), 0);

    let store = Arc::new(InMemorySandboxStore::default());
    let mut agent = test_agent(AgentStatus::Working, None);
    agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
    store.create_agent(agent.clone()).await.unwrap();
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
    let service = AgentOperationService::new(store.clone(), registry.clone());
    assert_eq!(
        service.steer(&owner(), &agent.id, "more".into()).await,
        Err(AgentOperationError::CapabilityUnsupported {
            capability: RuntimeCapability::Steer
        })
    );
    assert_eq!(registry.resolutions(), 0);
    assert!(inputs.lock().unwrap().is_empty());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));

    let store = Arc::new(InMemorySandboxStore::default());
    let agent = test_agent(AgentStatus::Working, None);
    seed_active_parent(&store).await;
    store.create_agent(agent.clone()).await.unwrap();
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(
        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        sender,
    );
    let service = AgentOperationService::new(store.clone(), registry);
    assert_eq!(
        service.steer(&owner(), &agent.id, "more".into()).await,
        Err(AgentOperationError::CapabilityUnsupported {
            capability: RuntimeCapability::Steer
        })
    );
    assert!(inputs.lock().unwrap().is_empty());
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
}

#[tokio::test]
async fn steer_and_interrupt_send_the_expected_runtime_inputs() {
    let steer_store = Arc::new(InMemorySandboxStore::default());
    seed_active_parent(&steer_store).await;
    let working = test_agent(AgentStatus::Working, None);
    steer_store.create_agent(working.clone()).await.unwrap();
    let (sender, steer_inputs) = recording_sender(Ok(()));
    let service = AgentOperationService::new(
        steer_store,
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    let receipt = service
        .steer(&owner(), &working.id, "Narrow the search.".into())
        .await
        .unwrap();
    assert_eq!(receipt.turn_sequence, ACTIVE_TURN);
    assert!(matches!(
        steer_inputs.lock().unwrap().as_slice(),
        [ConversationInput::Steer(content)] if prompt_text(content) == "Narrow the search."
    ));

    let interrupt_store = Arc::new(InMemorySandboxStore::default());
    seed_active_parent(&interrupt_store).await;
    interrupt_store.create_agent(working.clone()).await.unwrap();
    let (sender, interrupt_inputs) = recording_sender(Ok(()));
    let service = AgentOperationService::new(
        interrupt_store,
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );
    service.interrupt(&owner(), &working.id).await.unwrap();
    assert!(matches!(
        interrupt_inputs.lock().unwrap().as_slice(),
        [ConversationInput::Cancel]
    ));
}

#[tokio::test]
async fn interrupt_accepts_only_active_working_or_waiting_agents() {
    for status in ALL_AGENT_STATUSES {
        if matches!(status, AgentStatus::Working | AgentStatus::WaitingApproval) {
            continue;
        }
        let store = Arc::new(InMemorySandboxStore::default());
        let agent = test_agent(status, None);
        store.create_agent(agent.clone()).await.unwrap();
        let (sender, inputs) = recording_sender(Ok(()));
        let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
        let service = AgentOperationService::new(store, registry.clone());
        assert_eq!(
            service.interrupt(&owner(), &agent.id).await,
            Err(AgentOperationError::StatusConflict { status })
        );
        assert_eq!(registry.resolutions(), 0);
        assert!(inputs.lock().unwrap().is_empty());
    }

    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        let store = Arc::new(InMemorySandboxStore::default());
        let mut agent = test_agent(status, None);
        agent.conversation.active_turn = None;
        store.create_agent(agent.clone()).await.unwrap();
        let (sender, inputs) = recording_sender(Ok(()));
        let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
        let service = AgentOperationService::new(store, registry.clone());
        assert_eq!(
            service.interrupt(&owner(), &agent.id).await,
            Err(AgentOperationError::NoActiveTurn)
        );
        assert_eq!(registry.resolutions(), 0);
        assert!(inputs.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn interrupt_requests_send_proof_before_refusing_a_reserved_first_message() {
    for reserved in [true, false] {
        let store = Arc::new(InMemorySandboxStore::default());
        seed_active_parent(&store).await;
        let mut agent = test_agent(AgentStatus::Working, reserved.then_some("first"));
        let mut operation = operation_record(AgentOperationIntent::steer("more"));
        operation.require_recovery(
            AgentOperationFailure::new("ambiguous", "receipt lost", LATER).unwrap(),
        ).unwrap();
        let sequence = operation.sequence;
        agent.conversation.last_seq = sequence;
        agent.conversation.operation = Some(operation);
        store.create_agent(agent.clone()).await.unwrap();
        let (sender, inputs) = recording_sender(Ok(()));
        let registry = TestRuntimeRegistry::new(full_capabilities(), sender);
        let service = AgentOperationService::new(store.clone(), registry.clone());
        let expected = if reserved {
            AgentOperationError::FirstMessageReserved { state: FirstMessageDelivery::Queued }
        } else {
            AgentOperationError::DispatchRecoveryRequired { operation_sequence: sequence }
        };
        assert_eq!(service.interrupt(&owner(), &agent.id).await, Err(expected));
        assert_eq!(registry.unclear_sends(), 1);
        assert_eq!(registry.resolutions(), 0);
        assert!(inputs.lock().unwrap().is_empty());
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
}

#[tokio::test]
async fn interrupt_waiting_for_approval_can_complete_immediately() {
    let store = Arc::new(InMemorySandboxStore::default());
    let waiting = seed_waiting_approval(&store).await;
    let sender = completing_sender(store.clone(), waiting.id.clone(), true);
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );

    let receipt = service.interrupt(&owner(), &waiting.id).await.unwrap();

    assert_eq!(receipt.delivery, AgentOperationDelivery::ExecutionObserved);
    assert_eq!(receipt.agent.status, AgentStatus::Ready);
    assert_eq!(receipt.agent.conversation.active_turn, None);
    assert!(store
        .agent_log(&waiting.id, 0, 30)
        .await
        .unwrap()
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. })));
}

#[tokio::test]
async fn interrupt_pre_write_failure_restores_waiting_for_approval() {
    let store = Arc::new(InMemorySandboxStore::default());
    let waiting = seed_waiting_approval(&store).await;
    let (sender, inputs) = recording_sender(Ok(()));
    let registry = TestRuntimeRegistry::new(full_capabilities(), sender).fail_on_resolution(2);
    let service = AgentOperationService::new(store.clone(), registry);

    assert!(matches!(
        service.interrupt(&owner(), &waiting.id).await,
        Err(AgentOperationError::RuntimeUnavailable(_))
    ));
    assert!(inputs.lock().unwrap().is_empty());
    let stored = store.get_agent(&waiting.id).await.unwrap().unwrap();
    assert_eq!(stored.status, AgentStatus::WaitingApproval);
    assert_eq!(stored.conversation.active_turn, Some(ACTIVE_TURN));
}

#[tokio::test]
async fn interrupt_settlement_stops_after_eight_conflicting_commits() {
    use std::sync::atomic::AtomicUsize;

    let store = Arc::new(RejectingConversationStore::default());
    let working = test_agent(AgentStatus::Working, None);
    seed_active_parent(&store.inner).await;
    store.inner.create_agent(working.clone()).await.unwrap();

    let writer_store = store.clone();
    let reads_at_write = Arc::new(AtomicUsize::new(0));
    let captured_reads = reads_at_write.clone();
    let writes = Arc::new(AtomicUsize::new(0));
    let captured_writes = writes.clone();
    let sender = layer3_adapter::ConversationInputSender::spawn(1, move |input| {
        assert!(matches!(input, ConversationInput::Cancel));
        captured_reads.store(
            writer_store.agent_reads.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
        captured_writes.fetch_add(1, Ordering::SeqCst);
        writer_store.conflict_commits.store(true, Ordering::SeqCst);
        async { Ok(()) }
    });
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );

    assert_eq!(
        service.interrupt(&owner(), &working.id).await,
        Err(AgentOperationError::OutcomeUnavailable(
            "agent changed during every outcome commit attempt".into(),
        )),
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.agent_reads.load(Ordering::SeqCst) - reads_at_write.load(Ordering::SeqCst),
        8,
    );
    assert_eq!(store.commit_attempts.load(Ordering::SeqCst), 9);
    let retained = store.inner.get_agent(&working.id).await.unwrap().unwrap();
    let interrupt = retained.conversation.operation.unwrap();
    assert_eq!(interrupt.sequence, 1);
    assert_eq!(interrupt.state, AgentOperationDelivery::DispatchFenced);
}

#[tokio::test]
async fn interrupt_rejects_a_same_sequence_runtime_lost_before_outcome_commit() {
    for failed in [false, true] {
        assert_runtime_lost_interrupt_refusal(failed).await;
    }
}

async fn assert_runtime_lost_interrupt_refusal(failed: bool) {
    use std::sync::atomic::AtomicUsize;

    let store = Arc::new(RejectingConversationStore::default());
    let parent = seed_active_parent(&store.inner).await;
    let working = test_agent(AgentStatus::Working, None);
    store.inner.create_agent(working.clone()).await.unwrap();
    let agent_id = working.id.clone();
    let writer_store = store.clone();
    let sends = Arc::new(AtomicUsize::new(0));
    let captured = sends.clone();
    let sender = layer3_adapter::ConversationInputSender::spawn(1, move |input| {
        assert!(matches!(input, ConversationInput::Cancel));
        captured.fetch_add(1, Ordering::SeqCst);
        let store = writer_store.clone();
        let parent = parent.clone();
        let agent_id = agent_id.clone();
        async move {
            let current = store.inner.get_agent(&agent_id).await.unwrap().unwrap();
            let at = crate::now_rfc3339();
            let (retired, recovered) = crate::sandbox::runtime_recovery_agents::recover_agent(
                &parent, &current, &at, false,
            )
            .unwrap();
            let mut log = store.inner.agent_log(&agent_id, 0, 50).await.unwrap();
            for kind in recovered {
                log.push(AgentLogEntry {
                    agent_id: agent_id.clone(),
                    seq: log.len() as u64 + 1,
                    appended_at: at.clone(),
                    kind,
                });
            }
            store
                .inner
                .save_agent(current.revision, retired)
                .await
                .unwrap();
            store.inner.replace_agent_log_for_test(&agent_id, log);
            if failed {
                Err(layer3_adapter::AdapterError::Rejected(
                    "receipt lost".into(),
                ))
            } else {
                Ok(())
            }
        }
    });
    let service = AgentOperationService::new(
        store.clone(),
        TestRuntimeRegistry::new(full_capabilities(), sender),
    );

    assert_eq!(
        service.interrupt(&owner(), &working.id).await,
        Err(AgentOperationError::Corrupt(
            if failed {
                "invalid agent.operation.state"
            } else {
                "invalid agent.operation.write"
            }
            .into()
        )),
    );
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    assert_eq!(store.commit_attempts.load(Ordering::SeqCst), 1);
    let retained = store.inner.get_agent(&working.id).await.unwrap().unwrap();
    let operation = retained.conversation.operation.unwrap();
    assert_eq!(operation.sequence, 1);
    assert_eq!(operation.state, AgentOperationDelivery::RuntimeLost);
    assert_eq!(operation.failure.unwrap().code, "runtime_lost");
}
