//! Bounded, non-PII diagnostic classification for `sandbox_unsettled` deferrals.
use super::*;
use layer2_core::sandbox::{SandboxNativePool, SandboxWorkStep};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UnsettledSandboxDiagnostics {
    pub(super) sandbox_status: &'static str,
    pub(super) deferral_subreason: &'static str,
    pub(super) has_work_step: bool,
    pub(super) has_operation: bool,
    pub(super) native_cleaned: bool,
    pub(super) has_cleanup: bool,
    pub(super) has_runtime_update: bool,
    pub(super) has_native_pool: bool,
    pub(super) target_bound: bool,
}

/// Accounts for a `Blocked` Sandbox during a spare-drain scan.
///
/// Returns `Ok(None)` when the Sandbox's retained home or assigned Claim is
/// safely recorded in `evidence`, or `Ok(Some(diag))` with the exact bounded
/// deferral subreason when spare drain must defer on `sandbox_unsettled`.
pub(super) fn record_blocked_for_drain(
    sandbox: &Sandbox,
    target: &PoolTarget,
    evidence: &mut NativePoolDrain,
) -> Result<Option<UnsettledSandboxDiagnostics>, WarmPoolError> {
    if eligibility::superseded_home_blocks_target(sandbox, target)? {
        let native = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.native_pool.as_deref());
        return Ok(Some(classify(
            sandbox,
            target,
            native,
            "superseded_home_retained",
        )));
    }
    if let Some(home) = eligibility::settled_native_home(sandbox, target)? {
        evidence.homes.push(home);
        return Ok(None);
    }
    let Some(native) = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.native_pool.as_ref())
    else {
        return Ok(Some(classify(sandbox, target, None, "no_native_pool")));
    };
    if target.binding.as_ref() != Some(&native.request.pool) {
        let subreason = if target.binding.is_none() {
            "target_unbound"
        } else if native.request.pool.config_sha256 != target.plan.config_sha256 {
            "other_pool_reference"
        } else {
            "binding_mismatch"
        };
        return Ok(Some(classify(sandbox, target, Some(native), subreason)));
    }
    let Some(claim) = native.claim.as_ref().filter(|claim| {
        !native.cleaned
            && native.cleanup.is_none()
            && claim.request == native.request
            && claim.sandbox_name.is_some()
    }) else {
        let subreason = if native.cleaned {
            "native_already_cleaned"
        } else if native.cleanup.is_some() {
            "cleanup_in_progress"
        } else {
            match native.claim.as_ref() {
                None => "missing_claim",
                Some(claim) if claim.request != native.request => "claim_request_mismatch",
                Some(_) => "unassigned_claim",
            }
        };
        return Ok(Some(classify(sandbox, target, Some(native), subreason)));
    };
    if matches!(
        sandbox.status,
        SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
    ) {
        evidence.terminal_claim_uids.insert(claim.uid.clone());
    }
    evidence.claims.push(claim.clone());
    Ok(None)
}

pub(super) fn log_unsettled_deferral(target: &PoolTarget, diag: UnsettledSandboxDiagnostics) {
    tracing::info!(
        target: "cma::warm_pools",
        pool = %target.id,
        machine = target.machine,
        reason = "sandbox_unsettled",
        sandbox_status = diag.sandbox_status,
        deferral_subreason = diag.deferral_subreason,
        has_work_step = diag.has_work_step,
        has_operation = diag.has_operation,
        native_cleaned = diag.native_cleaned,
        has_cleanup = diag.has_cleanup,
        has_runtime_update = diag.has_runtime_update,
        has_native_pool = diag.has_native_pool,
        target_bound = diag.target_bound,
        "native warm pool retirement deferred"
    );
}

