use super::*;
use layer2_core::sandbox::store::{DirectRetireWithClaim, SandboxTransactionStore};
use layer2_core::OperationClaim;
use std::sync::Arc;
use std::time::SystemTime;

async fn delete(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    key: &str,
) -> Result<DirectRetireWithClaim, SandboxStoreError> {
    let claim = OperationClaim::new(
        sandbox.owner.clone(),
        format!("sandbox:delete:{}", sandbox.id.as_str()),
        key,
        [1; 32],
        SystemTime::now() + Duration::from_secs(120),
        Duration::from_secs(600),
    );
    store
        .try_retire_owned_sandbox_with_claim(
            &sandbox.owner,
            &sandbox.id,
            AT,
            &claim,
            Arc::new(|current| Ok(current.status.as_str().as_bytes().to_vec())),
        )
        .await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_delete_finishes_the_original_operator_admission_once() {
    let (client, db, store) = database("owner_replay").await;
    let store = store
        .enable_agent_ownership("owner-worker".into())
        .await
        .unwrap();
    let original = sandbox("sbx_replay", "owner", "replay", SandboxStatus::Paused, "v1");
    let lease = legacy_parent(&store, &original).await;
    let key = doc! { "_id": original.id.as_str() };
    let expected = DirectRetireWithClaim::Completed(b"retiring".to_vec());
    assert_eq!(delete(&store, &original, "first").await.unwrap(), expected);
    let sealed = store
        .sandboxes
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    let (parent, current, seal) = Seal::read_snapshot(&sealed).unwrap();
    assert_eq!(current, lease);
    assert_eq!(seal.receipt.op_id, lease.op_id);
    assert_eq!(parent.revision, original.revision + 1);
    assert!(parent.lifecycle.owner_slot_released);
    assert_eq!(delete(&store, &original, "first").await.unwrap(), expected);
    assert_eq!(delete(&store, &original, "second").await.unwrap(), expected);
    assert_eq!(
        store.sandboxes.find_one(key).await.unwrap().unwrap(),
        sealed
    );
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_delete_races_operator_recovery_without_a_second_retirement() {
    let (client, db, store) = database("owner_race").await;
    let store = store
        .enable_agent_ownership("owner-worker".into())
        .await
        .unwrap();
    let original = active_native_parent();
    let child = agent(&original, "agt_race", AgentStatus::Working);
    store.create_agent(child.clone()).await.unwrap();
    let lease = legacy_parent(&store, &original).await;
    let target = RetireTarget {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let (owner, worker) = tokio::join!(
        delete(&store, &original, "race"),
        store.seal_operator_retirement(&target, bson::DateTime::now().timestamp_millis())
    );
    worker.unwrap();
    assert!(matches!(
        owner.unwrap(),
        DirectRetireWithClaim::Completed(_)
    ));
    let row = store
        .sandboxes
        .find_one(doc! { "_id":original.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let (parent, current, _) = Seal::read_snapshot(&row).unwrap();
    assert_eq!(current, lease);
    assert_eq!(parent.revision, original.revision + 1);
    assert_eq!(
        store.get_agent(&child.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_delete_refuses_unproven_operator_admission_without_a_receipt() {
    let (client, db, store) = database("owner_proof").await;
    let store = store
        .enable_agent_ownership("owner-worker".into())
        .await
        .unwrap();
    let original = sandbox("sbx_proof", "owner", "proof", SandboxStatus::Paused, "v1");
    legacy_parent(&store, &original).await;
    let key = doc! { "_id": original.id.as_str() };
    let pristine = store
        .sandboxes
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    for mutation in [
        doc! { "$set": { "operator_retirement_admission.predecessor.revision": 7_i64 } },
        doc! { "$set": { "operator_retirement_admission.op_fence": 9_i64 } },
        doc! { "$unset": { "operator_retirement_admission": "" } },
        doc! { "$set": { "retirement_seal": Bson::Null } },
    ] {
        store
            .sandboxes
            .update_one(key.clone(), mutation)
            .await
            .unwrap();
        let before = store
            .sandboxes
            .find_one(key.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(delete(&store, &original, "invalid").await.is_err());
        assert_eq!(
            store
                .sandboxes
                .find_one(key.clone())
                .await
                .unwrap()
                .unwrap(),
            before
        );
        store
            .sandboxes
            .replace_one(key.clone(), pristine.clone())
            .await
            .unwrap();
    }
    store
        .sandbox_events
        .delete_many(doc! { "sandbox_id":original.id.as_str() })
        .await
        .unwrap();
    assert!(delete(&store, &original, "invalid").await.is_err());
    assert_eq!(
        store.sandboxes.find_one(key).await.unwrap().unwrap(),
        pristine
    );
    assert_eq!(
        client
            .database(&db)
            .collection::<Document>("operation_claims")
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    client.database(&db).drop().await.unwrap();
}
