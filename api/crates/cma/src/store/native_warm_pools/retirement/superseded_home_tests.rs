//! Regression coverage for unreleased/uncleaned superseded native homes and
//! ambiguous pool identities under parked runtime updates and spare drain.
use super::{
    diagnostics::record_blocked_for_drain,
    eligibility::{owned_home, Owned},
    eligibility_tests::upgraded,
    *,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    SandboxHomeRestore, SandboxHomeRestoreEvidence, SandboxHomeRestoreEvidenceKind,
    SandboxSupersededHome, TypedFailure,
};

fn successor(sandbox: &Sandbox, id: &str, kind: MajorOpKind, at: &str) -> ActiveOpLease {
    let at_ms = i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000;
    ActiveOpLease::successor(
        sandbox.operation_lease(),
        id.into(),
        kind,
        "worker".into(),
        at_ms,
    )
    .unwrap()
}

fn other_pool_target(base: &PoolTarget, digit: char) -> PoolTarget {
    let mut other = base.clone();
    other.id = format!("pool-{digit}");
    other.plan.config_sha256 = digit.to_string().repeat(64);
    other.plan.spec.image.uri = format!(
        "registry.example/runtime@sha256:{}",
        digit.to_string().repeat(64)
    );
    if let Some(binding) = other.binding.as_mut() {
        binding.config_sha256 = other.plan.config_sha256.clone();
        binding.spec.image.uri = other.plan.spec.image.uri.clone();
        binding.name = format!("pool-{digit}");
        binding.uid = format!("pool-uid-{digit}");
        binding.template_name = format!("template-{digit}");
        binding.template_uid = format!("template-uid-{digit}");
    }
    other
}

fn parked_sandbox_with_superseded_home_on_pool_b() -> (Sandbox, PoolTarget, PoolTarget, String) {
    let (mut sandbox, pool_a, current_image) = upgraded();
    let pool_b = other_pool_target(&pool_a, 'c');
    let pool_b_binding = pool_b.binding.clone().unwrap();

    let mut old_home = sandbox.lifecycle.home.clone().unwrap();
    let old_native = old_home.native_pool.as_mut().unwrap();
    old_native.request.pool = pool_b_binding;
    let old_claim = old_native.claim.as_mut().unwrap();
    old_claim.request = old_native.request.clone();
    old_claim.name = "claim-old-b".into();
    old_claim.uid = "claim-uid-old-b".into();
    old_claim.sandbox_name = Some("member-old-b".into());
    let old_receipt = old_home.receipt.as_mut().unwrap();
    let old_origin = old_receipt.native_authority.as_mut().unwrap();
    old_origin.claim = old_claim.clone();
    old_origin.pvc_uid = "pvc-uid-old-b".into();
    old_origin.sandbox_uid = "sandbox-uid-old-b".into();
    old_receipt.storage_generation = old_origin.pvc_uid.clone();
    old_receipt.storage_reference = old_origin.storage_reference().unwrap();
    let old_identity = old_home.attachment().unwrap().identity().unwrap();
    sandbox
        .lifecycle
        .superseded_homes
        .push(SandboxSupersededHome {
            restore_id: "restore-1".into(),
            home: old_home,
            home_identity: old_identity,
            source_generation: 1,
            superseded_at: "2026-11-29T00:00:00Z".into(),
        });
    sandbox.validate().unwrap();

    let target_uri = pool_b.plan.spec.image.uri.clone();
    sandbox
        .request_runtime_update(target_uri.clone(), false, "2026-11-29T00:01:00Z".into())
        .unwrap();
    let admitted_at = "2026-11-29T00:01:01Z";
    let lease = successor(
        &sandbox,
        "fixture-image-update",
        MajorOpKind::UpdateSandboxImage,
        admitted_at,
    );
    sandbox
        .begin_image_rotation(target_uri, admitted_at.into(), lease.clone())
        .unwrap();
    sandbox
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "rotation failed".into(),
            },
            &lease,
            "2026-11-29T00:01:03Z".into(),
        )
        .unwrap();
    assert_eq!(
        sandbox.in_flight_operation().unwrap().phase,
        OpExecPhase::FencingRollback
    );
    sandbox.validate().unwrap();
    (sandbox, pool_a, pool_b, current_image)
}

