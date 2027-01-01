use super::cross_interface_tests::{authenticated, read, Route};
use super::*;
use axum::body::{to_bytes, Body};
use cma_conversation_service::agent_command_service::{
    AgentCommandService, CommandSubmission, CommandSubmissionSource,
};
use cma_conversation_service::agent_command_worker::InterruptPickup;
use cma_core_store::agent_command_store::AgentCommandStore;
use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
use futures_util::{FutureExt, StreamExt};
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::AgentLogEntry;
use mongodb::{bson::doc, Client, Database};
use tower::ServiceExt;

use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;
use crate::store::MongoSandboxStore;

mod interrupt_recovery;
mod proof;
mod streaming_cancel;

const INPUTS: [(Route, &str, &str); 3] = [
    (Route::Responses, "mongo-legacy-first", "sdk-raw-with-tools"),
    (Route::Agui, "mongo-agui-second", "Second input from AG-UI"),
    (Route::ResponsesV2, "mongo-v2-third", "Third input from v2"),
];

fn request(route: Route, agent: &AgentId, key: &str, input: &str) -> Request<Body> {
    let mut request = route.request(agent, input);
    request
        .headers_mut()
        .insert("idempotency-key", key.parse().unwrap());
    request
}

async fn commands(store: &MongoSandboxStore, count: usize) -> Vec<AdmittedAgentCommand> {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let page = store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap();
            assert!(page.next.is_none());
            if page.items.len() == count {
                let mut items = page.items;
                items.sort_by_key(|item| item.receipt.agent_order);
                return items;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("public handlers persist all admissions in Mongo")
}

fn receipt_headers(response: &Response, command: &AdmittedAgentCommand) {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["x-cma-command-id"],
        command.receipt.envelope.command_id.as_str()
    );
    assert_eq!(
        response.headers()["x-cma-response-id"],
        command.receipt.response_id.as_ref().unwrap().as_str()
    );
}

