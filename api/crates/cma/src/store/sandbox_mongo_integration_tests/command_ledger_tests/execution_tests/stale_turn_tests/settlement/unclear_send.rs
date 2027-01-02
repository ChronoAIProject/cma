//! A send whose delivery stayed open ends only on the runtime's own proof.
//! Every row comes from the production writers, and no case ends a claim early.
use super::*;
use crate::sandbox::UnclearSendCheck;
use layer2_core::agent_ownership::{Authority as Ownership, HEARTBEAT_INTERVAL_MS};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentCommandPolicy as _, CommandFailureCode,
    QueuedCancellationReservation, QueuedCancellationTarget, QueuedInputOutcome,
    QueuedInputReservation,
};
use layer2_core::seconds_from_rfc3339;
use layer3_adapter::AdapterError;
use std::time::{Duration, Instant};

/// An Agent of this replica with a complete history. Its runtime has reported
/// output before the message, as it does when a conversation opens.
pub(super) struct Owned {
    client: Client,
    name: String,
    pub(super) store: Arc<MongoSandboxStore>,
    manager: Arc<OwnershipCoordinator>,
    owner: Arc<Ownership>,
    agent: Agent,
    parent: Sandbox,
    output: RuntimeOutputSource,
    /// Keeps the member and its Agent, as every serving replica does.
    heartbeat: tokio::task::JoinHandle<()>,
}

/// How the history of the Agent is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum History {
    Rows,
    Segments,
    /// Segments whose active part has a certificate.
    Certified,
}

impl Owned {
    async fn prepare(test: &str) -> Self {
        Self::prepare_with(test, History::Rows).await
    }

    pub(super) async fn prepare_with(test: &str, history: History) -> Self {
        let (client, name) = database(test).await;
        Self::prepare_in(client, name, history, vec![]).await
    }

