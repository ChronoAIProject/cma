use super::*;
use tokio::net::TcpListener;

fn dispatcher(setup: &Setup, base: &str, timeout: Duration) -> Dispatcher {
    Arc::new(HttpExecutionPort::new(
        HttpServer::client_at(base, true, true, timeout),
        setup.port.clone(),
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
    ))
    .dispatcher()
}

async fn dispatch(dispatcher: &Dispatcher, setup: &Setup, worker: &str) -> DispatchOutcome {
    dispatcher
        .dispatch(&setup.plan.identity, &setup.target().id, worker)
        .await
        .unwrap()
}

fn assert_retry(outcome: DispatchOutcome, seconds: u64) {
    assert!(
        matches!(outcome, DispatchOutcome::Retry(delay) if delay == Duration::from_secs(seconds))
    );
}

fn assert_accepted(outcome: DispatchOutcome) {
    assert!(matches!(
        outcome,
        DispatchOutcome::Replay { ref response_id, durable_cursor: None, .. }
            if response_id == "resp_accepted"
    ));
}

fn assert_exact_post_replay(http: &HttpServer, setup: &Setup) {
    let seen = http.seen();
    assert_eq!(seen.len(), 2);
    for request in &seen {
        assert_eq!(request.method, "POST");
        assert_eq!(request.uri, "/api/v2/responses");
        assert_eq!(
            request.idempotency.as_deref(),
            Some(setup.target().launch.idempotency_key.as_str())
        );
    }
    assert_eq!(seen[0].body, seen[1].body);
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
    let memory = http.memory.lock().unwrap();
    assert_eq!(memory.admitted_posts.len(), 1);
    assert_eq!(
        memory
            .admitted_posts
            .get(seen[0].idempotency.as_ref().unwrap()),
        Some(&seen[0].body)
    );
}

#[tokio::test]
async fn front_503_retries_the_original_start_after_backoff() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.record_post_admissions = true;
        memory.config.post_status = 503;
        memory.config.post_error_content_type = "application/problem+json".into();
        memory.config.post_error_body = Some(
            r#"{"status":503,"code":"agent_manager_unavailable","detail":"Agent Manager is temporarily unavailable."}"#
                .into(),
        );
    }
    let timeout = Duration::from_secs(2);
    let first = dispatcher(&setup, &http.base, timeout);
    assert_retry(dispatch(&first, &setup, "first").await, 5);
    assert_eq!(http.seen().len(), 1);
    assert!(http.memory.lock().unwrap().admitted_posts.is_empty());
    http.memory.lock().unwrap().config.post_status = 200;

    // Rebuild the HTTP port and dispatcher to check that a new worker uses the
    // original request and honors the retained retry time.
    setup.server.memory.clock.fetch_add(4, Ordering::SeqCst);
    let restarted = dispatcher(&setup, &http.base, timeout);
    assert_retry(dispatch(&restarted, &setup, "early").await, 1);
    assert_eq!(http.seen().len(), 1);
    setup.server.memory.clock.fetch_add(1, Ordering::SeqCst);
    assert_accepted(dispatch(&restarted, &setup, "retry").await);
    assert_exact_post_replay(&http, &setup);
}

#[tokio::test]
async fn response_get_recovery_alone_does_not_repost_after_front_503() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    http.memory.lock().unwrap().config.post_status = 503;
    let dispatcher = http_port(&setup, &http, None).dispatcher();
    assert!(matches!(
        dispatch(&dispatcher, &setup, "first").await,
        DispatchOutcome::Unknown
    ));
    http.memory.lock().unwrap().config.post_status = 200;
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    assert!(matches!(
        dispatch(&dispatcher, &setup, "retry").await,
        DispatchOutcome::Unknown
    ));
    assert_eq!(http.seen().len(), 1);
}

#[tokio::test]
async fn closed_transport_retries_after_listener_starts_serving_http() {
    let mut activity = fixture::custom(None);
    activity.event_id = fixture::event_id("transport-retry");
    if let cmaeg_core::activity::ActivityKind::Event { ce, .. } = &mut activity.kind {
        ce.id = activity.event_id.as_str().to_owned();
    }
    let setup = setup_for(request_for(activity), None).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let base = format!("http://{address}");
    let dispatcher = dispatcher(&setup, &base, Duration::from_secs(2));
    // Close the first connection before handing it to any HTTP handler.
    // Retain the listening socket for the retry on the same endpoint.
    let first = dispatch(&dispatcher, &setup, "disconnected");
    tokio::pin!(first);
    let (connection, _) = tokio::select! {
        accepted = listener.accept() => accepted.unwrap(),
        _ = &mut first => panic!("provider dispatch finished before opening its connection"),
    };
    drop(connection);
    assert_retry(first.await, 5);

    let http = HttpServer::listen(listener);
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    assert_accepted(dispatch(&dispatcher, &setup, "retry").await);
    let seen = http.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].idempotency.as_deref(),
        Some(setup.target().launch.idempotency_key.as_str())
    );
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn timeout_after_admission_replays_with_exactly_one_turn() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.record_post_admissions = true;
        memory.config.post_delay = Duration::from_secs(20);
    }
    let first = dispatcher(&setup, &http.base, Duration::from_secs(1));
    assert_retry(dispatch(&first, &setup, "timed-out").await, 5);
    assert_eq!(http.seen().len(), 1);
    assert_eq!(http.memory.lock().unwrap().admitted_posts.len(), 1);
    http.memory.lock().unwrap().config.post_delay = Duration::ZERO;

    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let restarted = dispatcher(&setup, &http.base, Duration::from_secs(2));
    assert_accepted(dispatch(&restarted, &setup, "retry").await);
    assert_exact_post_replay(&http, &setup);
}

#[tokio::test]
async fn typed_refusal_stays_terminal_with_exact_post_replay_enabled() {
    let setup = setup(None).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 410;
        memory.config.post_error_body = Some(
            r#"{"error":{"type":"invalid_request_error","code":"partition_agent_missing","param":"conversation","message":"No Agent."}}"#
                .into(),
        );
    }
    let dispatcher = dispatcher(&setup, &http.base, Duration::from_secs(2));
    for worker in ["first", "again"] {
        assert!(matches!(
            dispatch(&dispatcher, &setup, worker).await,
            DispatchOutcome::Terminal(Phase::Refused { code }) if code == "partition_agent_missing"
        ));
    }
    assert_eq!(http.seen().len(), 1);
}

#[tokio::test]
async fn interrupted_start_stops_at_execution_deadline_without_claiming_refusal() {
    let setup = setup(None).await.with_turn_timeout(Duration::from_secs(6));
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 503;
        memory.config.post_error_content_type = "text/plain".into();
        memory.config.post_error_body = Some("temporarily unavailable".into());
    }
    let dispatcher = dispatcher(&setup, &http.base, Duration::from_secs(2));
    assert_retry(dispatch(&dispatcher, &setup, "first").await, 5);
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    assert_retry(dispatch(&dispatcher, &setup, "retry").await, 5);
    setup.server.memory.clock.fetch_add(1, Ordering::SeqCst);
    assert!(matches!(
        dispatch(&dispatcher, &setup, "at-deadline").await,
        DispatchOutcome::TimedOut
    ));
    assert_eq!(http.seen().len(), 2);
    assert_eq!(
        super::super::delivery_tests::stored(&setup).await.phase,
        Phase::Unknown
    );
}
