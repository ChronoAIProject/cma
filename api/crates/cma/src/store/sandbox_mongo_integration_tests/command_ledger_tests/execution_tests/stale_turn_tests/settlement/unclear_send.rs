//! A send whose delivery stayed unclear ends only on the runtime's own proof.
use super::*;
use layer2_core::sandbox::agent_io::{AgentCommandPolicy as _, CommandFailureCode};
use layer3_adapter::AdapterError;

const CONVERSATION: &str = "conversation-unclear-send";

/// A live runtime that counts how often its answer about a send is wanted.
struct Asked(ConversationInputSender, AtomicUsize);

#[async_trait::async_trait]
impl AgentRuntimeRegistry for Asked {
    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        panic!("a waiting Stop cannot retire a runtime")
    }

    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Ok(AgentRuntimeConnection {
            capabilities: RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Interrupt,
            ]),
            input: self.0.clone(),
        })
    }

    fn report_unclear_send(&self, _: &AgentId) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_unclear_send_ends_on_proof_while_its_stop_waits() {
    let (client, name) = database("stale_turn_unclear_send").await;
    let mut parent = active_sandbox("sbx_stale_turn");
    parent.lifecycle.home = Some(Box::new(
        crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home(&parent.id),
    ));
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    runtime.boot_id = Some("b".repeat(32));
    let lost = ConversationInputSender::spawn(2, |_| async {
        Err(AdapterError::Unavailable("synthetic lost write".into()))
    });
    let (original, mut agent, parent, execution, _, sends) = composed_with_input_history(
        &client,
        &name,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        parent,
        None,
        Some((lost, CONVERSATION.into())),
    )
    .await;
    agent.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
    ]);
    original
        .agents
        .replace_one(
            doc! {"_id": agent.id.as_str()},
            crate::store::agents::agent_document(&agent).unwrap(),
        )
        .await
        .unwrap();
    let ready = original.get_agent(&agent.id).await.unwrap().unwrap();
    let message = record(
        original
            .reserve_command(live_request(&ready, &parent, "unclear-message"))
            .await
            .unwrap(),
    );
    let id = &message.receipt.envelope.command_id;
    let worker =
        AgentCommandWorker::new(original.clone(), execution, "unclear-worker".into()).unwrap();
    worker.run_scheduled(id).await.unwrap();
    original.reconcile_command(id).await.unwrap();
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        original
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .operation
            .unwrap()
            .state,
        AgentOperationDelivery::RecoveryRequired
    );

    let store = replica(&client, &name).await;
    let manager = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "test-owner".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://127.0.0.1:1".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let owner = manager.acquire(&agent.id).await.unwrap().unwrap();
    let source = RuntimeOutputSource {
        stream_id: "b7111111-1111-4111-8111-111111111111".into(),
        cursor: 1,
        native_conversation_id: CONVERSATION.into(),
        payload_sha256: format!("{:064x}", 1),
    };
    let (acks, _unused) = tokio::sync::mpsc::channel(4);
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    owner
        .run(
            recorder.record_update(
                &agent.id,
                1,
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::RuntimeOutput {
                    receipt: RuntimeOutputReceipt::new(source.clone(), acks),
                    update: Some(
                        Box::new(
                            ConversationUpdate::Said(SessionUpdate::AvailableCommandsUpdate(
                                AvailableCommandsUpdate::new(vec![]),
                            ))
                            .without_prompt_evidence(),
                        )
                        .into(),
                    ),
                },
                layer2_core::now_rfc3339(),
            ),
        )
        .await
        .unwrap()
        .unwrap();

    // The owner stops the turn. The Stop cannot act, and nothing is written.
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let mut command = live_request(&current, &parent, "unclear-stop");
    command.envelope.command = AgentCommand::Interrupt;
    command.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    command.response_id = None;
    command.queue_capacity = 8;
    let mut audit = super::super::super::super::audit_tests::personal_audit(&current, &parent);
    audit.capability = layer2_core::resource_access::ResourceCapability::OperateAgent;
    audit.observations[0].capabilities = vec![audit.capability];
    command.admission_audit = Some(audit);
    let stop = store
        .reserve_targeted_control(TargetedControlReservation {
            command,
            target: TargetedResponse {
                response_id: message.receipt.response_id.clone().unwrap(),
                turn_sequence: current.conversation.active_turn.unwrap(),
            },
            observed_agent_revision: current.revision,
            revision_policy: Default::default(),
            agent_created_at: current.created_at.clone(),
            retry_deadline: None,
        })
        .await
        .unwrap()
        .binding
        .command_id;
    let writes = Arc::new(AtomicUsize::new(0));
    let written = writes.clone();
    let working = ConversationInputSender::spawn(2, move |_| {
        written.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }
    });
    let runtime = Arc::new(Asked(working.clone(), 0.into()));
    let (composed, _) = fixture_interruptible_command_execution(&store, &agent, working);
    let execution = Arc::new(crate::commands::ResourceCommandExecution {
        source_guard: None,
        authority: composed.authority.clone(),
        access: composed.access.clone(),
        store: composed.store.clone(),
        operations: AgentOperationService::new(store.clone(), runtime.clone())
            .with_connections(Arc::new(FixedSandboxCredentialPrerequisite::Ready)),
        context: composed.context.clone(),
    });
    let worker = AgentCommandWorker::new(store.clone(), execution, "later-worker".into()).unwrap();
    owner
        .run(worker.run_scheduled(&stop))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    // It is not claimed either, but it asks for the runtime's answer.
    assert!(runtime.1.load(Ordering::SeqCst) > 0);
    assert!(!store
        .get_command(&stop)
        .await
        .unwrap()
        .unwrap()
        .status
        .is_terminal());

    // Automatic stops are off, and the runtime may be asked at once. Without
    // its answer the send stays open, and nothing is stopped or written.
    let mut check = crate::sandbox::UnclearSendCheck::attach(
        store.clone(),
        manager.clone(),
        &owner,
        &current,
        source,
    )
    .await;
    // The check uses the clock of the database, which can lag a little behind.
    tokio::time::sleep(std::time::Duration::from_millis(1_100)).await;
    check.ask().await;
    check.sweep().await;
    assert_eq!((check.declines(), check.stop_calls()), (2, 0));
    let open = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        open.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(
        open.conversation.active_turn,
        current.conversation.active_turn
    );
    let waiting = store.get_command(id).await.unwrap().unwrap();
    assert!(!waiting.status.is_terminal());

    // One proof ends it once. A later check finds nothing left to ask.
    check.let_the_runtime_answer();
    check.ask().await;
    check.ask().await;
    check.sweep().await;
    assert_eq!((check.declines(), check.stop_calls()), (3, 0));

    let settled = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(settled.status, AgentStatus::Ready);
    assert!(settled.conversation.active_turn.is_none());
    assert_eq!(
        settled.conversation.operation.as_ref().unwrap().state,
        AgentOperationDelivery::PreWriteFailed
    );
    store.reconcile_command(id).await.unwrap();
    let message = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(message.status, AgentResponseStatus::Failed);
    assert_eq!(
        message.work.failure.unwrap().code,
        CommandFailureCode::RuntimeUnavailable
    );
    owner
        .run(worker.run_scheduled(&stop))
        .await
        .unwrap()
        .unwrap();
    let stop = store.get_command(&stop).await.unwrap().unwrap();
    assert_eq!(stop.status, AgentResponseStatus::Failed);
    assert_eq!(
        stop.work.failure.unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert_eq!(writes.load(Ordering::SeqCst), 0);

    // The lane is free again. Only the new message is written, once.
    let next = record(
        store
            .reserve_command(live_request(&settled, &parent, "after-unclear"))
            .await
            .unwrap(),
    );
    owner
        .run(worker.run_scheduled(&next.receipt.envelope.command_id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(sends.load(Ordering::SeqCst), 1);
    client.database(&name).drop().await.unwrap();
}
