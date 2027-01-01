use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use super::*;
use crate::agent_command_worker::{AgentCommandExecution, AgentCommandWorker};
use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::ids::AgentCommandId;

const FOLLOWUP_KEY: &str = "queued-followup";

async fn append(service: &AgentCommandService, key: &str) -> CommandStatusView {
    service
        .admit(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            submission(key),
        )
        .await
        .unwrap()
}

async fn record(store: &InMemorySandboxStore, id: &AgentCommandId) -> AdmittedAgentCommand {
    store.get_command(id).await.unwrap().unwrap()
}

fn queued_target(command: &AdmittedAgentCommand) -> QueuedCancellationTarget {
    QueuedCancellationTarget {
        response_id: command.receipt.response_id.clone().unwrap(),
        source_command_id: command.receipt.envelope.command_id.clone(),
        expected_command_revision: command.revision,
    }
}

async fn send_now(
    service: &AgentCommandService,
    target: &TargetedControlSubmission,
    original: &AdmittedAgentCommand,
) -> Result<InterruptingMessageStatusView, TargetedControlError> {
    service
        .interrupt_with_queued_message(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            QueuedInterruptSubmission {
                agent_id: target.agent_id.clone(),
                source: queued_target(original),
                target: target.target.clone(),
                expected_agent_revision: target.expected_agent_revision,
                idempotency_key: "promote-followup".into(),
            },
        )
        .await
}

fn lifetime(command: &CommandStatusView) -> u64 {
    layer2_core::seconds_from_rfc3339(&command.queue_deadline).unwrap()
        - layer2_core::seconds_from_rfc3339(&command.receipt.admitted_at).unwrap()
}

struct BlockedStop(CommandReadiness);

#[async_trait]
impl AgentCommandExecution for BlockedStop {
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness {
        if command.receipt.envelope.command == AgentCommand::Interrupt {
            self.0
        } else {
            CommandReadiness::WaitingForActiveTurn
        }
    }

    async fn prepare_queued(
        &self,
        _: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        panic!("the active Sandbox requires no preparation")
    }

    async fn execute(&self, _: &AdmittedAgentCommand) -> CommandAttempt {
        panic!("a blocked or expired command must never dispatch")
    }
}

async fn long_followup(
    store: &InMemorySandboxStore,
    admitted: &CommandStatusView,
    age: u64,
) -> AdmittedAgentCommand {
    let admission = layer2_core::seconds_from_rfc3339(&admitted.receipt.admitted_at).unwrap();
    store.set_queued_command_times_for_test(
        &admitted.receipt.command_id,
        at(admission - age),
        at(admission - age + 1800),
    );
    record(store, &admitted.receipt.command_id).await
}

fn at(second: u64) -> String {
    layer2_core::rfc3339_at(SystemTime::UNIX_EPOCH + Duration::from_secs(second))
}

fn age_queued_command(store: &InMemorySandboxStore, receipt: &CommandStatusView, seconds: u64) {
    let admitted = layer2_core::seconds_from_rfc3339(&receipt.receipt.admitted_at).unwrap();
    let deadline = layer2_core::seconds_from_rfc3339(&receipt.queue_deadline).unwrap();
    store.set_queued_command_times_for_test(
        &receipt.receipt.command_id,
        at(admitted - seconds),
        at(deadline - seconds),
    );
}

#[tokio::test]
async fn delayed_stop_preserves_the_followup_until_its_turn() {
    verify_stop_outcome(CommandReadiness::Retry, CommandFailureCode::QueueTimeout).await;
}

#[tokio::test]
async fn refused_stop_preserves_the_followup_until_its_turn() {
    verify_stop_outcome(
        CommandReadiness::Reject(CommandFailureCode::ExecutionFailed),
        CommandFailureCode::ExecutionFailed,
    )
    .await;
}

