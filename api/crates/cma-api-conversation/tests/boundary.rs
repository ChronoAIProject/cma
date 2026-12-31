use axum::{
    body::to_bytes,
    http::{HeaderMap, HeaderValue, Uri},
};
use cma_api_conversation::responses::v2::validate_response_read_query;
use serde_json::{json, Value};

const EVENTS: &str = "/api/v2/responses/resp_fixture/events";

#[tokio::test]
async fn event_context_distinguishes_missing_and_non_binding_credentials() {
    let router = agent::router(false).await;
    let path = "/api/v1/cmaeg/bindings/fixture/conversations/fixture/events/fixture";
    for (request, status, code, message) in [
        (
            Request::get(path).body(Body::empty()).unwrap(),
            401,
            "authentication_required",
            "A current authenticated request credential is required.",
        ),
        (
            agent::request(path, None),
            403,
            "binding_key_required",
            "Event context requires a current binding key.",
        ),
    ] {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["content-type"], "application/json");
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body,
            json!({"error":{"type":"invalid_request_error","code":code,"message":message,"param":null}})
        );
    }
}

#[test]
fn responses_v1_ids_keep_the_agent_and_canonical_positive_turn() {
    use cma_api_conversation::responses::parse_response_id;

    let (agent, turn) = parse_response_id("resp_agt_a_b_18446744073709551615").unwrap();
    assert_eq!(agent.as_str(), "agt_a_b");
    assert_eq!(turn, 18_446_744_073_709_551_615);
    for id in [
        "resp_agt__1",
        "resp_sesn_retired_1",
        "resp_agt_a_b_0",
        "resp_agt_a_b_01",
        "resp_agt_a_b_+1",
        "resp_agt_a_b_18446744073709551616",
    ] {
        assert!(parse_response_id(id).is_none(), "{id}");
    }
}

#[tokio::test]
async fn responses_v1_metadata_refusals_preserve_pair_count_and_character_limits() {
    let router = agent::router(false).await;
    for (metadata, detail) in [
        (
            Value::Object((0..17).map(|i| (i.to_string(), json!("v"))).collect()),
            "metadata accepts at most 16 string pairs.",
        ),
        (
            Value::Object(serde_json::Map::from_iter([("x".repeat(65), json!(false))])),
            "metadata keys and values must be strings.",
        ),
        (
            Value::Object(serde_json::Map::from_iter([("x".repeat(65), json!("v"))])),
            "metadata keys accept at most 64 characters and values at most 512 characters.",
        ),
        (
            json!({"a": "é".repeat(513)}),
            "metadata keys accept at most 64 characters and values at most 512 characters.",
        ),
    ] {
        let payload =
            json!({"conversation":"agt_fixture","input":"hello","stream":true,"metadata":metadata});
        let response = responses_v1_request(&router, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"type":"https://spec.chrono-ai.fun/cma/1.0/problems/responses-field-unsupported","title":"responses field unsupported","status":422,"code":"responses_field_unsupported","field":"metadata","detail":detail})
        );
    }
    let mut metadata: serde_json::Map<String, Value> =
        (0..15).map(|i| (i.to_string(), json!("v"))).collect();
    metadata.insert("é".repeat(64), json!("é".repeat(512)));
    let valid_metadata = json!({"conversation":"agt_fixture","input":"hello","stream":true,"metadata":metadata,"previous_response_id":true});
    let response = responses_v1_request(&router, valid_metadata).await;
    assert_eq!(response.status(), 422);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["field"], "previous_response_id");
}

async fn responses_v1_request(router: &axum::Router, payload: Value) -> Response {
    let mut request = agent::request("/api/v1/responses", None);
    *request.method_mut() = axum::http::Method::POST;
    *request.body_mut() = Body::from(serde_json::to_vec(&payload).unwrap());
    request
        .headers_mut()
        .insert("content-type", HeaderValue::from_static("application/json"));
    router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn responses_v1_validates_decoded_user_input_before_stream_options() {
    let router = agent::router(false).await;
    for (input, field) in [
        (json!(""), "input"),
        (json!(" "), "stream"),
        (json!([{"role":"user","content":"hello"}]), "stream"),
        (
            json!([{"role":"user","type":null,"content":"hello"}]),
            "input",
        ),
        (json!([{"role":"assistant","content":"hello"}]), "input"),
        (
            json!([{"role":"user","content":"hello","name":"other"}]),
            "input",
        ),
        (
            json!([{"type":"message","role":"user","content":[{"type":"input_text","text":"hello"}]}]),
            "stream",
        ),
        (
            json!([{"role":"user","content":[{"type":"input_text","text":""}]}]),
            "input",
        ),
        (
            json!([{"role":"user","content":[{"type":"input_text","text":"hello","extra":null}]}]),
            "input",
        ),
    ] {
        let payload = json!({"conversation":"agt_fixture","input":input,"stream":false});
        let response = responses_v1_request(&router, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["field"], field);
        assert_eq!(body["code"], "responses_field_unsupported");
    }
}

#[tokio::test]
async fn responses_v1_rejects_stream_model_and_store_in_that_order() {
    let router = agent::router(false).await;
    for (stream, model, store, field, detail) in [
        (false, json!(4), false, "stream", "stream: true is required; non-streaming responses are unavailable in v1."),
        (true, json!(4), false, "model", "model, when supplied, must be a string; CMA uses the Agent's configured conversation model."),
        (true, json!("candidate"), false, "store", "store: false is unavailable because chat responses are durable conversation projections."),
    ] {
        let payload = json!({"conversation":"agt_fixture","input":"hello","stream":stream,"model":model,"store":store});
        let response = responses_v1_request(&router, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["code"], "responses_field_unsupported");
        assert_eq!(body["field"], field);
        assert_eq!(body["detail"], detail);
    }
}

#[tokio::test]
async fn responses_v2_checks_decoded_metadata_and_message_before_turn_order() {
    let router = agent::router(false).await;
    let valid_input = json!([{"role":"user","content":[
        {"type":"input_text","text":""}, {"type":"input_text","text":"hello"}
    ]}]);
    let mut valid_metadata: serde_json::Map<String, Value> =
        (0..15).map(|i| (i.to_string(), json!("v"))).collect();
    valid_metadata.insert("é".repeat(64), json!("é".repeat(512)));
    for (input, metadata, field, code) in [
        (
            valid_input.clone(),
            json!({"a": "é".repeat(513)}),
            "metadata",
            "invalid_metadata",
        ),
        (
            json!([{"role":"user","type":null,"content":"hello"}]),
            json!({}),
            "input",
            "invalid_response_input",
        ),
        (
            json!([{"role":"user","content":"hello"}, {"role":"user","content":"again"}]),
            json!({}),
            "input",
            "invalid_response_input",
        ),
        (
            json!([{"role":"user","content":[{"type":"input_text","text":"hello","extra":null}]}]),
            json!({}),
            "input",
            "invalid_response_input",
        ),
        (
            valid_input,
            Value::Object(valid_metadata),
            "after_turn_sequence",
            "invalid_after_turn_sequence",
        ),
    ] {
        let payload = json!({"conversation":"agt_fixture","input":input,"stream":true,
            "metadata":metadata,"after_turn_sequence":0});
        let response = responses_v2_request(&router, "/api/v2/responses", payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["param"], field);
        assert_eq!(body["error"]["code"], code);
    }
}

async fn responses_v2_request(router: &axum::Router, path: &str, payload: Value) -> Response {
    let mut request = agent::request(path, None);
    request
        .extensions_mut()
        .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
    *request.method_mut() = axum::http::Method::POST;
    *request.body_mut() = Body::from(serde_json::to_vec(&payload).unwrap());
    request
        .headers_mut()
        .insert("content-type", HeaderValue::from_static("application/json"));
    router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn responses_v2_previous_response_and_conversation_keep_typed_refusal_order() {
    let router = agent::router(false).await;
    let global = "/api/v2/responses";
    let agent = "/api/v2/agents/agt_fixture/responses";
    for (path, payload, code) in [
        (
            global,
            json!({"previous_response_id": false}),
            "previous_response_unsupported",
        ),
        (
            global,
            json!({"previous_response_id": false, "conversation": null}),
            "conversation_previous_response_conflict",
        ),
        (
            agent,
            json!({"previous_response_id": false}),
            "conversation_previous_response_conflict",
        ),
        (
            global,
            json!({"previous_response_id": null, "stream": true}),
            "conversation_required",
        ),
        (
            agent,
            json!({"stream": true, "conversation": null}),
            "invalid_conversation",
        ),
        (
            agent,
            json!({"stream": true, "conversation": {"id":"agt_other"}, "model": false}),
            "conversation_alias_mismatch",
        ),
        (
            agent,
            json!({"stream": true, "conversation": {"id":"agt_fixture"}, "model": false}),
            "invalid_model",
        ),
        (
            agent,
            json!({"stream": true, "model": false}),
            "invalid_model",
        ),
    ] {
        let response = responses_v2_request(&router, path, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
    }
}

#[tokio::test]
async fn responses_v2_predecessor_must_fit_a_positive_signed_turn_without_an_answer() {
    let router = agent::router(false).await;
    for predecessor in [
        Value::Null,
        json!(0),
        json!(-1),
        json!("1"),
        json!(1.5),
        json!(9_223_372_036_854_775_808u64),
    ] {
        let payload = json!({"conversation":"agt_fixture","input":"hello","stream":true,
            "after_turn_sequence": predecessor});
        let response = responses_v2_request(&router, "/api/v2/responses", payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_after_turn_sequence");
        assert_eq!(body["error"]["param"], "after_turn_sequence");
    }
    let payload = json!({"conversation":"agt_fixture","input":"hello","stream":true,
        "after_turn_sequence": 1, "answer_context": null});
    let response = responses_v2_request(&router, "/api/v2/responses", payload).await;
    assert_eq!(response.status(), 422);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "invalid_after_turn_sequence");
}

#[tokio::test]
async fn responses_v2_creation_shape_keeps_field_and_flag_refusals() {
    let router = agent::router(false).await;
    for (payload, field, code) in [
        (
            json!({"previous_response_ids": [], "stream": false}),
            "previous_response_ids",
            "responses_field_unsupported",
        ),
        (
            json!({"conversation":"agt_fixture"}),
            "stream",
            "stream_required",
        ),
        (
            json!({"conversation":"agt_fixture", "stream":null}),
            "stream",
            "stream_required",
        ),
        (
            json!({"conversation":"agt_fixture", "stream":true, "model":" ", "store":false}),
            "model",
            "invalid_model",
        ),
        (
            json!({"conversation":"agt_fixture", "stream":true, "store":null}),
            "store",
            "store_required",
        ),
        (
            json!({"conversation":"agt_fixture", "stream":true, "model":"candidate", "store":true}),
            "input",
            "invalid_response_input",
        ),
        (
            json!({"conversation":"agt_fixture", "stream":true}),
            "input",
            "invalid_response_input",
        ),
    ] {
        let response = responses_v2_request(&router, "/api/v2/responses", payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["param"], field);
        assert_eq!(body["error"]["code"], code);
    }
}

#[tokio::test]
async fn responses_replay_preserves_typed_refusal_order() {
    let mut duplicate = HeaderMap::new();
    duplicate.append("last-event-id", HeaderValue::from_static("wrong"));
    duplicate.append("last-event-id", HeaderValue::from_static("9"));
    let mut wrong = HeaderMap::new();
    wrong.insert("last-event-id", HeaderValue::from_static("wrong"));
    let mut future = HeaderMap::new();
    future.insert("last-event-id", HeaderValue::from_static("10"));
    for (query, headers, field, message) in [
        (
            "?other=9",
            &duplicate,
            "query",
            "Only starting_after is supported by this replay extension.",
        ),
        (
            "?starting_after=9",
            &duplicate,
            "Last-Event-ID",
            "Supply one Last-Event-ID cursor.",
        ),
        (
            "?starting_after=9",
            &wrong,
            "Last-Event-ID",
            "Last-Event-ID must be an unsigned event sequence number.",
        ),
        (
            "?starting_after=9",
            &future,
            "starting_after",
            "The query cursor and Last-Event-ID must agree.",
        ),
    ] {
        let uri: Uri = format!("{EVENTS}{query}").parse().unwrap();
        let error = *validate_response_read_query(&uri, headers).unwrap_err();
        assert_eq!(error.status(), 422);
        assert_eq!(error.headers()["content-type"], "application/json");
        let bytes = to_bytes(error.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body,
            json!({"error":{
                "type":"invalid_request_error",
                "code":"invalid_replay_cursor",
                "message":message,
                "param":field
            }})
        );
    }
    let uri = format!("{EVENTS}?starting_after=10").parse().unwrap();
    assert!(validate_response_read_query(&uri, &future).is_ok());
}

#[tokio::test]
async fn responses_replay_preserves_its_decimal_header_format() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "last-event-id",
        HeaderValue::from_static("+018446744073709551615"),
    );
    let uri = format!("{EVENTS}?starting_after=18446744073709551615")
        .parse()
        .unwrap();
    assert!(validate_response_read_query(&uri, &headers).is_ok());

    headers.insert(
        "last-event-id",
        HeaderValue::from_static("18446744073709551616"),
    );
    let error = *validate_response_read_query(&uri, &headers).unwrap_err();
    assert_eq!(error.status(), 422);
    let bytes = to_bytes(error.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body,
        json!({"error":{
            "type":"invalid_request_error",
            "code":"invalid_replay_cursor",
            "message":"Last-Event-ID must be an unsigned event sequence number.",
            "param":"Last-Event-ID"
        }})
    );
}

#[path = "../src/agui/launch_fixture.rs"]
mod launch;

use axum::{body::Body, http::Request, response::Response};
use cma_api_conversation::agui::{launch_companion_router, LaunchCompanionState};
use cma_api_rest::AuthenticatedSubject;
use layer2_core::{trigger_domain::LaunchEventKind, SubjectId};
use std::sync::Arc;
use tower::ServiceExt;

async fn launch_replay(store: &launch::TestLaunchStore, query: &str) -> Response {
    launch_replay_with_header(store, query, None).await
}

async fn launch_replay_with_header(
    store: &launch::TestLaunchStore,
    query: &str,
    last_event_id: Option<&str>,
) -> Response {
    launch_replay_with_id(store, "lch_one", query, last_event_id).await
}

async fn launch_replay_with_id(
    store: &launch::TestLaunchStore,
    id: &str,
    query: &str,
    last_event_id: Option<&str>,
) -> Response {
    let mut request = Request::get(format!(
        "/api/v1/agui/launches/{id}/events?follow=false{query}"
    ))
    .body(Body::empty())
    .unwrap();
    if let Some(last_event_id) = last_event_id {
        request
            .headers_mut()
            .insert("last-event-id", last_event_id.parse().unwrap());
    }
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(SubjectId::new("owner")));
    launch_companion_router(LaunchCompanionState::new(Arc::new(store.clone())))
        .oneshot(request)
        .await
        .unwrap()
}

