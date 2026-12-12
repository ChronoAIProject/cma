use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_reopened_tool_reconnects_only_the_confirmed_live_attachment() {
    let (client, name, store, state) = persisted().await;
    let source =
        MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key(9))
            .unwrap();
    let runtime = RuntimeHandle("access-runtime".into());
    let initial = request(&state);
    let binding = source
        .resolve(&runtime, &initial, 1)
        .await
        .unwrap()
        .unwrap();
    let conversation = "original-native";
    source.confirm_open(&binding, conversation).await.unwrap();
    let original = state.resource.lineage.agent.as_ref().unwrap();
    publish(&store, &original.id).await;
    let lease = ActiveOpLease::successor(
        original.operation_lease(),
        "fixture-revive".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        mongodb::bson::DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let row = doc! {"_id": original.id.as_str()};
    let mut agent = store.get_agent(&original.id).await.unwrap().unwrap();
    let request = AgentOpenRequest::new("a".repeat(64), initial.options, Some(conversation.into()));
    let attachment = doc! {
        "version": 1_i64,
        "runtime_id": &runtime.0,
        "provision_generation": 1_i64,
        "boot_id": "b".repeat(32),
        "rt_op_id": &request.operation_id,
        "authority_fence": 7_i64,
        "conversation_id": conversation,
        "conversation_generation": 1_i64,
        "stream_id": mongodb::bson::Bson::Null,
    };
    store
        .agents
        .update_one(
            row.clone(),
            doc! {"$set": {
                "op_lease": record_bson(&lease).unwrap(),
                "agent_settled_operation": {
                    "operation_id": &lease.op_id,
                    "op_fence": i64::try_from(lease.op_fence).unwrap(),
                },
                "runtime_attachment": attachment,
            }},
        )
        .await
        .unwrap();
    let reopened = source
        .resolve(&runtime, &request, 7)
        .await
        .unwrap()
        .unwrap();
    source.confirm_open(&reopened, conversation).await.unwrap();
    for status in [AgentStatus::Working, AgentStatus::WaitingApproval] {
        agent.status = status;
        agent.conversation.active_turn = Some(2);
        agent.revision += 1;
        let fields = crate::store::agents::agent_replacement_fields(&agent).unwrap();
        store
            .agents
            .update_one(row.clone(), doc! {"$set": fields})
            .await
            .unwrap();
        let restored = source
            .resolve(&runtime, &request, 7)
            .await
            .unwrap()
            .unwrap();
        assert!(restored == reopened);
        source.confirm_open(&restored, conversation).await.unwrap();
        assert!(source.resolve(&runtime, &request, 8).await.is_err());
        assert!(source
            .confirm_open(&restored, "another-native")
            .await
            .is_err());
    }
    let other = AgentOpenRequest::new(
        "d".repeat(64),
        request.options.clone(),
        Some(conversation.into()),
    );
    let prior = store
        .agents
        .find_one_and_update(
            row.clone(),
            doc! {"$set": {"runtime_attachment.rt_op_id": &other.operation_id}},
        )
        .await
        .unwrap()
        .unwrap();
    assert!(source.resolve(&runtime, &other, 7).await.is_err());
    store.agents.replace_one(row.clone(), prior).await.unwrap();
    for change in [
        doc! {"runtime_attachment.boot_id": "c".repeat(32)},
        doc! {"runtime_attachment.conversation_generation": 2_i64},
        doc! {"agent_settled_operation.operation_id": "foreign"},
    ] {
        let prior = store
            .agents
            .find_one_and_update(row.clone(), doc! {"$set": change})
            .await
            .unwrap()
            .unwrap();
        assert!(source.resolve(&runtime, &request, 7).await.is_err());
        assert!(source.confirm_open(&reopened, conversation).await.is_err());
        store.agents.replace_one(row.clone(), prior).await.unwrap();
    }
    let denied = source.with_account_standing(Arc::new(ErasingOwner));
    assert!(denied.resolve(&runtime, &request, 7).await.is_err());
    client.database(&name).drop().await.unwrap();
}
