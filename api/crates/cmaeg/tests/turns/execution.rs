use super::{fake_provider::FakeProviderConfig, support::Fixture};
use cmaeg::ingress::launch::{LaunchOutcome, TurnLauncher};
use cmaeg_core::ids::ConsumerId;
use std::time::{Duration, Instant};

#[tokio::test]
async fn admitted_turn_has_bounded_metadata_and_completes() {
    let mut fixture = Fixture::new(Default::default(), Default::default(), 4).await;
    let request = fixture.request("event-1");
    let event_ref = request.event_ref.as_str().to_owned();
    assert!(matches!(
        fixture.runner.launch(request).await,
        LaunchOutcome::Admitted { .. }
    ));
    let result = fixture.terminal().await;
    result.assert_completed();
    assert_eq!(result.replies, ["hello"]);
    let requests = fixture.fake.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "PUT");
    let post = &requests[1];
    assert_eq!(post.method, "POST");
    assert_eq!(post.idempotency_key.as_deref(), Some("evt_event-1"));
    assert_eq!(
        post.authorization.as_deref(),
        Some("Bearer runtime-test-provider-bearer")
    );
    let body: serde_json::Value = serde_json::from_str(&post.body).unwrap();
    assert_eq!(body["metadata"]["cmaeg.event"], "event-1");
    for name in ["cmaeg.channel", "cmaeg.partition"] {
        assert_eq!(body["metadata"][name].as_str().unwrap().len(), 16);
    }
    assert_eq!(body["metadata"]["cmaeg.actor"], "user-1");
    assert!(body["metadata"]
        .as_object()
        .unwrap()
        .values()
        .all(|v| v.as_str().unwrap().len() <= 512));
    assert!(event_ref.len() > 512);
    assert!(body["metadata"].get("cmaeg.event_ref").is_none());
    assert!(!post.body.contains("runtime-test-provider-bearer"));
}

#[tokio::test]
async fn interrupted_submission_recovers_the_retained_response_without_another_post() {
    for status in ["completed", "in_progress"] {
        let mut fixture = Fixture::new(
            FakeProviderConfig {
                disconnect_after: Some(1),
                recovery_status: Some(status),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        assert!(matches!(
            fixture.runner.launch(fixture.request("interrupted")).await,
            LaunchOutcome::Admitted { .. }
        ));
        let result = fixture.terminal().await;
        result.assert_completed();
        assert_eq!(result.replies, ["recovered answer"]);
        let calls = fixture.fake.log();
        assert_eq!(calls.iter().filter(|c| c.method == "POST").count(), 1);
        let paths: Vec<_> = calls
            .iter()
            .filter(|c| c.method == "GET")
            .map(|c| c.path.as_str())
            .collect();
        assert_eq!(
            paths,
            [
                "/api/v2/responses/resp_fake",
                "/api/v2/responses/resp_fake/events"
            ]
        );
    }
}

#[tokio::test]
async fn delayed_acceptance_keeps_durable_custody_after_ingress_returns() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            terminal_delay: Duration::from_millis(250),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    let started = Instant::now();
    assert!(matches!(
        fixture.runner.launch(fixture.request("slow")).await,
        LaunchOutcome::Admitted { .. }
    ));
    assert!(started.elapsed() < Duration::from_millis(150));
    fixture.terminal().await.assert_completed();
    assert!(started.elapsed() >= Duration::from_millis(250));
}

#[tokio::test]
async fn durable_admission_does_not_wait_for_provider_headers() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            header_delay: Duration::from_millis(200),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    let mut request = fixture.request("headers");
    request.received_at = Instant::now() - Duration::from_millis(80);
    let started = Instant::now();
    assert!(matches!(
        fixture.runner.launch(request).await,
        LaunchOutcome::Admitted { .. }
    ));
    assert!(started.elapsed() < Duration::from_millis(80));
    fixture.terminal().await.assert_completed();
}

#[tokio::test]
async fn upstream_busy_retries_frozen_body_and_conversation_is_prepared_once() {
    for missing in [false, true] {
        let mut fixture = Fixture::new(
            FakeProviderConfig {
                busy_once: true,
                missing_turn_once: missing,
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        assert!(matches!(
            fixture.runner.launch(fixture.request("retry")).await,
            LaunchOutcome::Admitted { .. }
        ));
        fixture.terminal().await.assert_completed();
        let requests = fixture.fake.requests();
        assert_eq!(requests.iter().filter(|c| c.method == "PUT").count(), 1);
        let posts: Vec<_> = requests.iter().filter(|c| c.method == "POST").collect();
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0].body, posts[1].body);
        assert_eq!(posts[0].idempotency_key, posts[1].idempotency_key);
    }
}

