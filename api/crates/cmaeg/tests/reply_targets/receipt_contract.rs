use super::support::App;
use reqwest::{header, RequestBuilder};
use serde_json::{json, Value};

async fn expect_problem(request: RequestBuilder, status: u16, code: &str, detail: &str) {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let problem: Value = response.json().await.unwrap();
    assert_eq!(problem["status"], status);
    assert_eq!(problem["code"], code);
    assert_eq!(problem["detail"], detail);
}

#[tokio::test]
async fn receipt_lookup_refuses_bad_requests_and_unavailable_storage_without_sending() {
    let app = App::new(vec![]).await;
    let event = app.event("alice", "lookup").await;
    let event = event
        .open(&app.state.keys, super::support::now())
        .unwrap()
        .payload;
    let body = json!({
        "channel_id": app.id,
        "binding_id": app.definition.provider.binding_id,
        "event_id": event.event_id,
        "response_id": "response_fixture",
        "item_id": "item_fixture",
    });
    let request = || {
        app.client
            .post(format!("{}/v1/accepted-answer-receipts/lookup", app.base))
            .bearer_auth(&app.key)
    };
    expect_problem(
        request().body(body.to_string()),
        415,
        "unsupported_media_type",
        "application/json is required",
    )
    .await;
    let mut unknown = body.clone();
    unknown["unexpected"] = json!(true);
    expect_problem(
        request().json(&unknown),
        400,
        "invalid_request",
        "invalid tool request body",
    )
    .await;
    expect_problem(
        request().json(&body),
        503,
        "internal",
        "answer_receipt_unavailable",
    )
    .await;
    assert!(app.relay.requests.lock().unwrap().is_empty());
}
