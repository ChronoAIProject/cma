//! Durable admission owns replay; the optional legacy context reader cannot gate it.
use super::{fake_provider::FakeProviderConfig, support::App};
use std::time::Duration;

async fn check(config: FakeProviderConfig) {
    let mut app = App::new(|_| {}, config, Default::default(), 0).await;
    let event = app.event("context-independent").to_string();
    let first = app
        .request(&format!("{}?mode=stream", app.url), event.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), 200);
    let stream = first.text().await.unwrap();
    assert!(stream.contains("event: cmaeg.completed"));
    assert!(!stream.contains(app.secret.as_str()));
    assert!(!stream.contains(&app.key));
    let replay = app.request(&app.url, event).send().await.unwrap();
    assert_eq!(replay.status(), 202);
    assert!(replay.headers().get("retry-after").is_none());
    app.drain().await;
    assert_eq!(app.provider.admitted().len(), 1);
    assert_eq!(
        app.provider
            .requests()
            .iter()
            .map(|r| r.method.as_str())
            .collect::<Vec<_>>(),
        ["PUT", "POST"]
    );
    let reads: Vec<_> = app
        .provider
        .log()
        .into_iter()
        .filter(|r| r.method == "GET")
        .collect();
    assert_eq!(reads.len(), 2);
    assert!(reads
        .iter()
        .all(|r| r.path.starts_with("/api/v2/responses/")));
    assert_eq!(app.receiver.events().len(), 1);
    assert!(app.waiters.is_empty());
}
#[tokio::test]
async fn slow_legacy_context_cannot_delay_durable_admission() {
    check(FakeProviderConfig {
        context_delay: Duration::from_millis(3200),
        ..Default::default()
    })
    .await;
}
#[tokio::test]
async fn unavailable_legacy_context_cannot_refuse_durable_admission() {
    check(FakeProviderConfig {
        context_status: Some(503),
        ..Default::default()
    })
    .await;
}
#[tokio::test]
async fn legacy_context_delays_do_not_change_durable_admission() {
    check(FakeProviderConfig {
        context_steps: vec![(Duration::from_millis(3200), None, None)],
        ..Default::default()
    })
    .await;
}
#[tokio::test]
async fn retained_admission_replays_without_context_retries() {
    check(FakeProviderConfig {
        context_steps: vec![(Duration::ZERO, Some(503), None)],
        ..Default::default()
    })
    .await;
}
#[tokio::test]
async fn legacy_context_auth_and_malformed_responses_cannot_override_local_authority() {
    for status in [401, 403, 409, 200] {
        check(FakeProviderConfig {
            context_status: Some(status),
            ..Default::default()
        })
        .await;
    }
}
#[tokio::test]
async fn persistent_legacy_context_outage_does_not_duplicate_provider_work() {
    check(FakeProviderConfig {
        context_status: Some(503),
        ..Default::default()
    })
    .await;
}
#[tokio::test]
async fn legacy_context_retry_after_is_not_an_ingress_retry_instruction() {
    check(FakeProviderConfig {
        context_steps: vec![(Duration::ZERO, Some(429), Some("10".into()))],
        ..Default::default()
    })
    .await;
}