#[tokio::test]
async fn invalid_launch_identifiers_are_refused_before_the_store_read() {
    let store = launch::TestLaunchStore::new([LaunchEventKind::Created]);
    for id in [
        "lch_".into(),
        "lch.a".into(),
        "lch_a.b".into(),
        format!("lch_{}", "a".repeat(125)),
    ] {
        let response = launch_replay_with_id(&store, &id, "", None).await;
        assert_eq!(response.status(), 404);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["code"], "launch_not_found");
    }
    assert_eq!(store.reads(), (0, vec![]));
    let accepted_shape = format!("lch_{}", "a".repeat(124));
    let response = launch_replay_with_id(&store, &accepted_shape, "", None).await;
    assert_eq!(response.status(), 404);
    assert_eq!(store.reads(), (1, vec![]));
}

#[tokio::test]
async fn agui_launch_replay_prefers_the_header_and_respects_the_page_limit() {
    let store =
        launch::TestLaunchStore::new([LaunchEventKind::Created, LaunchEventKind::Completed]);
    let response =
        launch_replay_with_header(&store, "&starting_after=0&limit=200", Some("1")).await;
    assert_eq!(response.status(), 200);
    assert_eq!(store.reads().1, vec![(1, 200)]);
    assert_eq!(
        to_bytes(response.into_body(), 4096).await.unwrap(),
        concat!(
            "id: 2\n",
            "data: {\"launch_id\":\"lch_one\",\"seq\":2,\"appended_at\":\"2026-09-05T00:00:00Z\",",
            "\"kind\":{\"type\":\"completed\"}}\n\n"
        )
    );
    for query in ["&limit=201", "&limit=0", "&starting_after=01"] {
        let response = launch_replay_with_header(&store, query, Some("1")).await;
        assert_eq!(response.status(), 400);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["code"], "invalid_launch_event_query");
    }
    assert_eq!(store.reads().1, vec![(1, 200)]);
}

#[tokio::test]
async fn agui_decimal_cursor_overflow_is_refused() {
    let store =
        launch::TestLaunchStore::new([LaunchEventKind::Created, LaunchEventKind::Completed]);
    for (query, code, head) in [
        (
            "&starting_after=18446744073709551615",
            "cursor_beyond_end",
            json!(2),
        ),
        (
            "&starting_after=18446744073709551616",
            "invalid_launch_event_query",
            Value::Null,
        ),
        (
            "&starting_after=01",
            "invalid_launch_event_query",
            Value::Null,
        ),
    ] {
        let response = launch_replay(&store, query).await;
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], code);
        assert_eq!(body["head"], head);
    }

    let response = launch_replay(&store, "&starting_after=1&limit=1").await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    assert_eq!(
        to_bytes(response.into_body(), 4096).await.unwrap(),
        concat!(
            "id: 2\n",
            "data: {\"launch_id\":\"lch_one\",\"seq\":2,\"appended_at\":\"2026-09-05T00:00:00Z\",",
            "\"kind\":{\"type\":\"completed\"}}\n\n"
        ),
    );
}

#[tokio::test]
async fn agui_launch_replay_refuses_unordered_rows() {
    let store =
        launch::TestLaunchStore::new([LaunchEventKind::Created, LaunchEventKind::Completed]);
    store.swap_rows(0, 1);
    let response = launch_replay(&store, "").await;
    assert_eq!(response.status(), 503);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body,
        json!({
            "type":"https://spec.chrono-ai.fun/cma/1.0/problems/launch-store-unavailable",
            "title":"launch store unavailable",
            "status":503,
            "detail":"The Launch store could not complete this operation.",
            "code":"launch_store_unavailable"
        }),
    );
}

#[tokio::test]
async fn agui_launch_replay_checks_percent_encoded_query_fields() {
    let store =
        launch::TestLaunchStore::new([LaunchEventKind::Created, LaunchEventKind::Completed]);
    for query in [
        "&starting_after=%",
        "&starting_after=%3",
        "&starting_after=%3g",
    ] {
        let response = launch_replay(&store, query).await;
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "invalid_launch_event_query");
    }
    let response = launch_replay(&store, "&%6cimit=1&starting_after=%31").await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        to_bytes(response.into_body(), 4096).await.unwrap(),
        concat!(
            "id: 2\n",
            "data: {\"launch_id\":\"lch_one\",\"seq\":2,\"appended_at\":\"2026-09-05T00:00:00Z\",",
            "\"kind\":{\"type\":\"completed\"}}\n\n"
        ),
    );
}

#[path = "support/agent.rs"]
mod agent;

const INCARNATION: &str = "0678c251766748f714363aa17a6e5c2255512201654e9928e3b056fd2be8610f";

