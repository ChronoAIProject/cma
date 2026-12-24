use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput, AgentRuntimePromptResponse as PromptResponse,
    AgentRuntimeTurnStopReason as TurnStopReason, AgentRuntimeUpdate as ConversationUpdate,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::ResourcePolicyFence,
    sandbox::{
        agent_io::*,
        store::{AgentLogStore, AgentStore, PageRequest, SandboxMutationGuard, SandboxStore},
        AgentLogKind, AgentMessageAssembly, AgentOperationService, AgentRuntimeConnection,
        AgentRuntimeError, AgentRuntimeRegistry, AgentRuntimeTarget, AgentUpdateRecorder,
        DurableAgentUpdateRecorder,
    },
    AgentId, RuntimeCapabilities, RuntimeCapability,
};
use serde_json::{json, Value};

use super::super::controls::fixtures::{
    call, context, fixture, intent, Fixture, PATH as CONTROLS, SOURCE,
};
const PATH: &str = "/api/v2/agents/agt_fixture/responses/resp_control_source/interrupt";

struct Runtime(Arc<Mutex<Vec<ConversationInput>>>);
#[async_trait]
impl AgentRuntimeRegistry for Runtime {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        let writes = self.0.clone();
        Ok(AgentRuntimeConnection {
            capabilities: RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Interrupt,
            ]),
            input: layer2_core::sandbox::AgentRuntimeInputSender::spawn(4, move |input| {
                writes.lock().unwrap().push(input);
                async { Ok(()) }
            }),
        })
    }
    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

async fn body(f: &Fixture) -> Value {
    let mut body = intent(f, json!({"type":"cancel"})).await;
    body.as_object_mut().unwrap().remove("command");
    body["text"] = json!("Start a new turn\n<attachment>kept</attachment>");
    body
}

async fn reserve(f: &Fixture, key: &str) -> AdmittedAgentCommand {
    let agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    let parent = f
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let source = f
        .store
        .get_command(&AgentCommandId(SOURCE.into()))
        .await
        .unwrap()
        .unwrap();
    let mut envelope = source.receipt.envelope.clone();
    envelope.command_id = AgentCommandId::generate();
    envelope.command = AgentCommand::message(key);
    envelope.request_fingerprint = envelope.command.fingerprint().unwrap();
    let CommandReservationResult::Created(command) = f
        .store
        .reserve_command(CommandReservation {
            envelope,
            binding: None,
            key_sha256: command_key_digest(key).unwrap(),
            response_id: Some(AgentResponseId::generate()),
            admitted_at: source.receipt.admitted_at,
            queue_deadline: source.queue_deadline,
            queue_capacity: 64,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(&parent),
            policy: ResourcePolicyFence {
                sandbox_id: parent.id,
                sandbox_created_at: parent.created_at,
                policy_revision: 0,
            },
            authority_deadline: None,
            admission_audit: None,
        })
        .await
        .unwrap()
    else {
        panic!("new queued input")
    };
    *command
}

async fn claim(f: &Fixture) -> Option<AdmittedAgentCommand> {
    let now = SystemTime::now();
    f.store
        .claim_next_command(CommandClaimRequest {
            agent_id: AgentId("agt_fixture".into()),
            holder: "interrupt-worker".into(),
            now: layer2_core::rfc3339_at(now),
            expires_at: layer2_core::rfc3339_at(now + Duration::from_secs(30)),
        })
        .await
        .unwrap()
}

fn command_id(status: &Value) -> AgentCommandId {
    AgentCommandId(status["receipt"]["command_id"].as_str().unwrap().into())
}

async fn run_next(f: &Fixture, operations: &AgentOperationService) -> AgentCommandId {
    let next = claim(f).await.unwrap();
    operations
        .execute_claimed_command(&context("owner-a").caller, &next)
        .await
        .unwrap();
    let id = next.receipt.envelope.command_id;
    f.store.reconcile_command(&id).await.unwrap();
    id
}

fn prompts(writes: &Mutex<Vec<ConversationInput>>) -> Vec<Value> {
    let written = writes.lock().unwrap();
    written
        .iter()
        .filter_map(|input| match input {
            ConversationInput::RecoverablePrompt { content, .. } => {
                Some(serde_json::to_value(content).unwrap()[0]["text"].clone())
            }
            _ => None,
        })
        .collect()
}

