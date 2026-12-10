use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::{store::SandboxStore, RuntimeBinding};
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn active_claim_race_has_one_incumbent_and_its_successor_fences_the_old_member() {
    let (client, name, store) = database().await;
    let mut parent = crate::store::agent_access_fixtures::sandbox("active-takeover");
    parent.status = SandboxStatus::Active;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: "original-runtime".into(),
        runtime_version: "image".into(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: parent.created_at.clone(),
    });
    parent.lifecycle.home = Some(Box::new(
        crate::agent_manager::takeover::tests::home::native_home(&parent.id),
    ));
    parent.lifecycle.runtime_generation_high_water = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let buckets = [sandbox_shard_id(parent.id.as_str())];
    let db = client.database(&name);
    let rows = db.collection::<Document>("sandboxes");
    rows.update_one(
        doc! {"_id": parent.id.as_str()},
        doc! {"$set":{"shard_id": i32::from(buckets[0])}},
    )
    .await
    .unwrap();
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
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