#[tokio::test]
async fn readiness_retry_respects_the_scheduler_delay_after_admission() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            busy_once: true,
            busy_retry_after: Some(30),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("readiness")).await,
        LaunchOutcome::Admitted { .. }
    ));
    tokio::time::timeout(Duration::from_secs(45), async {
        while fixture
            .fake
            .requests()
            .iter()
            .filter(|call| call.method == "POST")
            .count()
            < 2
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the retained retry must eventually submit again");
    fixture.terminal().await.assert_completed();
    let calls = fixture.fake.requests();
    let posts: Vec<_> = calls.iter().filter(|c| c.method == "POST").collect();
    assert_eq!(posts.len(), 2);
    let waited = posts[1].received_at.duration_since(posts[0].received_at);
    eprintln!("readiness_retry_wait_seconds={:.3}", waited.as_secs_f64());
    assert!(waited >= Duration::from_secs(30), "{waited:?}");
    assert_eq!(posts[0].body, posts[1].body);
    assert_eq!(posts[0].idempotency_key, posts[1].idempotency_key);
}

#[tokio::test]
async fn permanent_busy_retains_prepared_work_without_claiming_completion() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            busy_always: true,
            ..Default::default()
        },
        Default::default(),
        1,
    )
    .await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("busy")).await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.wait_for_posts(1).await;
    // A readiness acknowledgement, when present, needs a real gated receipt.
    let phase = fixture.cma.routed_phase(&fixture.keys, "prepared");
    tokio::pin!(phase);
    loop {
        tokio::select! {
            state = &mut phase => { assert!(state["phase"]["response_id"].is_null()); break; },
            command = fixture.outcomes.recv() => crate::routed_harness::confirm_delivery(command.unwrap()).await,
        }
    }
    assert!(fixture.fake.admitted().is_empty());
}

#[tokio::test]
async fn a_lost_acceptance_is_unknown_and_never_reposted() {
    let fixture = Fixture::new(
        FakeProviderConfig {
            disconnect_after: Some(0),
            ..Default::default()
        },
        Default::default(),
        1,
    )
    .await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("unknown")).await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.cma.routed_phase(&fixture.keys, "unknown").await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("unknown")).await,
        LaunchOutcome::Admitted { .. }
    ));
    assert_eq!(
        fixture
            .fake
            .requests()
            .iter()
            .filter(|c| c.method == "POST")
            .count(),
        1
    );
    assert!(fixture.fake.log().iter().all(|c| c.method != "GET"));
}

#[tokio::test]
async fn the_default_consumer_named_explicitly_serves_the_turn() {
    let mut fixture = Fixture::new(Default::default(), Default::default(), 4).await;
    let mut request = fixture.request("explicit-default");
    request.consumer = Some(ConsumerId::default_consumer());
    assert!(matches!(
        fixture.runner.launch(request).await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.terminal().await.assert_completed();
    assert_eq!(fixture.fake.admitted().len(), 1);
    assert_eq!(
        fixture.fake.admitted()[0].authorization.as_deref(),
        Some("Bearer runtime-test-provider-bearer")
    );
}

#[tokio::test]
async fn a_turn_for_an_unconfigured_consumer_fails_before_any_provider_call() {
    let fixture = Fixture::new(Default::default(), Default::default(), 4).await;
    let mut request = fixture.request("unserved");
    request.consumer = Some(ConsumerId::parse("csm_0123456789ab").unwrap());
    assert!(matches!(
        fixture.runner.launch(request).await,
        LaunchOutcome::Refused(_)
    ));
    assert!(fixture.fake.log().is_empty());
    assert!(fixture.cma.records().is_empty());
}

#[tokio::test]
async fn ingress_receipt_timeout_prevents_all_provider_calls() {
    let mut fixture = Fixture::new(
        Default::default(),
        cmaeg::TurnConfig {
            turn_timeout: Duration::from_millis(300),
            ..Default::default()
        },
        4,
    )
    .await;
    let mut request = fixture.request("expired-in-queue");
    request.received_at = Instant::now() - Duration::from_millis(500);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut event = request.event_ref.open(&fixture.keys, now).unwrap().payload;
    event.reply = cmaeg_core::seal::ReplyAddress::NyxidRelay {
        platform: cmaeg_core::channel::Platform::Telegram,
        route_id: "route-1".into(),
        message_id: "timeout-message".into(),
        thread_reply: false,
        reply_token: cmaeg_core::channel::Secret::new("synthetic-reply"),
        reply_token_expires_at: now + 60,
    };
    request.event_ref = cmaeg_core::seal::EventRef::seal(&event, &fixture.keys).unwrap();
    assert!(matches!(
        fixture.runner.launch(request.clone()).await,
        LaunchOutcome::Admitted { .. }
    ));
    let reply = tokio::time::timeout(Duration::from_secs(2), fixture.outcomes.recv())
        .await
        .unwrap()
        .unwrap();
    let cmaeg::delivery::intents::DeliveryCommand::DurableReply(notice) = &reply else {
        panic!("expected a durable timeout notice")
    };
    assert_eq!(
        notice.message.text.as_deref(),
        Some(cmaeg::DeliveryConfig::default().failure_text.as_str())
    );
    crate::routed_harness::confirm_delivery(reply).await;
    let state = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let state = fixture.cma.routed_phase(&fixture.keys, "pending").await;
            if state["timeout_settled"] == true {
                return state;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(fixture.fake.log().is_empty());
    assert_eq!(state["timed_out"], true);
    assert!(matches!(
        fixture.runner.launch(request).await,
        LaunchOutcome::Admitted { .. }
    ));
    assert!(fixture.fake.log().is_empty());
    assert!(fixture.outcomes.try_recv().is_err());
}
