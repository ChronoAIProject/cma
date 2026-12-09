use super::*;

#[tokio::test]
async fn unknown_write_survives_new_keys_restart_and_expiry_without_duplicate_effects() {
    let (mut app, telegram) = fixture(false, -100, 123).await;
    telegram
        .0
        .lock()
        .unwrap()
        .overrides
        .insert("closeForumTopic".into(), (500, json!({"ok":false})));
    let first = body(app.manage(app.target(), "close", "unknown").await).await;
    assert_eq!(first["outcome"]["status"], "unknown");
    telegram.0.lock().unwrap().overrides.clear();
    app.state.telegram_topics = Some(Arc::new(TelegramTopics::new(Arc::new(
        TelegramClient::production(Duration::from_secs(1))
            .unwrap()
            .with_transport(telegram.clone()),
    ))));
    app.mount().await;
    assert_eq!(
        body(app.manage(app.target(), "close", "unknown").await).await,
        first
    );
    assert_eq!(
        body(app.manage(app.target(), "reopen", "another-key").await).await["outcome"]["status"],
        "unknown"
    );
    assert_eq!(telegram.writes().len(), 1);
    app.backend.expire_at(app.event.expires_at + 1);
    let records = app.backend.records();
    let fences: Vec<_> = records
        .iter()
        .filter(|(id, row)| {
            cmaeg_core::seal::open_interaction(&app.state.keys, id, &row.blob)
                .ok()
                .and_then(|v| serde_json::from_slice::<Value>(&v.payload).ok())
                .is_some_and(|v| v["kind"] == "telegram_topic_fence_v1")
        })
        .collect();
    assert_eq!(fences.len(), 1);
    let store = ledger::Store::telegram(app.state.resolver.record_client(), app.state.keys.clone());
    assert!(store
        .acquire_topic("77", "-100", "123", &app.definition.owner.subject)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn persistent_fence_includes_chat_local_topic_and_blocks_concurrent_opposite_actions() {
    let (app, telegram) = fixture(false, -100, 123).await;
    let store = ledger::Store::telegram(app.state.resolver.record_client(), app.state.keys.clone());
    let owner = &app.definition.owner.subject;
    let held = store
        .acquire_topic("77", "-100", "123", owner)
        .await
        .unwrap()
        .unwrap();
    assert!(store
        .acquire_topic("77", "-100", "123", owner)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .acquire_topic("77", "-200", "123", owner)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        body(app.manage(app.target(), "reopen", "held").await).await["outcome"]["status"],
        "unknown"
    );
    assert!(telegram.0.lock().unwrap().calls.is_empty());
    store.release(held).await.unwrap();
    assert_eq!(
        body(app.manage(app.target(), "close", "free").await).await["outcome"]["status"],
        "confirmed"
    );
}

#[tokio::test]
async fn topic_deadline_or_lost_receipt_keeps_fence_across_restart() {
    for lost_receipt in [false, true] {
        let (mut app, telegram) = fixture(false, -100, 123).await;
        if lost_receipt {
            let fail = app.backend.fail_put.clone();
            telegram.0.lock().unwrap().write_hook = Some(Box::new(move || {
                fail.store(true, std::sync::atomic::Ordering::SeqCst)
            }));
        } else {
            let mut client = TelegramTopics::new(Arc::new(
                TelegramClient::production(Duration::from_secs(1))
                    .unwrap()
                    .with_transport(telegram.clone()),
            ));
            client.budget = Duration::from_millis(400);
            app.state.telegram_topics = Some(Arc::new(client));
            telegram.0.lock().unwrap().delay = Duration::from_secs(1);
            app.mount().await;
        }
        assert_eq!(
            body(app.manage(app.target(), "close", "first").await).await["outcome"]["status"],
            "unknown"
        );
        app.backend
            .fail_put
            .store(false, std::sync::atomic::Ordering::SeqCst);
        telegram.0.lock().unwrap().delay = Duration::ZERO;
        app.state.telegram_topics = Some(Arc::new(TelegramTopics::new(Arc::new(
            TelegramClient::production(Duration::from_secs(1))
                .unwrap()
                .with_transport(telegram.clone()),
        ))));
        app.mount().await;
        assert_eq!(
            body(app.manage(app.target(), "reopen", "other-key").await).await["outcome"]["status"],
            "unknown"
        );
        assert_eq!(telegram.writes().len(), 1);
    }
}
