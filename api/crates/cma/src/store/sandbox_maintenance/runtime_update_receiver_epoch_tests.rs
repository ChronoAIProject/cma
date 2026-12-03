use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn active_image_update_advances_ownership_only_for_a_changed_receiver_member() {
    let (client, name, store) = database().await;
    let now = store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let at = layer2_core::now_rfc3339();
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let prior = ActiveOpLease::successor(
        None,
        "committed-revive".into(),
        MajorOpKind::ReviveSandbox,
        "retained-member".into(),
        now - 120_000,
    )
    .unwrap();
    sandbox.hydrate_operation_lease(Some(prior.clone()));
    assert!(sandbox.in_flight_operation().is_none());
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let filter = doc! { "_id": sandbox.id.as_str() };
    store
        .sandboxes
        .update_one(
            filter.clone(),
            doc! { "$set": {
                "owner_epoch": 4_i64,
                "op_lease": mongodb::bson::serialize_to_bson(&prior).unwrap(),
            } },
        )
        .await
        .unwrap();

    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );

    for (member, expected) in [("retained-member", 4), ("restarted-member", 5)] {
        let mut session = client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let (session, rotating, lease, target) = store
            .stage_active_image_update_with_agents(
                scope,
                &sandbox,
                ActiveImageUpdate {
                    request_id: "active-update",
                    operation_id: "active-update",
                    target_image: UPDATE_IMAGE,
                    owner_member: member,
                    owner_epoch: 4,
                    admitted_at_ms: now,
                    at: &at,
                },
            )
            .await
            .unwrap_or_else(|err| match err {
                UpdateError::Domain(err) => panic!("{err}"),
                UpdateError::Driver(err) => panic!("{err}"),
            });
        let staged = store
            .sandboxes
            .find_one(filter.clone())
            .session(&mut *session)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(staged.get_i64("owner_epoch").unwrap(), expected);
        assert_eq!(rotating.status, SandboxStatus::Rotating);
        assert_eq!(lease.op_fence, prior.op_fence + 1);
        assert_eq!(lease.owner_member, member);
        assert_eq!(Some(&target.original), sandbox.runtime.as_ref());

        if member == "restarted-member" {
            session.commit_transaction().await.unwrap();
            let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
            let operation = store
                .read_admitted_sandbox_operation(&sandbox.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(operation.lease, lease);
            assert_eq!(operation.owner_epoch, 5);
        } else {
            session.abort_transaction().await.unwrap();
        }
    }
    client.database(&name).drop().await.unwrap();
}
