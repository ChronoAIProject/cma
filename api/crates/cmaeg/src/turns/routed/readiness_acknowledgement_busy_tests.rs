use super::*;

#[tokio::test]
async fn funding_preparation_outage_retries_with_original_put_before_terminal_refusal() {
    let setup = Setup::with_request(supported(), request(ACK_WINDOW_MS, true)).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.conversation_status = 503;
        memory.config.conversation_retry_after = Some("5");
        memory.config.conversation_problem = Some(
            json!({"error": {
                "type": "server_error", "code": "sandbox_funding_unavailable",
                "message": "Synthetic funding outage.", "param": null,
                "reason_code": "funding_unavailable", "retryable": true,
                "account_ref": null, "standing_revision": null, "top_up_url": null
            }})
            .to_string(),
        );
    }
    let (runner, _, work) = preparation_executor(&setup, &http);
    let runner = runner.with_preparation_acknowledgement(false);
    let Disposition::Retry(delay) = runner.execute(&work).await else {
        panic!("an unadmitted funding outage must retry");
    };
    assert_eq!(delay, Duration::from_secs(5));
    assert_eq!(stored(&setup).await.phase, Phase::Pending);
    assert_eq!(http.seen().len(), 1);

    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.conversation_status = 402;
        memory.config.conversation_retry_after = None;
        memory.config.conversation_problem = Some(json!({"error": {
            "type": "invalid_request_error", "code": "sandbox_funding_restricted",
            "message": "Synthetic funding restriction.", "param": null,
            "reason_code": "buffer_exceeded", "retryable": false,
            "account_ref": "synthetic-account", "standing_revision": "42",
            "top_up_url": "https://identity.example/billing/top-up?return_to=https%3A%2F%2Fcma.example%2Fusage%3Fbilling_return%3D1"
        }}).to_string());
    }
    setup
        .server
        .memory
        .clock
        .fetch_add(delay.as_secs() as i64, Ordering::SeqCst);
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    let phase = stored(&setup).await.phase;
    assert!(matches!(phase, Phase::Refused { ref code } if code == "sandbox_funding_restricted"));
    assert!(matches!(runner.execute(&work).await, Disposition::Settled));
    assert_eq!(stored(&setup).await.phase, phase);
    let seen = http.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|request| request.method == "PUT"));
    assert_eq!(seen[0].uri, seen[1].uri);
    assert_eq!(seen[0].body, seen[1].body);
}

#[tokio::test]
async fn repeated_busy_conversation_preparation_sends_one_due_acknowledgement() {
    for delay in [Duration::ZERO, Duration::from_millis(20)] {
        assert_busy_preparation(delay).await;
    }
}

async fn assert_busy_preparation(delay: Duration) {
    let setup = Setup::with_request(supported(), request(ACK_WINDOW_MS, true)).await;
    let http = HttpServer::start().await;
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.conversation_status = 409;
        memory.config.conversation_problem =
            Some(json!({"status":409,"code":"binding_not_ready"}).to_string());
        memory.config.conversation_delay = delay;
    }
    let (runner, mut sends, work) = preparation_executor(&setup, &http);
    for _ in 0..2 {
        assert!(matches!(runner.execute(&work).await, Disposition::Retry(_)));
        assert!(sends.try_recv().is_err());
    }

    setup.server.memory.clock.fetch_add(2, Ordering::SeqCst);
    let (flag_off, mut off_sends, _) = preparation_executor(&setup, &http);
    assert!(matches!(
        flag_off
            .with_preparation_acknowledgement(false)
            .execute(&work)
            .await,
        Disposition::Retry(_)
    ));
    assert!(off_sends.try_recv().is_err());

    let (restarted, mut retry_sends, work) = preparation_executor(&setup, &http);
    // A Busy PUT can return while the acknowledgement is still reading its claim.
    setup.server.memory.delay_ms.store(50, Ordering::SeqCst);
    let (result, ()) = tokio::join!(runner.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_millis(1500), command(&mut sends))
            .await
            .expect("busy preparation must let the due acknowledgement finish");
        assert_eq!(reply.source, ReplySource::Acknowledgement);
        assert_eq!(
            reply.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        let requests = http.seen();
        assert_eq!(requests.len(), 4);
        assert!(requests.iter().all(|request| request.method == "PUT"));
        assert!(matches!(
            restarted.execute(&work).await,
            Disposition::Retry(_)
        ));
        assert!(retry_sends.try_recv().is_err());
        assert_eq!(http.seen().len(), requests.len());
        let _permit = reply.gate.attempt().await.expect("live send authority");
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("progress".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Retry(_)));
    setup.server.memory.delay_ms.store(0, Ordering::SeqCst);

    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Retry(_)
    ));
    assert!(retry_sends.try_recv().is_err());
    assert_eq!(stored(&setup).await.phase, Phase::Pending);

    http.memory.lock().unwrap().config.conversation_status = 201;
    cold_provider(&http);
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Retry(_)
    ));
    assert!(retry_sends.try_recv().is_err());
    {
        let mut memory = http.memory.lock().unwrap();
        memory.config.post_status = 200;
        memory.config.replay_frames = Some(frames());
        memory.config.mirror_replay_metadata = true;
    }
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    let (result, ()) = tokio::join!(restarted.execute(&work), async {
        let reply = tokio::time::timeout(Duration::from_secs(2), command(&mut retry_sends))
            .await
            .expect("the original message receives its final answer");
        assert_eq!(reply.source, ReplySource::Stream);
        assert_eq!(
            reply.event,
            model::delivery_event(&setup.plan, setup.target())
        );
        assert_eq!(reply.message.text.as_deref(), Some("hello world"));
        reply
            .receipt
            .send(receipt_for(DeliveryOutcome::Confirmed {
                platform_message_id: Some("answer".into()),
            }))
            .unwrap();
    });
    assert!(matches!(result, Disposition::Settled));
    assert!(matches!(
        restarted.execute(&work).await,
        Disposition::Settled
    ));
    assert!(retry_sends.try_recv().is_err());
    let posts = http
        .seen()
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect::<Vec<_>>();
    assert_eq!(posts.len(), 2);
    assert!(posts[0].idempotency.is_some());
    assert_eq!(posts[0].idempotency, posts[1].idempotency);
    assert_eq!(posts[0].body, posts[1].body);
}
