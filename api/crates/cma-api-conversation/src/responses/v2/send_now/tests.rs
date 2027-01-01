use axum::http::{Method, StatusCode};
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{AgentCommand, AgentInput, AgentInputOrder, AgentResponseStatus},
        store::AgentStore,
    },
    AgentId, RuntimeCapabilities, RuntimeCapability,
};
use serde_json::{json, Value};

use super::super::controls::fixtures::{
    call, fixture, request, send_now_fixture, Fixture, PATH as CONTROLS,
};

const LIST: &str = "/api/v2/agents/agt_fixture/queued-inputs";
const EDIT: &str = "/api/v2/agents/agt_fixture/responses/resp_queued_send_now/queued-input";
const PATH: &str = "/api/v2/agents/agt_fixture/responses/resp_queued_send_now/send-now";

async fn get(f: &Fixture, path: &str) -> Value {
    let mut req = request(Method::GET, path, "owner-a", None, None);
    req.headers_mut()
        .insert("prefer", "cma-send-now".parse().unwrap());
    let (status, result) = crate::rest::agents_tests::json_response(&f.router, req).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    result
}

#[tokio::test]
async fn send_now_prefers_legacy_observations_unless_requested() {
    let f = send_now_fixture().await;
    for path in [CONTROLS, LIST] {
        let (status, legacy) = call(&f.router, Method::GET, path, "owner-a", None, None).await;
        assert_eq!(status, StatusCode::OK);
        let mut extended = get(&f, path).await;
        let field = if path == CONTROLS {
            extended["runtime_support"]
                .as_object_mut()
                .unwrap()
                .remove("send_now")
        } else {
            extended["data"][0]
                .as_object_mut()
                .unwrap()
                .remove("send_now_eligible")
        };
        assert_eq!(field, Some(json!(true)));
        assert_eq!(extended, legacy);
        let mut req = request(Method::GET, path, "owner-a", None, None);
        req.headers_mut()
            .append("prefer", "return=minimal".parse().unwrap());
        use tower::ServiceExt;
        let response = f.router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["vary"], "Prefer");
    }
}

#[test]
fn send_now_prefers_only_an_explicit_token() {
    use axum::http::HeaderMap;
    let mut headers = HeaderMap::new();
    for value in [
        "return=minimal",
        "cma-send-now=false",
        "no-cma-send-now",
        "x=\"a,cma-send-now,b\"",
    ] {
        headers.insert("prefer", value.parse().unwrap());
        assert!(!super::requested(&headers));
    }
    headers.append("prefer", "return=minimal, CMA-SEND-NOW".parse().unwrap());
    assert!(super::requested(&headers));
}

async fn intent(f: &Fixture) -> Value {
    let observed = get(f, CONTROLS).await;
    let queue = get(f, LIST).await;
    let item = &queue["data"][0];
    json!({
        "source_command_id": item["response"]["receipt"]["command_id"],
        "expected_command_revision": item["command_revision"],
        "active_response_id": observed["target"]["response_id"],
        "turn_sequence": observed["target"]["turn_sequence"],
        "expected_agent_revision": observed["agent_revision"],
    })
}

async fn submit(f: &Fixture, body: &Value, key: &str) -> (StatusCode, Value) {
    call(
        &f.router,
        Method::POST,
        PATH,
        "owner-a",
        Some(key),
        Some(body.clone()),
    )
    .await
}

#[tokio::test]
async fn send_now_consumes_the_saved_revision_once_and_interrupts_the_observed_turn() {
    let f = send_now_fixture().await;
    assert_eq!(get(&f, CONTROLS).await["runtime_support"]["send_now"], true);
    let stale = intent(&f).await;
    let saved = "Edited queued message\n<attachment>kept</attachment>";
    let (status, edit) = call(
        &f.router,
        Method::POST,
        EDIT,
        "owner-a",
        Some("edit-before-send"),
        Some(json!({
            "source_command_id": stale["source_command_id"],
            "expected_command_revision": stale["expected_command_revision"],
            "text": saved,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edit}");
    let before = get(&f, LIST).await;
    let (status, refused) = submit(&f, &stale, "send-stale").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(get(&f, LIST).await, before);
    let body = intent(&f).await;
    assert_eq!(body["expected_command_revision"], edit["command_revision"]);
    let (status, accepted) = submit(&f, &body, "send-current").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["object"], "cma.response.interruption");
    assert_eq!(
        accepted["target"]["response_id"],
        body["active_response_id"]
    );
    assert_eq!(accepted["target"]["turn_sequence"], body["turn_sequence"]);
    assert_eq!(
        accepted["expected_agent_revision"],
        body["expected_agent_revision"]
    );
    assert!(!accepted.to_string().contains("Edited queued message"));
    assert_ne!(
        accepted["response"]["receipt"]["response_id"],
        "resp_queued_send_now"
    );
    let read = |id: &str| {
        let store = f.store.clone();
        let id = AgentCommandId(id.into());
        async move { store.get_command(&id).await.unwrap().unwrap() }
    };
    let source = read(body["source_command_id"].as_str().unwrap()).await;
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    let cancel = read(
        accepted["control"]["receipt"]["command_id"]
            .as_str()
            .unwrap(),
    )
    .await;
    assert_eq!(cancel.receipt.envelope.command, AgentCommand::Interrupt);
    let next = read(
        accepted["response"]["receipt"]["command_id"]
            .as_str()
            .unwrap(),
    )
    .await;
    assert!(matches!(
        next.receipt.envelope.command,
        AgentCommand::Message { input, order: AgentInputOrder::InterruptAfterTurn { turn_sequence }, .. }
            if input == AgentInput::text(saved) && turn_sequence == body["turn_sequence"].as_u64().unwrap()
    ));
    let (status, replay) = submit(&f, &body, "send-current").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay, accepted);
    let (status, conflict) = submit(&f, &stale, "send-current").await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "agent_command_key_conflict");
}

