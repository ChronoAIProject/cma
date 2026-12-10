use super::{
    eligibility::{owned_home, Owned},
    eligibility_tests::upgraded,
    *,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxHome, SandboxHomeRestore, SandboxHomeRestoreEvidence,
    SandboxHomeRestoreEvidenceKind, SandboxLifecycleAuthority, SandboxLifecycleOperation,
    SandboxPausePhase, SandboxReviveFailureClass, SandboxRuntimeUpdateRequest,
    SandboxRuntimeUpdateState, SandboxWorkLease, SandboxWorkStep, TypedFailure,
};
use layer3_adapter::{
    agent_sandbox::NativePoolCleanup, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
};

pub(super) fn other_pool_target(base: &PoolTarget, digit: char) -> PoolTarget {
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

pub(super) fn runtime_update_state(
    target_version: String,
    failure: Option<TypedFailure>,
) -> SandboxRuntimeUpdateState {
    SandboxRuntimeUpdateState {
        checked_at: "2026-11-30T00:00:00Z".into(),
        observed_version: target_version.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version,
            requested_at: "2026-11-30T00:00:00Z".into(),
            automatic: false,
            started_at: Some("2026-11-30T00:01:00Z".into()),
            completed_at: None,
            failure,
            retained_transition: None,
        }),
    }
}

pub(super) fn sample_failure() -> TypedFailure {
    TypedFailure {
        class: "runtime_update_failed".into(),
        detail: "rotation failed".into(),
    }
}

fn sample_runtime(image: &str) -> RuntimeBinding {
    RuntimeBinding {
        boot_id: None,
        runtime_id: "rt-1".into(),
        runtime_version: image.into(),
        provision_generation: Some(1),
        bound_at: "2026-11-30T00:00:00Z".into(),
    }
}

fn sample_operation() -> SandboxLifecycleOperation {
    SandboxLifecycleOperation::Pause {
        authority: SandboxLifecycleAuthority {
            operation_id: "op-1".into(),
            generation: 1,
            requested_at: "2026-11-30T00:00:00Z".into(),
            writer_resume_token: None,
            writer_resume_generation: 0,
        },
        phase: SandboxPausePhase::TeardownRuntime,
        checkpoint_epoch: None,
    }
}

fn sample_restore() -> SandboxHomeRestore {
    SandboxHomeRestore {
        restore_id: "restore-1".into(),
        backup_id: "backup-1".into(),
        operation_id: "op-1".into(),
        requested_at: "2026-11-30T00:00:00Z".into(),
        requested_by: layer2_core::SubjectId("user".into()),
        key_sha256: "a".repeat(64),
        evidence: SandboxHomeRestoreEvidence {
            kind: SandboxHomeRestoreEvidenceKind::Gone,
            observed_at: "2026-11-30T00:00:00Z".into(),
            observed_storage_generation: None,
        },
        replace_existing_home: None,
        receipt: None,
    }
}