async fn expect_problem(router: &axum::Router, request: Request<Body>, status: u16, code: &str) {
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["status"], status);
    assert_eq!(body["code"], code);
}

#[tokio::test]
async fn agent_event_errors_keep_the_public_status_code_and_detail() {
    let router = agent::router(false).await;
    for (path, status, code, detail) in [
        (
            "/api/v2/agents/agt_fixture/events/head?other=1",
            400,
            "invalid_agent_events_query",
            "Supply the documented Agent event query exactly once per field.",
        ),
        (
            "/api/v2/agents/agt_absent/events/head",
            404,
            "agent_not_found",
            "The Agent is unavailable to this caller.",
        ),
    ] {
        let response = router.clone().oneshot(agent::request(path, None)).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["content-type"], "application/problem+json");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["status"], status);
        assert_eq!(body["code"], code);
        assert_eq!(body["detail"], detail);
    }
}

#[tokio::test]
async fn agent_event_refuses_a_foreign_cursor_before_its_bound() {
    let router = agent::router(false).await;
    let cursor = format!("ag1.{}.18446744073709551615", "a".repeat(64));
    let path = format!("{}?follow=false", agent::EVENTS);
    expect_problem(
        &router,
        agent::request(&path, Some(&cursor)),
        409,
        "agent_incarnation_changed",
    )
    .await;
    let cursor = format!("ag1.{INCARNATION}.18446744073709551615");
    expect_problem(
        &router,
        agent::request(&path, Some(&cursor)),
        400,
        "agent_cursor_beyond_head",
    )
    .await;
}

#[tokio::test]
async fn agent_event_refuses_an_uppercase_incarnation() {
    let router = agent::router(false).await;
    let path = format!("{}?follow=false", agent::EVENTS);
    for cursor in [
        format!("ag1.{}.2", INCARNATION.to_ascii_uppercase()),
        format!("ags1.{INCARNATION}.2"),
        format!("ag1.{INCARNATION}.2.0"),
        format!("ag1.{INCARNATION}..2"),
        format!("ag1.{INCARNATION}."),
        format!("ag1.{INCARNATION}.{}", "7".repeat(60)),
    ] {
        expect_problem(
            &router,
            agent::request(&path, Some(&cursor)),
            400,
            "invalid_agent_cursor",
        )
        .await;
    }
    let cursor = format!("ag1.{INCARNATION}.2");
    let response = router
        .oneshot(agent::request(&path, Some(&cursor)))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
}

#[tokio::test]
async fn agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources() {
    let router = agent::router(false).await;
    let cursor = format!("ag1.{INCARNATION}.2");
    let path = format!("{}?after_cursor={cursor}&follow=false", agent::EVENTS);
    let conflicting = format!("ag1.{INCARNATION}.1");
    expect_problem(
        &router,
        agent::request(&path, Some(&conflicting)),
        400,
        "invalid_agent_cursor",
    )
    .await;
    let mut duplicate = agent::request(&path, Some(&cursor));
    duplicate
        .headers_mut()
        .append("last-event-id", HeaderValue::from_str(&cursor).unwrap());
    expect_problem(&router, duplicate, 400, "invalid_agent_events_query").await;

    let mut invalid_follow = agent::request(&format!("{}?follow=0", agent::EVENTS), None);
    invalid_follow
        .headers_mut()
        .insert("last-event-id", HeaderValue::from_bytes(&[0xff]).unwrap());
    expect_problem(&router, invalid_follow, 400, "invalid_agent_events_query").await;

    let response = router
        .oneshot(agent::request(&path, Some(&cursor)))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
}

#[tokio::test]
async fn agent_page_refuses_reversed_range_before_its_bound() {
    let router = agent::router(false).await;
    let path = format!(
        "{}/snapshot?page_cursor=ags1.{INCARNATION}.3.3",
        agent::EVENTS
    );
    expect_problem(
        &router,
        agent::request(&path, None),
        400,
        "invalid_agent_cursor",
    )
    .await;
    let path = format!(
        "{}/snapshot?page_cursor=ags1.{INCARNATION}.3.2",
        agent::EVENTS
    );
    expect_problem(
        &router,
        agent::request(&path, None),
        400,
        "agent_cursor_beyond_head",
    )
    .await;
    let path = format!(
        "{}/snapshot?page_cursor=ags1.{INCARNATION}.2.1",
        agent::EVENTS
    );
    let page = router.oneshot(agent::request(&path, None)).await.unwrap();
    assert_eq!(page.status(), 200);
    let bytes = to_bytes(page.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["through_cursor"], format!("ag1.{INCARNATION}.2"));
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["items"][0]["sequence"], 2);
    assert_eq!(body["next_page_cursor"], Value::Null);
}

#[tokio::test]
async fn agui_refuses_conflicting_replay_positions() {
    let router = agent::router(false).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false";
    for (query, header) in [
        ("&turn_id=3&last_seq_no=1&starting_after=4", Some("2")),
        ("&turn_id=3&last_seq_no=1&starting_after=3", Some("1")),
        ("&turn_id=2&last_seq_no=18446744073709551615", None),
    ] {
        expect_problem(
            &router,
            agent::request(&format!("{path}{query}"), header),
            400,
            "invalid_replay_query",
        )
        .await;
    }
}

#[tokio::test]
async fn agent_ui_requires_all_routes_and_a_recorder() {
    for (flag, responses, controls, recorder, enabled, fragments) in [
        (true, true, true, true, true, true),
        (false, true, true, true, false, true),
        (true, false, true, true, false, true),
        (true, true, false, true, false, true),
        (true, true, true, false, false, false),
    ] {
        let router = agent::ui_router(flag, responses, controls, recorder);
        let response = router
            .clone()
            .oneshot(agent::request("/api/v2/ui/transport", None))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["enabled"], enabled);
        assert_eq!(body["live_fragments"], fragments);
        let response = router
            .oneshot(agent::request("/api/v2/ui/task-experience", None))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["account_id"], "owner-a");
        assert_eq!(body["capabilities"], json!({
            "task_home_admission": true,
            "suggested_followup_admission": false,
            "desktop_enable": false,
            "browser_takeover": true,
            "replay_presentation": false
        }));
    }
}

