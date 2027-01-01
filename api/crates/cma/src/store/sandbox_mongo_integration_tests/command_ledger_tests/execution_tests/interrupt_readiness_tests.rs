use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use crate::store::agent_access_fixtures;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use layer2_core::sandbox::store::{
    AgentAdmissionStore, AgentStore, InMemorySandboxStore, SandboxStore, WorkspaceStore,
};

struct CountStanding(AtomicUsize);

#[async_trait::async_trait]
impl AccountStanding for CountStanding {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(false)
    }
}

#[tokio::test]
async fn ready_interrupt_uses_the_issuing_resource_read_before_claim() {
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = agent_access_fixtures::sandbox("interrupt");
    let workspace = agent_access_fixtures::workspace(&parent, "interrupt");
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let creation = store
        .admit_agent(agent_access_fixtures::admission(&workspace, "interrupt"))
        .await
        .unwrap();
    let mut agent = creation.creation().agent.clone();
    let previous = agent.revision;
    agent.status = AgentStatus::Working;
    agent.conversation.conversation_id = Some("control-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.active_turn = Some(1);
    agent.revision += 1;
    store.save_agent(previous, agent.clone()).await.unwrap();
    let mut request = live_request(&agent, &parent, "stop");
    request.response_id = None;
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    let command = request.record(1, 1, Some(1)).unwrap();
    let (mut execution, authority, _) = command_execution(
        &store,
        &agent,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        None,
        true,
    );
    let standing = Arc::new(CountStanding(0.into()));
    Arc::get_mut(&mut execution).unwrap().access = Arc::new(
        ResourceAccessService::new(store.clone(), authority)
            .with_account_standing(standing.clone()),
    );
    assert_eq!(
        execution.check_queued(&command).await,
        CommandReadiness::Ready
    );
    assert_eq!(
        standing.0.load(Ordering::SeqCst),
        1,
        "Stop reread account standing before claim"
    );
    let queued = live_request(&agent, &parent, "follow-up")
        .record(2, 2, None)
        .unwrap();
    standing.0.store(0, Ordering::SeqCst);
    let (readiness, proof) = execution.check_queued_with_authority(&queued).await;
    assert_eq!(readiness, CommandReadiness::WaitingForActiveTurn);
    assert!(proof.is_none());
    assert_eq!(
        standing.0.load(Ordering::SeqCst),
        1,
        "a waiting follow-up reread account standing without claiming"
    );
    let revision = agent.revision;
    agent.conversation.last_seq += 1;
    agent.conversation.active_turn = Some(2);
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();
    assert_eq!(
        execution.check_queued(&command).await,
        CommandReadiness::Reject(CommandFailureCode::TargetTurnChanged)
    );
    let revision = agent.revision;
    agent.conversation.last_seq += 1;
    agent.conversation.active_turn = None;
    agent.status = AgentStatus::Ready;
    agent.revision += 1;
    store.save_agent(revision, agent).await.unwrap();
    standing.0.store(0, Ordering::SeqCst);
    for attempt in 1..=2 {
        assert_eq!(
            execution.check_queued(&queued).await,
            CommandReadiness::Ready
        );
        assert_eq!(
            standing.0.load(Ordering::SeqCst),
            attempt,
            "each ready follow-up attempt requires one current standing check"
        );
    }
}

struct SlowCommandRead(Arc<InMemorySandboxStore>);

#[async_trait::async_trait]
impl AgentCommandStore for SlowCommandRead {
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        tokio::time::sleep(Duration::from_millis(3200)).await;
        self.0.get_command(id).await
    }

    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.0.get_response_command(id).await
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.0.reserve_command(request).await
    }
}

