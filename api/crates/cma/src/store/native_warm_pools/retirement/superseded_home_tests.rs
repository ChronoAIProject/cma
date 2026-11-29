//! Regression coverage for unreleased/uncleaned superseded native homes and
//! ambiguous pool identities under parked runtime updates and spare drain.
use super::{
    diagnostics::record_blocked_for_drain,
    eligibility::{owned_home, Owned},
    eligibility_tests::upgraded,
    *,
};
use layer2_core::sandbox::{
    SandboxHomeRestore, SandboxHomeRestoreEvidence, SandboxHomeRestoreEvidenceKind,
    SandboxRotationIdentity, SandboxSupersededHome, TypedFailure,
};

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
    let rot_id = SandboxRotationIdentity::capture(&sandbox, &[]).unwrap();
    sandbox
        .begin_image_rotation(target_uri, rot_id, "2026-11-29T00:01:01Z".into())
        .unwrap();
    let fence = sandbox
        .work
        .claim(
            "worker".into(),
            "2026-11-29T00:01:02Z",
            "2026-11-29T00:10:00Z".into(),
        )
        .unwrap();
    sandbox
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "rotation failed".into(),
            },
            "worker",
            fence,
            "2026-11-29T00:01:03Z".into(),
        )
        .unwrap();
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

    // Released-but-uncleaned superseded home STILL blocks pool B; only
    // released + cleaned + no cleanup lifts the hold on pool B.
    sandbox.lifecycle.superseded_homes[0].home.released = true;
    assert!(matches!(
        owned_home(&sandbox, &pool_b, &current_image).unwrap(),
        Owned::Blocked
    ));
    sandbox.lifecycle.superseded_homes[0]
        .home
        .native_pool
        .as_mut()
        .unwrap()
        .cleaned = true;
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