#[test]
fn parked_update_blocks_unreleased_superseded_home_and_allows_truly_disjoint_pool() {
    let (mut sandbox, pool_a, pool_b, current_image) =
        parked_sandbox_with_superseded_home_on_pool_b();
    let pool_c = other_pool_target(&pool_a, 'd');

    // Exact candidate pool B MUST block retirement BEFORE the provider marker
    // and defer spare drain with `superseded_home_retained`.
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));
    let mut drain = NativePoolDrain::default();
    let diag = record_blocked_for_drain(&sandbox, &pool_b, &mut drain)
        .unwrap()
        .expect("superseded home on pool B must defer spare drain");
    assert_eq!(diag.deferral_subreason, "superseded_home_retained");

    // Truly disjoint pool C stays Unrelated.
    assert!(matches!(
        owned_home(&sandbox, &pool_c, &current_image).unwrap(),
        Owned::Unrelated
    ));

    // Released-but-uncleaned superseded home STILL blocks pool B.
    sandbox.lifecycle.superseded_homes[0].home.released = true;
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));

    // Cleaned without a cleanup receipt violates NativePool validation -> Conflict.
    sandbox.lifecycle.superseded_homes[0]
        .home
        .native_pool
        .as_mut()
        .unwrap()
        .cleaned = true;
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Conflicting cleanup receipt (wrong Claim UID) MUST fail closed -> Conflict.
    let native_b = sandbox.lifecycle.superseded_homes[0]
        .home
        .native_pool
        .as_mut()
        .unwrap();
    let mut bad_claim = native_b.claim.clone().unwrap();
    bad_claim.uid = "conflicting-claim-uid".into();
    native_b.cleanup = Some(layer3_adapter::agent_sandbox::NativePoolCleanup {
        request: native_b.request.clone(),
        claim: Some(bad_claim),
        members: vec![],
    });
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Valid persisted settled shape: released=true, cleaned=true, consistent
    // final NativePoolCleanup receipt matching Claim identity (passes
    // `Sandbox::validate()`). The unresolved image rollback still holds pool B.
    let native_b = sandbox.lifecycle.superseded_homes[0]
        .home
        .native_pool
        .as_mut()
        .unwrap();
    native_b.cleanup = Some(layer3_adapter::agent_sandbox::NativePoolCleanup {
        request: native_b.request.clone(),
        claim: native_b.claim.clone(),
        members: vec![],
    });
    sandbox.validate().unwrap();
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));

    // Model the Paused publication after verified rollback finality, keeping
    // the failed update request and original retained runtime and lease.
    let rollback = sandbox.in_flight_operation().unwrap().clone();
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox
        .transition(SandboxStatus::Paused, "2026-11-29T00:02:00Z".into(), None)
        .unwrap();
    sandbox.validate().unwrap();
    assert_eq!(sandbox.operation_lease(), Some(&rollback));
    assert!(sandbox.in_flight_operation().is_none());
    assert!(sandbox.runtime_update_request().unwrap().failure.is_some());
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image).unwrap(),
        Owned::Unrelated
    ));
}

