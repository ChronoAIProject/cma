use super::*;

#[tokio::test]
async fn uncertain_creation_keeps_chat_fence_across_keys_restart_and_event_expiry() {
    for failure in ["upstream", "malformed", "timeout", "lost_receipt"] {
        let (mut app, telegram) = fixture_create(false, true).await;
        match failure {
            "upstream" => {
                telegram
                    .0
                    .lock()
                    .unwrap()
                    .overrides
                    .insert("createForumTopic".into(), (500, json!({"ok":false})));
            }
            "malformed" => {
                telegram.0.lock().unwrap().overrides.insert("createForumTopic".into(),(200,json!({"ok":true,"result":{"message_thread_id":1,"name":"Uncertain","icon_color":1}})));
            }
            "timeout" => {
                let mut client = client(&telegram);
                client.budget = Duration::from_millis(400);
                app.state.telegram_topics = Some(Arc::new(client));
                telegram.0.lock().unwrap().delay = Duration::from_secs(1);
                app.mount().await;
            }
            "lost_receipt" => {
                let fail = app.backend.fail_put.clone();
                telegram.0.lock().unwrap().write_hook = Some(Box::new(move || {
                    fail.store(true, std::sync::atomic::Ordering::SeqCst)
                }));
            }
            _ => unreachable!(),
        }
        assert_eq!(
            body(create(&app, json!({"name":"Uncertain"}), "first").await).await["outcome"]
                ["status"],
            "unknown",
            "{failure}"
        );
        app.backend
            .fail_put
            .store(false, std::sync::atomic::Ordering::SeqCst);
        telegram.0.lock().unwrap().overrides.clear();
        telegram.0.lock().unwrap().delay = Duration::ZERO;
        app.state.telegram_topics = Some(Arc::new(client(&telegram)));
        app.mount().await;
        let calls = telegram.0.lock().unwrap().calls.len();
        for (key, name) in [("first", "Uncertain"), ("new-key", "Different")] {
            assert_eq!(
                body(create(&app, json!({"name":name}), key).await).await["outcome"]["status"],
                "unknown"
            );
        }
        assert_eq!(telegram.0.lock().unwrap().calls.len(), calls);
        assert_eq!(telegram.writes().len(), 1);
        app.backend.expire_at(app.event.expires_at + 1);
        let store =
            ledger::Store::telegram(app.state.resolver.record_client(), app.state.keys.clone());
        assert!(store
            .acquire_topic_creation("77", "-100", &app.definition.owner.subject)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .acquire_topic_creation("77", "-200", &app.definition.owner.subject)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .acquire_topic("77", "-100", "123", &app.definition.owner.subject)
            .await
            .unwrap()
            .is_some());
    }
}

#[tokio::test]
async fn concurrent_and_cancelled_creation_cannot_dispatch_a_second_topic() {
    let (app, telegram) = fixture_create(true, false).await;
    let dispatched = Arc::new(tokio::sync::Notify::new());
    let signal = dispatched.clone();
    telegram.0.lock().unwrap().write_hook = Some(Box::new(move || signal.notify_one()));
    telegram.0.lock().unwrap().delay = Duration::from_secs(10);
    let state = app.state.clone();
    let reference = app.reference();
    let caller = caller(&app);
    let first = tokio::spawn(async move {
        state
            .create_event_thread(
                caller,
                &reference,
                CreateThreadRequest {
                    name: "One topic".into(),
                    auto_archive_duration: None,
                },
                "first",
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), dispatched.notified())
        .await
        .unwrap();
    assert_eq!(
        body(create(&app, json!({"name":"Concurrent topic"}), "second").await).await["outcome"]
            ["status"],
        "unknown"
    );
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    telegram.0.lock().unwrap().delay = Duration::ZERO;
    for (key, name) in [("first", "One topic"), ("third", "Another topic")] {
        assert_eq!(
            body(create(&app, json!({"name":name}), key).await).await["outcome"]["status"],
            "unknown"
        );
    }
    assert_eq!(telegram.writes().len(), 1);
}

#[tokio::test]
async fn confirmed_creation_after_custody_revocation_does_not_issue_fresh_authority() {
    let (app, telegram) = fixture_create(true, true).await;
    let mut definition = app.definition.clone();
    let Source::Telegram { topic_creation, .. } = &mut definition.sources[0] else {
        panic!()
    };
    *topic_creation = false;
    let backend = app.backend.clone();
    let keys = app.state.keys.clone();
    telegram.0.lock().unwrap().write_hook = Some(Box::new(move || {
        backend.seed(
            definition.record_id.as_str(),
            &definition.owner.subject,
            seal_blob(
                &keys,
                &serde_json::to_vec(&definition.to_blob_json()).unwrap(),
            )
            .unwrap(),
        );
    }));
    let result =
        body(create(&app, json!({"name":"Created before revocation"}), "create").await).await;
    assert_eq!(result["outcome"]["status"], "confirmed");
    assert!(result.get("thread").is_none());
    assert_eq!(telegram.writes().len(), 1);
}