fn classify(
    sandbox: &Sandbox,
    target: &PoolTarget,
    native: Option<&SandboxNativePool>,
    deferral_subreason: &'static str,
) -> UnsettledSandboxDiagnostics {
    UnsettledSandboxDiagnostics {
        sandbox_status: sandbox.status.name(),
        deferral_subreason,
        has_work_step: sandbox.work.step != SandboxWorkStep::None,
        has_operation: sandbox.lifecycle.operation.is_some(),
        native_cleaned: native.is_some_and(|n| n.cleaned),
        has_cleanup: native.is_some_and(|n| n.cleanup.is_some()),
        has_runtime_update: sandbox
            .runtime_update_request()
            .is_some_and(|request| request.completed_at.is_none()),
        has_native_pool: native.is_some(),
        target_bound: target.binding.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::native_warm_pools::retirement::eligibility::{owned_home, Owned};
    use crate::store::native_warm_pools::retirement::eligibility_tests::upgraded;
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::SandboxReviveFailureClass;

    #[test]
    fn failed_sandbox_with_unassigned_claim_stays_fail_closed_and_reports_exact_diagnostics() {
        let (mut sandbox, target, image) = upgraded();
        sandbox.status = SandboxStatus::Failed;
        sandbox.runtime = None;
        sandbox.work.step = SandboxWorkStep::None;
        sandbox.failure =
            Some(SandboxReviveFailureClass::ProvisioningFailed.typed_failure("claim unassigned"));
        {
            let home = sandbox.lifecycle.home.as_mut().unwrap();
            home.receipt = None;
            home.native_pool
                .as_mut()
                .unwrap()
                .claim
                .as_mut()
                .unwrap()
                .sandbox_name = None;
        }
        sandbox.validate().unwrap();
        // Live unassigned K8s SandboxClaim still exists until cleanup_native_home cleans it.
        assert!(matches!(
            owned_home(&sandbox, &target, &image).unwrap(),
            Owned::Blocked
        ));
        let mut drain = NativePoolDrain::default();
        let diag = record_blocked_for_drain(&sandbox, &target, &mut drain)
            .unwrap()
            .expect("unassigned claim must stay fail-closed as sandbox_unsettled");
        assert_eq!(
            diag,
            UnsettledSandboxDiagnostics {
                sandbox_status: "failed",
                deferral_subreason: "unassigned_claim",
                has_work_step: false,
                has_operation: false,
                native_cleaned: false,
                has_cleanup: false,
                has_runtime_update: false,
                has_native_pool: true,
                target_bound: true,
            }
        );
    }

    #[test]
    fn unsettled_diagnostics_classify_every_deferral_subreason_without_pii() {
        let (base, target, _) = upgraded();

        // 1. no_native_pool
        let mut no_pool = active_sandbox("no-pool");
        no_pool.status = SandboxStatus::Provisioning;
        no_pool.runtime = None;
        no_pool.work.step = SandboxWorkStep::ProvisionRuntime;
        let diag = record_blocked_for_drain(&no_pool, &target, &mut NativePoolDrain::default())
            .unwrap()
            .unwrap();
        assert_eq!(diag.deferral_subreason, "no_native_pool");
        assert_eq!(diag.sandbox_status, "provisioning");
        assert!(diag.has_work_step);
        assert!(!diag.has_native_pool);

        // 2. target_unbound
        let mut provisioning = base.clone();
        provisioning.status = SandboxStatus::Provisioning;
        let mut unbound_target = target.clone();
        unbound_target.binding = None;
        let diag = record_blocked_for_drain(
            &provisioning,
            &unbound_target,
            &mut NativePoolDrain::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(diag.deferral_subreason, "target_unbound");
        assert!(!diag.target_bound);

        // 3. binding_mismatch
        let mut mismatched = target.clone();
        mismatched.binding.as_mut().unwrap().uid = "other-uid".into();
        let diag =
            record_blocked_for_drain(&provisioning, &mismatched, &mut NativePoolDrain::default())
                .unwrap()
                .unwrap();
        assert_eq!(diag.deferral_subreason, "binding_mismatch");
        assert!(diag.target_bound);

        // 4. missing_claim
        let mut missing_claim = provisioning.clone();
        missing_claim.lifecycle.home.as_mut().unwrap().receipt = None;
        missing_claim
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .native_pool
            .as_mut()
            .unwrap()
            .claim = None;
        let diag =
            record_blocked_for_drain(&missing_claim, &target, &mut NativePoolDrain::default())
                .unwrap()
                .unwrap();
        assert_eq!(diag.deferral_subreason, "missing_claim");

        // 5. claim_request_mismatch
        let mut bad_req = provisioning.clone();
        bad_req.lifecycle.home.as_mut().unwrap().receipt = None;
        bad_req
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
            .request
            .runtime_generation = 99;
        let diag = record_blocked_for_drain(&bad_req, &target, &mut NativePoolDrain::default())
            .unwrap()
            .unwrap();
        assert_eq!(diag.deferral_subreason, "claim_request_mismatch");

        // 6. native_already_cleaned
        let mut cleaned = provisioning;
        cleaned
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .native_pool
            .as_mut()
            .unwrap()
            .cleaned = true;
        let diag = record_blocked_for_drain(&cleaned, &target, &mut NativePoolDrain::default())
            .unwrap()
            .unwrap();
        assert_eq!(diag.deferral_subreason, "native_already_cleaned");
        assert!(diag.native_cleaned);
    }

    #[test]
    fn deferred_unsettled_preserves_reason_and_all_ten_bounded_subreasons_without_pii() {
        let (base, target, image) = upgraded();
        let mut other = target.clone();
        other.id = "pool-c".into();
        other.plan.config_sha256 = "c".repeat(64);
        other.plan.spec.image.uri = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
        if let Some(binding) = other.binding.as_mut() {
            binding.config_sha256 = other.plan.config_sha256.clone();
            binding.spec.image.uri = other.plan.spec.image.uri.clone();
            binding.name = "pool-c".into();
            binding.uid = "pool-uid-c".into();
        }
        let assert_fenced = |sandbox: &Sandbox, pool: &PoolTarget, expected: &'static str| {
            let diag = record_blocked_for_drain(sandbox, pool, &mut NativePoolDrain::default())
                .unwrap()
                .unwrap_or_else(|| panic!("expected deferral for subreason={expected}"));
            assert_eq!(diag.deferral_subreason, expected);
            let RetirementScan::Blocked(failure) = deferred_unsettled(pool, diag) else {
                panic!("expected RetirementScan::Blocked");
            };
            assert_eq!(failure.phase, "retirement");
            assert_eq!(failure.reason, "sandbox_unsettled");
            assert_eq!(failure.subreason, Some(expected));
            assert!(!failure.message.contains(sandbox.id.as_str()));
        };

        // Retiring with `native.claim == None && !native.cleaned` MUST stay fenced (`missing_claim`).
        let mut retiring_missing_claim = base.clone();
        retiring_missing_claim.status = SandboxStatus::Retiring;
        retiring_missing_claim.runtime = None;
        {
            let home = retiring_missing_claim.lifecycle.home.as_mut().unwrap();
            home.receipt = None;
            let native = home.native_pool.as_mut().unwrap();
            native.claim = None;
            native.cleanup = None;
            native.cleaned = false;
        }
        retiring_missing_claim.validate().unwrap();
        assert!(matches!(
            owned_home(&retiring_missing_claim, &target, &image).unwrap(),
            Owned::Blocked
        ));
        assert_fenced(&retiring_missing_claim, &target, "missing_claim");

        // Provisioning & Installing with `home.native_pool == None` MUST stay fenced (`no_native_pool`).
        for status in [SandboxStatus::Provisioning, SandboxStatus::Installing] {
            let mut pre_select = active_sandbox("pre-select");
            pre_select.status = status;
            pre_select.runtime = None;
            assert!(matches!(
                owned_home(&pre_select, &target, &image).unwrap(),
                Owned::Blocked
            ));
            assert_fenced(&pre_select, &target, "no_native_pool");
        }

        // Remaining bounded subreasons:
        let mut unassigned = base.clone();
        unassigned.status = SandboxStatus::Failed;
        unassigned.runtime = None;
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
        assert_fenced(&unassigned, &target, "unassigned_claim");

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
            native.cleanup = Some(layer3_adapter::agent_sandbox::NativePoolCleanup {
                request: native.request.clone(),
                claim: native.claim.clone(),
                members: vec![],
            });
            native.cleaned = false;
        }
        assert_fenced(&cleaning, &target, "cleanup_in_progress");

        let mut superseded = active_sandbox("superseded");
        superseded.lifecycle.superseded_homes = vec![layer2_core::sandbox::SandboxSupersededHome {
            restore_id: "restore-1".into(),
            home: base.lifecycle.home.clone().unwrap(),
            home_identity: "id-1".into(),
            source_generation: 1,
            superseded_at: "2026-11-30T00:00:00Z".into(),
        }];
        assert_fenced(&superseded, &target, "superseded_home_retained");

        let mut prov = base.clone();
        prov.status = SandboxStatus::Provisioning;
        let mut unbound = target.clone();
        unbound.binding = None;
        assert_fenced(&prov, &unbound, "target_unbound");

        let mut mismatched = target.clone();
        mismatched.binding.as_mut().unwrap().uid = "other-uid".into();
        assert_fenced(&prov, &mismatched, "binding_mismatch");

        let mut active_other = base.clone();
        active_other.lifecycle.runtime_update =
            Some(layer2_core::sandbox::SandboxRuntimeUpdateState {
                checked_at: "2026-11-30T00:00:00Z".into(),
                observed_version: other.plan.spec.image.uri.clone(),
                request: Some(layer2_core::sandbox::SandboxRuntimeUpdateRequest {
                    target_version: other.plan.spec.image.uri.clone(),
                    requested_at: "2026-11-30T00:00:00Z".into(),
                    automatic: false,
                    started_at: Some("2026-11-30T00:01:00Z".into()),
                    completed_at: None,
                    failure: None,
                    retained_transition: None,
                }),
            });
        assert_fenced(&active_other, &other, "other_pool_reference");

        let mut cleaned_rt = base;
        cleaned_rt.status = SandboxStatus::Retiring;
        cleaned_rt
            .lifecycle
            .home
            .as_mut()
            .unwrap()
            .native_pool
            .as_mut()
            .unwrap()
            .cleaned = true;
        assert_fenced(&cleaned_rt, &target, "native_already_cleaned");

        let mut bad_claim = prov;
        bad_claim.lifecycle.home.as_mut().unwrap().receipt = None;
        bad_claim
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
            .request
            .runtime_generation = 99;
        assert_fenced(&bad_claim, &target, "claim_request_mismatch");
    }
}
