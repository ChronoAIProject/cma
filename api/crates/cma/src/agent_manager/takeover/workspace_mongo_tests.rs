use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::{store::SandboxStore, RuntimeBinding};
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn active_claim_race_has_one_incumbent_and_its_successor_fences_the_old_member() {
    let (client, name, store) = database().await;
    let parent = active_parent(&store).await;
    let buckets = [sandbox_shard_id(parent.id.as_str())];
    let db = client.database(&name);
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set":{"shard_id": i32::from(buckets[0])}},
        )
        .await
        .unwrap();
    let first = WorkScope {
        member_instance_id: "first",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let second = WorkScope {
        member_instance_id: "second",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let purpose = ActiveReceiverPurpose::Workspace;
    // Each contender observed an absent epoch. Only the successful CAS may
    // return epoch 1, even if independent replicas both try to install it.
    let (a, b) = tokio::join!(
        store.reserve_active_credential_receiver(&first, &parent, 0, purpose),
        store.reserve_active_credential_receiver(&second, &parent, 0, purpose)
    );
    let (owner, successor) = match (a.unwrap(), b.unwrap()) {
        (Some(grant), None) if grant.owner_epoch == 1 => (&first, &second),
        (None, Some(grant)) if grant.owner_epoch == 1 => (&second, &first),
        observed => panic!("both contenders must not acquire epoch 1: {observed:?}"),
    };
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let same = store
        .reserve_active_credential_receiver(owner, &parent, 1, purpose)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        same.owner_epoch, 1,
        "time alone cannot supersede this member on its original boot"
    );
    // The new placement owner can take over immediately using the observed epoch.
    let replacement = store
        .reserve_active_credential_receiver(successor, &parent, 1, purpose)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(replacement.owner_epoch, 2);
    assert!(store
        .reserve_active_credential_receiver(owner, &parent, 1, purpose)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .read_active_credential_receiver(owner, &parent, 1, purpose)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .read_active_credential_receiver(successor, &parent, 2, purpose)
        .await
        .unwrap()
        .is_some());
    db.drop().await.unwrap();
}

async fn active_parent(store: &crate::store::MongoSandboxStore) -> Sandbox {
    let mut parent = crate::store::agent_access_fixtures::sandbox("active-takeover");
    parent.status = SandboxStatus::Active;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "original-runtime".into(),
        runtime_version: format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(
        crate::agent_manager::takeover::tests::home::native_home(&parent.id),
    ));
    parent.lifecycle.runtime_generation_high_water = 1;

    store.create_sandbox(parent.clone()).await.unwrap();
    store.get_sandbox(&parent.id).await.unwrap().unwrap()
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn stale_membership_cannot_retake_the_active_receiver_after_a_dead_holder_is_replaced() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::store::agent_ownership::MongoAgentOwnership;
    use mongodb::bson::DateTime;

    let (client, name, store) = database().await;
    let db = client.database(&name);
    let store = Arc::new(store);
    let parent = active_parent(&store).await;
    let shard = sandbox_shard_id(parent.id.as_str());
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"shard_id": i32::from(shard)}},
        )
        .await
        .unwrap();
    let membership = Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap());
    let (_first, first) = DispatchRouting::register_test_member(membership.clone(), "first").await;
    let old_view = first.snapshot(Instant::now()).unwrap();
    let old_scope = old_view.work_scope().unwrap();
    let old = MongoOperationGrant {
        store: store.clone(),
        routing: first,
    };
    let work = |epoch| CustodyRequest::Active {
        sandbox: &parent,
        observed_epoch: epoch,
        purpose: ActiveReceiverPurpose::Workspace,
    };
    let grant = old
        .committed_grant(&old_scope, work(0))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grant.target.epoch, 1);
    assert_eq!(
        old.committed_grant(&old_scope, work(1))
            .await
            .unwrap()
            .unwrap()
            .target
            .epoch,
        1
    );

    let result = db
        .collection::<Document>("cma_agent_manager_members")
        .update_one(
            doc! {"_id":"first"},
            doc! {"$set":{"expires_at":DateTime::from_millis(0)}},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let (_second, second) = DispatchRouting::register_test_member(membership, "second").await;
    let new_view = second.snapshot(Instant::now()).unwrap();
    let new_scope = new_view.work_scope().unwrap();
    let new = MongoOperationGrant {
        store: store.clone(),
        routing: second,
    };
    assert_eq!(
        new.committed_grant(&new_scope, work(1))
            .await
            .unwrap()
            .unwrap()
            .target
            .epoch,
        2
    );
    assert!(
        old.routing.snapshot(Instant::now()).is_some(),
        "old member still has a local view"
    );
    assert!(
        old.committed_grant(&old_scope, work(2))
            .await
            .unwrap()
            .is_none(),
        "stale placement must not take a fresh epoch away from the successor"
    );
    assert_eq!(store.active_receiver_epoch(&parent.id).await.unwrap(), 2);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn numbered_owner_epoch_is_reused_only_on_the_bound_boot() {
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    let (client, name, store) = database().await;
    let db = client.database(&name);
    let mut parent = active_parent(&store).await;
    let shard = sandbox_shard_id(parent.id.as_str());
    let scope = WorkScope {
        member_instance_id: "first",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let lease = ActiveOpLease::successor(
        None,
        "create".into(),
        MajorOpKind::ProvisionSandbox,
        "first".into(),
        1,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease.clone()));
    let rows = db.collection::<Document>("sandboxes");
    for (boot, expected) in [('a', 7), ('b', 8)] {
        rows.update_one(doc!{"_id":parent.id.as_str()}, doc!{
            "$set":{"shard_id":i32::from(shard), "owner_epoch":7_i64,
            "op_lease":mongodb::bson::serialize_to_document(&lease).unwrap(),
            "sandbox_receiver_owner":{"instance_id":"first", "epoch":7_i64,
                "protocol":1, "runtime":{"generation":1_i64,"sandbox_id":parent.id.as_str(),"boot_id":boot.to_string().repeat(32),
                "home_identity":parent.lifecycle.home.as_ref().unwrap().attachment().unwrap().identity().unwrap()}}},
            "$unset":{"active_credential_receiver":""}
        }).await.unwrap();
        let grant = store
            .reserve_active_credential_receiver(
                &scope,
                &parent,
                7,
                ActiveReceiverPurpose::Workspace,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(grant.owner_epoch, expected);
    }
    db.drop().await.unwrap();
}