async fn verify_stop_outcome(readiness: CommandReadiness, stop_failure: CommandFailureCode) {
    let (store, service, _, target) = fixture().await;
    let admitted = append(&service, FOLLOWUP_KEY).await;
    let original = long_followup(&store, &admitted, 20).await;
    let pair = send_now(&service, &target, &original).await.unwrap();

    let control_id = &pair.control.receipt.command_id;
    let successor_id = &pair.response.receipt.command_id;
    assert_eq!(lifetime(&pair.control), 300);

    let worker = AgentCommandWorker::new(
        store.clone(),
        Arc::new(BlockedStop(readiness)),
        "stop-worker".into(),
    )
    .unwrap();
    worker.run_scheduled(control_id).await.unwrap();
    if readiness == CommandReadiness::Retry {
        assert_eq!(
            record(&store, control_id).await.status,
            AgentResponseStatus::Queued
        );
        age_queued_command(&store, &pair.control, 310);
        worker.run_scheduled(control_id).await.unwrap();
    }
    let control = record(&store, control_id).await;
    assert_eq!(control.status, AgentResponseStatus::Failed);
    assert_eq!(control.work.failure.unwrap().code, stop_failure);
    assert!(control.work.dispatch.is_none());

    age_queued_command(&store, &pair.response, 310);
    worker.run_scheduled(successor_id).await.unwrap();
    let successor = record(&store, successor_id).await;
    assert_eq!(successor.status, AgentResponseStatus::Queued);
    assert!(successor.work.dispatch.is_none());
    assert_eq!(pair.response.queue_deadline, original.queue_deadline);

    let consumed = record(&store, &admitted.receipt.command_id).await;
    assert_eq!(consumed.status, AgentResponseStatus::Cancelled);
    assert!(consumed.work.dispatch.is_none());

    let agent = store.get_agent(&target.agent_id).await.unwrap().unwrap();
    assert_eq!(
        agent.conversation.active_turn,
        Some(target.target.turn_sequence)
    );
    DurableAgentUpdateRecorder::new(store.clone())
        .record_update(
            &target.agent_id,
            agent.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &layer3_adapter::ConversationUpdate::TurnEnded(layer3_adapter::PromptResponse::new(
                layer3_adapter::TurnStopReason::EndTurn,
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();

    let now = SystemTime::now();
    let request = CommandClaimRequest {
        agent_id: target.agent_id,
        holder: "followup-worker".into(),
        now: layer2_core::rfc3339_at(now),
        expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
    };
    let claimed = store
        .claim_next_command(request.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&claimed.receipt.envelope.command_id, successor_id);

    let sends = Arc::new(AtomicUsize::new(0));
    let delivered = sends.clone();
    let runtime = Arc::new(Runtime(ConversationInputSender::spawn(4, move |_| {
        delivered.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }
    })));
    let operations = AgentOperationService::new(store.clone(), runtime);
    let owner = context("owner");
    assert!(matches!(
        operations
            .execute_claimed_command(&owner.caller, &claimed)
            .await
            .unwrap(),
        AgentMessageOutcome::Dispatched(_)
    ));
    assert!(operations
        .execute_claimed_command(&owner.caller, &claimed)
        .await
        .is_err());
    assert!(store.claim_next_command(request).await.unwrap().is_none());
    assert_eq!(sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn late_promotion_gets_the_full_default_window_and_replay_keeps_it() {
    let (store, service, _, target) = fixture().await;
    let admitted = append(&service, FOLLOWUP_KEY).await;
    let original = long_followup(&store, &admitted, 1700).await;
    let pair = send_now(&service, &target, &original).await.unwrap();
    assert_eq!(lifetime(&pair.response), 300);
    assert!(pair.response.queue_deadline > original.queue_deadline);

    age_queued_command(&store, &pair.control, 20);
    age_queued_command(&store, &pair.response, 20);
    let stored_control = record(&store, &pair.control.receipt.command_id).await;
    let stored_successor = record(&store, &pair.response.receipt.command_id).await;
    let replay = send_now(&service, &target, &original).await.unwrap();
    assert_eq!(
        replay.control.receipt.command_id,
        pair.control.receipt.command_id
    );
    assert_eq!(replay.control.queue_deadline, stored_control.queue_deadline);
    assert_eq!(
        replay.response.receipt.command_id,
        pair.response.receipt.command_id
    );
    assert_eq!(
        replay.response.queue_deadline,
        stored_successor.queue_deadline
    );
    let replay_original = append(&service, FOLLOWUP_KEY).await;
    assert_eq!(replay_original.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        replay_original.receipt.command_id,
        admitted.receipt.command_id
    );
    assert_eq!(replay_original.queue_deadline, original.queue_deadline);
}

#[tokio::test]
async fn interrupt_with_new_input_keeps_the_default_deadlines() {
    let (_, service, _, target) = fixture().await;
    let pair = service
        .interrupt_with_message(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            InterruptingMessageSubmission {
                agent_id: target.agent_id,
                target: target.target,
                expected_agent_revision: target.expected_agent_revision,
                text: "New message".into(),
                idempotency_key: "interrupt-with-new-input".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(lifetime(&pair.control), 300);
    assert_eq!(lifetime(&pair.response), 300);
}

#[tokio::test]
async fn full_queue_refuses_promotion_without_consuming_the_original() {
    let (store, service, _, target) = fixture().await;
    let admitted = append(&service, FOLLOWUP_KEY).await;
    let original = long_followup(&store, &admitted, 20).await;
    for index in 1..MAX_COMMAND_QUEUE_CAPACITY {
        append(&service, &format!("waiting-{index}")).await;
    }
    let before = store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap();
    let refused = send_now(&service, &target, &original).await;
    assert!(
        matches!(
            refused,
            Err(TargetedControlError::Admission(
                CommandAdmissionError::Ledger(CommandLedgerError::QueueFull)
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(record(&store, &admitted.receipt.command_id).await, original);
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap(),
        before
    );
}