#[tokio::test]
async fn agent_event_query_and_snapshot_limit_are_bounded() {
    let router = agent::router(false).await;
    let valid_query = format!("limit=200{}", "&".repeat(1_015));
    let accepted = router
        .clone()
        .oneshot(agent::request(
            &format!("{}/snapshot?{valid_query}", agent::EVENTS),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(accepted.status(), 200);
    let bytes = to_bytes(accepted.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["agent_id"], "agt_fixture");
    assert_eq!(body["through_cursor"], format!("ag1.{INCARNATION}.2"));
    assert_eq!(body["next_page_cursor"], Value::Null);
    for query in [
        format!("{valid_query}&"),
        "limit=201".into(),
        "limit=0".into(),
        "limit=0200".into(),
        "limit=".into(),
        "limit=1&%6cimit=2".into(),
        "page_cursor=x&page%5Fcursor=y".into(),
        "limit=1&limit=1".into(),
        "other=1".into(),
    ] {
        expect_problem(
            &router,
            agent::request(&format!("{}/snapshot?{query}", agent::EVENTS), None),
            400,
            "invalid_agent_events_query",
        )
        .await;
    }
}

#[tokio::test]
async fn response_replay_numbers_durable_frames_but_not_future_cursor_errors() {
    use futures_util::StreamExt;

    let router = agent::router(true).await;
    let response = router.clone().oneshot(agent::request(EVENTS, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut frames = response.into_body().into_data_stream();
    let first = frames.next().await.unwrap().unwrap();
    let frame = std::str::from_utf8(&first).unwrap();
    assert!(frame.lines().any(|line| line == "event: response.created"));
    assert!(frame.lines().any(|line| line == "id: 0"));
    drop(frames);

    let path = format!("{EVENTS}?starting_after=7");
    let response = router.oneshot(agent::request(&path, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let mut frames = response.into_body().into_data_stream();
    let first = frames.next().await.unwrap().unwrap();
    let frame = std::str::from_utf8(&first).unwrap();
    assert!(frame.lines().any(|line| line == "event: error"));
    assert!(!frame.lines().any(|line| line.starts_with("id:")));
    assert!(frame.contains("\"code\":\"invalid_replay_cursor\""));
    assert!(frame.contains("\"sequence_number\":8"));
    assert!(frames.next().await.is_none());
}

#[tokio::test]
async fn responses_paged_replay_refuses_a_cursor_without_a_successor() {
    let router = agent::router(true).await;
    let path = "/api/v2/responses/resp_fixture/events?starting_after=18446744073709551615";
    let response = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(response.status(), 422);
    assert_eq!(response.headers()["content-type"], "application/json");
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body,
        json!({"error":{
            "type":"invalid_request_error",
            "code":"invalid_replay_cursor",
            "message":"The replay cursor is out of range.",
            "param":"starting_after"
        }})
    );
}

#[tokio::test]
async fn responses_v2_rejects_shapes_and_later_invalid_values() {
    let router = agent::router(false).await;
    let valid = json!({"conversation":"agt_fixture","input":"hello","stream":true});
    for (field, value, code) in [
        (
            "conversation",
            json!({"id":"agt_fixture","extra":null}),
            "invalid_conversation",
        ),
        ("conversation", json!({"id":3}), "invalid_conversation"),
        (
            "conversation",
            json!("\u{00a0}\u{2003}"),
            "invalid_conversation",
        ),
        ("model", json!("\u{00a0}\u{2003}"), "invalid_model"),
        ("model", json!(null), "invalid_model"),
        ("store", json!("true"), "store_required"),
        ("stream", json!(1), "stream_required"),
        ("unknown", json!(0), "responses_field_unsupported"),
        (
            "metadata",
            json!({"a":"kept", "z":"é".repeat(513)}),
            "invalid_metadata",
        ),
        (
            "input",
            json!([{"role":"user","content":[{"type":"input_text","text":"first"},42]}]),
            "invalid_response_input",
        ),
        (
            "input",
            json!([{"role":"user","content":[{"type":"input_text","text":"first"},{"type":"input_text","text":42}]}]),
            "invalid_response_input",
        ),
        (
            "input",
            json!([{"role":"user","content":[{"type":"input_text","text":"first"},{"type":"text","text":"wrong"}]}]),
            "invalid_response_input",
        ),
    ] {
        let mut body = valid.clone();
        body[field] = value;
        let response = responses_v2_request(&router, "/api/v2/responses", body).await;
        assert_eq!(response.status(), 422);
        let result: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(result["error"]["code"], code);
        assert_eq!(result["error"]["param"], field);
    }
    for (patch, field, code) in [
        (
            json!({"unknown":0, "stream":null, "conversation":null, "model":null, "store":null}),
            "unknown",
            "responses_field_unsupported",
        ),
        (
            json!({"stream":null, "conversation":null, "model":null, "store":null}),
            "stream",
            "stream_required",
        ),
        (
            json!({"conversation":null, "model":null, "store":null}),
            "conversation",
            "invalid_conversation",
        ),
        (
            json!({"model":null, "store":null}),
            "model",
            "invalid_model",
        ),
    ] {
        let mut body = valid.clone();
        body.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let response = responses_v2_request(&router, "/api/v2/responses", body).await;
        assert_eq!(response.status(), 422);
        let result: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(result["error"]["code"], code);
        assert_eq!(result["error"]["param"], field);
    }

    let valid_shape = json!({
        "conversation": {"id": "agt_fixture"},
        "input": [{"type":"message","role":"user","content":[
            {"type":"input_text","text":"first"},
            {"type":"input_text","text":"second"}
        ]}],
        "metadata": {"a": "kept", ("\u{00e9}".repeat(64)): "\u{00e9}".repeat(512)},
        "model": "model",
        "stream": true,
        "store": true,
        "after_turn_sequence": 0
    });
    let response = responses_v2_request(&router, "/api/v2/responses", valid_shape).await;
    assert_eq!(response.status(), 422);
    let result: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(result["error"]["code"], "invalid_after_turn_sequence");
}

#[tokio::test]
async fn binding_conceals_matching_subject_with_a_different_capability_set() {
    use layer2_core::{
        resource_access::{CallerContext, CredentialSource},
        Authorization, Capability,
    };

    let (app, principal) = agent::binding_router().await;
    for (authority, status, code) in [
        (
            Authorization::new([Capability::ReadEventLog]),
            404,
            "conversation_not_found",
        ),
        (
            principal.caller().authorization,
            429,
            "conversation_not_ready",
        ),
    ] {
        let mut request = agent::request("/api/v2/responses", None);
        let context = request.extensions_mut().get_mut::<CallerContext>().unwrap();
        context.credential_source = CredentialSource::Binding;
        context.credential.issuer = "binding:local".into();
        context.credential.credential_id = principal.key_sha256().into();
        context.caller.authorization = authority.clone();
        request.extensions_mut().insert(authority);
        request
            .extensions_mut()
            .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
        *request.method_mut() = axum::http::Method::POST;
        *request.body_mut() =
            Body::from(r#"{"conversation":"conversation-external","stream":true,"input":"Hello"}"#);
        request
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/json"));
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        let result: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(result["error"]["code"], code);
        assert_eq!(result["error"]["param"], "conversation");
    }
}

#[tokio::test]
async fn before_returns_the_nearest_preceding_items_in_traversal_order() {
    use layer2_core::sandbox::AgentLogKind;

    let history = (0..3)
        .flat_map(|turn| {
            let turn_sequence = 3 + turn * 4;
            [
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    origin_key: None,
                    model: None,
                },
                AgentLogKind::OwnerMessage {
                    content: (turn * 2 + 1).to_string(),
                },
                AgentLogKind::AgentMessage {
                    content: (turn * 2 + 2).to_string(),
                },
                AgentLogKind::TurnCompleted { turn_sequence },
            ]
        })
        .collect();
    let router = agent::router_with_history(false, history).await;
    let read = async |query: &str| {
        let path = format!("/api/v2/conversations/agt_fixture/items?{query}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    for order in ["asc", "desc"] {
        let full = read(&format!("order={order}")).await;
        let items = full["data"].as_array().unwrap();
        let texts = items
            .iter()
            .map(|item| item["content"][0]["text"].as_str().unwrap())
            .collect::<Vec<_>>();
        let expected = if order == "asc" {
            ["1", "2", "3", "4", "5", "6"]
        } else {
            ["6", "5", "4", "3", "2", "1"]
        };
        assert_eq!(texts, expected);
        let query = |cursor: usize| {
            format!(
                "order={order}&before={}&limit=2",
                items[cursor]["id"].as_str().unwrap(),
            )
        };
        for (cursor, start, more) in [(5, 3, true), (2, 0, false), (1, 0, false)] {
            let page = read(&query(cursor)).await;
            assert_eq!(
                page["data"],
                json!(items[start..cursor]),
                "{order} before {cursor}"
            );
            assert_eq!(page["first_id"], items[start]["id"]);
            assert_eq!(page["last_id"], items[cursor - 1]["id"]);
            assert_eq!(page["has_more"], more);
        }
        let after = read(&format!(
            "order={order}&after={}&limit=2",
            items[1]["id"].as_str().unwrap(),
        ))
        .await;
        assert_eq!(after["data"], json!(items[2..4]));
        assert_eq!(after["has_more"], true);
        let initial = read(&format!("order={order}&limit=2")).await;
        assert_eq!(initial["data"], json!(items[..2]));
        assert_eq!(initial["has_more"], true);
        let empty = read(&query(0)).await;
        assert_eq!(
            empty,
            json!({"object":"list","first_id":null,"last_id":null,"has_more":false,"data":[]})
        );
    }
}

#[tokio::test]
async fn items_query_preserves_input_refusal_order_and_cursor_location() {
    let router = agent::router(false).await;
    for (query, field, code) in [
        ("cursor=b&limit=0", "cursor", "responses_field_unsupported"),
        (
            "limit=101&order=bad&after=a&before=b",
            "limit",
            "invalid_items_limit",
        ),
        ("limit=abc", "limit", "invalid_items_limit"),
        ("order=bad&after=a&before=b", "order", "invalid_items_order"),
        ("after=a&before=b", "before", "invalid_items_cursor"),
        ("before=missing", "before", "invalid_items_cursor"),
        ("after=missing", "after", "invalid_items_cursor"),
    ] {
        let path = format!("/api/v2/conversations/agt_fixture/items?{query}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{query}");
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["error"]["code"], code, "{query}");
        assert_eq!(result["error"]["param"], field, "{query}");
    }
}

struct LiveFixture(std::sync::Mutex<Option<layer2_core::sandbox::AgentLiveSubscription>>);

impl layer2_core::sandbox::AgentLiveSource for LiveFixture {
    fn subscribe(
        &self,
        id: &layer2_core::AgentId,
    ) -> Option<layer2_core::sandbox::AgentLiveSubscription> {
        assert_eq!(id.as_str(), "agt_fixture");
        self.0.lock().unwrap().take()
    }
}

#[tokio::test]
async fn agent_stream_releases_only_current_fragments() {
    use futures_util::StreamExt;
    use layer2_core::{
        agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION},
        sandbox::{AgentLiveFragment, AgentLiveFragmentKind, AgentLiveSubscription},
        AgentId,
    };

    let (publisher, subscriber) = AgentLiveSubscription::channel();
    let source = Arc::new(LiveFixture(std::sync::Mutex::new(Some(subscriber))));
    let router = agent::live_router(source).await;
    let authority = Authority::new(
        OwnershipToken {
            agent_id: AgentId("agt_fixture".into()),
            instance_id: "fixture".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    let fragment = |agent: &str, generation, turn, after, text: &str| AgentLiveFragment {
        agent_id: AgentId(agent.into()),
        runtime_generation: generation,
        turn_sequence: turn,
        after_seq: after,
        message_id: "visible".into(),
        kind: AgentLiveFragmentKind::Message,
        delta: text.into(),
    };
    for frame in [
        fragment("agt_other", 1, 3, 5, "foreign"),
        fragment("agt_fixture", 1, 4, 5, "wrong turn"),
        fragment("agt_fixture", 1, 3, 4, "already committed"),
        fragment("agt_fixture", 2, 3, 5, "wrong generation"),
        fragment("agt_fixture", 1, 3, 5, "current"),
        fragment("agt_fixture", 1, 3, 6, "future"),
    ] {
        publisher.publish(frame, authority.clone());
    }
    let path = format!("{}?follow=true", agent::EVENTS);
    let cursor = format!("ag1.{INCARNATION}.5");
    let response = router
        .oneshot(agent::request(&path, Some(&cursor)))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut body = response.into_body().into_data_stream();
    let mut frames = Vec::new();
    for _ in 0..3 {
        let bytes = tokio::time::timeout(std::time::Duration::from_secs(2), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        frames.push(String::from_utf8(bytes.to_vec()).unwrap());
    }
    assert!(frames[0].contains("reconnected"));
    assert!(frames[1].contains("lagged"));
    assert!(frames[2].contains("current"));
    for hidden in [
        "foreign",
        "wrong turn",
        "already committed",
        "wrong generation",
        "future",
    ] {
        assert!(!frames.iter().any(|frame| frame.contains(hidden)));
    }
}

#[tokio::test]
async fn agent_stream_catchup_precedes_live_queue() {
    let router = agent::router(false).await;
    let path = format!("{}?follow=false", agent::EVENTS);
    let cursor = format!("ag1.{INCARNATION}.1");
    let response = router
        .clone()
        .oneshot(agent::request(&path, Some(&cursor)))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 16_384).await.unwrap();
    let body = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(body.matches("event: cma.agent.event").count(), 1);
    assert!(body.contains(&format!("id: ag1.{INCARNATION}.2")));
    assert!(!body.contains("cma.agent.live_gap"));
    let end = format!("ag1.{INCARNATION}.2");
    let response = router
        .oneshot(agent::request(&path, Some(&end)))
        .await
        .unwrap();
    assert!(to_bytes(response.into_body(), 4096)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn agent_stream_rejects_stale_attachment_and_expiry() {
    use futures_util::StreamExt;
    use layer2_core::{
        agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION},
        sandbox::{AgentLiveFragment, AgentLiveFragmentKind, AgentLiveSubscription},
        AgentId,
    };
    let (publisher, subscriber) = AgentLiveSubscription::channel();
    let source = Arc::new(LiveFixture(std::sync::Mutex::new(Some(subscriber))));
    let router = agent::live_router(source).await;
    let authority = Authority::new(
        OwnershipToken {
            agent_id: AgentId("agt_fixture".into()),
            instance_id: "fixture".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        },
        tokio::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    publisher.publish(
        AgentLiveFragment {
            agent_id: AgentId("agt_fixture".into()),
            runtime_generation: 1,
            turn_sequence: 3,
            after_seq: 5,
            message_id: "revoked".into(),
            kind: AgentLiveFragmentKind::Message,
            delta: "revoked text".into(),
        },
        authority.clone(),
    );
    let cursor = format!("ag1.{INCARNATION}.5");
    let response = router
        .oneshot(agent::request(
            &format!("{}?follow=true", agent::EVENTS),
            Some(&cursor),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let mut stream = response.into_body().into_data_stream();
    let initial = stream.next().await.unwrap().unwrap();
    assert!(std::str::from_utf8(&initial)
        .unwrap()
        .contains("reconnected"));
    authority.revoke();
    let next = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let next = std::str::from_utf8(&next).unwrap();
    assert!(next.contains("lagged"));
    assert!(!next.contains("revoked text"));
}

#[tokio::test]
async fn agui_replay_never_enters_another_turn() {
    use layer2_core::sandbox::AgentLogKind;
    let history = [3, 7]
        .into_iter()
        .flat_map(|turn_sequence| {
            [
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    origin_key: None,
                    model: None,
                },
                AgentLogKind::OwnerMessage {
                    content: "request".into(),
                },
                AgentLogKind::AgentMessage {
                    content: format!("answer {turn_sequence}"),
                },
                AgentLogKind::TurnCompleted { turn_sequence },
            ]
        })
        .collect();
    let router = agent::router_with_history(false, history).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=3";
    let response = router
        .clone()
        .oneshot(agent::request(path, Some("4")))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    assert!(wire.contains("answer 3"), "{wire}");
    assert!(!wire.contains("answer 7"), "{wire}");
    assert!(!wire.contains("request"), "{wire}");
    assert_eq!(
        wire.lines()
            .filter(|line| line.starts_with("id: "))
            .collect::<Vec<_>>(),
        ["id: 5", "id: 6"]
    );
    assert_eq!(wire.matches("RUN_FINISHED").count(), 1);

    let mut repeated = agent::request(path, Some("4"));
    repeated
        .headers_mut()
        .append("last-event-id", "4".parse().unwrap());
    expect_problem(&router, repeated, 400, "invalid_replay_query").await;
    expect_problem(
        &router,
        agent::request(path, Some("04")),
        400,
        "invalid_replay_query",
    )
    .await;
    expect_problem(
        &router,
        agent::request(path, Some("11")),
        400,
        "cursor_beyond_end",
    )
    .await;
    let absent = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=11";
    expect_problem(&router, agent::request(absent, None), 404, "turn_not_found").await;
}

#[tokio::test]
async fn agui_replay_keeps_unicode_text_before_the_next_turn() {
    use layer2_core::sandbox::AgentLogKind;
    let content = format!("{}😀abc", "x".repeat(8191));
    let history = vec![
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "request".into(),
        },
        AgentLogKind::AgentMessage {
            content: content.clone(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::TurnStarted {
            turn_sequence: 7,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "next".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 7 },
    ];
    let router = agent::router_with_history(false, history).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=3";
    let response = router
        .oneshot(agent::request(path, Some("4")))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    let frames = wire
        .split("\n\n")
        .filter_map(|frame| {
            let data = frame.lines().find_map(|line| line.strip_prefix("data: "))?;
            let event: Value = serde_json::from_str(data).unwrap();
            let cursor = frame.lines().find_map(|line| line.strip_prefix("id: "));
            Some((event, cursor))
        })
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 5);
    assert_eq!(frames[0].0["type"], "TEXT_MESSAGE_START");
    assert_eq!(frames[0].0["role"], "assistant");
    assert_eq!(frames[1].0["delta"], "x".repeat(8191));
    assert_eq!(frames[2].0["delta"], "😀abc");
    assert_eq!(frames[3].0["type"], "TEXT_MESSAGE_END");
    assert_eq!(frames[4].0["type"], "RUN_FINISHED");
    assert_eq!(
        frames.iter().map(|(_, cursor)| *cursor).collect::<Vec<_>>(),
        [None, None, None, Some("5"), Some("6")]
    );
    assert!(frames.iter().all(|(event, _)| event["runId"] == "3"));
}

#[tokio::test]
async fn agui_discovery_is_confined_to_the_current_error_suffix() {
    use layer2_core::sandbox::{store::AGENT_LOG_CAPACITY_FAILURE, AgentLogKind, TypedFailure};
    let notice = "This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export.";
    let history = vec![
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "first".into(),
        },
        AgentLogKind::TurnFailed {
            turn_sequence: 3,
            failure: TypedFailure {
                class: AGENT_LOG_CAPACITY_FAILURE.into(),
                detail: notice.into(),
            },
        },
    ];
    let router = agent::router_with_history(false, history).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=3";
    let response = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    let mut found = 0;
    for frame in wire.split("\n\n") {
        let Some(data) = frame.lines().find_map(|line| line.strip_prefix("data: ")) else {
            continue;
        };
        let event: Value = serde_json::from_str(data).unwrap();
        if event["type"] == "RUN_ERROR" {
            assert_eq!(event["cma:retainedOutput"]["available"], true);
            assert!(frame.lines().any(|line| line == "id: 5"));
            found += 1;
        } else {
            assert!(event.get("cma:retainedOutput").is_none());
        }
    }
    assert_eq!(found, 1, "{wire}");
}

#[tokio::test]
async fn agui_replay_checks_the_selected_run_boundary() {
    use layer2_core::sandbox::AgentLogKind;
    let entries = [3, 7]
        .into_iter()
        .flat_map(|turn_sequence| {
            [
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    origin_key: None,
                    model: None,
                },
                AgentLogKind::OwnerMessage {
                    content: "request".into(),
                },
                AgentLogKind::AgentMessage {
                    content: format!("answer {turn_sequence}"),
                },
                AgentLogKind::TurnCompleted { turn_sequence },
            ]
        })
        .collect();
    let router = agent::router_with_history(false, entries).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=3";
    let terminal = router
        .clone()
        .oneshot(agent::request(path, Some("6")))
        .await
        .unwrap();
    assert_eq!(terminal.status(), 200);
    let bytes = to_bytes(terminal.into_body(), 4096).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    assert!(wire.contains("CMA_REPLAY_BOUNDARY"));
    assert!(wire.contains("\"boundaryCursor\":6"));
    assert!(wire.contains("\"reason\":\"terminal\""));
    assert!(!wire.contains("answer"));
    assert!(!wire.contains("id: "));
    let past = router
        .clone()
        .oneshot(agent::request(path, Some("7")))
        .await
        .unwrap();
    assert_eq!(past.status(), 400);
    let missing = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=4";
    expect_problem(
        &router,
        agent::request(missing, None),
        404,
        "turn_not_found",
    )
    .await;
}

#[tokio::test]
async fn agui_replay_refresh_checks_the_original_head() {
    use layer2_core::sandbox::AgentLogKind;
    let mut entries = vec![
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "input".into(),
        },
    ];
    entries.extend((5..205).map(|sequence| AgentLogKind::AgentMessage {
        content: format!("reply {sequence}"),
    }));
    entries.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
    let router = agent::router_with_history(false, entries).await;
    let path = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&turn_id=3";
    let response = router
        .clone()
        .oneshot(agent::request(path, Some("4")))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    let ids = wire
        .lines()
        .filter_map(|line| line.strip_prefix("id: "))
        .map(|id| id.parse::<u64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, (5..=205).collect::<Vec<_>>());
    assert_eq!(wire.matches("RUN_FINISHED").count(), 1);
    expect_problem(
        &router,
        agent::request(path, Some("206")),
        400,
        "cursor_beyond_end",
    )
    .await;
    let legacy = "/api/v1/agui/events?thread_id=agt_fixture&follow=false&starting_after=204";
    let response = router.oneshot(agent::request(legacy, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let wire = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(wire.matches("RUN_FINISHED").count(), 1);
    assert!(!wire.contains("reply 204"));
    assert!(wire.contains("id: 205"));
}

#[tokio::test]
async fn agui_launch_replay_checks_standing_before_delivery() {
    use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Standing(AtomicBool);

    #[async_trait::async_trait]
    impl AccountStanding for Standing {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            assert_eq!(subject, &SubjectId::new("owner"));
            Ok(self.0.load(Ordering::SeqCst))
        }
    }

    let store =
        launch::TestLaunchStore::new([LaunchEventKind::Created, LaunchEventKind::Completed]);
    let standing = Arc::new(Standing(AtomicBool::new(false)));
    let router = launch_companion_router(
        LaunchCompanionState::new(Arc::new(store.clone())).with_account_standing(standing.clone()),
    );
    let request = || {
        Request::get("/api/v1/agui/launches/lch_one/events?follow=false")
            .extension(AuthenticatedSubject(SubjectId::new("owner")))
            .body(Body::empty())
            .unwrap()
    };

    let mut duplicate = request();
    duplicate
        .headers_mut()
        .append("last-event-id", "1".parse().unwrap());
    duplicate
        .headers_mut()
        .append("last-event-id", "2".parse().unwrap());
    expect_problem(&router, duplicate, 400, "invalid_launch_event_query").await;
    assert!(store.reads().1.is_empty());
    let mut beyond = request();
    beyond
        .headers_mut()
        .insert("last-event-id", "3".parse().unwrap());
    expect_problem(&router, beyond, 400, "cursor_beyond_end").await;
    assert!(store.reads().1.is_empty());

    let response = router.clone().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), 200);
    standing.0.store(true, Ordering::SeqCst);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert!(bytes.is_empty());
    let reads = store.reads().1;
    expect_problem(&router, request(), 403, "account_deletion_in_progress").await;
    assert_eq!(store.reads().1, reads);
}

#[tokio::test]
async fn agui_sandbox_reports_the_current_lineage() {
    let router = agent::router(false).await;
    let path = "/api/v1/agui/agents/agt_fixture/sandbox";
    let response = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["threadId"], "agt_fixture");
    assert_eq!(body["sandbox"]["id"], "sbx_route");
    assert_eq!(body["sandbox"]["paused"], false);
    assert_eq!(body["workspace"]["id"], "wks_route");
    assert_eq!(body["worktree"]["id"], "wkt_agt_fixture");
}

#[tokio::test]
async fn agent_v2_approval_uses_only_a_configured_review_origin() {
    const PREF: &str = "cma-external-approval-v1";
    for buffered in [false, true] {
        for (origin, accepted) in [
            ("https://identity.example.test/", true),
            ("http://identity.example.test", false),
            ("https://actor@identity.example.test", false),
            ("https://identity.example.test/path", false),
            ("https://identity.example.test/?secret=1", false),
            ("https://identity.example.test/#fragment", false),
            ("https:\\identity.example.test", false),
            ("\u{2007}https://identity.example.test", false),
        ] {
            let router = agent::review_router(origin, buffered).await;
            for suffix in ["/head", "/snapshot"] {
                let path = format!("{}{suffix}", agent::EVENTS);
                let mut request = agent::request(&path, None);
                request
                    .headers_mut()
                    .insert("prefer", PREF.parse().unwrap());
                let response = router.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status(), 200, "{origin} {suffix}");
                assert_eq!(response.headers()["preference-applied"], PREF);
                assert_eq!(response.headers()["cache-control"], "private, no-store");
                let advertised = response
                    .headers()
                    .get("cma-approval-review-origin")
                    .and_then(|value| value.to_str().ok());
                assert_eq!(
                    advertised,
                    accepted.then_some("https://identity.example.test")
                );
                let action = if accepted { "review" } else { "none" };
                assert_eq!(response.headers()["cma-external-approval-action"], action);
                let ordinary = router
                    .clone()
                    .oneshot(agent::request(&path, None))
                    .await
                    .unwrap();
                assert!(!ordinary
                    .headers()
                    .contains_key("cma-approval-review-origin"));
                assert!(!ordinary
                    .headers()
                    .contains_key("cma-external-approval-action"));
            }
        }
    }
}

#[tokio::test]
async fn agent_v2_approval_keeps_the_frozen_page_cursor() {
    use layer2_core::sandbox::AgentLogKind;
    let router = agent::router_with_history(
        false,
        vec![
            AgentLogKind::TurnStarted {
                turn_sequence: 3,
                model: None,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "read only".into(),
            },
            AgentLogKind::AgentMessage {
                content: "done".into(),
            },
        ],
    )
    .await;
    let path = format!("{}/snapshot?limit=1", agent::EVENTS);
    let mut request = agent::request(&path, None);
    request
        .headers_mut()
        .insert("prefer", "cma-external-approval-v1".parse().unwrap());
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cma-external-approval-action"], "none");
    let page: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    let next = page["next_page_cursor"].as_str().unwrap();
    let following = format!("{path}&page_cursor={next}");
    let response = router
        .oneshot(agent::request(&following, None))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let second: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        second["items"][0]["sequence"],
        page["items"][0]["sequence"].as_u64().unwrap() + 1
    );
    assert_eq!(second["through_cursor"], page["through_cursor"]);
    assert!(second["items"][0].get("retained_output").is_none());
}

async fn submit_binding_request(
    router: &axum::Router,
    principal: &layer2_core::sandbox::binding::BindingPrincipal,
    payload: Value,
) -> Response {
    use layer2_core::resource_access::{CallerContext, CredentialSource};

    let mut request = agent::request("/api/v2/responses", None);
    let context = request.extensions_mut().get_mut::<CallerContext>().unwrap();
    context.credential_source = CredentialSource::Binding;
    context.credential.issuer = "binding:local".into();
    context.credential.credential_id = principal.key_sha256().into();
    context.caller = principal.caller();
    request
        .extensions_mut()
        .insert(principal.caller().authorization);
    request
        .extensions_mut()
        .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
    *request.method_mut() = axum::http::Method::POST;
    *request.body_mut() = Body::from(payload.to_string());
    request
        .headers_mut()
        .insert("content-type", HeaderValue::from_static("application/json"));
    request.headers_mut().insert(
        "idempotency-key",
        HeaderValue::from_static("binding-observation"),
    );
    router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn binding_refuses_stale_generation_before_provider_resolution() {
    let (router, principal) = agent::binding_router().await;
    let response = submit_binding_request(
        &router,
        &principal,
        json!({
            "conversation":"conversation-external", "stream":true, "input":"Hello",
            "binding_generation":principal.generation()+1,
            "event_context":{"schema_version":2}
        }),
    )
    .await;
    assert_eq!(response.status(), 409);
    assert!(!response.headers().contains_key("x-cma-response-id"));
    assert!(!response.headers().contains_key("retry-after"));
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "binding_generation_changed");
    assert_eq!(body["error"]["param"], "binding_generation");
}

#[tokio::test]
async fn binding_checks_both_event_schema_versions_before_resolution() {
    let (router, principal) = agent::binding_router().await;
    for (envelope, activity, id) in [
        (2, json!(1), json!("event-1")),
        (1, json!(2), json!("event-1")),
        (1, json!(1.0), json!("event-1")),
        (1, json!(1), Value::Null),
    ] {
        let response = submit_binding_request(&router, &principal, json!({
            "conversation":"conversation-external", "stream":true, "input":"Hello",
            "event_context":{
                "schema_version":envelope, "channel_id":"channel", "conversation_id":"conversation-external",
                "activity":{"schema_version":activity, "event_id":id}, "event_ref":"reference"
            }
        })).await;
        assert_eq!(response.status(), 422);
        assert!(!response.headers().contains_key("x-cma-response-id"));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_event_context");
        assert_eq!(body["error"]["param"], "event_context");
    }
}

#[tokio::test]
async fn control_routes_keep_credential_and_query_precedence() {
    let app = agent::router(false).await;
    let base = "/api/v2/agents/agt_fixture/responses/resp_fixture";
    for path in [
        "controls",
        "queued-cancellation",
        "queued-input",
        "send-now",
    ] {
        let url = format!("{base}/{path}?unexpected=1");
        let request = Request::post(&url).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 401, "{path}");
        let mut request = agent::request(&url, None);
        *request.method_mut() = axum::http::Method::POST;
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 401, "{path}");
        let mut request = agent::request(&url, None);
        *request.method_mut() = axum::http::Method::POST;
        request
            .extensions_mut()
            .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 422, "{path}");
    }
    let path = format!("{base}/controls");
    for (payload, first, second, status, code, param) in [
        ("{", "key", None, 400, "invalid_json", "body"),
        ("{}", "key", None, 422, "invalid_control_request", "body"),
        (
            r#"{"turn_sequence":0,"expected_agent_revision":0,"command":{"type":"cancel"}}"#,
            "key",
            Some("key"),
            422,
            "invalid_idempotency_key",
            "Idempotency-Key",
        ),
        (
            r#"{"turn_sequence":0,"expected_agent_revision":0,"command":{"type":"cancel"}}"#,
            "key",
            None,
            422,
            "invalid_control_observation",
            "turn_sequence",
        ),
        (
            r#"{"turn_sequence":1,"expected_agent_revision":0,"command":{"type":"cancel"}}"#,
            "key",
            None,
            422,
            "invalid_control_observation",
            "expected_agent_revision",
        ),
    ] {
        let mut request = agent::request(&path, None);
        *request.method_mut() = axum::http::Method::POST;
        request
            .extensions_mut()
            .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
        request
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/json"));
        request
            .headers_mut()
            .insert("idempotency-key", HeaderValue::from_static(first));
        if let Some(second) = second {
            request
                .headers_mut()
                .append("idempotency-key", HeaderValue::from_static(second));
        }
        *request.body_mut() = Body::from(payload);
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert!(!response.headers().contains_key("x-cma-response-id"));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["param"], param);
    }
}