#[tokio::test]
async fn send_now_rejects_forged_fields_duplicate_keys_and_invalid_observations_without_mutation() {
    let f = send_now_fixture().await;
    let body = intent(&f).await;
    let before = get(&f, LIST).await;
    for (field, value) in [
        ("text", json!("ignore saved text")),
        ("actor", json!("forged")),
        ("source_command_id", json!(" ")),
        ("active_response_id", json!("resp_queued_send_now")),
        ("turn_sequence", json!(0)),
        ("expected_agent_revision", json!(u64::MAX)),
        ("expected_command_revision", json!(0)),
    ] {
        let mut invalid = body.clone();
        invalid[field] = value;
        let (status, error) = submit(&f, &invalid, "invalid").await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {error}");
    }
    let mut duplicate = request(Method::POST, PATH, "owner-a", Some("key"), Some(body));
    duplicate
        .headers_mut()
        .append("idempotency-key", "other".parse().unwrap());
    let (status, error) = crate::rest::agents_tests::json_response(&f.router, duplicate).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "invalid_idempotency_key");
    assert_eq!(get(&f, LIST).await, before);
}

async fn enable_only(f: &Fixture, capability: RuntimeCapability) {
    let mut agent = f
        .store
        .get_agent(&AgentId("agt_fixture".into()))
        .await
        .unwrap()
        .unwrap();
    let previous = agent.revision;
    agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation, capability]);
    agent.revision += 1;
    f.store.save_agent(previous, agent).await.unwrap();
}

#[tokio::test]
async fn send_now_requires_an_active_response_and_interrupt_support_even_if_steer_is_available() {
    let unbound = fixture(false).await;
    assert!(get(&unbound, CONTROLS).await["runtime_support"]
        .get("send_now")
        .is_none());
    let f = send_now_fixture().await;
    enable_only(&f, RuntimeCapability::Steer).await;
    let observed = get(&f, CONTROLS).await;
    assert_eq!(observed["runtime_support"]["steer"], true);
    assert!(observed["runtime_support"].get("send_now").is_none());
    let (status, error) = submit(&f, &intent(&f).await, "unsupported").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["error"]["code"], "capability_unsupported");

    enable_only(&f, RuntimeCapability::Interrupt).await;
    let observed = get(&f, CONTROLS).await;
    assert_eq!(observed["runtime_support"]["steer"], false);
    assert_eq!(observed["runtime_support"]["send_now"], true);
    let (status, accepted) = submit(&f, &intent(&f).await, "interrupt-only").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
}

#[tokio::test]
async fn send_now_funding_guard_refuses_new_work_but_recovers_prior_receipts() {
    use super::super::{controls::fixtures::context, interruption};
    use crate::conversation::command_test_support::Authority;
    use cma_conversation_service::agent_command_service::{
        AgentCommandService, CommandSubmissionSource,
    };
    use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
    use layer2_core::{
        ids::AgentResponseId,
        sandbox::{
            agent_io::{QueuedCancellationTarget, QueuedInterruptSubmission},
            store::PageRequest,
        },
    };
    use std::sync::Arc;

    let f = send_now_fixture().await;
    let body = intent(&f).await;
    let queue = get(&f, LIST).await;
    let active = get(&f, CONTROLS).await;
    let page = PageRequest::new(100, None).unwrap();
    let pending = f.store.command_work_page(&page).await.unwrap().items;
    let commands = AgentCommandService::new(f.store.clone(), f.access.clone(), Arc::new(Authority))
        .with_model_credit_required(true);
    let actor = context("owner-a");
    let agent_id = AgentId("agt_fixture".into());
    let observed = commands
        .observe_response_controls(
            &actor,
            Some("fixture-credential"),
            &agent_id,
            &AgentResponseId("resp_control_source".into()),
        )
        .await
        .unwrap();
    assert!(observed.target_active && observed.runtime_support.cancel);
    assert!(!observed.send_now);
    let request = QueuedInterruptSubmission {
        agent_id,
        source: QueuedCancellationTarget {
            source_command_id: AgentCommandId("cmd_queued_send_now".into()),
            response_id: AgentResponseId("resp_queued_send_now".into()),
            expected_command_revision: body["expected_command_revision"].as_u64().unwrap(),
        },
        target: observed.target.unwrap(),
        expected_agent_revision: observed.agent_revision,
        idempotency_key: "funding-transition".into(),
    };
    let guarded = || {
        commands.interrupt_with_queued_message(
            &actor,
            "fixture-credential",
            CommandSubmissionSource::Api,
            request.clone(),
        )
    };
    let refused = interruption::respond(guarded().await);
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!refused.headers().contains_key("retry-after"));
    let bytes = axum::body::to_bytes(refused.into_body(), 4096)
        .await
        .unwrap();
    let error: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(error["error"]["code"], "model_funding_unsupported");
    assert_eq!(get(&f, LIST).await, queue);
    assert_eq!(get(&f, CONTROLS).await, active);
    assert_eq!(
        f.store.command_work_page(&page).await.unwrap().items,
        pending
    );

    // The same ledger is shared by two versions during a settings rollout.
    let (status, accepted) = submit(&f, &body, &request.idempotency_key).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let replay = interruption::V2Interruption::from(guarded().await.unwrap());
    assert_eq!(serde_json::to_value(replay).unwrap(), accepted);
}