#[tokio::test(start_paused = true)]
async fn claimed_stop_binds_once_before_a_slow_postclaim_read() {
    let store = Arc::new(InMemorySandboxStore::default());
    let parent = agent_access_fixtures::sandbox("slow-read");
    let workspace = agent_access_fixtures::workspace(&parent, "slow-read");
    store.create_sandbox(parent.clone()).await.unwrap();
    store.create_workspace(workspace.clone()).await.unwrap();
    let mut admission = agent_access_fixtures::admission(&workspace, "slow-read");
    admission.capabilities = RuntimeCapabilities::new([
        RuntimeCapability::Conversation,
        RuntimeCapability::Interrupt,
    ]);
    let creation = store.admit_agent(admission).await.unwrap();
    let mut agent = creation.creation().agent.clone();
    let previous = agent.revision;
    agent.status = AgentStatus::Ready;
    agent.conversation.conversation_id = Some("stop-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    agent.revision += 1;
    store.save_agent(previous, agent.clone()).await.unwrap();
    let cancels = Arc::new(AtomicUsize::new(0));
    let count = cancels.clone();
    let input = ConversationInputSender::spawn(4, move |input| {
        if matches!(input, layer3_adapter::ConversationInput::Cancel) {
            count.fetch_add(1, Ordering::SeqCst);
        }
        async { Ok(()) }
    });
    let (mut execution, _, _) = command_execution(
        &store,
        &agent,
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        Some(input),
        true,
    );
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let source = record(
        store
            .reserve_command(live_request(&agent, &parent, "source"))
            .await
            .unwrap(),
    );
    let source_worker =
        AgentCommandWorker::new(store.clone(), execution.clone(), "worker".into()).unwrap();
    source_worker
        .run_scheduled(&source.receipt.envelope.command_id)
        .await
        .unwrap();
    drop(source_worker);
    let active = store.get_agent(&agent.id).await.unwrap().unwrap();
    let turn = active
        .conversation
        .active_turn
        .expect("source was delivered");
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let mut request = live_request(&active, &parent, "stop");
    request.envelope.command = AgentCommand::Interrupt;
    request.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    request.response_id = None;
    request.queue_deadline = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(5));
    let stop = record(store.reserve_command(request).await.unwrap());
    assert_eq!(stop.target_turn, Some(turn));
    let id = &stop.receipt.envelope.command_id;
    let (readiness, proof) = execution.check_queued_with_authority(&stop).await;
    assert_eq!(readiness, CommandReadiness::Ready);
    let Some(QueuedCommandAuthorization::Execute(proof)) = proof else {
        panic!("a Stop must never authorize revival");
    };
    let claimed = store
        .claim_observed_command(
            claim_request(&active, "previous-worker", &layer2_core::now_rfc3339()),
            id,
            stop.revision,
        )
        .await
        .unwrap()
        .unwrap();
    let claim = &claimed.work.lease.as_ref().unwrap().claim;
    store
        .release_command_claim(claim, layer2_core::now_rfc3339())
        .await
        .unwrap();
    assert_eq!(
        execution
            .execute_with_authority(&claimed, Some(proof))
            .await,
        CommandAttempt::Retry
    );
    assert!(store
        .get_command(id)
        .await
        .unwrap()
        .unwrap()
        .work
        .dispatch
        .is_none());
    assert_eq!(cancels.load(Ordering::SeqCst), 0);

    Arc::get_mut(&mut execution).unwrap().store = Arc::new(SlowCommandRead(store.clone()));
    let worker = AgentCommandWorker::new(store.clone(), execution, "worker".into()).unwrap();
    tokio::time::timeout(Duration::from_millis(2773), worker.run_scheduled(id))
        .await
        .expect("Stop must bind within the remaining queue window")
        .unwrap();
    let current = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(current.receipt, stop.receipt);
    assert_eq!(current.queue_deadline, stop.queue_deadline);
    assert_eq!(current.work.dispatch.unwrap().turn_sequence, turn);
    worker.run_scheduled(id).await.unwrap();
    assert_eq!(cancels.load(Ordering::SeqCst), 1);
}
