use super::super::*;
use crate::store::native_warm_pools::MongoNativeWarmPools;
use layer3_adapter::agent_sandbox::NativePoolBinding;
use mongodb::bson::{doc, Bson, DateTime, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn request_reconcile_clears_backoff_and_updates_retry_after_without_mutating_authority() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri)
        .await
        .expect("test Mongo configuration");
    let db = client.database(&format!("warm_reconcile_{}", uuid::Uuid::new_v4().simple()));
    let store = MongoNativeWarmPools::open(&db, "test").await.unwrap();
    let rows = db.collection::<Document>("native_warm_pool_targets");
    let future = DateTime::from_millis(DateTime::now().timestamp_millis() + 300_000);
    let observed_at = 1_700_000_000_000_i64;

    // 1. Active pool with binding, operator_resize, and reconciliation_failure (with extra subreason).
    let mut active = target();
    active.id = "wp_reconcile_active".into();
    active.revision = 2;
    active.applied_revision = 1;
    active.target_replicas = 3;
    active.lease = None;
    active.lease_until = DateTime::from_millis(0);
    active.reconcile_after = future;
    let binding = NativePoolBinding {
        name: "pool-reconcile-active".into(),
        uid: "pool-uid-active".into(),
        template_name: "tpl-reconcile-active".into(),
        template_uid: "tpl-uid-active".into(),
        spec: active.plan.spec.clone(),
        pod_policy: active.plan.pod_policy.clone(),
        config_sha256: active.plan.config_sha256.clone(),
    };
    let resize_fence = OperatorResize {
        revision: 2,
        pool_uid: binding.uid.clone(),
        template_uid: binding.template_uid.clone(),
    };
    active.binding = Some(binding.clone());
    active.operator_resize = Some(resize_fence.clone());
    active.error = Some("Provider unavailable".into());
    store.insert(active.clone()).await.unwrap();
    rows.update_one(
        doc! {"_id": &active.id},
        doc! {"$set": {
            "reconciliation_failure": {
                "phase": "reconciliation",
                "reason": "unavailable",
                "subreason": "webhook_timeout",
                "observed_at_ms": observed_at,
                "retry_after_ms": future.timestamp_millis(),
            }
        }},
    )
    .await
    .unwrap();

    assert!(store.claim().await.unwrap().is_none());

    let before_ms = DateTime::now().timestamp_millis();
    let queued = store.request_reconcile(&active.id, 2).await.unwrap();
    let after_ms = DateTime::now().timestamp_millis();

    assert_eq!(queued.revision, 2);
    assert_eq!(queued.applied_revision, 1);
    assert_eq!(queued.target_replicas, 3);
    assert_eq!(queued.binding, Some(binding));
    assert_eq!(queued.operator_resize, Some(resize_fence));
    assert_eq!(queued.error.as_deref(), Some("Provider unavailable"));
    assert_eq!(queued.reconcile_after, DateTime::from_millis(0));
    let failure = queued.reconciliation_failure.expect("failure retained");
    assert_eq!(failure.phase, "reconciliation");
    assert_eq!(failure.reason, "unavailable");
    assert_eq!(failure.observed_at_ms, observed_at);
    assert!((before_ms..=after_ms).contains(&failure.retry_after_ms));

    // Verify raw MongoDB document preserved optional subreason via $mergeObjects.
    let raw = rows
        .find_one(doc! {"_id": &active.id})
        .await
        .unwrap()
        .unwrap();
    let raw_failure = raw.get_document("reconciliation_failure").unwrap();
    assert_eq!(raw_failure.get_str("subreason").unwrap(), "webhook_timeout");
    assert_eq!(raw_failure.get_i64("observed_at_ms").unwrap(), observed_at);

    // Worker claim now picks it up immediately; active lease rejects concurrent retry with Conflict.
    let claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(claimed.id, active.id);
    assert_eq!(
        store.request_reconcile(&active.id, 2).await.unwrap_err(),
        WarmPoolError::Conflict
    );

    // Finish cleanly -> reconciliation_failure becomes null; request_reconcile keeps it null.
    store.finish(&claimed, true).await.unwrap();
    let cleared = store.request_reconcile(&active.id, 2).await.unwrap();
    assert_eq!(cleared.revision, 2);
    assert_eq!(cleared.applied_revision, 2);
    assert!(cleared.reconciliation_failure.is_none());
    assert_eq!(cleared.reconcile_after, DateTime::from_millis(0));
    let raw_cleared = rows
        .find_one(doc! {"_id": &active.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw_cleared.get("reconciliation_failure"), Some(&Bson::Null));
    // Push active pool back into future backoff so retiring claim test below is unambiguous.
    rows.update_one(
        doc! {"_id": &active.id},
        doc! {"$set": {"reconcile_after": future}},
    )
    .await
    .unwrap();

    // 2. Retiring pool backed off for 5 minutes with omitted reconciliation_failure field.
    let mut retiring = target();
    retiring.id = "wp_reconcile_retiring".into();
    retiring.plan.config_sha256 = "9".repeat(64);
    retiring.revision = 4;
    retiring.applied_revision = 4;
    retiring.retiring = true;
    retiring.target_replicas = 0;
    retiring.lease = None;
    retiring.lease_until = DateTime::from_millis(0);
    retiring.reconcile_after = future;
    retiring.reconciliation_failure = None;
    store.insert(retiring.clone()).await.unwrap();

    assert!(store.claim().await.unwrap().is_none());

    let retiring_queued = store.request_reconcile(&retiring.id, 4).await.unwrap();
    assert_eq!(retiring_queued.revision, 4);
    assert_eq!(retiring_queued.applied_revision, 4);
    assert!(retiring_queued.retiring);
    assert_eq!(retiring_queued.reconcile_after, DateTime::from_millis(0));
    assert!(retiring_queued.reconciliation_failure.is_none());
    let raw_retiring = rows
        .find_one(doc! {"_id": &retiring.id})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        raw_retiring.get("reconciliation_failure"),
        None | Some(Bson::Null)
    ));

    let retiring_claimed = store.claim().await.unwrap().unwrap();
    assert_eq!(retiring_claimed.id, retiring.id);

    // 3. Wrong revision, retired target, and missing id return exact Conflict / NotFound errors.
    assert_eq!(
        store.request_reconcile(&active.id, 99).await.unwrap_err(),
        WarmPoolError::Conflict
    );
    let mut retired = target();
    retired.id = "wp_reconcile_retired".into();
    retired.plan.config_sha256 = "8".repeat(64);
    retired.retiring = true;
    retired.retired = true;
    retired.target_replicas = 0;
    retired.lease = None;
    retired.lease_until = DateTime::from_millis(0);
    store.insert(retired.clone()).await.unwrap();
    assert_eq!(
        store.request_reconcile(&retired.id, 1).await.unwrap_err(),
        WarmPoolError::Conflict
    );
    assert_eq!(
        store.request_reconcile("wp_missing", 1).await.unwrap_err(),
        WarmPoolError::NotFound
    );

    db.drop().await.unwrap();
}
