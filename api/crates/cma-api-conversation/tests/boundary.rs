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

#[path = "support/launch.rs"]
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
    let mut request = Request::get(format!(
        "/api/v1/agui/launches/lch_one/events?follow=false{query}"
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
    let cursor = format!("ag1.{}.2", INCARNATION.to_ascii_uppercase());
    expect_problem(
        &router,
        agent::request(&path, Some(&cursor)),
        400,
        "invalid_agent_cursor",
    )
    .await;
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
