use super::*;
use crate::store::native_warm_pools::retirement::eligibility_tests::upgraded;
use crate::store::native_warm_pools::retirement::unsettled_subreason_tests::{
    legacy_bound_home, other_pool_target, runtime_update_state, sample_failure,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use crate::store::sandboxes::sandbox_document;
use layer2_core::sandbox::{
    SandboxHome, SandboxReviveFailureClass, SandboxSupersededHome, SandboxWorkStep,
};
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolStatus};

async fn claim_for_scan(
    db: &Database,
    store: &MongoNativeWarmPools,
    target_id: &str,
) -> PoolTarget {
    db.collection::<Document>(COLLECTION)
        .update_one(
            doc! {"_id": target_id},
            doc! {"$set": {
                "reconcile_after": DateTime::from_millis(0),
                "lease": mongodb::bson::Bson::Null,
                "lease_until": DateTime::from_millis(0),
            }},
        )
        .await
        .unwrap();
    store.claim_retirement(target_id).await.unwrap().unwrap()
}

async fn finish_and_assert_view_subreason(
    store: &MongoNativeWarmPools,
    claimed: &PoolTarget,
    failure: PoolFailure,
    expected_subreason: &'static str,
) {
    store.finish_with_failure(claimed, failure).await.unwrap();

    let stored = store.find(&claimed.id).await.unwrap().unwrap();
    let stored_failure = stored.reconciliation_failure.as_ref().unwrap();
    assert_eq!(stored_failure.phase, "retirement");
    assert_eq!(stored_failure.reason, "sandbox_unsettled");
    assert_eq!(
        stored_failure.subreason.as_deref(),
        Some(expected_subreason)
    );

    let live = stored.binding.as_ref().map(|binding| NativePoolStatus {
        binding: binding.clone(),
        desired_replicas: 0,
        ready_replicas: 0,
        observed: true,
    });
    let view = stored.view(live.as_ref(), true);
    let view_failure = view.reconciliation_failure.as_ref().unwrap();
    assert_eq!(view_failure.reason, "sandbox_unsettled");
    assert_eq!(view_failure.subreason.as_deref(), Some(expected_subreason));
}

