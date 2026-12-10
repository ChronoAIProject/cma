use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

/// Reopen after a settled operation of `member` at owner epoch 4. The routed
/// reopening member is `fixture-member`.
async fn reopen_after(
    store: &MongoSandboxStore,
    fixture_id: &str,
    member: &str,
) -> RetainedReopenRequest {
    let mut request = reopen_fixture(store, fixture_id).await;
    let id = request.snapshot.retained.sandbox.id.clone();
    let prior = ActiveOpLease::successor(
        None,
        "committed-revive".into(),
        MajorOpKind::ReviveSandbox,
        member.into(),
        1_000,
    )
    .unwrap();
    let seeded = store
        .sandboxes
        .update_one(
            doc! { "_id": id.as_str() },
            doc! { "$set": {
                "owner_epoch": 4_i64,
                "op_lease": mongodb::bson::serialize_to_bson(&prior).unwrap(),
            } },
        )
        .await
        .unwrap();
    assert_eq!(seeded.matched_count, 1);
    request.snapshot = store.retained_reopen_snapshot(&id).await.unwrap();
    assert_eq!(
        request.snapshot.retained.sandbox.operation_lease(),
        Some(&prior)
    );
    request
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reopen_advances_ownership_only_for_a_changed_receiver_member() {
    let (client, name, store) = database().await;
    for (fixture_id, previous, expected) in [
        ("sbx_reopen_same_member", "fixture-member", 4),
        ("sbx_reopen_changed_member", "retained-member", 5),
    ] {
        let request = reopen_after(&store, fixture_id, previous).await;
        let id = request.snapshot.retained.sandbox.id.clone();
        store.admit_retained_reopen(request).await.unwrap();
        let operation = store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(operation.lease.owner_member, "fixture-member");
        let row = store
            .sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("owner_epoch").unwrap(), expected);
        assert_eq!(operation.owner_epoch, u64::try_from(expected).unwrap());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_reopen_refuses_an_owner_epoch_advanced_after_its_observation() {
    let (client, name, store) = database().await;
    let request = reopen_after(&store, "sbx_reopen_stale_epoch", "retained-member").await;
    let id = request.snapshot.retained.sandbox.id.clone();
    let filter = doc! { "_id": id.as_str() };
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    // The first read pins the admitting transaction's snapshot at epoch 4.
    let observed = scope
        .find_one(&store.sandboxes, filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.get_i64("owner_epoch").unwrap(), 4);
    let advanced = store
        .sandboxes
        .update_one(filter.clone(), doc! { "$set": { "owner_epoch": 6_i64 } })
        .await
        .unwrap();
    assert_eq!(advanced.modified_count, 1);

    assert!(transaction::apply_scoped(&store, &request, scope)
        .await
        .is_err());
    let _ = session.abort_transaction().await;
    let row = store.sandboxes.find_one(filter).await.unwrap().unwrap();
    assert_eq!(row.get_i64("owner_epoch").unwrap(), 6);
    assert_eq!(row.get_str("status").unwrap(), "failed");
    assert!(store.retained_reopen_receipt(&id).await.unwrap().is_none());
    client.database(&name).drop().await.unwrap();
}