#[tokio::test]
async fn queued_inputs_enforce_their_exclusive_order() {
    let app = agent::router(false).await;
    let path = "/api/v2/agents/agt_fixture/queued-inputs";
    for query in ["limit=0", "limit=5", "after=0", "after=9223372036854775808"] {
        let response = app
            .clone()
            .oneshot(agent::request(&format!("{path}?{query}"), None))
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{query}");
    }
    let response = app
        .oneshot(agent::request(&format!("{path}?limit=4"), None))
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["data"], json!([]));
    assert_eq!(body["next_after"], Value::Null);
}

#[tokio::test]
async fn control_receipt_preserves_private_refusal_order() {
    let app = agent::router(false).await;
    let path = "/api/v2/agents/agt_fixture/responses/resp_fixture/controls/lookup";
    let response = app
        .clone()
        .oneshot(Request::post(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["cache-control"], "private, no-store");

    let input = "/api/v2/agents/agt_fixture/responses/receipt";
    let mut request = agent::request(input, None);
    *request.method_mut() = axum::http::Method::POST;
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(response.headers()["cache-control"], "private, no-store");

    for (duplicate, expected) in [
        (true, "invalid_idempotency_key"),
        (false, "responses_field_unsupported"),
    ] {
        let mut request = agent::request(input, None);
        *request.method_mut() = axum::http::Method::POST;
        request
            .extensions_mut()
            .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
        request
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/json"));
        request
            .headers_mut()
            .insert("idempotency-key", HeaderValue::from_static("original"));
        if duplicate {
            request
                .headers_mut()
                .append("idempotency-key", HeaderValue::from_static("second"));
        }
        *request.body_mut() = Body::from(r#"{"input":"Hello","stream":true,"event_context":null}"#);
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 422);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(!response.headers().contains_key("x-cma-response-id"));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], expected);
    }
}

