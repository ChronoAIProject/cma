use super::*;

#[tokio::test]
async fn refused_revoking_bind_keeps_dispatch_and_corrected_mutations_available() {
    for custody in [false, true] {
        for status in [
            axum::http::StatusCode::BAD_REQUEST,
            axum::http::StatusCode::CONFLICT,
        ] {
            let (fixture, mut state, mut body, created) = setup(custody).await;
            let recording = Arc::get_mut(&mut state.sender_stop).unwrap().recording();
            body["credentials"]["discord_bot_token"] = "fixture-replacement".into();
            *fixture.peer.refuse_bind.lock().unwrap() = Some(status);
            let creator = owner("alice", false);
            assert!(matches!(
                update(&state, &creator, &created.channel_id,
                    fixture.update(&body, created.version, "Rotate")).await,
                Err(ManagementError::Provider(ProviderError::Rejected { status: actual, .. }))
                    if actual == status.as_u16()
            ));
            let current = load(&state, &creator, &created.channel_id).await.unwrap();
            assert_dispatchable(&state, &current.definition, current.record.version);
            assert!(recording.stages.lock().unwrap().is_empty());
            *fixture.peer.refuse_bind.lock().unwrap() = None;
            let retried = update(
                &state,
                &creator,
                &created.channel_id,
                fixture.update(&body, created.version, "Rotate"),
            )
            .await;
            if custody {
                let consumer = current.definition.consumer(None).unwrap();
                assert_eq!(
                    current.definition.mutation.as_ref().unwrap().effect,
                    Some(format!(
                        "bind:{}:{}",
                        consumer.provider.slug, consumer.provider.binding_id
                    ))
                );
                assert!(matches!(retried, Err(ManagementError::Conflict { .. })));
                assert!(matches!(
                    update(
                        &state,
                        &creator,
                        &created.channel_id,
                        fixture.update(&body, created.version, "Corrected")
                    )
                    .await,
                    Err(ManagementError::Conflict { .. })
                ));
                assert_dispatchable(&state, &current.definition, current.record.version);
                assert!(recording.stages.lock().unwrap().is_empty());
                continue;
            }
            let updated = retried.unwrap();
            assert_dispatchable(&state, &updated.definition, updated.record.version);
            let corrected = update(
                &state,
                &creator,
                &created.channel_id,
                fixture.update(&body, updated.record.version, "Corrected"),
            )
            .await
            .unwrap();
            delete(
                &state,
                &creator,
                &created.channel_id,
                corrected.record.version,
            )
            .await
            .unwrap();
        }
    }

    let (fixture, mut state, mut body, created) = setup(true).await;
    state.channel_update_receipts_enabled = true;
    let recording = Arc::get_mut(&mut state.sender_stop).unwrap().recording();
    body["credentials"]["discord_bot_token"] = "fixture-replacement".into();
    let creator = owner("alice", false);
    let original_calls = fixture.peer.calls.lock().unwrap().len();
    let replay = crate::channels::update_replay::Replay::new("oversized-receipt", body.clone());
    let render = |_: &ChannelDefinition, _| Ok(json!({"padding": "x".repeat(12 * 1024)}));
    assert!(matches!(
        update_with_receipt(
            &state,
            &creator,
            &created.channel_id,
            fixture.update(&body, created.version, "Rotate"),
            Some((&replay, &render))
        )
        .await,
        Err(ManagementError::Invalid(error))
            if error.pointer == "/headers/Idempotency-Key"
                && error.message == "channel update receipt capacity exceeded"
    ));
    assert_eq!(fixture.peer.calls.lock().unwrap().len(), original_calls);
    let current = load(&state, &creator, &created.channel_id).await.unwrap();
    assert_eq!(current.record.version, created.version);
    assert!(current.definition.mutation.is_none());
    assert_dispatchable(&state, &current.definition, current.record.version);
    assert!(recording.stages.lock().unwrap().is_empty());
    let corrected = update(
        &state,
        &creator,
        &created.channel_id,
        fixture.update(&body, created.version, "Corrected"),
    )
    .await
    .unwrap();
    assert_dispatchable(&state, &corrected.definition, corrected.record.version);
    delete(
        &state,
        &creator,
        &created.channel_id,
        corrected.record.version,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn conflicting_revoking_put_does_not_close_a_held_update() {
    let (fixture, state, mut body, created) = setup(true).await;
    body["credentials"]["discord_bot_token"] = "fixture-replacement".into();
    let held = fixture.update(&body, created.version, "Held");
    reserve_update(&state, &created, &held).await;
    let creator = owner("alice", false);
    assert!(matches!(
        update(
            &state,
            &creator,
            &created.channel_id,
            fixture.update(&body, created.version, "Conflicting")
        )
        .await,
        Err(ManagementError::Conflict { .. })
    ));
    let current = load(&state, &creator, &created.channel_id).await.unwrap();
    assert_dispatchable(&state, &current.definition, current.record.version);
    let updated = update(&state, &creator, &created.channel_id, held)
        .await
        .unwrap();
    assert_dispatchable(&state, &updated.definition, updated.record.version);
    delete(
        &state,
        &creator,
        &created.channel_id,
        updated.record.version,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn conflicting_delete_does_not_claim_closing_or_brick_held_update_retry() {
    for legacy in [false, true] {
        let (fixture, state, mut body, mut created) = setup(true).await;
        if legacy {
            created.definition.creation = None;
            created.version = state
                .records
                .put(
                    &created.record_id,
                    &created.definition.owner.subject,
                    &seal_definition(&state.master_keys, &created.definition).unwrap(),
                    Some(created.version),
                )
                .await
                .unwrap();
        }
        body["credentials"]["discord_bot_token"] = "fixture-replacement".into();
        let held = fixture.update(&body, created.version, "Held");
        reserve_update(&state, &created, &held).await;
        let creator = owner("alice", false);
        let result = if legacy {
            delete_legacy(&state, &creator, &created.record_id, created.version).await
        } else {
            delete(&state, &creator, &created.channel_id, created.version).await
        };
        assert!(matches!(result, Err(ManagementError::Conflict { .. })));
        let current = load(&state, &creator, &created.channel_id).await.unwrap();
        assert_dispatchable(&state, &current.definition, current.record.version);
        let updated = update(&state, &creator, &created.channel_id, held)
            .await
            .unwrap();
        assert_dispatchable(&state, &updated.definition, updated.record.version);
        delete(
            &state,
            &creator,
            &created.channel_id,
            updated.record.version,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn unkeyed_lost_publication_ack_recovers_on_stale_put_and_preserves_version_floor() {
    for receipts_enabled in [false, true] {
        let (fixture, mut state, mut body, created) = setup(true).await;
        state.channel_update_receipts_enabled = receipts_enabled;
        body["credentials"]["discord_bot_token"] = "fixture-replacement".into();
        let request = fixture.update(&body, created.version, "Rotate");
        let reservation = reserve_update(&state, &created, &request).await;
        let closed = state
            .sender_stop
            .close_channel(&created.definition, created.version, operation("lost-ack"))
            .await
            .unwrap();
        let creator = owner("alice", false);
        // Reservation writes advance storage too; an unpublished intent must stay closed.
        let held = load(&state, &creator, &created.channel_id).await.unwrap();
        assert!(held.record.version > created.version);
        assert!(state.sender_stop.is_closing(&created.definition));
        let (_, published_version) = reservation
            .publish(&state.records, &state.master_keys, &reservation.desired)
            .await
            .unwrap();
        drop(closed);
        assert!(matches!(
            update(&state, &creator, &created.channel_id, request).await,
            Err(ManagementError::Conflict { .. })
        ));
        assert_dispatchable(&state, &reservation.desired, published_version);
        assert!(state
            .sender_stop
            .begin_dispatch(
                &created.definition,
                published_version - 1,
                operation("stale")
            )
            .is_err());
        let corrected = update(
            &state,
            &creator,
            &created.channel_id,
            fixture.update(&body, published_version, "Corrected"),
        )
        .await
        .unwrap();
        delete(
            &state,
            &creator,
            &created.channel_id,
            corrected.record.version,
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn retired_binding_prune_retries_sender_stop_before_removing_the_channel() {
    use crate::providers::{ProviderClient, ProviderRegistry};
    use axum::{routing::get, Json, Router};

    let (_fixture, mut state, _, created) = setup(false).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let provider = Router::new().route(
        "/api/v1/cmaeg/bindings/{id}",
        get(|| async { Json(json!({"state":"retired"})) }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let registry = json!([{"slug":"cma_codex","kind":"responses_http","base_url":endpoint,
        "max_inflight":2,"paths":{"agent_card":"/card","binding":"/api/v1/cmaeg/bindings/{binding_id}",
        "conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}","responses":"/responses"}}]);
    state.providers = Arc::new(
        ProviderClient::new(
            ProviderRegistry::parse(&registry.to_string()).unwrap(),
            Duration::from_secs(1),
            Duration::from_secs(2),
            2,
        )
        .unwrap(),
    );
    let recording = Arc::get_mut(&mut state.sender_stop).unwrap().recording();
    *recording.fail.lock().unwrap() = Some(ReceiptRecorded);
    let creator = owner("alice", false);
    assert!(matches!(
        inspect_live(&state, &creator, &created.channel_id).await,
        Err(ManagementError::Record(
            crate::records::RecordError::Unavailable(_)
        ))
    ));
    let pending = load(&state, &creator, &created.channel_id).await.unwrap();
    assert!(pending.definition.mutation.is_some());
    assert!(state.sender_stop.is_closing(&created.definition));

    // The pinned retirement proof is sufficient even after the provider disappears.
    server.abort();
    *recording.fail.lock().unwrap() = None;
    assert!(matches!(
        inspect_live(&state, &creator, &created.channel_id).await,
        Err(ManagementError::NotFound)
    ));
    assert!(matches!(
        load(&state, &creator, &created.channel_id).await,
        Err(ManagementError::NotFound)
    ));
    assert_eq!(
        recording.stages.lock().unwrap().last(),
        Some(&ReceiptRecorded)
    );
}