    /// An Agent in this database, in a Sandbox with these install commands.
    pub(super) async fn prepare_in(
        client: Client,
        name: String,
        history: History,
        install: Vec<String>,
    ) -> Self {
        let mut parent = active_sandbox("sbx_stale_turn");
        parent.profile.content.software_install_commands = install;
        parent.lifecycle.home = Some(Box::new(
            crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home(&parent.id),
        ));
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.runtime_id = "agent-sandbox:member:sandbox-uid".into();
        runtime.boot_id = Some("b".repeat(32));
        let (original, agent, parent, ..) = composed_with_history(
            &client,
            &name,
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            parent,
            Some((8, false)),
        )
        .await;
        original
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"record.capabilities": ["conversation", "interrupt"]}},
            )
            .await
            .unwrap();
        if history != History::Rows {
            configure_metered(&original, &agent.owner).await;
            adopt(&client, &name, &original, &agent).await;
        }
        let mut store = replica(&client, &name).await;
        if history == History::Certified {
            let plain = Arc::into_inner(store).unwrap();
            store = Arc::new(plain.with_prepared_active_proof_for_test(&agent.id).await);
        }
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
        let member = manager.clone();
        let heartbeat = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
                member.maintain().await.unwrap();
            }
        });
        let output = RuntimeOutputSource {
            stream_id: "b7111111-1111-4111-8111-111111111111".into(),
            cursor: 1,
            native_conversation_id: agent.conversation.conversation_id.clone().unwrap(),
            payload_sha256: format!("{:064x}", 1),
        };
        let (acks, _unused) = tokio::sync::mpsc::channel(4);
        let update = ConversationUpdate::Said(SessionUpdate::AvailableCommandsUpdate(
            AvailableCommandsUpdate::new(vec![]),
        ));
        owner
            .run(
                DurableAgentUpdateRecorder::new(store.clone()).record_update(
                    &agent.id,
                    1,
                    &mut AgentMessageAssembly::default(),
                    &ConversationUpdate::RuntimeOutput {
                        receipt: RuntimeOutputReceipt::new(output.clone(), acks),
                        update: Some(Box::new(update.without_prompt_evidence()).into()),
                    },
                    layer2_core::now_rfc3339(),
                ),
            )
            .await
            .unwrap()
            .unwrap();
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        Self {
            client,
            name,
            store,
            manager,
            owner,
            agent,
            parent,
            output,
            heartbeat,
        }
    }

    pub(super) async fn finish(self) {
        self.heartbeat.abort();
        assert!(self.heartbeat.await.unwrap_err().is_cancelled());
        self.client.database(&self.name).drop().await.unwrap();
    }

    pub(super) async fn check(
        &self,
        input: ConversationInputSender,
        automatic: bool,
    ) -> UnclearSendCheck {
        UnclearSendCheck::attach(
            self.store.clone(),
            self.manager.clone(),
            &self.owner,
            &self.agent,
            self.output.clone(),
            input,
            automatic,
        )
        .await
    }

    /// The production worker, which writes through the registry of the check.
    pub(super) fn worker(&self, check: &UnclearSendCheck) -> Arc<AgentCommandWorker> {
        let unused = ConversationInputSender::spawn(1, |_| async { Ok(()) });
        let (composed, _) =
            fixture_interruptible_command_execution(&self.store, &self.agent, unused);
        let execution = Arc::new(crate::commands::ResourceCommandExecution {
            source_guard: None,
            authority: composed.authority.clone(),
            access: composed.access.clone(),
            store: composed.store.clone(),
            operations: AgentOperationService::new(self.store.clone(), check.registry())
                .with_connections(Arc::new(FixedSandboxCredentialPrerequisite::Ready)),
            context: composed.context.clone(),
        });
        AgentCommandWorker::new(self.store.clone(), execution, "sending-worker".into()).unwrap()
    }

    pub(super) fn database(&self) -> mongodb::Database {
        self.client.database(&self.name)
    }

    /// The output of the runtime at this position.
    pub(super) fn output_at(&self, cursor: u64) -> RuntimeOutputSource {
        RuntimeOutputSource {
            cursor,
            payload_sha256: format!("{cursor:064x}"),
            ..self.output.clone()
        }
    }

    /// Store what the runtime reports, through the recorder of production.
    pub(super) async fn report(
        &self,
        assembly: &mut AgentMessageAssembly,
        source: RuntimeOutputSource,
        update: SessionUpdate,
    ) {
        let (acks, _unused) = tokio::sync::mpsc::channel(1);
        self.owner
            .run(
                DurableAgentUpdateRecorder::new(self.store.clone()).record_update(
                    &self.agent.id,
                    1,
                    assembly,
                    &ConversationUpdate::RuntimeOutput {
                        receipt: RuntimeOutputReceipt::new(source, acks),
                        update: Some(Box::new(ConversationUpdate::Said(update)).into()),
                    },
                    layer2_core::now_rfc3339(),
                ),
            )
            .await
            .unwrap()
            .unwrap();
    }

    async fn reserve(&self, key: &str) -> AgentCommandId {
        self.reserve_text(key, "Inspect this.").await
    }

    pub(super) async fn reserve_text(&self, key: &str, text: &str) -> AgentCommandId {
        let agent = self.agent().await;
        let admitted = record(
            self.store
                .reserve_command(asking(live_request(&agent, &self.parent, key), text))
                .await
                .unwrap(),
        );
        admitted.receipt.envelope.command_id
    }

    /// Replace the text of a waiting message. The original stays stored beside it.
    pub(super) async fn edit(&self, id: &AgentCommandId, text: &str) {
        let source = self.command(id).await;
        let agent = self.agent().await;
        let mut command = live_request(&agent, &self.parent, "edit");
        command.envelope.command = AgentCommand::Interrupt;
        command.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
        command.response_id = None;
        let mut audit =
            super::super::super::super::audit_tests::personal_audit(&agent, &self.parent);
        audit.capability = layer2_core::resource_access::ResourceCapability::OperateAgent;
        audit.observations[0].capabilities = vec![audit.capability];
        command.admission_audit = Some(audit);
        let outcome = self
            .store
            .edit_queued_input(QueuedInputReservation {
                cancellation: QueuedCancellationReservation {
                    command,
                    target: QueuedCancellationTarget {
                        response_id: source.receipt.response_id.clone().unwrap(),
                        source_command_id: id.clone(),
                        expected_command_revision: source.revision,
                    },
                    observed_agent: agent.into(),
                },
                text: text.into(),
            })
            .await
            .unwrap();
        assert!(matches!(outcome, QueuedInputOutcome::Applied(_)));
    }

    pub(super) async fn run(&self, worker: &AgentCommandWorker, id: &AgentCommandId) {
        self.owner
            .run(worker.run_scheduled(id))
            .await
            .unwrap()
            .unwrap();
    }

    pub(super) async fn agent(&self) -> Agent {
        self.store.get_agent(&self.agent.id).await.unwrap().unwrap()
    }

    pub(super) async fn command(&self, id: &AgentCommandId) -> AdmittedAgentCommand {
        self.store.get_command(id).await.unwrap().unwrap()
    }

    pub(super) async fn delivery(&self) -> AgentOperationDelivery {
        self.agent().await.conversation.operation.unwrap().state
    }

    /// How long the turn of the message stays open from now on.
    pub(super) async fn until_closed(&self) -> Duration {
        let started = Instant::now();
        while self.agent().await.conversation.active_turn.is_some() {
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "the turn is still open: {:?}",
                self.agent().await.conversation.operation
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        started.elapsed()
    }

    /// The runtime proved that it never received the message.
    pub(super) async fn assert_not_received(&self, id: &AgentCommandId) {
        let settled = self.agent().await;
        assert_eq!(settled.status, AgentStatus::Ready);
        assert!(settled.conversation.active_turn.is_none());
        assert_eq!(
            settled.conversation.operation.unwrap().state,
            AgentOperationDelivery::PreWriteFailed
        );
        self.store.reconcile_command(id).await.unwrap();
        let message = self.command(id).await;
        assert_eq!(message.status, AgentResponseStatus::Failed);
        assert_eq!(
            message.work.failure.unwrap().code,
            CommandFailureCode::RuntimeUnavailable
        );
    }
}