async fn end(f: &Fixture, reason: TurnStopReason) {
    DurableAgentUpdateRecorder::new(f.store.clone())
        .record_update(
            &AgentId("agt_fixture".into()),
            1,
            &mut AgentMessageAssembly::default(),
            &ConversationUpdate::TurnEnded(PromptResponse::new(reason)),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn interrupt_stops_original_then_starts_distinct_message_before_preserved_fifo() {
    let f = fixture(true).await;
    let first = reserve(&f, "existing-one").await;
    let second = reserve(&f, "existing-two").await;
    let request = body(&f).await;
    let (status, accepted) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some("interrupt-one"),
        Some(request.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let cancel_id = AgentCommandId(
        accepted["control"]["receipt"]["command_id"]
            .as_str()
            .unwrap()
            .into(),
    );
    let new_id = AgentCommandId(
        accepted["response"]["receipt"]["command_id"]
            .as_str()
            .unwrap()
            .into(),
    );
    assert_ne!(
        accepted["response"]["receipt"]["response_id"],
        "resp_control_source"
    );
    let writes = Arc::new(Mutex::new(Vec::new()));
    let operations = AgentOperationService::new(f.store.clone(), Arc::new(Runtime(writes.clone())));
    let cancel = claim(&f).await.unwrap();
    assert_eq!(cancel.receipt.envelope.command_id, cancel_id);
    operations
        .execute_claimed_command(&context("owner-a").caller, &cancel)
        .await
        .unwrap();
    f.store.reconcile_command(&cancel_id).await.unwrap();
    assert!(matches!(
        writes.lock().unwrap().as_slice(),
        [ConversationInput::Cancel]
    ));
    assert!(
        claim(&f).await.is_none(),
        "delivery alone cannot start replacement"
    );
    end(&f, TurnStopReason::Cancelled).await;
    assert_eq!(
        f.store
            .reconcile_command(&AgentCommandId(SOURCE.into()))
            .await
            .unwrap()
            .status,
        AgentResponseStatus::Cancelled
    );
    let replacement = claim(&f).await.unwrap();
    assert_eq!(replacement.receipt.envelope.command_id, new_id);
    operations
        .execute_claimed_command(&context("owner-a").caller, &replacement)
        .await
        .unwrap();
    assert!(
        matches!(writes.lock().unwrap().as_slice(), [ConversationInput::Cancel, ConversationInput::RecoverablePrompt { content, .. }]
        if serde_json::to_value(content).unwrap() == json!([{"type":"text","text":request["text"]}]))
    );
    f.store.reconcile_command(&new_id).await.unwrap();
    let logs = f
        .store
        .agent_log(&AgentId("agt_fixture".into()), 0, 100)
        .await
        .unwrap();
    let turns: Vec<_> = logs
        .iter()
        .filter_map(|entry| match entry.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
            _ => None,
        })
        .collect();
    assert_eq!(turns.len(), 2);
    assert!(turns[1] > turns[0]);
    let (status, recovered) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some("interrupt-one"),
        Some(request.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{recovered}");
    assert_eq!(
        recovered["control"]["receipt"],
        accepted["control"]["receipt"]
    );
    assert_eq!(
        recovered["response"]["receipt"],
        accepted["response"]["receipt"]
    );
    assert_eq!(
        writes.lock().unwrap().len(),
        2,
        "exact retry does not write runtime input"
    );
    for queued in [first, second] {
        end(&f, TurnStopReason::EndTurn).await;
        let next = claim(&f).await.unwrap();
        assert_eq!(
            next.receipt, queued.receipt,
            "ordinary queue retains identity and FIFO order"
        );
        operations
            .execute_claimed_command(&context("owner-a").caller, &next)
            .await
            .unwrap();
        f.store
            .reconcile_command(&next.receipt.envelope.command_id)
            .await
            .unwrap();
    }
    let mut changed = request;
    changed["text"] = json!("different content");
    let (status, conflict) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some("interrupt-one"),
        Some(changed),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "agent_command_key_conflict");
}

/// Stop and a message that interrupts are two buttons of one page. A person can press the first
/// and then the second while the same response is still running.
#[tokio::test]
async fn interrupt_after_an_accepted_stop_starts_its_message_once_before_a_waiting_one() {
    for delivered in [false, true] {
        let f = fixture(true).await;
        let waiting = reserve(&f, "waiting").await.receipt.envelope.command_id;
        let writes = Arc::new(Mutex::new(Vec::new()));
        let operations =
            AgentOperationService::new(f.store.clone(), Arc::new(Runtime(writes.clone())));

        let stop = intent(&f, json!({"type":"cancel"})).await;
        let (status, stopped) = call(
            &f.router,
            Method::POST,
            CONTROLS,
            "owner-a",
            Some("stop"),
            Some(stop),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{stopped}");
        let stop = command_id(&stopped["control"]);
        if delivered {
            assert_eq!(run_next(&f, &operations).await, stop);
        }

        let request = body(&f).await;
        let mut pairs = vec![];
        for _ in 0..2 {
            let (status, pair) = call(
                &f.router,
                Method::POST,
                PATH,
                "owner-a",
                Some("interrupt"),
                Some(request.clone()),
            )
            .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{pair}");
            pairs.push((command_id(&pair["control"]), command_id(&pair["response"])));
        }
        assert_eq!(pairs[0], pairs[1], "the same key names the same pair");
        let (cancel, message) = pairs.remove(0);
        assert_ne!(cancel, stop);

        if !delivered {
            assert_eq!(run_next(&f, &operations).await, stop);
        }
        assert_eq!(run_next(&f, &operations).await, cancel);
        assert!(claim(&f).await.is_none(), "the response has not ended");
        end(&f, TurnStopReason::Cancelled).await;
        f.store
            .reconcile_command(&AgentCommandId(SOURCE.into()))
            .await
            .unwrap();
        assert_eq!(run_next(&f, &operations).await, message);
        end(&f, TurnStopReason::EndTurn).await;
        assert_eq!(run_next(&f, &operations).await, waiting);

        assert_eq!(
            prompts(&writes),
            [request["text"].clone(), json!("waiting")]
        );
        let written = writes.lock().unwrap();
        assert!(matches!(
            written.as_slice(),
            [
                ConversationInput::Cancel,
                ConversationInput::Cancel,
                ConversationInput::RecoverablePrompt { .. },
                ConversationInput::RecoverablePrompt { .. }
            ]
        ));
    }
}

/// A page without an answer cannot tell whether its pair arrived. The person presses Stop, and
/// afterwards the page sends the same pair again.
#[tokio::test]
async fn stop_after_an_interrupt_keeps_the_message_and_refuses_a_pair_that_comes_too_late() {
    for arrived in [true, false] {
        let f = fixture(true).await;
        let waiting = reserve(&f, "waiting").await.receipt.envelope.command_id;
        let writes = Arc::new(Mutex::new(Vec::new()));
        let operations =
            AgentOperationService::new(f.store.clone(), Arc::new(Runtime(writes.clone())));
        let request = body(&f).await;
        let send = || {
            call(
                &f.router,
                Method::POST,
                PATH,
                "owner-a",
                Some("interrupt"),
                Some(request.clone()),
            )
        };

        let mut cancels = vec![];
        let mut message = None;
        if arrived {
            let (status, pair) = send().await;
            assert_eq!(status, StatusCode::ACCEPTED, "{pair}");
            cancels.push(command_id(&pair["control"]));
            message = Some(command_id(&pair["response"]));
        }
        let stop = intent(&f, json!({"type":"cancel"})).await;
        let (status, stopped) = call(
            &f.router,
            Method::POST,
            CONTROLS,
            "owner-a",
            Some("stop"),
            Some(stop),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{stopped}");
        cancels.push(command_id(&stopped["control"]));
        for cancel in cancels {
            assert_eq!(run_next(&f, &operations).await, cancel);
        }
        assert!(claim(&f).await.is_none(), "the response has not ended");
        end(&f, TurnStopReason::Cancelled).await;
        f.store
            .reconcile_command(&AgentCommandId(SOURCE.into()))
            .await
            .unwrap();

        let (status, again) = send().await;
        if let Some(message) = message {
            assert_eq!(status, StatusCode::ACCEPTED, "{again}");
            assert_eq!(command_id(&again["response"]), message);
            assert_eq!(run_next(&f, &operations).await, message);
            end(&f, TurnStopReason::EndTurn).await;
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "{again}");
            assert_eq!(again["error"]["code"], "response_interrupt_not_admitted");
        }
        assert_eq!(run_next(&f, &operations).await, waiting);
        let expected = if arrived {
            vec![request["text"].clone(), json!("waiting")]
        } else {
            vec![json!("waiting")]
        };
        assert_eq!(prompts(&writes), expected);
    }
}

#[tokio::test]
async fn interruption_capacity_failure_rolls_back_both_commands_and_original_key() {
    let f = fixture(true).await;
    for i in 0..63 {
        reserve(&f, &format!("queued-{i}")).await;
    }
    let request = body(&f).await;
    let before = f
        .store
        .command_work_page(&PageRequest::new(100, None).unwrap())
        .await
        .unwrap()
        .items;
    let (status, rejected) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some("full-interrupt"),
        Some(request),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{rejected}");
    assert_eq!(rejected["error"]["code"], "agent_command_queue_full");
    assert_eq!(
        f.store
            .command_work_page(&PageRequest::new(100, None).unwrap())
            .await
            .unwrap()
            .items,
        before
    );
    assert!(
        claim(&f).await.is_none(),
        "no partial cancel escapes a full-queue transaction"
    );
}

#[tokio::test]
async fn interruption_requires_current_authority_and_strict_nonempty_input() {
    let f = fixture(true).await;
    let request = body(&f).await;
    let (status, _) = call(
        &f.router,
        Method::POST,
        PATH,
        "other-owner",
        Some("key"),
        Some(request.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for text in [json!(""), json!(" "), Value::Null] {
        let mut invalid = request.clone();
        invalid["text"] = text;
        let (status, rejected) = call(
            &f.router,
            Method::POST,
            PATH,
            "owner-a",
            Some("key"),
            Some(invalid),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(rejected["error"]["code"], "invalid_interrupt_request");
    }
    let mut invalid = request;
    invalid["actor"] = json!("forged");
    let (status, rejected) = call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some("key"),
        Some(invalid),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(rejected["error"]["code"], "invalid_interrupt_request");
}
