#[tokio::test]
#[ignore = "requires authenticated-mongo-contract.sh am and the compiled gateway"]
async fn configured_gateway_replays_real_m1_reset_and_preserves_both_scope_floors() {
    let (client, database, store, binding, old) = super::fixture().await;
    let mut scope = binding.clone();
    scope.binding_id = "binding-default".into();
    scope.key_sha256 = "b".repeat(64);
    scope.revision = 1;
    scope.state = BindingState::Provisioning;
    scope.work = BindingWork::AwaitingCredential;
    store.save_binding(None, scope.clone()).await.unwrap();
    scope.state = BindingState::Ready;
    scope.work = BindingWork::Idle;
    scope.advance_revision(layer2_core::now_rfc3339()).unwrap();
    store.save_binding(Some(1), scope.clone()).await.unwrap();
    let provider = Provider::start(store.clone(), &binding).await;
    let mut gateway = Gateway::start(&provider, &client).await;
    let (channel, channel_before) = seed(&gateway, &provider, &binding, &scope).await;
    let keys = MasterKeyRing::parse(&gateway.master).unwrap();
    let conversation = ConversationId::derive_for_consumer(
        &keys,
        &channel,
        1,
        &ConsumerId::parse(CONSUMER).unwrap(),
        &compact_partition_key("repair"),
    );
    // Adapt the initial synthetic mapping to the gateway-derived transport ID.
    assert_eq!(
        store
            .bindings
            .conversations
            .delete_one(doc! {"_id":conversation_storage_key(&old)})
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let old = mapping(&store, &binding, &old, conversation.to_string()).await;
    let control_id = ConversationId::derive(&keys, &channel, 1, "control");
    let control = mapping(&store, &scope, &old, control_id.to_string()).await;
    let before = [
        binding_row(&store, &binding.binding_id).await,
        binding_row(&store, &scope.binding_id).await,
    ];
    let logs = store.agent_log(&old.agent_id, 0, 100).await.unwrap();
    let inspected = gateway.inspect(&channel, "repair", CONSUMER).await;
    assert_eq!(inspected["mapping"]["agent_status"], "deleted");
    assert_eq!(
        inspected["reset_advice"],
        json!({"eligible":false,"reason":"partition_reset_disabled"})
    );
    let control_before = gateway.inspect(&channel, "control", "default").await;
    let body = json!({"partition_key":"repair","consumer_id":CONSUMER,"expected_version":1,"expected_agent_id":old.agent_id});
    assert_eq!(
        gateway.reset(&channel, "repair", &body, 409).await["detail"],
        "partition_reset_disabled"
    );
    provider.enabled.store(true, Ordering::SeqCst);
    assert_eq!(
        gateway.inspect(&channel, "repair", CONSUMER).await["reset_advice"],
        json!({"eligible":true,"reason":null})
    );
    let mut wrong = body.clone();
    wrong["expected_agent_id"] = "agt_wrong".into();
    assert_eq!(
        gateway.reset(&channel, "refused", &wrong, 409).await["detail"],
        "partition_reset_mapping_changed"
    );
    let ids = [&binding.binding_id, &scope.binding_id];
    for (id, original) in ids.into_iter().zip(&before) {
        assert_eq!(&binding_row(&store, id).await, original);
        assert!(store
            .conversation_reset_state(id)
            .await
            .unwrap()
            .receipts
            .is_empty());
    }
    provider.lose_once.store(true, Ordering::SeqCst);
    gateway.reset(&channel, "repair", &body, 503).await;
    let retained = store
        .conversation_reset_state(&scope.binding_id)
        .await
        .unwrap();
    assert_eq!(retained.receipts.len(), 1);
    let receipt = retained.receipts.values().next().unwrap();
    assert_eq!(receipt.request.binding_id, binding.binding_id);
    assert_eq!(receipt.request.idempotency_binding_id, scope.binding_id);
    assert_eq!(receipt.request.expected_agent_id, old.agent_id);
    assert_eq!(receipt.request.owner, binding.resource_owner());
    assert!(store
        .get_agent(&receipt.head.successor.agent_id)
        .await
        .unwrap()
        .is_none());
    for original in [&binding, &scope] {
        let current = store.binding(&original.binding_id).await.unwrap().unwrap();
        assert_eq!(current.reset_format, Some(ConversationResetFormat::V1));
        assert_eq!(current.profile, original.profile);
        assert_eq!(current.generation, original.generation);
        let mut stale = original.clone();
        stale.advance_revision(layer2_core::now_rfc3339()).unwrap();
        assert_eq!(
            store.save_binding(Some(original.revision), stale).await,
            Err(SandboxStoreError::Conflict)
        );
    }
    provider.enabled.store(false, Ordering::SeqCst);
    *provider.routes.write().await =
        routes(MongoSandboxStore::open(&client, &database).await.unwrap());
    let records = gateway
        .database
        .collection::<Document>("eg_channel_records");
    let channel_filter = doc! {"_id":channel_before.get_str("_id").unwrap()};
    let channel_advanced = records
        .find_one_and_update(channel_filter.clone(), doc! {"$inc":{"version":1_i64}})
        .return_document(mongodb::options::ReturnDocument::After)
        .await
        .unwrap()
        .unwrap();
    gateway.restart().await;
    let (one, two) = tokio::join!(
        gateway.reset(&channel, "repair", &body, 200),
        gateway.reset(&channel, "repair", &body, 200)
    );
    assert_eq!(one, two);
    assert_eq!(
        one["reset"]["successor_agent_id"],
        receipt.head.successor.agent_id.as_str()
    );
    assert_eq!(one["reset"]["state"], "reserved");
    assert_eq!(one["reset"]["incarnation"], 1);
    gateway.reset(&channel, "new", &body, 409).await;
    let mut fresh = body.clone();
    fresh["expected_version"] = 2.into();
    assert_eq!(
        gateway.reset(&channel, "new", &fresh, 409).await["detail"],
        "partition_reset_disabled"
    );
    let mut changed = body.clone();
    changed["partition_key"] = "other".into();
    assert_eq!(
        gateway.reset(&channel, "repair", &changed, 409).await["detail"],
        "partition_reset_key_conflict"
    );
    let after = gateway.inspect(&channel, "repair", CONSUMER).await;
    assert_eq!(
        after["mapping"]["agent_id"],
        one["reset"]["successor_agent_id"]
    );
    assert_eq!(after["mapping"]["incarnation"], 1);
    assert_eq!(
        gateway.inspect(&channel, "control", "default").await,
        control_before
    );
    for original in [&control, &old] {
        let stored = store
            .binding_conversation(&original.binding_id, 1, &original.conversation_id)
            .await
            .unwrap();
        assert_eq!(stored.as_ref(), Some(original));
    }
    assert_eq!(store.agent_log(&old.agent_id, 0, 100).await.unwrap(), logs);
    assert_eq!(
        store
            .conversation_reset_state(&scope.binding_id)
            .await
            .unwrap(),
        retained
    );
    let gateway_db = &gateway.database;
    assert_eq!(
        records.find_one(channel_filter).await.unwrap(),
        Some(channel_advanced)
    );
    assert_eq!(records.count_documents(doc! {}).await.unwrap(), 1);
    gateway.child.kill().await.unwrap();
    gateway.child.wait().await.unwrap();
    gateway_db.drop().await.unwrap();
    client.database(&database).drop().await.unwrap();
}