/// A link that counts its writes and loses each one if it has an error for it.
pub(super) fn counted_writes(
    lost: Option<&'static str>,
) -> (ConversationInputSender, Arc<AtomicUsize>) {
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = writes.clone();
    let input = ConversationInputSender::spawn(2, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        async move { lost.map_or(Ok(()), |error| Err(AdapterError::Unavailable(error.into()))) }
    });
    (input, writes)
}

fn claim_is_live(command: &AdmittedAgentCommand) -> bool {
    let lease = command.work.lease.as_ref().unwrap();
    lease.live_at(&layer2_core::now_rfc3339())
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_unclear_send_ends_on_proof_while_its_stop_waits() {
    for automatic_stops in [false, true] {
        Box::pin(ends_on_proof(automatic_stops)).await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_proof_cannot_settle_after_its_recorder_detaches() {
    let case = Owned::prepare("stale_turn_detached_recorder").await;
    let (input, writes) = counted_writes(Some("synthetic lost write"));
    let mut check = case.check(input, false).await;
    let worker = case.worker(&check);
    let id = case.reserve("detached-recorder").await;
    case.run(&worker, &id).await;
    let turn = case.agent().await.conversation.active_turn.unwrap();
    let admitted = case.command(&id).await;
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::RecoveryRequired
    );
    assert!(!admitted.status.is_terminal());

    // The runtime supplies a valid unwritten receipt, then the only recorder detaches.
    check.let_the_runtime_answer();
    check.detach_recorder_when_the_runtime_answers(case.owner.clone());
    check.ask_when_reported().await;

    assert_eq!(check.calls(), (1, 0), "{:?}", check.holds());
    assert_eq!(check.holds(), ["recorder_unavailable"]);
    assert_eq!(case.agent().await.conversation.active_turn, Some(turn));
    assert_eq!(case.command(&id).await, admitted);
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    case.finish().await;
}

async fn ends_on_proof(automatic_stops: bool) {
    let case = Owned::prepare("stale_turn_unclear_send").await;
    let (input, writes) = counted_writes(Some("synthetic lost write"));
    let mut check = case.check(input, automatic_stops).await;
    let worker = case.worker(&check);
    let id = case.reserve("unclear-message").await;
    case.run(&worker, &id).await;
    let message = case.command(&id).await;
    let turn = case.agent().await.conversation.active_turn.unwrap();
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(
        message.work.observation.as_ref().unwrap().delivery,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);

    // The lost write reports itself, and the runtime is asked at once.
    check.ask_when_reported().await;
    assert_eq!(check.calls(), (1, 0), "{:?}", check.holds());

    // The owner stops the turn. The Stop cannot act, and nothing is written.
    // It is not claimed either, but it asks for the runtime's answer again.
    let stop = reserve_stop(&case, &message, turn).await;
    case.run(&worker, &stop).await;
    assert!(!case.command(&stop).await.status.is_terminal());
    check.ask_when_reported().await;
    check.sweep().await;
    assert_eq!(check.calls(), (3, 0), "{:?}", check.holds());
    assert_eq!(writes.load(Ordering::SeqCst), 1);

    // Without an answer the send stays open. Its claim was live all the time.
    let waiting = case.command(&id).await;
    assert!(!waiting.status.is_terminal());
    assert!(claim_is_live(&waiting));
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::RecoveryRequired
    );
    assert_eq!(case.agent().await.conversation.active_turn, Some(turn));

    // One proof ends it once. A later check finds nothing left to ask.
    check.let_the_runtime_answer();
    check.ask().await;
    check.ask().await;
    check.sweep().await;
    assert_eq!(check.calls(), (4, 0), "{:?}", check.holds());
    case.assert_not_received(&id).await;
    case.run(&worker, &stop).await;
    let stop = case.command(&stop).await;
    assert_eq!(stop.status, AgentResponseStatus::Failed);
    assert_eq!(
        stop.work.failure.unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);

    // A lost write closes its link, and a new one replaces it. The lane is free
    // again: only the new message is written, once.
    let (input, later) = counted_writes(None);
    let relinked = case.check(input, automatic_stops).await;
    let next = case.reserve("after-unclear").await;
    case.run(&case.worker(&relinked), &next).await;
    assert_eq!(later.load(Ordering::SeqCst), 1);
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    case.finish().await;
}

pub(super) async fn reserve_stop(
    case: &Owned,
    message: &AdmittedAgentCommand,
    turn: u64,
) -> AgentCommandId {
    let current = case.agent().await;
    let mut command = live_request(&current, &case.parent, "unclear-stop");
    command.envelope.command = AgentCommand::Interrupt;
    command.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    command.response_id = None;
    command.queue_capacity = 8;
    let mut audit = super::super::super::super::audit_tests::personal_audit(&current, &case.parent);
    audit.capability = layer2_core::resource_access::ResourceCapability::OperateAgent;
    audit.observations[0].capabilities = vec![audit.capability];
    command.admission_audit = Some(audit);
    case.store
        .reserve_targeted_control(TargetedControlReservation {
            command,
            target: TargetedResponse {
                response_id: message.receipt.response_id.clone().unwrap(),
                turn_sequence: turn,
            },
            observed_agent_revision: current.revision,
            revision_policy: Default::default(),
            agent_created_at: current.created_at.clone(),
            retry_deadline: None,
        })
        .await
        .unwrap()
        .binding
        .command_id
}

/// Nobody calls the check here. The loop asks because the send reported itself,
/// long before its claim or its own interval would allow that.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_unclear_send_is_asked_about_by_the_running_loop() {
    let case = Owned::prepare("stale_turn_unclear_loop").await;
    let (input, writes) = counted_writes(Some("synthetic lost write"));
    let check = case.check(input, false).await;
    let worker = case.worker(&check);
    check.let_the_runtime_answer();
    let running = check.start();
    let id = case.reserve("unclear-message").await;
    case.run(&worker, &id).await;
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::RecoveryRequired
    );
    let waited = case.until_closed().await;
    println!("a send without a result was closed after {waited:?}");
    assert!(waited < Duration::from_secs(15), "closed after {waited:?}");
    assert_eq!(running.calls(), (1, 0));
    case.assert_not_received(&id).await;
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    running.stop().await;
    case.finish().await;
}