async fn assert_sandbox_defers<F>(
    db: &Database,
    store: &MongoNativeWarmPools,
    target_id: &str,
    image: &str,
    sandbox: &Sandbox,
    expected_subreason: &'static str,
    mutate_scan_target: F,
) where
    F: FnOnce(&mut PoolTarget),
{
    let sandboxes = db.collection::<Document>("sandboxes");
    sandbox.validate().unwrap();
    sandboxes
        .insert_one(sandbox_document(sandbox, 0).unwrap())
        .await
        .unwrap();
    let claimed = claim_for_scan(db, store, target_id).await;
    let mut scan_target = claimed.clone();
    mutate_scan_target(&mut scan_target);
    let RetirementScan::Blocked(failure) = store
        .scan_retirement_drain(&scan_target, image)
        .await
        .unwrap()
    else {
        panic!("expected sandbox_unsettled deferral for subreason={expected_subreason}");
    };
    assert_eq!(failure.reason, "sandbox_unsettled");
    assert_eq!(failure.subreason, Some(expected_subreason));
    finish_and_assert_view_subreason(store, &claimed, failure, expected_subreason).await;
    sandboxes.delete_many(doc! {}).await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn safe_unsettled_exemptions_unblock_zero_replica_retiring_pool() {
    let (base, target, _) = upgraded();
    let (db, store, old, image) = fixture_with_old(target).await;
    let old = store.begin_retirement(&old).await.unwrap();
    assert!(old.retiring && old.target_replicas == 0);
    let sandboxes = db.collection::<Document>("sandboxes");
    let old_image = old.plan.spec.image.uri.clone();

    for (id, status) in [
        ("pre-vct-failed", SandboxStatus::Failed),
        ("pre-vct-retiring", SandboxStatus::Retiring),
    ] {
        let mut sbx = active_sandbox(id);
        sbx.status = status;
        sbx.runtime = None;
        sbx.work.step = SandboxWorkStep::None;
        if status == SandboxStatus::Failed {
            sbx.failure =
                Some(SandboxReviveFailureClass::ProvisioningFailed.typed_failure("pre-selection"));
        }
        sbx.lifecycle.home = Some(Box::new(
            SandboxHome::reserve(&sbx.id, old.plan.spec.home.clone()).unwrap(),
        ));
        sbx.validate().unwrap();
        sandboxes
            .insert_one(sandbox_document(&sbx, 0).unwrap())
            .await
            .unwrap();
    }

    let mut ephemeral = active_sandbox("ephemeral-parked-update");
    ephemeral.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    ephemeral.work.step = SandboxWorkStep::None;
    ephemeral.lifecycle.runtime_update = Some(runtime_update_state(
        old_image.clone(),
        Some(sample_failure()),
    ));
    ephemeral.validate().unwrap();
    sandboxes
        .insert_one(sandbox_document(&ephemeral, 0).unwrap())
        .await
        .unwrap();

    let mut legacy = active_sandbox("legacy-parked-update");
    legacy.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    legacy.work.step = SandboxWorkStep::None;
    legacy.lifecycle.home = Some(Box::new(legacy_bound_home(&legacy)));
    legacy.lifecycle.runtime_update = Some(runtime_update_state(
        old_image.clone(),
        Some(sample_failure()),
    ));
    legacy.validate().unwrap();
    sandboxes
        .insert_one(sandbox_document(&legacy, 0).unwrap())
        .await
        .unwrap();

    let mut cleaned_retiring = base;
    cleaned_retiring.id = layer2_core::SandboxId("cleaned-retiring".into());
    cleaned_retiring.status = SandboxStatus::Retiring;
    cleaned_retiring.runtime = None;
    cleaned_retiring.work.step = SandboxWorkStep::None;
    {
        let home = cleaned_retiring.lifecycle.home.as_mut().unwrap();
        home.request.sandbox_id = cleaned_retiring.id.to_string();
        let native = home.native_pool.as_mut().unwrap();
        native.request.home = home.request.clone();
        native.claim.as_mut().unwrap().request = native.request.clone();
        let receipt = home.receipt.as_mut().unwrap();
        receipt.request_sha256 = home.request.computed_sha256();
        receipt.native_authority.as_mut().unwrap().claim = native.claim.clone().unwrap();
        native.cleanup = Some(NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: vec![],
        });
        native.cleaned = true;
    }
    cleaned_retiring.lifecycle.runtime_update =
        Some(runtime_update_state(old_image, Some(sample_failure())));
    cleaned_retiring.validate().unwrap();
    sandboxes
        .insert_one(sandbox_document(&cleaned_retiring, 0).unwrap())
        .await
        .unwrap();

    let scan = store.scan_retirement_drain(&old, &image).await.unwrap();
    assert!(matches!(
        scan,
        RetirementScan::Ready {
            ref drain,
            definitions_removable: true
        } if drain.homes.is_empty() && drain.claims.is_empty()
    ));

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fenced_deferrals_persist_exact_subreason_in_mongo_and_surface_on_view() {
    let (base, target, _) = upgraded();
    let (db, store, old, image) = fixture_with_old(target).await;
    let old = store.begin_retirement(&old).await.unwrap();
    assert!(old.retiring && old.target_replicas == 0);
    let old_image = old.plan.spec.image.uri.clone();

    let mut other = other_pool_target(&old, 'c');
    other.activated_at = Some(DateTime::from_millis(1));
    other.retiring = true;
    other.target_replicas = 0;
    store.insert(other.clone()).await.unwrap();

    let mut missing_claim = base.clone();
    missing_claim.status = SandboxStatus::Retiring;
    missing_claim.runtime = None;
    {
        let home = missing_claim.lifecycle.home.as_mut().unwrap();
        home.receipt = None;
        let native = home.native_pool.as_mut().unwrap();
        native.claim = None;
        native.cleanup = None;
        native.cleaned = false;
    }
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &missing_claim,
        "missing_claim",
        |_| {},
    )
    .await;

    for status in [SandboxStatus::Provisioning, SandboxStatus::Installing] {
        let mut pre_select = active_sandbox("pre-select-fenced");
        pre_select.status = status;
        pre_select.runtime = None;
        assert_sandbox_defers(
            &db,
            &store,
            &old.id,
            &image,
            &pre_select,
            "no_native_pool",
            |_| {},
        )
        .await;
    }

    let mut unassigned = base.clone();
    unassigned.status = SandboxStatus::Failed;
    unassigned.runtime = None;
    unassigned.work.step = SandboxWorkStep::None;
    unassigned.failure =
        Some(SandboxReviveFailureClass::ProvisioningFailed.typed_failure("unassigned"));
    unassigned.lifecycle.home.as_mut().unwrap().receipt = None;
    unassigned
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .sandbox_name = None;
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &unassigned,
        "unassigned_claim",
        |_| {},
    )
    .await;

    let mut cleaning = base.clone();
    cleaning.status = SandboxStatus::Retiring;
    cleaning.runtime = None;
    {
        let native = cleaning
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .native_pool
            .as_mut()
            .unwrap();
        native.cleanup = Some(NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: vec![],
        });
        native.cleaned = false;
    }
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &cleaning,
        "cleanup_in_progress",
        |_| {},
    )
    .await;

    let mut superseded = active_sandbox(base.id.as_str());
    let old_home = base.lifecycle.home.clone().unwrap();
    let old_identity = old_home.attachment().unwrap().identity().unwrap();
    superseded.lifecycle.superseded_homes = vec![SandboxSupersededHome {
        restore_id: "restore-1".into(),
        home: old_home,
        home_identity: old_identity,
        source_generation: 1,
        superseded_at: "2026-11-30T00:00:00Z".into(),
    }];
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &superseded,
        "superseded_home_retained",
        |_| {},
    )
    .await;

    let mut updating_other = base.clone();
    updating_other.lifecycle.runtime_update = Some(runtime_update_state(
        other.plan.spec.image.uri.clone(),
        None,
    ));
    assert_sandbox_defers(
        &db,
        &store,
        &other.id,
        &image,
        &updating_other,
        "other_pool_reference",
        |_| {},
    )
    .await;

    let mut prov_with_image = base.clone();
    prov_with_image.status = SandboxStatus::Provisioning;
    prov_with_image.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &prov_with_image,
        "target_unbound",
        |scan| scan.binding = None,
    )
    .await;
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &prov_with_image,
        "binding_mismatch",
        |scan| scan.binding.as_mut().unwrap().uid = "other-uid".into(),
    )
    .await;

    let mut cleaned_with_rt = base;
    cleaned_with_rt.status = SandboxStatus::Retiring;
    cleaned_with_rt.runtime.as_mut().unwrap().runtime_version = old_image;
    {
        let native = cleaned_with_rt
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .native_pool
            .as_mut()
            .unwrap();
        native.cleanup = Some(NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: vec![],
        });
        native.cleaned = true;
    }
    assert_sandbox_defers(
        &db,
        &store,
        &old.id,
        &image,
        &cleaned_with_rt,
        "native_already_cleaned",
        |_| {},
    )
    .await;

    let claimed = claim_for_scan(&db, &store, &old.id).await;
    finish_and_assert_view_subreason(
        &store,
        &claimed,
        PoolFailure::retirement_with_subreason(
            "sandbox_unsettled",
            "claim_request_mismatch",
            "claim mismatch",
        ),
        "claim_request_mismatch",
    )
    .await;

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_failure_without_subreason_and_plain_failures_stay_backward_compatible() {
    let (_, target, _) = upgraded();
    let (db, store, old, _) = fixture_with_old(target).await;
    let old = store.begin_retirement(&old).await.unwrap();
    let targets = db.collection::<Document>(COLLECTION);

    let claimed = claim_for_scan(&db, &store, &old.id).await;
    store
        .finish_with_failure(
            &claimed,
            PoolFailure::retirement("spare_drain_pending", "waiting for drain"),
        )
        .await
        .unwrap();
    let raw = targets
        .find_one(doc! {"_id": &old.id})
        .await
        .unwrap()
        .unwrap();
    let raw_failure = raw.get_document("reconciliation_failure").unwrap();
    assert_eq!(
        raw_failure.get_str("reason").unwrap(),
        "spare_drain_pending"
    );
    assert!(!raw_failure.contains_key("subreason"));

    targets
        .update_one(
            doc! {"_id": &old.id},
            doc! {"$set": {
                "reconciliation_failure": {
                    "phase": "retirement",
                    "reason": "sandbox_unsettled",
                    "observed_at_ms": 1_000_i64,
                    "retry_after_ms": 16_000_i64,
                }
            }},
        )
        .await
        .unwrap();
    let loaded = store.find(&old.id).await.unwrap().unwrap();
    let view = loaded.view(None, true);
    let view_failure = view.reconciliation_failure.as_ref().unwrap();
    assert_eq!(view_failure.reason, "sandbox_unsettled");
    assert_eq!(view_failure.subreason, None);
    let json = serde_json::to_value(view_failure).unwrap();
    assert!(json.get("subreason").is_none());

    db.drop().await.unwrap();
}
