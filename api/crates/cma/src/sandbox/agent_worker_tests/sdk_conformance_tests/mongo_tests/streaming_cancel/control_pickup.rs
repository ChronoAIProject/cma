use super::*;
use crate::commands::CommandScheduler;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::agent_io::CommandFailureCode;
use layer3_adapter::{PromptResponse, TurnStopReason};
use tokio::sync::{mpsc, oneshot, watch, Notify};
use tokio::time::{sleep, timeout, Instant};

const BUDGET: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(15);

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn accepted_cancel_interrupts_during_slow_discovery() {
    with_mongo(Scenario::ControlPickup {
        delayed: true,
        send_next: false,
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn accepted_cancel_interrupts_during_prompt_discovery() {
    with_mongo(Scenario::ControlPickup {
        delayed: false,
        send_next: false,
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interrupt_and_send_orders_successor_without_a_local_wake() {
    with_mongo(Scenario::ControlPickup {
        delayed: false,
        send_next: true,
    })
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn interrupt_and_send_orders_successor_during_slow_discovery_without_a_local_wake() {
    with_mongo(Scenario::ControlPickup {
        delayed: true,
        send_next: true,
    })
    .await;
}

async fn terminal(store: &MongoSandboxStore, id: &AgentCommandId) -> AdmittedAgentCommand {
    timeout(SETTLE, async {
        loop {
            let command = store.get_command(id).await.unwrap().unwrap();
            if command.status.is_terminal() {
                break command;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("original command settles")
}

async fn finish_turn(harness: &Harness<MongoSandboxStore>, active: &Agent) {
    harness
        .updates
        .record_update(
            &active.id,
            active.conversation.runtime_generation.unwrap(),
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
}

pub(super) async fn exercise(
    harness: &Harness<MongoSandboxStore>,
    router: &Router,
    worker: Arc<AgentCommandWorker>,
    coordinator: Arc<layer2_core::agent_ownership::OwnershipCoordinator>,
    original: &AdmittedAgentCommand,
    active: &Agent,
    controls_path: &str,
    revision: u64,
    probe: Arc<runtime_tests::RuntimeProbe>,
    wake: Arc<Notify>,
    delayed: bool,
    send_next: bool,
) {
    let turn = active.conversation.active_turn.unwrap();
    let response_id = original.receipt.response_id.as_ref().unwrap();
    let (observed, mut scans) = mpsc::channel(8);
    let (release, hold) = oneshot::channel();
    let (shutdown, signal) = watch::channel(false);
    let scheduler = CommandScheduler::new(worker)
        .with_control_pickup(harness.store.clone(), Some(coordinator))
        .with_cancel_wake(Some(wake))
        .with_turn_terminal_wake(harness.store.agent_turn_terminal.clone())
        .observe_discovery(observed, Some(hold))
        .spawn(signal);
    // The scheduler has read its pre-admission page and cannot return it yet.
    timeout(SETTLE, scans.recv()).await.unwrap().unwrap();
    let (id, next) = if send_next {
        let (id, next) = replacement::submit(
            router,
            &active.id,
            response_id,
            turn,
            revision,
            Cutoff::Ordinary,
        )
        .await;
        (id, Some(next))
    } else {
        let (status, accepted) = submit_cancel(router, controls_path, &json!({
            "turn_sequence": turn, "expected_agent_revision": revision, "command": {"type": "cancel"}
        })).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        assert_eq!(accepted["target"]["turn_sequence"], turn);
        (
            AgentCommandId(
                accepted["control"]["receipt"]["command_id"]
                    .as_str()
                    .unwrap()
                    .into(),
            ),
            None,
        )
    };
    let acknowledged = Instant::now();
    let admitted = harness.store.get_command(&id).await.unwrap().unwrap();
    let seconds = layer2_core::seconds_from_rfc3339;
    assert_eq!(
        seconds(&admitted.queue_deadline).unwrap()
            - seconds(&admitted.receipt.admitted_at).unwrap(),
        BUDGET.as_secs()
    );
    let gate = async {
        if delayed {
            tokio::time::sleep_until(acknowledged + BUDGET).await;
        }
        release
            .send(())
            .expect("discovery gate survives a scan timeout");
    };
    // The synthetic foreground can complete normally only after the actual
    // durable control has expired. An independent pickup can interrupt it first.
    let foreground = async {
        loop {
            if probe
                .inputs()
                .iter()
                .any(|(_, input)| matches!(input, ConversationInput::Cancel))
            {
                probe.release_reply();
                break;
            }
            let control = harness.store.get_command(&id).await.unwrap().unwrap();
            if control.status == AgentResponseStatus::Failed {
                assert_eq!(
                    control.work.failure.unwrap().code,
                    CommandFailureCode::QueueTimeout
                );
                assert!(control.work.dispatch.is_none());
                assert_eq!(
                    harness.stored(&active.id).await.conversation.active_turn,
                    Some(turn)
                );
                finish_turn(harness, active).await;
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::join!(gate, async {
        timeout(SETTLE, foreground)
            .await
            .expect("control reaches the runtime or expires")
    });
    let source = terminal(&harness.store, &original.receipt.envelope.command_id).await;
    let control = terminal(&harness.store, &id).await;
    assert_eq!(source.receipt, original.receipt);
    assert_eq!(source.work.dispatch.as_ref().unwrap().turn_sequence, turn);
    assert_eq!(control.receipt, admitted.receipt);
    let public: Value =
        serde_json::from_str(&read(router, &format!("/api/v2/responses/{response_id}")).await)
            .unwrap();
    assert_eq!(public["id"], response_id.as_str());
    assert_eq!(public["conversation"]["id"], active.id.as_str());

    if let Some(next) = next {
        verify_successor(harness, router, &probe, active, turn, &next).await;
    }
    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
    let writes = probe.inputs();
    let cancels = writes
        .iter()
        .filter(|(_, input)| matches!(input, ConversationInput::Cancel))
        .count();
    eprintln!("accepted=202 delayed={delayed} send_next={send_next} budget_s=5 source={:?} response={} reason={} control={:?} failure={:?} bound={} cancel_writes={cancels}", source.status, public["status"], public["incomplete_details"]["reason"], control.status, control.work.failure.as_ref().map(|f|f.code), control.work.dispatch.is_some());
    assert_eq!(
        public["status"], "incomplete",
        "accepted control must interrupt its original response"
    );
    assert_eq!(public["incomplete_details"]["reason"], "interrupted");
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    assert_eq!(control.status, AgentResponseStatus::Completed);
    assert_eq!(control.work.dispatch.unwrap().turn_sequence, turn);
    assert_eq!(writes.len(), if send_next { 3 } else { 2 });
    assert_eq!(cancels, 1);
    assert!(matches!(writes[1].1, ConversationInput::Cancel));
    assert!(writes.iter().all(|(target, _)| target == &writes[0].0));
}

async fn verify_successor(
    harness: &Harness<MongoSandboxStore>,
    router: &Router,
    probe: &runtime_tests::RuntimeProbe,
    active: &Agent,
    turn: u64,
    id: &AgentCommandId,
) {
    let replacement_input = |input: &ConversationInput| {
        let ConversationInput::RecoverablePrompt { content, .. } = input else {
            return false;
        };
        matches!(content.as_slice(), [ContentBlock::Text(text)] if text.text == "Continue with the replacement message.")
    };
    let successor = timeout(SETTLE, async {
        loop {
            let successor = harness.store.get_command(id).await.unwrap().unwrap();
            if successor.work.dispatch.is_some()
                && probe
                    .inputs()
                    .iter()
                    .any(|(_, input)| replacement_input(input))
            {
                break successor;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("public replacement receipt reaches runtime");
    let next_turn = successor.work.dispatch.as_ref().unwrap().turn_sequence;
    assert!(next_turn > turn);
    let logs = harness.store.agent_log(&active.id, 0, 100).await.unwrap();
    let ends: Vec<_> = logs.iter().filter(|entry| {
        matches!(entry.kind,
            AgentLogKind::TurnInterrupted { turn_sequence } | AgentLogKind::TurnCompleted { turn_sequence, .. }
            if turn_sequence == turn)
    }).collect();
    let starts: Vec<_> = logs.iter().filter(|entry| {
        matches!(entry.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == next_turn)
    }).collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(starts.len(), 1);
    assert!(ends[0].seq < starts[0].seq);
    assert_eq!(
        harness.stored(&active.id).await.conversation.active_turn,
        Some(next_turn)
    );
    finish_turn(harness, active).await;
    let completed = terminal(&harness.store, id).await;
    assert_eq!(completed.status, AgentResponseStatus::Completed);
    let response_id = successor.receipt.response_id.unwrap();
    let public: Value =
        serde_json::from_str(&read(router, &format!("/api/v2/responses/{response_id}")).await)
            .unwrap();
    assert_eq!(public["id"], response_id.as_str());
    assert_eq!(public["status"], "completed");
    let writes = probe.inputs();
    assert_eq!(
        writes
            .iter()
            .filter(|(_, input)| replacement_input(input))
            .count(),
        1
    );
    assert!(replacement_input(&writes.last().unwrap().1));
    eprintln!(
        "original_terminal_seq={} successor_start_seq={} successor_response=completed",
        ends[0].seq, starts[0].seq
    );
}