/// A report shortly before the interval moves neither the interval nor the
/// check of the next report.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_reports_leave_the_interval_on_time() {
    let case = Owned::prepare("stale_turn_report_pace").await;
    let (input, _writes) = counted_writes(Some("synthetic lost write"));
    let mut check = case.check(input, false).await;
    let worker = case.worker(&check);
    let operations = AgentOperationService::new(case.store.clone(), check.registry());
    // The scan of the running turns alternates with that of the waiting turns.
    // After this one, the loop reads the running turns after 22 to 30 seconds.
    check.sweep().await;
    let started = Instant::now();
    let running = check.start();
    let id = case.reserve("unclear-message").await;
    case.run(&worker, &id).await;
    running.until_asked(1).await;

    tokio::time::sleep(Duration::from_secs(18).saturating_sub(started.elapsed())).await;
    let asked = running.calls().0;
    operations.request_send_proof(&case.agent().await);
    running.until_asked(asked + 1).await;
    let reported = started.elapsed();
    running.until_asked(asked + 2).await;
    let scanned = started.elapsed();

    running.let_the_runtime_answer();
    operations.request_send_proof(&case.agent().await);
    let waited = case.until_closed().await;
    println!("reported check at {reported:?}, interval at {scanned:?}, next report {waited:?}");
    assert!(reported < Duration::from_secs(22), "too late: {reported:?}");
    assert!(scanned < Duration::from_secs(40), "scanned at {scanned:?}");
    assert!(waited < Duration::from_secs(15), "closed after {waited:?}");
    assert_eq!(running.calls(), (asked + 3, 0));
    case.assert_not_received(&id).await;
    running.stop().await;
    case.finish().await;
}