pub(super) fn legacy_bound_home(sandbox: &Sandbox) -> SandboxHome {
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
fn retired_sandbox_with_cleaned_native_home_unblocks_and_preserves_fail_closed_guards() {
    let (mut sandbox, target, image) = upgraded();
    let other_pool = other_pool_target(&target, 'c');
    sandbox.status = SandboxStatus::Retired;
    sandbox.retired_at = Some("2026-11-30T00:00:00Z".into());
    sandbox.runtime = None;
    sandbox.lifecycle.suspended_runtime = None;
    sandbox.lifecycle.operation = None;
    sandbox.work.step = SandboxWorkStep::WaitForPurge;
    {
        let home = sandbox.lifecycle.home.as_mut().unwrap();
        home.released = false;
        let native = home.native_pool.as_mut().unwrap();
        native.cleanup = Some(NativePoolCleanup {
            request: native.request.clone(),
            claim: native.claim.clone(),
            members: vec![],
        });
        native.cleaned = true;
    }

    assert!(matches!(
        owned_home(&sandbox, &target, &image).unwrap(),
        Owned::Unrelated
    ));

    // Stale uncompleted runtime updates (failed or non-failed) do not re-block a cleaned
    // Retired Sandbox on either its own pool or another target pool.
    for failure in [Some(sample_failure()), None] {
        let mut stale_own = sandbox.clone();
        stale_own.lifecycle.runtime_update = Some(runtime_update_state(
            target.plan.spec.image.uri.clone(),
            failure.clone(),
        ));
        assert!(matches!(
            owned_home(&stale_own, &target, &image).unwrap(),
            Owned::Unrelated
        ));

        let mut stale_other = sandbox.clone();
        stale_other.lifecycle.runtime_update = Some(runtime_update_state(
            other_pool.plan.spec.image.uri.clone(),
            failure,
        ));
        assert!(matches!(
            owned_home(&stale_other, &other_pool, &image).unwrap(),
            Owned::Unrelated
        ));
    }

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

    let mut with_runtime = sandbox.clone();
    with_runtime.runtime = Some(sample_runtime(&target.plan.spec.image.uri));
    assert!(matches!(
        owned_home(&with_runtime, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut with_suspended = sandbox.clone();
    with_suspended.lifecycle.suspended_runtime =
        Some(Box::new(sample_runtime(&target.plan.spec.image.uri)));
    assert!(matches!(
        owned_home(&with_suspended, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut with_op = sandbox.clone();
    with_op.lifecycle.operation = Some(sample_operation());
    assert!(matches!(
        owned_home(&with_op, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut replaced = target;
    replaced.binding.as_mut().unwrap().uid = "replaced-uid".into();
    assert!(matches!(
        owned_home(&sandbox, &replaced, &image),
        Err(WarmPoolError::Conflict)
    ));
}

#[test]
fn pre_selection_terminal_native_vct_unblocks_only_when_provably_unclaimed() {
    let (base, target, image) = upgraded();
    let vct_policy = target.plan.spec.home.clone();
    let receipt = base.lifecycle.home.as_ref().unwrap().receipt.clone();

    for status in [
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        let mut sbx = active_sandbox("pre-selection-vct");
        sbx.status = status;
        sbx.runtime = None;
        sbx.lifecycle.suspended_runtime = None;
        sbx.lifecycle.operation = None;
        sbx.work.step = SandboxWorkStep::None;
        if status == SandboxStatus::Failed {
            sbx.failure =
                Some(SandboxReviveFailureClass::ProvisioningFailed.typed_failure("pre-selection"));
        }
        if status == SandboxStatus::Retired {
            sbx.retired_at = Some("2026-11-30T00:00:00Z".into());
        }
        sbx.lifecycle.home = Some(Box::new(
            SandboxHome::reserve(&sbx.id, vct_policy.clone()).unwrap(),
        ));
        assert!(
            matches!(owned_home(&sbx, &target, &image).unwrap(), Owned::Unrelated),
            "terminal pre-selection VCT status={status:?} must be unrelated"
        );

        let mut with_receipt = sbx.clone();
        with_receipt.lifecycle.home.as_mut().unwrap().receipt = receipt.clone();
        assert!(matches!(
            owned_home(&with_receipt, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_rt = sbx.clone();
        with_rt.runtime = Some(sample_runtime(&target.plan.spec.image.uri));
        assert!(matches!(
            owned_home(&with_rt, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_suspended = sbx.clone();
        with_suspended.lifecycle.suspended_runtime =
            Some(Box::new(sample_runtime(&target.plan.spec.image.uri)));
        assert!(matches!(
            owned_home(&with_suspended, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_op = sbx.clone();
        with_op.lifecycle.operation = Some(sample_operation());
        assert!(matches!(
            owned_home(&with_op, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_restore = sbx.clone();
        with_restore.lifecycle.home_restore = Some(Box::new(sample_restore()));
        assert!(matches!(
            owned_home(&with_restore, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_active_update = sbx.clone();
        with_active_update.lifecycle.runtime_update =
            Some(runtime_update_state(image.clone(), None));
        assert!(matches!(
            owned_home(&with_active_update, &target, &image).unwrap(),
            Owned::Blocked
        ));

        let mut with_failed_target_update = sbx;
        with_failed_target_update.lifecycle.runtime_update = Some(runtime_update_state(
            target.plan.spec.image.uri.clone(),
            Some(sample_failure()),
        ));
        assert!(matches!(
            owned_home(&with_failed_target_update, &target, &image).unwrap(),
            Owned::Blocked
        ));
    }

    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Installing,
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
    ] {
        let mut non_terminal = active_sandbox("non-terminal-vct");
        non_terminal.status = status;
        non_terminal.runtime = None;
        non_terminal.lifecycle.home = Some(Box::new(
            SandboxHome::reserve(&non_terminal.id, vct_policy.clone()).unwrap(),
        ));
        assert!(
            matches!(
                owned_home(&non_terminal, &target, &image).unwrap(),
                Owned::Blocked
            ),
            "non-terminal status={status:?} VCT without native_pool must stay blocked"
        );
    }
}

#[test]
fn settled_non_native_and_ephemeral_with_parked_failed_runtime_update_unblock_safely() {
    let (_, target, image) = upgraded();
    let old_image = target.plan.spec.image.uri.clone();

    for with_legacy_home in [false, true] {
        for status in [
            SandboxStatus::Active,
            SandboxStatus::Paused,
            SandboxStatus::Failed,
            SandboxStatus::Retiring,
            SandboxStatus::Retired,
        ] {
            let mut sbx = active_sandbox("settled-non-native-parked-update");
            sbx.status = status;
            sbx.work.step = SandboxWorkStep::None;
            sbx.work.lease = None;
            sbx.lifecycle.operation = None;
            sbx.lifecycle.runtime_update = Some(runtime_update_state(
                old_image.clone(),
                Some(sample_failure()),
            ));
            if with_legacy_home {
                sbx.lifecycle.home = Some(Box::new(legacy_bound_home(&sbx)));
            }
            if matches!(status, SandboxStatus::Active | SandboxStatus::Retiring) {
                sbx.runtime.as_mut().unwrap().runtime_version = old_image.clone();
            } else {
                sbx.runtime = None;
            }
            assert!(
                matches!(owned_home(&sbx, &target, &image).unwrap(), Owned::Unrelated),
                "legacy={with_legacy_home}, status={status:?} with parked failed update must unblock"
            );
        }
    }

    let mut active_update = active_sandbox("ephemeral-active-update");
    active_update.lifecycle.runtime_update = Some(runtime_update_state(old_image.clone(), None));
    assert!(matches!(
        owned_home(&active_update, &target, &image).unwrap(),
        Owned::Blocked
    ));

    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Installing,
        SandboxStatus::Reviving,
    ] {
        let mut sbx = active_sandbox("non-settled-failed-update");
        sbx.status = status;
        sbx.runtime = None;
        sbx.work.step = SandboxWorkStep::None;
        sbx.lifecycle.runtime_update = Some(runtime_update_state(
            old_image.clone(),
            Some(sample_failure()),
        ));
        assert!(matches!(
            owned_home(&sbx, &target, &image).unwrap(),
            Owned::Blocked
        ));
    }

    let mut scheduled = active_sandbox("ephemeral-scheduled");
    scheduled.work.step = SandboxWorkStep::RunLifecycleOperation;
    scheduled.lifecycle.runtime_update = Some(runtime_update_state(
        old_image.clone(),
        Some(sample_failure()),
    ));
    assert!(matches!(
        owned_home(&scheduled, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut leased = active_sandbox("ephemeral-leased");
    leased.work.lease = Some(SandboxWorkLease {
        holder: "worker-1".into(),
        fence: 1,
        expires_at: "2026-11-30T00:05:00Z".into(),
    });
    leased.lifecycle.runtime_update = Some(runtime_update_state(
        old_image.clone(),
        Some(sample_failure()),
    ));
    assert!(matches!(
        owned_home(&leased, &target, &image).unwrap(),
        Owned::Blocked
    ));

    let mut with_op = active_sandbox("ephemeral-op");
    with_op.lifecycle.operation = Some(sample_operation());
    with_op.lifecycle.runtime_update =
        Some(runtime_update_state(old_image, Some(sample_failure())));
    assert!(matches!(
        owned_home(&with_op, &target, &image).unwrap(),
        Owned::Blocked
    ));
}
