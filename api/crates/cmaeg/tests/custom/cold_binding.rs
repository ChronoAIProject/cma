//! Conversation preparation precedes one immutable routed submission.
use super::{fake_provider::FakeProviderConfig, support::App};
use serde_json::{json, Value};
use std::time::Duration;

#[tokio::test]
async fn ordinary_custom_stream_completes_for_an_existing_agent_on_a_fixed_partition() {
    let mut app = App::new(
        |channel| {
            channel["provider"]["target"] = json!({"type":"existing_agent","agent_id":"agt_test"});
            channel["partition"]["key"] = "fixed".into();
            channel["reply"] =
                json!({"auto_final":true,"ack_after_ms":0,"sinks":[{"type":"sync"}]});
        },
        Default::default(),
        Default::default(),
        0,
    )
    .await;
    let event = json!({
        "specversion": "1.0", "id": "delivery-1", "type": "chrono.message.created",
        "source": "urn:example:test", "subject": "thread-1", "data": {"text": "hello"}
    });
    let response = app
        .request(&format!("{}?mode=stream", app.url), event.to_string())
        .header("accept", "text/event-stream")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let stream = response.text().await.unwrap();
    assert_eq!(
        stream.matches("event: cmaeg.completed").count(),
        1,
        "{stream}"
    );
    assert!(!stream.contains("event: cmaeg.failed"), "{stream}");
    let requests = app.provider.requests();
    assert_eq!(requests.iter().filter(|r| r.method == "POST").count(), 1);
    app.drain().await;
}

#[tokio::test]
async fn cold_binding_keeps_the_first_custom_event_and_admits_it_once() {
    let mut app = App::new(
        |_| {},
        FakeProviderConfig {
            conversation_statuses: vec![(409, "binding_not_ready".into())],
            exact_admission: true,
            ..Default::default()
        },
        Default::default(),
        0,
    )
    .await;
    let event = app.event("cold-binding-first").to_string();
    let response = app
        .request(&format!("{}?mode=stream", app.url), event.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(response
        .text()
        .await
        .unwrap()
        .contains("event: cmaeg.completed"));
    app.routed_records
        .routed_settled(&app.fixture.state.master_keys)
        .await;
    let requests = app.provider.requests();
    assert_eq!(
        requests
            .iter()
            .map(|r| r.method.as_str())
            .collect::<Vec<_>>(),
        ["PUT", "PUT", "POST"]
    );
    assert_eq!(requests[0].path, requests[1].path);
    assert_eq!(requests[0].body, requests[1].body);
    assert_eq!(requests[0].authorization, requests[1].authorization);
    assert!(
        requests[1]
            .received_at
            .duration_since(requests[0].received_at)
            >= Duration::from_millis(500)
    );
    assert_eq!(app.provider.admitted().len(), 1);
    let body: Value = serde_json::from_str(&requests[2].body).unwrap();
    assert_eq!(
        body["event_context"]["activity"]["event_id"],
        "cold-binding-first"
    );
    assert_eq!(
        body["conversation"],
        body["event_context"]["conversation_id"]
    );
    assert!(requests[1]
        .path
        .ends_with(body["conversation"].as_str().unwrap()));
    let replay = app.request(&app.url, event.clone()).send().await.unwrap();
    assert_eq!(replay.status(), 202);
    assert_eq!(app.provider.requests(), requests);
    assert_eq!(app.receiver.events().len(), 1);
    assert!(app.waiters.is_empty());
    app.drain().await;
    let replay = app.request(&app.url, event).send().await.unwrap();
    assert_eq!(replay.status(), 503);
    assert!(replay.text().await.unwrap().contains("draining"));
    assert_eq!(app.provider.requests(), requests);
}

#[tokio::test]
async fn preparation_refusals_never_probe_with_a_responses_post() {
    for (status, code) in [
        (409, "binding_resources_unavailable"),
        (409, "binding_generation_changed"),
        (401, "binding_not_ready"),
        (403, "binding_not_ready"),
        (503, "binding_unavailable"),
    ] {
        let mut app = App::new(
            |_| {},
            FakeProviderConfig {
                conversation_statuses: vec![(status, code.into())],
                ..Default::default()
            },
            Default::default(),
            0,
        )
        .await;
        let response = app
            .request(&app.url, app.event("preparation-refused").to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        wait_put(&app).await;
        app.stop().await;
        assert!(app.provider.requests().iter().all(|r| r.method == "PUT"));
        assert!(app.provider.admitted().is_empty());
        assert!(app.receiver.events().is_empty());
    }
}

#[tokio::test]
async fn pending_preparation_is_durable_and_shutdown_is_bounded() {
    let mut app = App::new(
        |_| {},
        FakeProviderConfig {
            conversation_statuses: vec![(409, "binding_not_ready".into()); 10],
            ..Default::default()
        },
        Default::default(),
        0,
    )
    .await;
    assert_eq!(
        app.request(&app.url, app.event("cold-binding-budget").to_string())
            .send()
            .await
            .unwrap()
            .status(),
        202
    );
    wait_put(&app).await;
    app.stop().await;
    let state = app
        .routed_records
        .routed_phase(&app.fixture.state.master_keys, "pending")
        .await;
    assert!(state["phase"]["response_id"].is_null());
    assert!(app.provider.admitted().is_empty());
    assert!(app.provider.requests().iter().all(|r| r.method == "PUT"));
}

#[tokio::test]
async fn cold_binding_does_not_resubmit_an_unknown_response_outcome() {
    let mut app = App::new(
        |_| {},
        FakeProviderConfig {
            disconnect_after: Some(0),
            exact_admission: true,
            ..Default::default()
        },
        Default::default(),
        0,
    )
    .await;
    let event = app.event("cold-binding-unknown").to_string();
    assert_eq!(
        app.request(&app.url, event.clone())
            .send()
            .await
            .unwrap()
            .status(),
        202
    );
    app.routed_records
        .routed_phase(&app.fixture.state.master_keys, "unknown")
        .await;
    let requests = app.provider.requests();
    assert_eq!(
        requests
            .iter()
            .map(|r| r.method.as_str())
            .collect::<Vec<_>>(),
        ["PUT", "POST"]
    );
    assert_eq!(app.provider.admitted().len(), 1);
    assert_eq!(
        app.request(&app.url, event).send().await.unwrap().status(),
        202
    );
    app.stop().await;
    assert_eq!(app.provider.requests(), requests);
    assert!(app.receiver.events().is_empty());
}

async fn wait_put(app: &App) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while app.provider.requests().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("conversation preparation attempted");
}
