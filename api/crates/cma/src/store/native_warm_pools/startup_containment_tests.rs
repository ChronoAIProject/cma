use super::*;

impl MongoNativeWarmPools {
    pub(crate) fn set_startup_document_containment(&mut self, enabled: bool) {
        self.startup_document_containment = enabled;
    }
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_keeps_corrupt_pool_out_of_inventory_and_fences_replacement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("cma_pool_hold_{}", uuid::Uuid::new_v4().simple()));
    let mut store = MongoNativeWarmPools::open(&db, "test").await.unwrap();
    let old = crate::warm_pools::tests::target();
    store.insert(old.clone()).await.unwrap();
    let mut current = old.clone();
    current.id = "current".into();
    current.plan.config_sha256 = "b".repeat(64);
    current.plan.spec.image.uri = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    current.binding = None;
    store.insert(current).await.unwrap();
    let rows = db.collection::<Document>(COLLECTION);
    let key = doc! {"_id":&old.id};
    rows.update_one(key.clone(), doc! {"$set":{"target_replicas":"invalid"}})
        .await
        .unwrap();
    let original = rows.find_one(key.clone()).await.unwrap().unwrap();
    assert!(store.list().await.is_err());
    store.startup_document_containment = true;
    let targets = store.list().await.unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].id, "current");
    assert!(store.corrupt_default_target(&old.plan).await.unwrap());
    assert!(!store
        .corrupt_default_target(&targets[0].plan)
        .await
        .unwrap());
    assert!(store
        .default_pin_conflicts(&old.plan, old.machine)
        .await
        .unwrap());
    assert!(matches!(
        store.insert(old).await,
        Err(WarmPoolError::Conflict)
    ));
    assert_eq!(rows.find_one(key).await.unwrap(), Some(original));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_claims_the_healthy_neighbor_without_leasing_corrupt_bson() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_pool_claim_hold_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let mut store = MongoNativeWarmPools::open(&db, "test").await.unwrap();
    store.startup_document_containment = true;
    let mut target = crate::warm_pools::tests::target();
    target.id = "a-corrupt".into();
    target.lease = None;
    target.lease_until = DateTime::from_millis(0);
    store.insert(target.clone()).await.unwrap();
    target.id = "b-healthy".into();
    target.plan.config_sha256 = "b".repeat(64);
    store.insert(target.clone()).await.unwrap();

    let rows = db.collection::<Document>(COLLECTION);
    let key = doc! {"_id":"a-corrupt"};
    rows.update_one(key.clone(), doc! {"$set":{"target_replicas":"invalid"}})
        .await
        .unwrap();
    let original = rows.find_one(key.clone()).await.unwrap();
    assert!(store.claim_target("a-corrupt").await.unwrap().is_none());
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.id, target.id);
    assert!(claimed.lease.is_some());
    assert_eq!(
        store.find(&target.id).await.unwrap().unwrap().lease,
        claimed.lease
    );
    assert!(store.claim().await.unwrap().is_none());
    assert_eq!(rows.find_one(key).await.unwrap(), original);
    db.drop().await.unwrap();
}