async fn exercise(
    harness: Harness<MongoSandboxStore>,
    agent: Agent,
    database: &Database,
    uri: &str,
) {
    let authority = layer2_core::agent_ownership::execution_authority().unwrap();
    let probe = runtime_tests::RuntimeProbe::gated();
    let (router, worker) =
        conversation_router_with_probe(&harness, Some(probe.clone()), "mongo-public-first-worker")
            .await;
    let router = authenticated(router, &harness);
    let mut pending = Vec::new();
    let mut original = Vec::new();

    // Legacy AfterTurn(None) is first on a fresh conversation. The other two
    // protocols append; their ordering fingerprints are intentionally distinct.
    for (index, (route, key, input)) in INPUTS.iter().copied().enumerate() {
        let request = request(route, &agent.id, key, input);
        let handler = router.clone();
        let authority = authority.clone();
        pending.push(tokio::spawn(async move {
            authority
                .run(handler.oneshot(request))
                .await
                .unwrap()
                .unwrap()
        }));
        original = commands(&harness.store, index + 1).await;
        assert_eq!(original[index].receipt.agent_order, index as u64 + 1);
    }
    assert!(probe.inputs().is_empty());
    for command in &original {
        assert_eq!(command.receipt.envelope.agent_id, agent.id);
        assert_eq!(command.receipt.envelope.source.kind, AgentSourceKind::Api);
        assert!(matches!(
            command.receipt.envelope.actor,
            AgentActor::Api { .. }
        ));
        assert_eq!(command.status, AgentResponseStatus::Queued);
        assert!(command.work.dispatch.is_none());
    }
    proof::reject_changed_inputs(&router, &agent.id).await;
    assert_eq!(commands(&harness.store, original.len()).await, original);
    assert!(probe.inputs().is_empty());
    // A duplicate queued v2 request recovers the same persisted receipt before
    // any command worker has been run, without consuming another queue order.
    let (route, key, input) = INPUTS[2];
    let duplicate = router
        .clone()
        .oneshot(request(route, &agent.id, key, input))
        .await
        .unwrap();
    receipt_headers(&duplicate, &original[2]);
    drop(duplicate);
    assert_eq!(commands(&harness.store, 3).await, original);

    let first_id = &original[0].receipt.envelope.command_id;
    worker.run_one(first_id).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(15), pending.remove(0))
        .await
        .unwrap()
        .unwrap();
    receipt_headers(&first, &original[0]);
    let mut stream = first.into_body().into_data_stream();
    let frame = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(std::str::from_utf8(&frame).unwrap().contains("data:"));
    drop(stream);
    for task in pending {
        task.abort();
        let _ = task.await;
    }
    let bound = harness.store.get_command(first_id).await.unwrap().unwrap();
    assert_eq!(bound.receipt, original[0].receipt);
    assert!(bound.work.dispatch.is_some());
    assert_eq!(bound.status, AgentResponseStatus::InProgress);
    assert_eq!(probe.inputs().len(), 1);
    drop(worker);
    drop(router);

    // This is in-process replacement with an independent Mongo client/store,
    // public services and command worker. The fixture runtime remains alive;
    // this does not simulate process death or a deployed runtime reconnect.
    let reopened_client = Client::with_uri_str(uri).await.unwrap();
    let reopened_store = Arc::new(
        MongoSandboxStore::open(&reopened_client, database.name())
            .await
            .unwrap()
            .enable_agent_ownership(authority.token.instance_id.clone())
            .await
            .unwrap(),
    );
    assert!(!Arc::ptr_eq(&harness.store, &reopened_store));
    let harness = Harness {
        updates: DurableAgentUpdateRecorder::new(reopened_store.clone()),
        store: reopened_store,
        ..harness
    };
    let (reopened, replacement) = conversation_router_with_probe(
        &harness,
        Some(probe.clone()),
        "mongo-public-replacement-worker",
    )
    .await;
    let reopened = authenticated(reopened, &harness);
    assert_eq!(
        harness.store.get_command(first_id).await.unwrap().unwrap(),
        bound
    );
    replacement.run_one(first_id).await.unwrap();
    replacement
        .run_one(&original[2].receipt.envelope.command_id)
        .await
        .unwrap();
    replacement
        .run_one(&original[1].receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(
        probe.inputs().len(),
        1,
        "an active first turn blocks later public inputs"
    );

    for index in 0..original.len() {
        let command = &original[index];
        let id = &command.receipt.envelope.command_id;
        if index > 0 {
            // Selecting a later command must not skip the admitted head.
            if index == 1 {
                replacement
                    .run_one(&original[2].receipt.envelope.command_id)
                    .await
                    .unwrap();
                assert_eq!(probe.inputs().len(), 1);
            }
            replacement.run_one(id).await.unwrap();
        }
        proof::assert_inputs(&probe, &agent, index + 1);
        probe.release_reply();
        proof::completed(&reopened, &harness.store, &replacement, command).await;
    }
    let done = harness.store.get_command(first_id).await.unwrap().unwrap();
    assert_eq!(done.work.dispatch, bound.work.dispatch);
    proof::assert_inputs(&probe, &agent, 3);
    let final_agent = harness.stored(&agent.id).await;
    assert_eq!(final_agent.id, agent.id);
    assert_eq!(final_agent.sandbox_id, agent.sandbox_id);
    assert_eq!(final_agent.workspace_id, agent.workspace_id);
    assert_eq!(final_agent.worktree_id, agent.worktree_id);
    assert_eq!(
        final_agent.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        final_agent.conversation.runtime_generation,
        agent.conversation.runtime_generation
    );
    let logs = harness.store.agent_log(&agent.id, 0, 100).await.unwrap();
    proof::ordered_history(&logs);
    proof::replay_and_retry(
        &reopened,
        &harness.store,
        &replacement,
        &agent,
        &original,
        &logs,
    )
    .await;
    proof::assert_inputs(&probe, &agent, 3);
    assert_eq!(
        harness.store.agent_log(&agent.id, 0, 100).await.unwrap(),
        logs
    );
    assert_eq!(
        database
            .collection::<mongodb::bson::Document>("agent_commands")
            .count_documents(doc! {})
            .await
            .unwrap(),
        3
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_protocol_fifo_and_retries_survive_mongo_service_and_worker_replacement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("test Mongo replica URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::new(client).await;
    let database = fixture.database.clone();
    let coordinator = fixture.coordinator.clone();
    let run = async {
        let admitted = fixture.admit("mongo-public-agent", None).await;
        fixture.run_startup(&admitted.id).await;
        let agent = fixture.stored(&admitted.id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        let authority = fixture.authority(&agent).await;
        authority
            .run(exercise(fixture.harness, agent, &database, &uri))
            .await
            .unwrap();
    };
    let result = std::panic::AssertUnwindSafe(async {
        // Only the command worker is replaced. Its serving member still renews ownership.
        tokio::select! {
            () = run => (),
            _ = async {
                let mut tick = tokio::time::interval(Duration::from_millis(
                    layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS,
                ));
                loop {
                    tick.tick().await;
                    coordinator.maintain().await.unwrap();
                }
            } => unreachable!("ownership maintenance runs alongside the command workers"),
        }
    })
    .catch_unwind()
    .await;
    database.drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[tokio::test]
async fn long_window_interrupt_dispatches_on_first_worker_pickup() {
    let (harness, agent) = ready_sdk_agent("interrupt-pickup").await;
    exercise_long_interrupt(&harness, &agent, None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn long_window_interrupt_accepted_by_public_route_stops_the_running_turn() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let fixture = Fixture::new(client.clone()).await;
    let result = std::panic::AssertUnwindSafe(async {
        let records =
            crate::store::MongoOperationStore::open_for_test(&client, fixture.database.name())
                .await
                .unwrap();
        let admitted = fixture.admit("interrupt-route", None).await;
        fixture.run_startup(&admitted.id).await;
        let agent = fixture.stored(&admitted.id).await;
        fixture
            .authority(&agent)
            .await
            .run(exercise_long_interrupt(
                &fixture.harness,
                &agent,
                Some(records),
            ))
            .await
            .unwrap();
    })
    .catch_unwind()
    .await;
    fixture.database.drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

async fn exercise_long_interrupt<S: FixtureStore>(
    harness: &Harness<S>,
    agent: &Agent,
    records: Option<crate::store::MongoOperationStore>,
) {
    use layer1_public::rest::{agent_router, AgentRoutesState};
    use layer2_core::resource_access::ResourceAccessService;
    use layer2_core::seconds_from_rfc3339 as seconds;

    let probe = runtime_tests::RuntimeProbe::interruptible();
    let (services, context) = projection_components(harness, Some(probe.clone())).await;
    let authority = Arc::new(v2_tests::Authority(agent.owner.clone()));
    let commands = AgentCommandService::new(
        harness.store.clone(),
        Arc::new(ResourceAccessService::new(
            harness.store.clone(),
            authority.clone(),
        )),
        authority,
    );
    let route = records.map(|records| {
        let state = AgentRoutesState::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            services.agents(),
            services.reads(),
            services.operations(),
            Arc::new(records),
        )
        .with_commands(commands.clone());
        authenticated(agent_router(state), harness)
    });
    let (_, worker) = v2_tests::compose(harness, services, context, "interrupt-worker");
    let owner = v2_tests::context(&agent.owner);
    let admit = |key: &str, command| {
        commands.admit(
            &owner,
            "local-sdk-conformance",
            CommandSubmissionSource::Api,
            CommandSubmission {
                agent_id: agent.id.clone(),
                command,
                idempotency_key: key.into(),
                expected_agent_revision: None,
                requested_model: None,
            },
        )
    };
    let source = admit(
        "prompt",
        AgentCommand::message("Continue until interrupted."),
    )
    .await
    .unwrap()
    .receipt
    .command_id;
    worker.run_scheduled(&source).await.unwrap();
    let turn = harness
        .stored(&agent.id)
        .await
        .conversation
        .active_turn
        .unwrap();
    let store = &harness.store;
    let (command, pickup) = if let Some(router) = route {
        let response = router
            .oneshot(
                Request::post(format!("/api/v1/agents/{}/interrupt", agent.id))
                    .header("authorization", TEST_BEARER)
                    .header("idempotency-key", "interrupt")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let queued = store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .into_iter()
            .find(|c| c.receipt.envelope.command == AgentCommand::Interrupt)
            .unwrap();
        (queued, None)
    } else {
        let id = admit("interrupt", AgentCommand::Interrupt)
            .await
            .unwrap()
            .receipt
            .command_id;
        let command = store.get_command(&id).await.unwrap().unwrap();
        // Supply the control scan's lane hint to the in-memory ledger. Only the
        // original prompt has used this lane, and its claim has been released.
        let lane = CommandLane {
            last_order: command.receipt.agent_order,
            next_fence: 2,
            lease: None,
        };
        let pickup = InterruptPickup {
            command: command.clone(),
            lane,
        };
        (command, Some(Box::new(pickup)))
    };
    assert_eq!(command.target_turn, Some(turn));
    assert_eq!(
        seconds(&command.queue_deadline).unwrap() - seconds(&command.receipt.admitted_at).unwrap(),
        300
    );
    let id = &command.receipt.envelope.command_id;
    let delay = worker.run_with_pickup(id, pickup).await.unwrap();
    let delivered = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(
        delivered.work.dispatch.as_ref().map(|d| d.turn_sequence),
        Some(turn),
        "first interrupt attempt returned {delay:?} with status {:?}",
        delivered.status
    );
    assert_eq!(delivered.queue_deadline, command.queue_deadline);
    assert_eq!(delivered.receipt, command.receipt);
    worker.run_scheduled(id).await.unwrap();
    let inputs = probe.inputs();
    assert_eq!(inputs.len(), 2);
    assert!(matches!(inputs[1].1, ConversationInput::Cancel));
    assert_eq!(inputs[0].0, inputs[1].0);
    probe.release_reply();
    tokio::time::timeout(Duration::from_secs(10), async {
        while harness
            .stored(&agent.id)
            .await
            .conversation
            .active_turn
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("runtime confirms cancellation");
    worker.run_scheduled(&source).await.unwrap();
    assert_eq!(
        store.get_command(&source).await.unwrap().unwrap().status,
        AgentResponseStatus::Cancelled
    );
}