#[test]
fn ambiguous_superseded_home_identity_and_active_home_restore_fail_closed() {
    let (sandbox, pool_a, pool_b, current_image) = parked_sandbox_with_superseded_home_on_pool_b();
    let pool_c = other_pool_target(&pool_a, 'd');
    let pool_b_binding = pool_b.binding.clone().unwrap();

    // Unbound target with matching config_sha256 -> Conflict.
    let mut unbound_b = pool_b.clone();
    unbound_b.binding = None;
    assert!(matches!(
        owned_home(&sandbox, &unbound_b, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Same config_sha256, mismatched binding UID -> Conflict.
    let mut wrong_uid_b = pool_b.clone();
    wrong_uid_b.binding.as_mut().unwrap().uid = "other-uid".into();
    assert!(matches!(
        owned_home(&sandbox, &wrong_uid_b, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Different config_sha256, colliding pool UID or name -> Conflict.
    let mut colliding_uid_c = pool_c.clone();
    colliding_uid_c.binding.as_mut().unwrap().uid = pool_b_binding.uid.clone();
    assert!(matches!(
        owned_home(&sandbox, &colliding_uid_c, &current_image),
        Err(WarmPoolError::Conflict)
    ));
    let mut colliding_name_c = pool_c.clone();
    colliding_name_c.binding.as_mut().unwrap().name = pool_b_binding.name;
    assert!(matches!(
        owned_home(&sandbox, &colliding_name_c, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Receipt native_authority disagreeing with superseded native_pool -> Conflict.
    let mut mismatched_origin = sandbox.clone();
    mismatched_origin.lifecycle.superseded_homes[0]
        .home
        .receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim
        .request
        .pool
        .uid = "tampered-uid".into();
    assert!(matches!(
        owned_home(&mismatched_origin, &pool_b, &current_image),
        Err(WarmPoolError::Conflict)
    ));

    // Unreleased native-VCT superseded home missing `native_pool` -> Blocked.
    let mut missing_pool = sandbox.clone();
    missing_pool.lifecycle.superseded_homes[0].home.native_pool = None;
    assert!(matches!(
        owned_home(&missing_pool, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));

    // Active `home_restore` suppresses parked-update exemption on its target image.
    let mut restoring = sandbox;
    restoring.lifecycle.superseded_homes.clear();
    restoring.lifecycle.home_restore = Some(Box::new(SandboxHomeRestore {
        restore_id: "restore-2".into(),
        backup_id: "bkp-2".into(),
        operation_id: "op-2".into(),
        requested_at: "2026-11-29T00:01:00Z".into(),
        requested_by: layer2_core::SubjectId("owner".into()),
        key_sha256: "f".repeat(64),
        evidence: SandboxHomeRestoreEvidence {
            kind: SandboxHomeRestoreEvidenceKind::Gone,
            observed_at: "2026-11-29T00:01:00Z".into(),
            observed_storage_generation: None,
        },
        replace_existing_home: None,
        receipt: None,
    }));
    assert!(matches!(
        owned_home(&restoring, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));
}

/// Real-Mongo regression for SA-07 Finding 1 & Finding 2:
/// 1. A validated Retired Sandbox whose current home is released+cleaned while
///    retaining an unreleased superseded native home on `pool_b` MUST be
///    selected by `retirement_sandbox_filter()` and block both pre-barrier and
///    post-barrier retirement scans on `pool_b`.
/// 2. Once that superseded home carries a validated released+cleaned+matching
///    `NativePoolCleanup` receipt, both scans clear the hold on `pool_b`.
pub(super) async fn assert_retired_superseded_home_filter(
    db: &mongodb::Database,
    store: &MongoNativeWarmPools,
    live_image: &str,
) {
    let (mut sandbox, _pool_a, mut pool_b, _) = parked_sandbox_with_superseded_home_on_pool_b();
    pool_b.id = "pool-superseded-b".into();
    pool_b.activated_at = Some(DateTime::from_millis(1));
    store.insert(pool_b.clone()).await.unwrap();
    let retired_at = "2026-11-29T00:05:00Z";
    let retire = successor(
        &sandbox,
        "fixture-retirement",
        MajorOpKind::RetireSandbox,
        retired_at,
    );
    sandbox
        .begin_retirement(retired_at.into(), retire.clone())
        .unwrap();
    sandbox.id = layer2_core::SandboxId("sbx_retired_superseded".into());
    sandbox.runtime = None;
    sandbox.lifecycle.suspended_runtime = None;
    sandbox.lifecycle.runtime_update = None;
    sandbox.lifecycle.rollback_image = None;
    let cur = sandbox.lifecycle.home.as_mut().unwrap();
    cur.request.sandbox_id = sandbox.id.to_string();
    cur.request.volume_id = format!("home-{}", sandbox.id);
    cur.receipt.as_mut().unwrap().volume_id = cur.request.volume_id.clone();
    cur.receipt.as_mut().unwrap().request_sha256 = cur.request.computed_sha256();
    let cur_native = cur.native_pool.as_mut().unwrap();
    cur_native.request.home = cur.request.clone();
    cur_native.claim.as_mut().unwrap().request = cur_native.request.clone();
    cur.receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim = cur_native.claim.clone().unwrap();
    cur_native.cleanup = Some(layer3_adapter::agent_sandbox::NativePoolCleanup {
        request: cur_native.request.clone(),
        claim: cur_native.claim.clone(),
        members: vec![],
    });
    cur_native.cleaned = true;
    cur.released = true;

    let old = sandbox.lifecycle.superseded_homes[0].home.as_mut();
    old.request.sandbox_id = sandbox.id.to_string();
    old.request.volume_id = format!("home-{}-old", sandbox.id);
    old.receipt.as_mut().unwrap().volume_id = old.request.volume_id.clone();
    old.receipt.as_mut().unwrap().request_sha256 = old.request.computed_sha256();
    let old_native = old.native_pool.as_mut().unwrap();
    old_native.request.home = old.request.clone();
    old_native.claim.as_mut().unwrap().request = old_native.request.clone();
    old.receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim = old_native.claim.clone().unwrap();
    sandbox.lifecycle.superseded_homes[0].home_identity =
        old.attachment().unwrap().identity().unwrap();
    sandbox
        .transition(SandboxStatus::Retired, retired_at.into(), None)
        .unwrap();
    assert_eq!(sandbox.operation_lease(), Some(&retire));
    sandbox.validate().unwrap();

    let col = db.collection::<Document>("sandboxes");
    let mut document = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    document.insert(
        "op_lease",
        crate::store::sandbox_mongo::record_bson(&retire).unwrap(),
    );
    col.insert_one(document).await.unwrap();

    // Finding 1: Mongo filter MUST select the Retired sandbox with retained superseded home.
    let selected = documents(store, "sandboxes", retirement_sandbox_filter())
        .await
        .unwrap();
    assert_eq!(
        selected.len(),
        1,
        "Retired sandbox with unreleased superseded home must match retirement_sandbox_filter"
    );
    assert_eq!(
        store.retirement_homes(&pool_b, live_image).await.unwrap(),
        None,
        "pre-barrier scan must block pool_b while Retired sandbox retains unreleased superseded home"
    );
    assert!(matches!(
        store
            .scan_retirement_drain(&pool_b, live_image)
            .await
            .unwrap(),
        RetirementScan::Blocked(_)
    ));

    // Finding 2: Validated settled superseded home clears the hold cleanly.
    let old = sandbox.lifecycle.superseded_homes[0].home.as_mut();
    let old_native = old.native_pool.as_mut().unwrap();
    old_native.cleanup = Some(layer3_adapter::agent_sandbox::NativePoolCleanup {
        request: old_native.request.clone(),
        claim: old_native.claim.clone(),
        members: vec![],
    });
    old_native.cleaned = true;
    old.released = true;
    sandbox.validate().unwrap();
    let mut document = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
    document.insert(
        "op_lease",
        crate::store::sandbox_mongo::record_bson(&retire).unwrap(),
    );
    col.replace_one(doc! { "_id": sandbox.id.as_str() }, document)
        .await
        .unwrap();
    assert_eq!(
        store.retirement_homes(&pool_b, live_image).await.unwrap(),
        Some(vec![]),
        "validated settled superseded home must clear the hold on pool_b"
    );
    assert!(matches!(
        store
            .scan_retirement_drain(&pool_b, live_image)
            .await
            .unwrap(),
        RetirementScan::Ready {
            definitions_removable: true,
            ..
        }
    ));

    col.delete_one(doc! { "_id": sandbox.id.as_str() })
        .await
        .unwrap();
    db.collection::<Document>(crate::store::native_warm_pools::COLLECTION)
        .delete_one(doc! { "_id": &pool_b.id })
        .await
        .unwrap();
}
