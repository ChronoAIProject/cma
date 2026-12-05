use super::{fake_provider::FakeProviderConfig, relay_support::Envelope, support::App};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[tokio::test]
async fn unknown_provider_refusal_retains_custody_without_claiming_failure_delivery() {
    check_provider_refusal("guest_denied", "unrecognized").await;
}

#[tokio::test]
async fn unqualified_refusal_codes_do_not_escape_durable_admission() {
    check_provider_refusal("media_source_refused", "media_source_refused").await;
}

async fn check_provider_refusal(provider_code: &str, _expected_code: &str) {
    for missing in [false, true] {
        let config = cmaeg::DeliveryConfig {
            failure_text: "Configured failure reply".into(),
            ..Default::default()
        };
        let mut app = App::new(
            vec![],
            0,
            config.clone(),
            FakeProviderConfig {
                missing_turn_once: missing,
                response_refusal: Some((403, provider_code.into())),
                ..Default::default()
            },
        )
        .await;
        let response = app.fixture.send(&Envelope::new()).await;
        assert_eq!(response.status(), 202);
        let accepted: Value = response.json().await.unwrap();
        assert_eq!(accepted["status"], "accepted");
        assert!(accepted.get("upstream").is_none());
        let state = app
            .routed_records
            .routed_phase(&app.fixture.state.master_keys, "unknown")
            .await;
        for forbidden in ["guest_denied", "private provider diagnostic"] {
            assert!(!state.to_string().contains(forbidden));
            assert!(!accepted.to_string().contains(forbidden));
        }
        app.stop().await;
        assert!(app.fake.texts().is_empty());
        assert_eq!(app.provider.requests().len(), 2);
    }
}

#[tokio::test]
async fn proved_provider_refusal_delivers_the_configured_failure_once_after_durable_admission() {
    let config = cmaeg::DeliveryConfig {
        failure_text: "Configured failure reply".into(),
        ..Default::default()
    };
    let mut app = App::new(
        vec![],
        0,
        config.clone(),
        FakeProviderConfig {
            response_refusal: Some((403, "verified_sender_context_invalid".into())),
            ..Default::default()
        },
    )
    .await;
    let envelope = Envelope::new();
    let response = app.fixture.send(&envelope).await;
    assert_eq!(response.status(), 202);
    let accepted: Value = response.json().await.unwrap();
    assert_eq!(accepted["status"], "accepted");
    assert!(accepted.get("upstream").is_none());
    app.routed_records
        .routed_phase(&app.fixture.state.master_keys, "refused")
        .await;
    assert_eq!(app.fixture.send(&envelope).await.status(), 202);
    app.stop().await;
    assert_eq!(app.fake.texts(), [config.failure_text]);
    assert_eq!(
        app.provider
            .requests()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
}

#[tokio::test]
async fn signed_callback_with_five_second_provider_sends_ack_then_final_and_drains() {
    let mut app = App::new(
        vec![],
        1000,
        Default::default(),
        FakeProviderConfig {
            terminal_delay: Duration::from_secs(5),
            text: "final answer".into(),
            ..Default::default()
        },
    )
    .await;
    let started = Instant::now();
    assert_eq!(app.fixture.send(&Envelope::new()).await.status(), 202);
    app.provider.wait_for_posts(1).await;
    assert!(
        app.tracker
            .drain(Instant::now() + Duration::from_secs(8))
            .await
    );
    app.drain().await;
    assert_eq!(app.fake.texts(), ["Working on it…", "final answer"]);
    let replies = app.fake.requests.lock().unwrap();
    assert!(replies[0].at.duration_since(started) >= Duration::from_secs(1));
    assert!(replies[0].at < replies[1].at);
    assert!(replies[1].at.duration_since(started) >= Duration::from_secs(5));
}
#[tokio::test]
async fn agent_tool_reply_during_signed_callback_turn_produces_exactly_one_platform_send() {
    let mut app = App::new(
        vec![],
        3000,
        Default::default(),
        FakeProviderConfig {
            terminal_delay: Duration::from_secs(5),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(app.fixture.send(&Envelope::new()).await.status(), 202);
    app.routed_records
        .routed_phase(&app.fixture.state.master_keys, "accepted")
        .await;
    let request: Value = serde_json::from_str(
        &app.provider
            .requests()
            .into_iter()
            .find(|request| request.method == "POST")
            .unwrap()
            .body,
    )
    .unwrap();
    let reference = request["event_context"]["event_ref"].as_str().unwrap();
    let response = app
        .fixture
        .client
        .post(format!("{}/v1/events/{reference}/replies", app.base))
        .bearer_auth(&app.key)
        .json(&json!({"text":"tool answer"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["delivery"]["outcome"],
        "confirmed"
    );
    assert!(
        app.tracker
            .drain(Instant::now() + Duration::from_secs(8))
            .await
    );
    app.drain().await;
    assert_eq!(app.fake.texts(), ["tool answer"]);
}
