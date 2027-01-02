use super::*;
use layer3_adapter::{ConversationUpdate, PromptResponse, TurnStopReason};

struct Fixture {
    client: Client,
    name: String,
    store: Arc<MongoSandboxStore>,
    agent: Agent,
    parent: Sandbox,
    worker: Arc<AgentCommandWorker>,
    sends: Arc<AtomicUsize>,
}

impl Fixture {
    async fn new(label: &str) -> Self {
        let (client, name) = database(label).await;
        let (store, mut agent, parent, _, _, _) = composed(&client, &name).await;
        agent.capabilities = RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
        ]);
        store
            .agents
            .replace_one(
                doc! {"_id": agent.id.as_str()},
                crate::store::agents::agent_document(&agent).unwrap(),
            )
            .await
            .unwrap();
        let input = ConversationInputSender::spawn(4, |_| async { Ok(()) });
        let (execution, sends) = fixture_interruptible_command_execution(&store, &agent, input);
        let worker =
            AgentCommandWorker::new(store.clone(), execution, "stop-worker".into()).unwrap();
        Self {
            client,
            name,
            store,
            agent,
            parent,
            worker,
            sends,
        }
    }

    async fn current_agent(&self) -> Agent {
        self.store.get_agent(&self.agent.id).await.unwrap().unwrap()
    }

    async fn running_prompt(&self) -> AdmittedAgentCommand {
        let current = self.current_agent().await;
        let first = self
            .admit(live_request(&current, &self.parent, "original"))
            .await;
        self.run(&first).await;
        let saved = self.read(&first).await;
        assert_eq!(saved.status, AgentResponseStatus::InProgress);
        assert!(saved.work.dispatch.is_some());
        saved
    }

    async fn admit(&self, request: CommandReservation) -> AdmittedAgentCommand {
        let reply = self.store.reserve_command(request).await.unwrap();
        assert!(
            matches!(reply, CommandReservationResult::Created(_)),
            "{reply:?}"
        );
        record(reply)
    }

    async fn run(&self, command: &AdmittedAgentCommand) {
        self.worker
            .run_one(&command.receipt.envelope.command_id)
            .await
            .unwrap();
    }

    async fn read(&self, command: &AdmittedAgentCommand) -> AdmittedAgentCommand {
        self.store
            .get_command(&command.receipt.envelope.command_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn row(&self, command: &AdmittedAgentCommand) -> Document {
        self.store
            .agent_commands
            .find_one(doc! {"_id": command.receipt.envelope.command_id.as_str()})
            .await
            .unwrap()
            .unwrap()
    }

    async fn finish(&self, reason: TurnStopReason) {
        let live = self.current_agent().await;
        DurableAgentUpdateRecorder::new(self.store.clone())
            .record_update(
                &live.id,
                live.conversation.runtime_generation.unwrap(),
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::TurnEnded(PromptResponse::new(reason)),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }

    async fn check_replay(&self, mut request: CommandReservation, original: &AdmittedAgentCommand) {
        request.envelope.command_id = AgentCommandId::generate();
        let reply = self.store.reserve_command(request).await.unwrap();
        assert!(
            matches!(reply, CommandReservationResult::Existing(_)),
            "{reply:?}"
        );
        assert_eq!(record(reply).receipt, original.receipt);
    }

    async fn cleanup(&self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

fn stop_request(agent: &Agent, parent: &Sandbox, key: &str) -> CommandReservation {
    let mut request = live_request(agent, parent, key);
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = request.envelope.command.fingerprint().unwrap();
    request.response_id = None;
    request.queue_capacity = 8;
    request
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn plain_stop_keeps_the_admitted_response_and_turn() {
    let fixture = Fixture::new("plain_stop_binding").await;
    let response = fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    let request = stop_request(&active, &fixture.parent, "plain");
    let stop = fixture.admit(request.clone()).await;
    let turn = response.work.dispatch.as_ref().unwrap().turn_sequence;
    let generation = response.work.dispatch.as_ref().unwrap().runtime_generation;
    let row = fixture.row(&stop).await;
    let binding: TargetedControlBinding = mongodb::bson::deserialize_from_document(
        row.get_document("explicit_control").unwrap().clone(),
    )
    .unwrap();
    binding.validate_response(&stop, &response).unwrap();
    assert_eq!(
        binding.response_id,
        response.receipt.response_id.clone().unwrap()
    );
    assert_eq!(stop.target_turn, Some(turn));
    let receipt = row.get_document("turn_cancel").unwrap();
    assert_eq!(receipt.get_i64("turn_sequence").unwrap(), turn as i64);
    assert_eq!(
        receipt.get_i64("runtime_generation").unwrap(),
        generation as i64
    );
    assert_eq!(receipt.get_str("deadline").unwrap(), stop.queue_deadline);
    assert_eq!(
        stop.receipt.envelope.request_fingerprint,
        AgentCommand::Interrupt.fingerprint().unwrap()
    );
    fixture.check_replay(request.clone(), &stop).await;

    fixture.run(&stop).await;
    let pending = fixture
        .store
        .reconcile_command(&stop.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(pending.status, AgentResponseStatus::InProgress);
    assert_eq!(
        fixture
            .current_agent()
            .await
            .conversation
            .operation
            .unwrap()
            .state,
        AgentOperationDelivery::WriteConfirmed
    );
    assert!(!fixture.row(&stop).await.contains_key("turn_cancel_outcome"));
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 2);
    fixture.check_replay(request.clone(), &stop).await;

    fixture.finish(TurnStopReason::Cancelled).await;
    let settled = fixture.read(&stop).await;
    assert_eq!(settled.status, AgentResponseStatus::Completed);
    assert_eq!(
        fixture.read(&response).await.status,
        AgentResponseStatus::Cancelled
    );
    assert!(fixture.row(&stop).await.contains_key("turn_cancel_outcome"));
    fixture.check_replay(request, &stop).await;
    fixture.run(&stop).await;
    assert_eq!(fixture.read(&stop).await, settled);
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 2);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn natural_end_releases_the_stop_and_the_queued_message() {
    let fixture = Fixture::new("plain_stop_natural_end").await;
    let response = fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    let stop = fixture
        .admit(stop_request(&active, &fixture.parent, "plain"))
        .await;
    let queued = fixture
        .admit(live_request(&active, &fixture.parent, "queued"))
        .await;

    fixture.run(&stop).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::InProgress
    );
    fixture.run(&queued).await;
    assert!(fixture.read(&queued).await.work.dispatch.is_none());

    fixture.finish(TurnStopReason::EndTurn).await;
    let terminal = fixture
        .store
        .reconcile_command(&stop.receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(terminal.status, AgentResponseStatus::Failed);
    assert_eq!(
        terminal.work.failure.unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert!(terminal.work.lease.is_none());
    assert_eq!(
        fixture.read(&response).await.status,
        AgentResponseStatus::Completed
    );

    fixture.run(&queued).await;
    assert!(fixture.read(&queued).await.work.dispatch.is_some());
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 3);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_second_stop_never_dispatches_on_the_next_turn() {
    let fixture = Fixture::new("plain_stop_next_turn").await;
    fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    let first = fixture
        .admit(stop_request(&active, &fixture.parent, "first"))
        .await;
    let mut next = live_request(&active, &fixture.parent, "queued");
    next.queue_capacity = 8;
    let next = fixture.admit(next).await;
    let second = fixture
        .admit(stop_request(&active, &fixture.parent, "second"))
        .await;
    assert_eq!(first.target_turn, second.target_turn);
    assert_ne!(
        first.receipt.envelope.command_id,
        second.receipt.envelope.command_id
    );

    fixture.run(&first).await;
    assert!(fixture.read(&second).await.work.dispatch.is_none());
    fixture.finish(TurnStopReason::Cancelled).await;
    assert_eq!(
        fixture.read(&first).await.status,
        AgentResponseStatus::Completed
    );
    fixture.run(&next).await;
    let active = fixture.current_agent().await;
    assert!(active.conversation.active_turn.unwrap() > first.target_turn.unwrap());
    fixture.run(&second).await;
    let refused = fixture.read(&second).await;
    assert_eq!(refused.status, AgentResponseStatus::Failed);
    assert_eq!(
        refused.work.failure.unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert!(refused.work.dispatch.is_none());
    assert_eq!(
        fixture.current_agent().await.conversation.active_turn,
        active.conversation.active_turn
    );
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 3);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn idle_refusal_and_legacy_receipt_replay_keep_their_existing_result() {
    let fixture = Fixture::new("plain_stop_legacy").await;
    let result = fixture
        .store
        .reserve_command(stop_request(&fixture.agent, &fixture.parent, "idle"))
        .await;
    assert!(
        matches!(result, Err(CommandLedgerError::NotAdmissible)),
        "{result:?}"
    );
    assert_eq!(
        fixture
            .store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );

    fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    let request = stop_request(&active, &fixture.parent, "legacy");
    let stop = fixture.admit(request.clone()).await;
    let updated = fixture
        .store
        .agent_commands
        .update_one(
            doc! {"_id": stop.receipt.envelope.command_id.as_str()},
            doc! {"$unset": {"explicit_control": "", "turn_cancel": ""}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    fixture.check_replay(request.clone(), &stop).await;
    fixture.run(&stop).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::Completed
    );
    fixture.finish(TurnStopReason::Cancelled).await;
    fixture.check_replay(request, &stop).await;
    assert!(!fixture.row(&stop).await.contains_key("turn_cancel"));
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn direct_personal_stop_writes_the_same_target_receipt() {
    let fixture = Fixture::new("plain_stop_direct").await;
    let response = fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    let request = stop_request(&active, &fixture.parent, "direct");
    let confirmation: DirectAuthorityConfirmation = Box::pin(async { Ok(true) });
    let direct = DirectPersonalCommandRequest {
        caller: Caller::new(
            active.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        actor: request.envelope.actor,
        source_kind: request.envelope.source.kind,
        agent_id: active.id.clone(),
        command: request.envelope.command,
        command_id: request.envelope.command_id,
        response_id: request.response_id,
        request_fingerprint: request.envelope.request_fingerprint,
        authorization: request.envelope.authorization,
        key_sha256: request.key_sha256,
        admitted_at: request.admitted_at,
        queue_deadline: request.queue_deadline,
        queue_capacity: request.queue_capacity,
        authority_deadline: None,
        claim: layer2_core::OperationClaim::new(
            active.owner.clone(),
            "agent-command",
            "direct",
            [7; 32],
            SystemTime::now() + Duration::from_secs(60),
            Duration::from_secs(60),
        ),
        outcome: Vec::new(),
        confirm_authority: Mutex::new(Some(confirmation)),
        authority_is_current: Box::new(|| true),
    };
    let DirectPersonalCommandOutcome::Committed(stop) = fixture
        .store
        .reserve_direct_personal_command(direct)
        .await
        .unwrap()
    else {
        panic!("the direct path must commit its Stop");
    };
    let row = fixture.row(&stop).await;
    let binding: TargetedControlBinding = mongodb::bson::deserialize_from_document(
        row.get_document("explicit_control").unwrap().clone(),
    )
    .unwrap();
    binding.validate_response(&stop, &response).unwrap();
    assert!(row.contains_key("turn_cancel"));
    fixture.run(&stop).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::InProgress
    );
    fixture.finish(TurnStopReason::Cancelled).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::Completed
    );
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn replacement_generation_cannot_receive_the_pending_stop() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER;
    let fixture = Fixture::new("plain_stop_replacement").await;
    let response = fixture.running_prompt().await;
    let original = fixture.current_agent().await;
    let dispatched = fixture
        .admit(stop_request(&original, &fixture.parent, "dispatched"))
        .await;
    let waiting = fixture
        .admit(stop_request(&original, &fixture.parent, "waiting"))
        .await;
    fixture.run(&dispatched).await;
    let open = fixture.read(&dispatched).await;
    assert_eq!(open.status, AgentResponseStatus::InProgress);

    // Replace the generation while retaining the same turn coordinates. An
    // active-turn-only dispatch check would accept this stale reservation.
    let mut replacement = fixture.current_agent().await;
    replacement.revision += 1;
    replacement.conversation.runtime_generation = replacement
        .conversation
        .runtime_generation
        .map(|generation| generation + 1);
    replacement.conversation.operation = None;
    fixture
        .store
        .agents
        .replace_one(
            doc! {"_id": replacement.id.as_str()},
            crate::store::agents::agent_document(&replacement).unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        fixture
            .store
            .reconcile_command(&dispatched.receipt.envelope.command_id)
            .await
            .unwrap(),
        open,
    );
    let row = fixture.row(&dispatched).await;
    let park = row.get_document(RECONCILIATION_MARKER).unwrap();
    assert_eq!(
        park.get_str("reason").unwrap(),
        "stop_response_runtime_replaced"
    );
    assert!(!row.contains_key("turn_cancel_outcome"));
    // Exercise the actual generation check separately from the lane held by
    // the dispatched Stop. This fixture explicitly expires its old lease.
    let stale = "2020-01-01T00:00:00Z";
    fixture
        .store
        .agent_command_orders
        .update_one(
            doc! {"_id": replacement.id.as_str()},
            doc! {"$set": {"lease.expires_at": stale}},
        )
        .await
        .unwrap();
    fixture.run(&waiting).await;
    assert!(fixture.read(&waiting).await.work.dispatch.is_none());
    assert_eq!(
        fixture.current_agent().await.conversation,
        replacement.conversation
    );
    assert_eq!(fixture.read(&response).await, response);
    assert_eq!(fixture.sends.load(Ordering::SeqCst), 2);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn plain_stop_cancels_a_response_waiting_for_owner_approval() {
    use layer3_adapter::{
        PermissionLocator, PermissionRequest, RequestPermissionRequest, ToolCallUpdate,
        ToolCallUpdateFields,
    };
    let fixture = Fixture::new("plain_stop_approval").await;
    let response = fixture.running_prompt().await;
    let active = fixture.current_agent().await;
    DurableAgentUpdateRecorder::new(fixture.store.clone())
        .record_update(
            &active.id,
            active.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::Asked(PermissionRequest {
                id: "example-approval".into(),
                locator: Some(PermissionLocator::new("example-locator")),
                request: RequestPermissionRequest::new(
                    "conversation",
                    ToolCallUpdate::new("call", ToolCallUpdateFields::new().title("Run it")),
                    vec![],
                ),
            }),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let response_id = &response.receipt.envelope.command_id;
    assert_eq!(
        fixture
            .store
            .reconcile_command(response_id)
            .await
            .unwrap()
            .status,
        AgentResponseStatus::WaitingAction,
    );

    let active = fixture.current_agent().await;
    let stop = fixture
        .admit(stop_request(&active, &fixture.parent, "plain"))
        .await;
    assert!(fixture.row(&stop).await.contains_key("turn_cancel"));
    fixture.run(&stop).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::InProgress
    );
    fixture.finish(TurnStopReason::Cancelled).await;
    assert_eq!(
        fixture.read(&stop).await.status,
        AgentResponseStatus::Completed
    );
    assert_eq!(
        fixture.read(&response).await.status,
        AgentResponseStatus::Cancelled
    );
    assert!(fixture
        .store
        .pending_agent_approvals(&active.id)
        .await
        .unwrap()
        .is_empty());
    fixture.cleanup().await;
}
