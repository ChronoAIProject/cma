use super::*;

fn funding_outage() -> serde_json::Value {
    json!({"error": {
        "type":"server_error", "code":"sandbox_funding_unavailable",
        "message":"Sandbox funding is temporarily unavailable.", "param":null,
        "reason_code":"funding_unavailable", "retryable":true,
        "account_ref":null, "standing_revision":null, "top_up_url":null
    }})
}

#[tokio::test]
async fn frozen_sandbox_funding_outage_is_bounded_and_reuses_the_original_input() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    {
        let mut state = http.memory.lock().unwrap();
        state.config.post_status = 503;
        state.config.post_error_retry_after = Some("5".into());
        state.config.post_error_body = Some(funding_outage().to_string());
    }
    let dispatcher = http_port(&setup, &http, None).dispatcher();
    let first = dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, "first")
        .await
        .unwrap();
    assert!(matches!(first, DispatchOutcome::Retry(delay) if delay == Duration::from_secs(5)));
    let early = dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, "before-deadline")
        .await
        .unwrap();
    assert!(matches!(early, DispatchOutcome::Retry(delay) if delay == Duration::from_secs(5)));
    assert_eq!(http.seen().len(), 1);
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
    assert_eq!(seen[0].body, seen[1].body);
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

#[tokio::test]
async fn ambiguous_funding_outages_never_authorize_another_post() {
    for (case, delay, response_id, mixed_authority) in [
        ("missing delay", None, false, false),
        ("different delay", Some("4"), false, false),
        ("accepted response ID", Some("5"), true, false),
        ("partial authority", Some("5"), false, true),
    ] {
        let setup = setup(None).await;
        let http = HttpServer::start().await;
        {
            let mut body = funding_outage();
            if mixed_authority {
                body["error"]["standing_revision"] = "42".into();
            }
            let mut state = http.memory.lock().unwrap();
            state.config.post_status = 503;
            state.config.post_error_retry_after = delay.map(str::to_owned);
            state.config.post_error_response_id = response_id;
            state.config.post_error_body = Some(body.to_string());
        }
        let dispatcher = http_port(&setup, &http, None).dispatcher();
        let first = dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "first")
            .await
            .unwrap();
        assert!(matches!(first, DispatchOutcome::Unknown), "{case}");
        setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
        let recovered = dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "recover")
            .await
            .unwrap();
        assert!(matches!(recovered, DispatchOutcome::Unknown), "{case}");
        let seen = http.seen();
        assert_eq!(seen.len(), 1, "{case}");
        assert_eq!(seen[0].method, "POST", "{case}");
    }
}
