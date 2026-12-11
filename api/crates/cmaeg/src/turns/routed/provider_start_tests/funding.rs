use super::*;

#[tokio::test]
async fn frozen_sandbox_funding_outage_is_bounded_and_reuses_the_original_input() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    {
        let mut state = http.memory.lock().unwrap();
        state.config.post_status = 503;
        state.config.post_error_retry_after = Some("5".into());
        state.config.post_error_body = Some(
            json!({"error": {
                "type":"server_error", "code":"sandbox_funding_unavailable",
                "message":"Sandbox funding is temporarily unavailable.", "param":null,
                "reason_code":"funding_unavailable", "retryable":true,
                "account_ref":null, "standing_revision":null, "top_up_url":null
            }})
            .to_string(),
        );
    }
    let dispatcher = http_port(&setup, &http, None).dispatcher();
    let first = dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, "first")
        .await
        .unwrap();
    assert!(matches!(first, DispatchOutcome::Retry(delay) if delay == Duration::from_secs(5)));
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let retry = dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, "retry")
        .await
        .unwrap();
    assert!(matches!(retry, DispatchOutcome::Retry(_)));
    let seen = http.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].idempotency.is_some());
    assert_eq!(seen[0].idempotency, seen[1].idempotency);
    setup
        .server
        .memory
        .clock
        .store(setup.target().launch.event.expires_at, Ordering::SeqCst);
    let expired = dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, "expired")
        .await
        .unwrap();
    assert!(matches!(
        expired,
        DispatchOutcome::Terminal(Phase::Refused { .. })
    ));
    assert_eq!(http.seen().len(), 2);
}
