use super::*;

#[tokio::test]
async fn native_whatsapp_reaction_named_consumers_cannot_use_another_consumers_reference() {
    let (app, graph) = fixture_for(true).await;
    let reference = reference(&app).await;
    let default_caller = AgentCaller {
        key_hash: *app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await
            .unwrap()
            .consumer_key_hash(None)
            .unwrap(),
    };
    assert!(app
        .state
        .set_message_reaction(default_caller, &reference, "foreign", request("👍"))
        .await
        .is_err());
    assert!(graph.calls.lock().unwrap().is_empty());
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "own", request("👍"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "confirmed"
    );
}

#[tokio::test]
async fn native_whatsapp_reaction_wrong_actor_thread_source_and_stale_events_issue_no_reference() {
    for defect in 0..5 {
        let (mut app, graph) = fixture().await;
        match defect {
            0 => app.activity.actor.id = "447700900999".into(),
            1 => app.activity.conversation.kind = ConversationKind::Group,
            2 => app.activity.conversation.thread_id = Some("thread".into()),
            3 => app.activity.source = SourceKind::Custom,
            4 => {
                app.activity.occurred_at = (time::OffsetDateTime::now_utc()
                    - time::Duration::days(31))
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap()
            }
            _ => unreachable!(),
        }
        app.event.activity_sha256 = Some(activity_digest(&app.activity));
        let channel = app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await
            .unwrap();
        assert!(
            whatsapp_authority::issue(&channel, &app.event, &app.activity, &app.state.keys)
                .is_none()
        );
        assert!(graph.calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_whatsapp_reaction_concurrent_keys_send_once() {
    let (app, graph) = fixture().await;
    let reference = reference(&app).await;
    graph.delay_ms.store(75, Ordering::SeqCst);
    let first =
        app.state
            .set_message_reaction(app.caller(), &reference, "parallel-one", request("👍"));
    let second =
        app.state
            .set_message_reaction(app.caller(), &reference, "parallel-two", request("❤️"));
    let (first, second) = tokio::join!(first, second);
    let outcomes = [
        first.unwrap().delivery.kind(),
        second.unwrap().delivery.kind(),
    ];
    assert!(outcomes.contains(&"confirmed") && outcomes.contains(&"unknown"));
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_reaction_rotation_remint_replays_stable_receipt() {
    let (mut app, graph) = fixture().await;
    let original = reference(&app).await;
    let first = app
        .state
        .set_message_reaction(app.caller(), &original, "stable", request("👍"))
        .await
        .unwrap();
    app.definition
        .secrets
        .whatsapp
        .as_mut()
        .unwrap()
        .access_token = Secret::new("rotated-fixture-access");
    definition_fixture::replace_default_credential(
        &mut app.definition,
        Some("rotated-fixture-provider"),
    );
    app.replace();
    app.restart();
    assert!(app
        .state
        .set_message_reaction(app.caller(), &original, "stale", request("👍"))
        .await
        .is_err());
    let renewed = reference(&app).await;
    assert_ne!(original, renewed);
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &renewed, "stable", request("👍"))
            .await
            .unwrap(),
        first
    );
    let conflict = app
        .state
        .set_message_reaction(app.caller(), &renewed, "stable", request("❤️"))
        .await
        .unwrap_err();
    assert_eq!(conflict.code, cmaeg_core::problem::ProblemCode::Conflict);
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_reaction_changed_original_source_or_provider_cannot_remint() {
    for defect in 0..3 {
        let (mut app, graph) = fixture().await;
        reference(&app).await;
        match defect {
            0 => {
                let cmaeg_core::channel::Source::Whatsapp { admission, .. } =
                    &mut app.definition.sources[0]
                else {
                    panic!()
                };
                *admission = cmaeg_core::channel::AdmissionPolicy::Allowlist {
                    sender_ids: vec!["447700900123".into()],
                };
            }
            1 => definition_fixture::replace_default_binding(
                &mut app.definition,
                "replacement-provider".parse().unwrap(),
            ),
            2 => definition_fixture::replace_default_credential(&mut app.definition, None),
            _ => unreachable!(),
        }
        app.replace();
        app.restart();
        assert!(
            context(&app).await.received_message.is_none(),
            "defect {defect}"
        );
        assert!(graph.calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_whatsapp_reaction_both_context_paths_require_retained_binding_and_preserve_context()
{
    let (mut app, graph) = fixture().await;
    let original = EventRef::seal(&app.event, &app.state.keys).unwrap();
    assert!(app
        .state
        .context(app.caller(), &original)
        .await
        .unwrap()
        .received_message
        .is_some());
    app.event.partition_key.push_str(":unbound");
    let unbound = EventRef::seal(&app.event, &app.state.keys).unwrap();
    for view in [
        app.state.context(app.caller(), &unbound).await.unwrap(),
        app.state
            .verify_context(app.caller(), &unbound, app.activity.clone())
            .await
            .unwrap(),
    ] {
        assert!(view.received_message.is_none());
        assert!(view.activity_verified);
        assert!(!serde_json::to_value(view)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("received_message"));
    }
    assert!(graph.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn native_whatsapp_reaction_short_reference_does_not_shorten_receipt_or_uncertainty_ttl() {
    for uncertain in [false, true] {
        let (mut app, graph) = fixture().await;
        let original = reference(&app).await;
        let payload = original.open(&app.state.keys).unwrap().payload;
        let authority = payload.whatsapp_reaction.as_ref().unwrap();
        let full_expiry =
            authority.received_at + cmaeg_core::seal::whatsapp_reaction::MAX_REACTION_AGE;
        assert!(authority.expires_at < full_expiry);
        graph.uncertain.store(uncertain, Ordering::SeqCst);
        let first = app
            .state
            .set_message_reaction(app.caller(), &original, "retained", request("👍"))
            .await
            .unwrap();
        let retained = app
            .backend
            .records()
            .into_iter()
            .filter_map(|(id, row)| {
                let opened =
                    cmaeg_core::seal::open_interaction(&app.state.keys, &id, &row.blob).ok()?;
                serde_json::from_slice::<Value>(&opened.payload).ok()
            })
            .collect::<Vec<_>>();
        for kind in [
            "whatsapp_received_reaction_v1",
            "whatsapp_received_mutation_v1",
        ] {
            let record = retained.iter().find(|row| row["kind"] == kind).unwrap();
            assert_eq!(record["expires_at"], full_expiry);
        }
        // A second configured channel receives the same physical user message.
        // Its independently admitted context expires after the first context.
        let first_expiry = app.event.expires_at;
        app.definition.record_id = uuid::Uuid::new_v4().to_string().parse().unwrap();
        app.event.record_id = app.definition.record_id.clone();
        let pointer = cmaeg_core::seal::ChannelPointer {
            v: 1,
            record_id: app.definition.record_id.clone(),
            record_url: app
                .state
                .resolver
                .record_client()
                .record_url(app.definition.record_id.as_str())
                .unwrap()
                .to_string(),
        };
        app.event.channel_id = pointer.seal_id(&app.state.keys).unwrap();
        app.event.partition_key = app.activity.partition_key(&app.definition.partition);
        app.event.conversation_id = cmaeg_core::ids::ConversationId::derive(
            &app.state.keys,
            &app.event.channel_id,
            app.definition.partition.version,
            &app.event.partition_key,
        );
        app.event.expires_at = first_expiry + 60;
        app.activity.routing = None;
        app.event.activity_sha256 = Some(activity_digest(&app.activity));
        app.replace();
        let channel = app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await
            .unwrap();
        let launch = crate::ingress::launch::LaunchRequest {
            channel,
            activity: app.activity.clone(),
            conversation_id: app.event.conversation_id.clone(),
            event_ref: EventRef::seal(&app.event, &app.state.keys).unwrap(),
            idempotency_key: cmaeg_core::ids::IdempotencyKey::from_event(&app.activity.event_id),
            received_at: std::time::Instant::now(),
            trace: tracing::Span::none(),
            timing: None,
            consumer: None,
        };
        (app.activity, app.event) = crate::turns::routed::bind_received_message_fixture(
            app.state.resolver.record_client(),
            app.state.keys.clone(),
            &launch,
            None,
        )
        .await;
        let later = reference(&app).await;
        assert!(
            later
                .open(&app.state.keys)
                .unwrap()
                .payload
                .whatsapp_reaction
                .unwrap()
                .expires_at
                > first_expiry
        );
        app.backend.expire_at(first_expiry + 1);
        app.restart();
        graph.uncertain.store(false, Ordering::SeqCst);
        assert_eq!(
            app.state
                .set_message_reaction(app.caller(), &original, "retained", request("👍"))
                .await
                .unwrap(),
            first
        );
        if uncertain {
            assert_eq!(
                app.state
                    .set_message_reaction(app.caller(), &later, "another", request("❤️"))
                    .await
                    .unwrap()
                    .delivery
                    .kind(),
                "unknown"
            );
        }
        assert_eq!(graph.calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn native_whatsapp_reaction_source_age_and_event_expiry_are_independent_bounds() {
    let (mut app, _) = fixture().await;
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    let current = now();
    for (age, event_expiry, expected) in [
        (30 * 86400 + 1, current + 600, false),
        (30 * 86400, current + 600, false),
        (30 * 86400 - 120, current + 600, true),
        (60, current, false),
        (-60, current + 600, false),
    ] {
        app.activity.occurred_at = time::OffsetDateTime::from_unix_timestamp(current - age)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        app.event.activity_sha256 = Some(activity_digest(&app.activity));
        app.event.expires_at = event_expiry;
        let issued =
            whatsapp_authority::issue(&channel, &app.event, &app.activity, &app.state.keys);
        assert_eq!(
            issued.is_some(),
            expected,
            "age {age}, expiry {event_expiry}"
        );
        if let Some(issued) = issued {
            assert_eq!(
                issued
                    .open(&app.state.keys)
                    .unwrap()
                    .payload
                    .whatsapp_reaction
                    .unwrap()
                    .expires_at,
                current + 120
            );
        }
    }
}

#[tokio::test]
async fn native_whatsapp_reaction_discovery_uses_its_own_issuance_flag() {
    let (mut app, graph) = fixture().await;
    app.state.lark_effects_issuance_enabled = false;
    let tools = crate::mcp::catalog::view(&app.state);
    let effect = tools
        .iter()
        .find(|tool| tool.name == "setMessageReaction")
        .unwrap();
    assert!(effect
        .description
        .contains("received native Telegram, Discord, WhatsApp, Lark or Feishu user message"));
    assert!(tools
        .iter()
        .any(|tool| tool.name == "readMessageCapabilities"));
    app.state.whatsapp_reactions = Some(Arc::new(WhatsappReactionsClient::new(
        crate::whatsapp::Client::production()
            .unwrap()
            .with_transport(graph),
        false,
    )));
    assert!(!crate::mcp::catalog::view(&app.state)
        .iter()
        .any(|tool| tool.name == "setMessageReaction"));
}

#[tokio::test]
async fn native_whatsapp_reaction_metadata_timeout_preserves_verified_context() {
    let (app, graph) = fixture().await;
    reference(&app).await; // Warm ordinary event authorization before delaying metadata reads.
    app.backend.get_delay_ms.store(2500, Ordering::SeqCst);
    let started = std::time::Instant::now();
    let view = context(&app).await;
    assert!(view.activity_verified);
    assert!(view.received_message.is_none());
    assert!(started.elapsed() < Duration::from_secs(4));
    app.backend.get_delay_ms.store(0, Ordering::SeqCst);
    assert!(context(&app).await.received_message.is_some());
    assert!(graph.calls.lock().unwrap().is_empty());
}
