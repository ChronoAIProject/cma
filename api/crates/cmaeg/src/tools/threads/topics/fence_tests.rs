use super::*;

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
async fn topic_mcp_close_and_reopen_share_rest_replay_and_gate() {
    let (mut app, telegram) = fixture(true, -100, 123).await;
    for action in ["close", "reopen"] {
        let response = reqwest::Client::new().post(format!("{}/mcp", app.base)).bearer_auth(&app.key)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"manageThread","arguments":{"request":{"target":app.target(),"action":action},"idempotency_key":action}}}))
            .send().await.unwrap();
        let result = body(response).await;
        assert!(result.to_string().contains("confirmed"), "{result}");
        assert_eq!(
            body(app.manage(app.target(), action, action).await).await["outcome"]["status"],
            "confirmed"
        );
    }
    assert_eq!(telegram.writes().len(), 2);
    app.state.telegram_topics = None;
    app.mount().await;
    assert!(!crate::mcp::catalog::view(&app.state)
        .iter()
        .any(|tool| tool.name == "manageThread"));
    assert_eq!(
        app.manage(app.target(), "close", "disabled").await.status(),
        403
    );
    assert_eq!(telegram.writes().len(), 2);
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

#[tokio::test]
async fn topic_missing_custody_expiry_and_optional_store_refuse_before_platform_io() {
    for defect in ["source", "owner", "consumer", "bot", "expired", "store"] {
        let (mut app, telegram) = fixture(true, -100, 123).await;
        match defect {
            "source" => {
                app.definition.sources.clear();
                app.save();
            }
            "owner" => {
                app.definition.owner.subject = "other-owner".into();
                app.save();
            }
            "consumer" => app.event.consumer = None,
            "bot" => {
                if let ReplyAddress::Telegram { bot_id, .. } = &mut app.event.reply {
                    *bot_id = "78".into();
                }
            }
            "expired" => app.event.expires_at = now() - 1,
            "store" => {
                app.state.resolver = crate::channels::resolver::ChannelResolver::new(
                    Arc::new(
                        crate::records::RecordClient::new(&app.backend.base_url, "cma-service")
                            .unwrap(),
                    ),
                    app.state.keys.clone(),
                    Default::default(),
                );
                app.mount().await;
            }
            _ => unreachable!(),
        }
        assert!(
            !app.manage(app.target(), "close", defect)
                .await
                .status()
                .is_success(),
            "{defect}"
        );
        assert!(telegram.0.lock().unwrap().calls.is_empty(), "{defect}");
        if defect == "store" {
            let channel = app
                .state
                .resolver
                .resolve_current(app.event.channel_id.as_str())
                .await
                .unwrap();
            assert!(app
                .state
                .topic_capabilities(caller(&app), &app.event, &channel)
                .await
                .is_none());
        }
    }
}

#[tokio::test]
async fn telegram_validates_names_on_non_rename_actions_before_dispatch() {
    let (app, telegram) = fixture(false, -100, 123).await;
    for action in ["close", "reopen"] {
        for name in [json!("Not allowed"), Value::Null] {
            let response = reqwest::Client::new()
                .post(format!("{}/v1/thread-operations", app.base))
                .bearer_auth(&app.key)
                .header("idempotency-key", "invalid-name")
                .json(&json!({"target":app.target(),"action":action,"name":name}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 400, "{action}");
        }
    }
    assert!(telegram.0.lock().unwrap().calls.is_empty());
}