/// A write that is still running is not asked about. If its writer disappears,
/// the claim keeps the question back to its end. Then the interval asks.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_running_send_is_asked_about_only_after_its_claim() {
    let case = Arc::new(Owned::prepare("stale_turn_running_send").await);
    let (started, mut writing) = tokio::sync::mpsc::unbounded_channel();
    let (finish, finished) = tokio::sync::watch::channel(false);
    let input = ConversationInputSender::spawn(2, move |_| {
        let (started, mut finished) = (started.clone(), finished.clone());
        async move {
            started.send(()).unwrap();
            finished.wait_for(|finished| *finished).await.unwrap();
            Ok(())
        }
    });
    let mut check = case.check(input, true).await;
    let worker = case.worker(&check);
    check.let_the_runtime_answer();
    let id = case.reserve("running-message").await;
    let sending = tokio::spawn({
        let (case, id) = (case.clone(), id.clone());
        async move { case.run(&worker, &id).await }
    });
    writing.recv().await.unwrap();
    check.ask().await;
    // One interval reads the running turns, the next one the waiting turns.
    check.sweep().await;
    check.sweep().await;
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::DispatchFenced
    );
    assert!(!sending.is_finished());
    assert_eq!(check.calls(), (0, 0), "{:?}", check.holds());

    // The writer disappears in the middle of its write and records nothing.
    sending.abort();
    assert!(sending.await.unwrap_err().is_cancelled());
    let open = case.command(&id).await;
    assert!(claim_is_live(&open));
    let claimed_until = open.work.lease.as_ref().unwrap().expires_at.clone();
    let running = check.start();
    // The grace of a fenced send is over after 15 seconds, its claim is not.
    loop {
        let calls = running.calls();
        if !claim_is_live(&open) {
            break;
        }
        assert_eq!(calls, (0, 0));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let waited = case.until_closed().await;
    println!("a send without its writer was closed {waited:?} after its claim ended");
    assert!(waited < Duration::from_secs(70), "closed after {waited:?}");
    let asked = running.asked_at().as_deref().and_then(seconds_from_rfc3339);
    assert!(asked >= seconds_from_rfc3339(&claimed_until), "{asked:?}");
    assert_eq!(running.calls(), (1, 0));
    case.assert_not_received(&id).await;
    drop(finish);
    running.stop().await;
    Arc::into_inner(case).unwrap().finish().await;
}