#[tokio::test]
async fn command_review_requires_a_positive_decimal_position() {
    let app = agent::router(false).await;
    let path = "/api/v2/agents/agt_fixture/command-reviews";
    for query in [
        "after=0",
        "after=01",
        "after=-1",
        "after=%2B1",
        "after=9223372036854775808",
        "limit=0",
        "limit=5",
    ] {
        let response = app
            .clone()
            .oneshot(agent::request(&format!("{path}?{query}"), None))
            .await
            .unwrap();
        assert_eq!(response.status(), 422, "{query}");
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_command_review_page");
    }
    let path = "/api/v2/agents/agt_fixture/responses/resp_fixture/interrupt";
    for text in ["  ".to_string(), "é".repeat(131073)] {
        let mut request = agent::request(path, None);
        *request.method_mut() = axum::http::Method::POST;
        request
            .extensions_mut()
            .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
        request
            .headers_mut()
            .insert("content-type", HeaderValue::from_static("application/json"));
        *request.body_mut() = Body::from(
            json!({"turn_sequence":1,"expected_agent_revision":1,"text":text}).to_string(),
        );
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_interrupt_request");
        assert_eq!(body["error"]["param"], "text");
    }
}

#[tokio::test]
async fn submission_rejects_invalid_fields_in_order() {
    let router = agent::router(false).await;
    for path in ["/api/v2/responses", "/api/v2/agents/agt_fixture/responses"] {
        for (credential, payload, key, duplicate, status, code, field) in [
            (
                false,
                "{",
                "first",
                true,
                401,
                "authentication_required",
                None,
            ),
            (true, "{", "first", true, 400, "invalid_json", Some("body")),
            (
                true,
                r#"{"event_context":null,"binding_generation":0}"#,
                "first",
                true,
                422,
                "invalid_idempotency_key",
                Some("Idempotency-Key"),
            ),
            (
                true,
                r#"{"event_context":null,"binding_generation":0}"#,
                "first",
                false,
                403,
                "binding_key_required",
                Some("event_context"),
            ),
            (
                true,
                r#"{"binding_generation":1}"#,
                "first",
                false,
                422,
                "invalid_binding_generation",
                Some("binding_generation"),
            ),
        ] {
            let mut request = agent::request(path, None);
            *request.method_mut() = axum::http::Method::POST;
            *request.body_mut() = Body::from(payload);
            if credential {
                request
                    .extensions_mut()
                    .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
            }
            request
                .headers_mut()
                .insert("content-type", HeaderValue::from_static("application/json"));
            request
                .headers_mut()
                .insert("idempotency-key", HeaderValue::from_static(key));
            request
                .headers_mut()
                .insert("prefer", HeaderValue::from_static("return=minimal"));
            if duplicate {
                request
                    .headers_mut()
                    .append("idempotency-key", HeaderValue::from_static("second"));
            }
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            assert!(!response.headers().contains_key("x-cma-command-id"));
            assert!(!response.headers().contains_key("retry-after"));
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(body["error"]["type"], "invalid_request_error");
            assert_eq!(body["error"]["code"], code);
            assert_eq!(body["error"]["param"], json!(field));
            if duplicate && status == 422 {
                assert_eq!(body["error"]["message"], "Supply one idempotency key.");
            }
        }
    }
}

