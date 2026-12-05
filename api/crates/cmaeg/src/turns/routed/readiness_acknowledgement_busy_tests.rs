use super::*;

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
