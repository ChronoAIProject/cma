use super::{
    diagnostics::record_blocked_for_drain,
    eligibility::{owned_home, Owned},
    eligibility_tests::upgraded,
    *,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use layer2_core::sandbox::{
    SandboxHome, SandboxHomeRestore, SandboxHomeRestoreEvidence, SandboxHomeRestoreEvidenceKind,
    SandboxLifecycleOperation, SandboxReviveFailureClass, SandboxRuntimeUpdateRequest,
    SandboxRuntimeUpdateState, SandboxSupersededHome, SandboxWorkLease, SandboxWorkStep,
    TypedFailure,
};
use layer3_adapter::{
    agent_sandbox::NativePoolCleanup, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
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

fn runtime_update_state(
    target_version: String,
    failure: Option<TypedFailure>,
) -> SandboxRuntimeUpdateState {
    SandboxRuntimeUpdateState {
        checked_at: "2026-11-29T00:00:00Z".into(),
        observed_version: target_version.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version,
            requested_at: "2026-11-29T00:00:00Z".into(),
            automatic: false,
            automatic_enabled_revision: None,
            automatic_policy_revision: None,
            started_at: Some("2026-11-29T00:01:00Z".into()),
            completed_at: None,
            failure,
            retained_transition: None,
        }),
    }
}

fn sample_failure() -> TypedFailure {
    TypedFailure {
        class: "runtime_update_failed".into(),
        detail: "rotation failed".into(),
    }
}

fn legacy_bound_home(sandbox: &Sandbox) -> SandboxHome {
    let policy = HomeVolumePolicy {
        mode: HomeVolumeMode::LegacySnapshot,
        storage_class: "premium-rwo".into(),
        capacity_gib: 20,
        template_name: "seed".into(),
        template_generation: "seed-uid".into(),
    };
    let mut home = SandboxHome::reserve(&sandbox.id, policy).unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "pvc-legacy".into(),
        storage_generation: "pvc-legacy-uid".into(),
    })
    .unwrap();
    home
}