#[tokio::test]
async fn response_read_preserves_missing_and_unauthenticated_refusals() {
    use cma_api_conversation::responses::v2::response_read_authorization_error;
    use layer2_core::sandbox::AgentReadError;

    let router = agent::router(false).await;
    let denied = router
        .oneshot(Request::get(EVENTS).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    let body: Value =
        serde_json::from_slice(&to_bytes(denied.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "authentication_required");

    for (failure, status, code, retry) in [
        (AgentReadError::NotFound, 404, "response_not_found", false),
        (AgentReadError::CommandOutputMismatch, 409, "response_review_required", false),
        (AgentReadError::CaptureAdvanced, 503, "response_unavailable", true),
        (AgentReadError::Corrupt("private input".into()), 503, "response_unavailable", true),
    ] {
        let response = response_read_authorization_error(failure);
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert_eq!(response.headers().get("retry-after").map(|value| value.to_str().unwrap()), retry.then_some("1"));
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["param"], Value::Null);
        assert_eq!(body["error"]["type"], if retry { "server_error" } else { "invalid_request_error" });
        assert!(!body.to_string().contains("private input"));
    }
}

#[tokio::test]
async fn response_output_refuses_an_unrelated_cursor() {
    let router = agent::router(true).await;
    for cursor in [
        "other:0",
        "legacy:",
        "indexed:18446744073709551616",
        "legacy:0:1",
        "indexed:0",
        "legacy:1",
    ] {
        let path = format!("/api/v2/responses/resp_fixture/output?after={cursor}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_output_cursor");
        assert_eq!(body["error"]["param"], "after");
    }
    let path = "/api/v2/responses/resp_fixture/output?after=legacy:%2B000";
    let response = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["object"], "cma.response.output_page");
    assert_eq!(body["response_id"], "resp_fixture");
    assert_eq!(body["data"], json!([]));
    assert_eq!(body["has_more"], false);
    assert_eq!(body["next_after"], Value::Null);
}

#[tokio::test]
async fn retained_output_rejects_bad_identifiers_and_unbound_cursors() {
    let router = agent::router(true).await;
    let digest = "Aa".repeat(32);
    for cursor in [
        format!("retained_{digest}"),
        format!("retained_{digest}0:0"),
        format!("retained_{}g:0", &digest[..63]),
        format!("retained_{digest}:18446744073709551616"),
        format!("retained_{digest}:%2B000"),
    ] {
        let path = format!("/api/v2/responses/resp_fixture/retained-output?cursor={cursor}");
        let response = router.clone().oneshot(agent::request(&path, None)).await.unwrap();
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "invalid_retained_output_cursor");
        assert_eq!(body["error"]["param"], "cursor");
    }
}

#[tokio::test]
async fn response_query_dispatch_uses_the_complete_suffix() {
    let headers = HeaderMap::new();
    let base = "/api/v2/responses/resp_fixture";
    for (suffix, query) in [("", ""), ("/events", "starting_after=0"), ("/output", "after=legacy:0")] {
        let uri = format!("{base}{suffix}?{query}").parse().unwrap();
        assert!(validate_response_read_query(&uri, &headers).is_ok());
    }
    for suffix in ["", "/events/extra", "/output/", "/EVENTS"] {
        let uri = format!("{base}{suffix}?starting_after=0").parse().unwrap();
        let response = *validate_response_read_query(&uri, &headers).unwrap_err();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], "responses_field_unsupported");
        assert_eq!(body["error"]["param"], "query");
    }
}

#[tokio::test]
async fn response_admission_distinguishes_funding_and_conflict() {
    use cma_api_conversation::responses::v2::response_read_status_error;
    use layer2_core::sandbox::{
        agent_io::{CommandAdmissionError, CommandAuthorizationError, CommandLedgerError},
        model_credit::FundingError,
        AgentOperationError,
    };

    for (failure, status, code, retry) in [
        (
            CommandAdmissionError::Input(AgentOperationError::ModelFunding(FundingError::Unavailable)),
            503,
            "model_funding_unavailable",
            false,
        ),
        (
            CommandAdmissionError::Input(AgentOperationError::ModelFunding(FundingError::Forbidden)),
            403,
            "response_forbidden",
            false,
        ),
        (
            CommandAdmissionError::Ledger(CommandLedgerError::StaleClaim),
            409,
            "agent_command_admission_conflict",
            false,
        ),
        (
            CommandAdmissionError::Ledger(CommandLedgerError::NotAdmissible),
            409,
            "agent_command_not_admissible",
            false,
        ),
        (
            CommandAdmissionError::Authority(CommandAuthorizationError::Revoked),
            403,
            "command_authority_required",
            false,
        ),
        (
            CommandAdmissionError::Authority(CommandAuthorizationError::Unavailable),
            503,
            "response_unavailable",
            true,
        ),
    ] {
        let response = response_read_status_error(failure);
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert_eq!(response.headers().contains_key("retry-after"), retry);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["param"], Value::Null);
    }
}