#[test]
fn settled_non_native_and_ephemeral_sandboxes_never_block_native_pool_retirement() {
    let (_, target, image) = upgraded();
    let old_image = target.plan.spec.image.uri.clone();

    // Ephemeral Active, Paused, Failed, Retiring, Retired Sandboxes running the same image.
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        let mut ephemeral = active_sandbox("ephemeral-same-image");
        ephemeral.status = status;
        match status {
            SandboxStatus::Active => {
                ephemeral.runtime.as_mut().unwrap().runtime_version = old_image.clone();
            }
            SandboxStatus::Paused => {
                ephemeral.runtime = None;
                ephemeral.work.step = SandboxWorkStep::None;
                let checkpoint = layer2_core::sandbox::SandboxCheckpointRef::seal(
                    &layer3_adapter::CheckpointReceipt {
                        epoch: 1,
                        object_reference: "checkpoints/1".into(),
                        sha256: "b".repeat(64),
                        writers: layer3_adapter::WriterState::Held,
                    },
                    &[],
                    "2026-11-29T00:00:00Z",
                )
                .unwrap();
                ephemeral.lifecycle.checkpoints.publish(checkpoint).unwrap();
            }
            SandboxStatus::Failed => {
                ephemeral.runtime = None;
                ephemeral.work.step = SandboxWorkStep::None;
                ephemeral.failure = Some(
                    SandboxReviveFailureClass::ProvisioningFailed.typed_failure("failed early"),
                );
            }
            SandboxStatus::Retiring => {
                ephemeral.runtime.as_mut().unwrap().runtime_version = old_image.clone();
            }
            SandboxStatus::Retired => {
                ephemeral.runtime = None;
                ephemeral.work.step = SandboxWorkStep::None;
                ephemeral.retired_at = Some("2026-11-29T00:00:00Z".into());
            }
            _ => unreachable!(),
        }
        ephemeral.validate().unwrap();
        assert!(
            matches!(
                owned_home(&ephemeral, &target, &image).unwrap(),
                Owned::Unrelated
            ),
            "ephemeral status={status:?} must be unrelated"
        );
    }

    // Bound non-native LegacySnapshot home (`native_pool: None`, `native_authority: None`).
    let mut legacy = active_sandbox("legacy-non-native");
    legacy.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    legacy.lifecycle.home = Some(Box::new(legacy_bound_home(&legacy)));
    legacy.validate().unwrap();
    assert!(matches!(
        owned_home(&legacy, &target, &image).unwrap(),
        Owned::Unrelated
    ));

    // Unsafe non-native cases MUST remain blocked fail-closed:
    // 1. Provisioning / Installing (could still be selecting a native pool).
    for status in [SandboxStatus::Provisioning, SandboxStatus::Installing] {
        let mut in_flight = active_sandbox("in-flight");
        in_flight.status = status;
        in_flight.runtime = None;
        assert!(matches!(
            owned_home(&in_flight, &target, &image).unwrap(),
            Owned::Blocked
        ));
    }

    // 2. Reviving ephemeral Sandbox (restore.rs can allocate a native home).
    let mut reviving = active_sandbox("reviving-ephemeral");
    reviving.status = SandboxStatus::Reviving;
    reviving.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    reviving.lifecycle.operation = Some(SandboxLifecycleOperation::Pause {
        authority: layer2_core::sandbox::SandboxLifecycleAuthority {
            operation_id: "op-1".into(),
            generation: 1,
            requested_at: "2026-11-29T00:00:00Z".into(),
            writer_resume_token: None,
            writer_resume_generation: 0,
        },
        phase: layer2_core::sandbox::SandboxPausePhase::TeardownRuntime,
        checkpoint_epoch: None,
    });
    assert!(matches!(
        owned_home(&reviving, &target, &image).unwrap(),
        Owned::Blocked
    ));

    // 3. Damaged NativeVct home missing `native_pool` stays blocked.
    let mut damaged_vct = active_sandbox("damaged-vct");
    damaged_vct.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    let vct_policy = target.plan.spec.home.clone();
    damaged_vct.lifecycle.home = Some(Box::new(
        SandboxHome::reserve(&damaged_vct.id, vct_policy).unwrap(),
    ));
    assert!(matches!(
        owned_home(&damaged_vct, &target, &image).unwrap(),
        Owned::Blocked
    ));

    // 4. Superseded native homes or active home_restore stay blocked.
    let (native_sbx, _, _) = upgraded();
    let mut with_superseded = active_sandbox("with-superseded");
    with_superseded.runtime.as_mut().unwrap().runtime_version = old_image.clone();
    with_superseded.lifecycle.superseded_homes = vec![SandboxSupersededHome {
        restore_id: "restore-1".into(),
        home: native_sbx.lifecycle.home.clone().unwrap(),
        home_identity: "id-1".into(),
        source_generation: 1,
        superseded_at: "2026-11-29T00:00:00Z".into(),
    }];
    assert!(matches!(
        owned_home(&with_superseded, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut with_restore = active_sandbox("with-restore");
    with_restore.runtime.as_mut().unwrap().runtime_version = old_image;
    with_restore.lifecycle.home_restore = Some(Box::new(SandboxHomeRestore {
        restore_id: "restore-1".into(),
        backup_id: "backup-1".into(),
        operation_id: "op-1".into(),
        requested_at: "2026-11-29T00:00:00Z".into(),
        requested_by: layer2_core::SubjectId("user".into()),
        key_sha256: "a".repeat(64),
        evidence: SandboxHomeRestoreEvidence {
            kind: SandboxHomeRestoreEvidenceKind::Gone,
            observed_at: "2026-11-29T00:00:00Z".into(),
            observed_storage_generation: None,
        },
        replace_existing_home: None,
        receipt: None,
    }));
    assert!(matches!(
        owned_home(&with_restore, &target, &image).unwrap(),
        Owned::Blocked
    ));
}

#[test]
fn retiring_sandbox_exempted_only_when_native_cleaned_and_runtime_absent() {
    let (mut sandbox, target, image) = upgraded();
    sandbox.status = SandboxStatus::Retiring;
    sandbox.runtime = None;
    sandbox.lifecycle.suspended_runtime = None;
    sandbox.lifecycle.operation = None;
    {
        let native = sandbox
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
    sandbox.validate().unwrap();
    assert!(matches!(
        owned_home(&sandbox, &target, &image).unwrap(),
        Owned::Unrelated
    ));

    // Even with a leftover uncompleted runtime_update_request from before deletion,
    // a cleaned Retiring Sandbox cannot execute updates and stays unrelated.
    let mut with_stale_update = sandbox.clone();
    with_stale_update.lifecycle.runtime_update = Some(runtime_update_state(
        target.plan.spec.image.uri.clone(),
        Some(sample_failure()),
    ));
    assert!(matches!(
        owned_home(&with_stale_update, &target, &image).unwrap(),
        Owned::Unrelated
    ));

    // Retiring with `native.cleaned == false` MUST stay blocked fail-closed.
    let mut uncleaned = sandbox.clone();
    uncleaned
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .native_pool
        .as_mut()
        .unwrap()
        .cleaned = false;
    assert!(matches!(
        owned_home(&uncleaned, &target, &image).unwrap(),
        Owned::Blocked
    ));
    let mut drain = NativePoolDrain::default();
    let diag = record_blocked_for_drain(&uncleaned, &target, &mut drain)
        .unwrap()
        .expect("cleanup in progress must defer as sandbox_unsettled");
    assert_eq!(diag.deferral_subreason, "cleanup_in_progress");
    assert_eq!(diag.sandbox_status, "retiring");
    assert!(!diag.native_cleaned);
    assert!(diag.has_cleanup);

    // Retiring with `native.cleaned == true` but a bound runtime MUST fail closed.
    let mut still_running = sandbox.clone();
    still_running.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        boot_id: None,
        runtime_id: "rt-1".into(),
        runtime_version: target.plan.spec.image.uri.clone(),
        provision_generation: Some(1),
        bound_at: "2026-11-29T00:00:00Z".into(),
    });
    assert!(matches!(
        owned_home(&still_running, &target, &image).unwrap(),
        Owned::Blocked
    ));

    // Retiring with `native.cleaned == true` but replaced pool UID MUST return Conflict.
    let mut replaced = target;
    replaced.binding.as_mut().unwrap().uid = "replaced-uid".into();
    assert!(matches!(
        owned_home(&sandbox, &replaced, &image),
        Err(WarmPoolError::Conflict)
    ));
}

#[test]
fn parked_failed_runtime_update_unblocks_other_target_pool_while_protecting_own_pool_and_active_updates(
) {
    let (mut sandbox, pool_p1, current_image) = upgraded();
    let pool_p2 = other_pool_target(&pool_p1, 'c');

    // Sandbox lives on P1 and has a parked failed runtime update targeting P2's image.
    sandbox.status = SandboxStatus::Rotating;
    sandbox.work.step = SandboxWorkStep::None;
    sandbox.work.lease = None;
    sandbox.lifecycle.runtime_update = Some(runtime_update_state(
        pool_p2.plan.spec.image.uri.clone(),
        Some(sample_failure()),
    ));

    // P2 (disjoint pool for the failed update's target image) has zero Claims/PVCs
    // from this Sandbox and is unblocked.
    assert!(matches!(
        owned_home(&sandbox, &pool_p2, &current_image).unwrap(),
        Owned::Unrelated
    ));

    // P1 (Sandbox's OWN home pool) MUST stay Blocked for definition removal,
    // while its assigned Claim allows spare drain.
    assert!(matches!(
        owned_home(&sandbox, &pool_p1, &current_image).unwrap(),
        Owned::Blocked
    ));
    let mut drain = NativePoolDrain::default();
    assert!(record_blocked_for_drain(&sandbox, &pool_p1, &mut drain)
        .unwrap()
        .is_none());
    assert_eq!(drain.claims.len(), 1);

    // An ACTIVE (non-failed) runtime update targeting P2 MUST keep P2 blocked fail-closed.
    let mut active_update = sandbox.clone();
    active_update
        .lifecycle
        .runtime_update
        .as_mut()
        .unwrap()
        .request
        .as_mut()
        .unwrap()
        .failure = None;
    assert!(matches!(
        owned_home(&active_update, &pool_p2, &current_image).unwrap(),
        Owned::Blocked
    ));
    let mut p2_drain = NativePoolDrain::default();
    let diag = record_blocked_for_drain(&active_update, &pool_p2, &mut p2_drain)
        .unwrap()
        .expect("active runtime update targeting another pool must defer");
    assert_eq!(diag.deferral_subreason, "other_pool_reference");
    assert!(diag.has_runtime_update);

    // A failed runtime update that still has a scheduled work step or active lease
    // is NOT parked and MUST keep P2 blocked fail-closed.
    let mut still_scheduled = sandbox.clone();
    still_scheduled.work.step = SandboxWorkStep::RunLifecycleOperation;
    assert!(matches!(
        owned_home(&still_scheduled, &pool_p2, &current_image).unwrap(),
        Owned::Blocked
    ));

    let mut still_leased = sandbox;
    still_leased.work.lease = Some(SandboxWorkLease {
        holder: "worker-1".into(),
        fence: 1,
        expires_at: "2026-11-29T00:05:00Z".into(),
    });
    assert!(matches!(
        owned_home(&still_leased, &pool_p2, &current_image).unwrap(),
        Owned::Blocked
    ));
}