#[tokio::test]
async fn queued_response_refusals_distinguish_conflict_and_missing() {
    let path = "/api/v2/agents/agt_fixture/responses/resp_fixture/queued-cancellation";
    let missing = agent::router(false).await.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(missing.status(), 404);
    let body: Value =
        serde_json::from_slice(&to_bytes(missing.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "response_not_found");

    let router = agent::router(true).await;
    let observed = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(observed.status(), 200);
    let body: Value =
        serde_json::from_slice(&to_bytes(observed.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["object"], "cma.response.queued_cancellation.observation");
    assert_eq!(body["response"]["receipt"]["command_id"], "cmd_replay_fixture");
    assert!(body["command_revision"].as_u64().is_some());
}

#[tokio::test]
async fn sdk_cancel_requires_a_visible_response() {
    let path = "/api/v2/responses/resp_fixture/cancel";
    for (seed, expected, code) in [
        (false, 404, "response_not_found"),
        (true, 422, "response_cancel_unsupported"),
    ] {
        let mut request = agent::request(path, None);
        *request.method_mut() = axum::http::Method::POST;
        let response = agent::router(seed).await.oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(body["error"]["param"], Value::Null);
    }
}

#[tokio::test]
async fn capabilities_require_authenticated_access() {
    let router = agent::router(false).await;
    let path = "/api/v2";
    let anonymous = Request::get(path).body(Body::empty()).unwrap();
    let response = router.clone().oneshot(anonymous).await.unwrap();
    assert_eq!(response.status(), 401);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "authentication_required");

    let response = router.oneshot(agent::request(path, None)).await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["object"], "cma.responses.capabilities");
    assert_eq!(body["controls"]["idempotency_required"], true);
    assert_eq!(body["controls"]["commands"], json!(["cancel", "steer", "resolve_approval"]));
}

#[tokio::test]
async fn agui_run_rejects_non_profile_fields_before_admission() {
    let router = agent::router(false).await;
    let caps = router
        .clone()
        .oneshot(agent::request("/api/v1/agui/capabilities", None))
        .await
        .unwrap();
    assert_eq!(caps.status(), 200);
    let caps: Value =
        serde_json::from_slice(&to_bytes(caps.into_body(), 16384).await.unwrap()).unwrap();
    assert_eq!(caps["features"]["custom"]["cma:liveFrames"], false);
    assert_eq!(caps["events"]["REASONING_MESSAGE_CONTENT"], false);
    let run = "/api/v1/agui/run";
    let receipt = "/api/v1/agui/run/receipt";
    for payload in [
        json!({"threadId":"agt_fixture","forwardedProps":{"agent":"other"}}),
        json!({"threadId":"agt_fixture","runId":"ä".repeat(65),"messages":[{"role":"user","content":"hi"}]}),
        json!({"threadId":"agt_fixture","runId":"\u{2003}","messages":[{"role":"user","content":"hi"}]}),
        json!({"threadId":"agt_fixture","resume":[{"interruptId":"a"},{"interruptId":"b"}]}),
        json!({"threadId":"agt_fixture","messages":[{"role":"user","content":"first"},{"role":"user"}]}),
        json!({"threadId":"agt_fixture","messages":[{"role":"user","content":" \t "},{"role":"assistant","content":"ignored"}]}),
    ] {
        let response = responses_v2_request(&router, run, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["code"], "invalid_run_request");
    }
    let response = responses_v2_request(&router, receipt, json!({"threadId":"agt_fixture"})).await;
    assert_eq!(response.status(), 422);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["code"], "invalid_idempotency_key");

    let mut request = agent::request(receipt, None);
    *request.method_mut() = axum::http::Method::POST;
    request
        .headers_mut()
        .insert("idempotency-key", HeaderValue::from_static("original"));
    request
        .headers_mut()
        .insert("content-type", HeaderValue::from_static("application/json"));
    *request.body_mut() = Body::from(json!({
        "threadId":"agt_fixture","resume":[{"interruptId":"a","status":"resolved","payload":{"decision":"allow"}}]
    }).to_string());
    expect_problem(&router, request, 422, "invalid_run_request").await;
}

#[tokio::test]
async fn responses_v1_retrieve_checks_options_before_identity_and_output_cursor() {
    let router = agent::router(false).await;
    for (suffix, status, field) in [
        ("invalid?stream=false&output_after=1", 422, Some("query")),
        ("invalid?output_after=1", 404, None),
        (
            "resp_agt_fixture_3?output_after=1",
            422,
            Some("output_after"),
        ),
        (
            "resp_agt_fixture_3?output_after=0&output_page=false",
            422,
            Some("output_after"),
        ),
    ] {
        let path = format!("/api/v1/responses/{suffix}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if let Some(field) = field {
            let body: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap())
                    .unwrap();
            assert_eq!(body["field"], field);
        }
    }
}

#[tokio::test]
async fn responses_v1_retrieve_refuses_a_changed_resource_caller() {
    use layer2_core::{resource_access::CallerContext, Authorization, Capability};
    let router = agent::router(false).await;
    let mut request = agent::request("/api/v1/responses/resp_agt_fixture_3", None);
    request
        .extensions_mut()
        .get_mut::<CallerContext>()
        .unwrap()
        .caller
        .authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ReadEventLog]);
    request
        .extensions_mut()
        .insert(cma_api_rest::DelegatedCredential::new("fixture".into()));
    // The resource extractor rejects conflicting authorities before the handler reads the Agent.
    expect_problem(&router, request, 401, "not_authenticated").await;
}

#[tokio::test]
async fn responses_v1_retrieve_keeps_original_turn_and_output_ids() {
    use layer2_core::sandbox::AgentLogKind;
    let history = vec![
        AgentLogKind::TurnStarted {
            turn_sequence: 3,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "first".into(),
        },
        AgentLogKind::AgentMessage {
            content: "second".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::TurnStarted {
            turn_sequence: 8,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "next question".into(),
        },
        AgentLogKind::AgentMessage {
            content: "other".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 8 },
    ];
    let router = agent::router_with_history(false, history).await;
    let read = async |query: &str| {
        let path = format!("/api/v1/responses/resp_agt_fixture_3{query}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 16384).await.unwrap())
            .unwrap()
    };
    let full = read("").await;
    let output = full["output"].as_array().unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(output[0]["id"], "msg_agt_fixture_3");
    assert_eq!(output[1]["id"], "msg_agt_fixture_3_1");
    for (offset, more) in [(0, true), (1, false), (2, false)] {
        let page = read(&format!("?output_page=true&output_after={offset}")).await;
        assert_eq!(page["has_more"], more);
        assert_eq!(
            page["data"],
            json!(&output[offset..output.len().min(offset + 1)])
        );
        assert_eq!(page["next_after"], json!(more.then_some(offset + 1)));
    }
}

#[tokio::test]
async fn responses_v1_prioritizes_unsupported_fields_and_owned_metadata() {
    let router = agent::router(false).await;
    for (payload, field) in [
        (
            json!({"include":[],"tools":[],"instructions":"a","unknown":true}),
            "instructions",
        ),
        (
            json!({"background":true,"tool_choice":"none","reasoning":{}}),
            "reasoning",
        ),
        (
            json!({"unknown":true,"stream_options":{},"include":[]}),
            "stream_options",
        ),
        (json!({"event_context":{}}), "event_context"),
        (
            json!({"conversation":" \t ","input":"hello","stream":true}),
            "conversation",
        ),
    ] {
        let response = responses_v1_request(&router, payload).await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["field"], field);
        assert_eq!(body["code"], "responses_field_unsupported");
    }
    for metadata in [
        json!({"agent_profile":"\u{2003}"}),
        json!({"workspace":"wks\u{7f}"}),
        json!({"sandbox":"ä".repeat(65)}),
        json!({"title":"unowned"}),
    ] {
        let response = responses_v2_request(
            &router,
            "/api/v1/conversations",
            json!({"metadata":metadata}),
        )
        .await;
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["field"], "metadata");
    }
}

#[tokio::test]
async fn responses_v1_rejects_a_foreign_previous_response_before_submission() {
    let router = agent::router(false).await;
    for id in ["resp_agt_other_3", "resp_agt_fixture_03", "not-a-response"] {
        let response = responses_v1_request(&router, json!({
            "conversation":"agt_fixture", "previous_response_id":id, "input":"hello", "stream":true
        })).await;
        assert_eq!(response.status(), 409);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["field"], "previous_response_id");
        assert_eq!(body["code"], "previous_response_id_conflict");
    }
}

#[tokio::test]
async fn responses_v1_items_keep_tool_updates_in_their_turn() {
    use layer2_core::sandbox::AgentLogKind;
    let turn = |turn_sequence| AgentLogKind::TurnStarted {
        turn_sequence,
        model: None,
        origin_key: None,
    };
    let update = |title: &str| AgentLogKind::ToolCallUpdated {
        call_id: "same-call".into(),
        title: Some(title.into()),
        status: "completed".into(),
        output: None,
    };
    let history = vec![
        turn(3),
        AgentLogKind::OwnerMessage {
            content: "first".into(),
        },
        AgentLogKind::ToolCallStarted {
            call_id: "same-call".into(),
            title: "started".into(),
            kind: "read".into(),
            status: "in_progress".into(),
        },
        update("first result"),
        AgentLogKind::AgentMessage {
            content: "answer".into(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        turn(9),
        AgentLogKind::OwnerMessage {
            content: "second".into(),
        },
        update("second result"),
        AgentLogKind::TurnCompleted { turn_sequence: 9 },
    ];
    let router = agent::router_with_history(false, history).await;
    let read = async |query: &str| {
        let path = format!("/api/v1/conversations/agt_fixture/items{query}");
        let response = router
            .clone()
            .oneshot(agent::request(&path, None))
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 16384).await.unwrap())
            .unwrap()
    };
    let full = read("").await;
    let items = full["data"].as_array().unwrap();
    assert_eq!(items.len(), 5);
    assert_eq!(items[0]["target"], "second result");
    assert_eq!(items[0]["kind"], "unknown");
    assert_eq!(items[3]["target"], "first result");
    assert_eq!(items[3]["kind"], "read");
    assert_eq!(items[2]["content"][0]["annotations"], json!([]));
    assert_eq!(items[2]["content"][0]["logprobs"], json!([]));
    assert!(items[4]["content"][0].get("annotations").is_none());
    let page = read(&format!(
        "?after={}&limit=2",
        items[1]["id"].as_str().unwrap()
    ))
    .await;
    assert_eq!(page["data"], json!(items[2..4]));
    assert_eq!(page["has_more"], true);
}
