#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PoolFailure {
    pub(crate) phase: &'static str,
    pub(crate) reason: &'static str,
    pub(crate) subreason: Option<&'static str>,
    pub(crate) message: &'static str,
}

pub(super) const SPARE_DRAIN_PENDING: PoolFailure = PoolFailure::retirement(
    "spare_drain_pending",
    "Waiting for the controller to confirm zero spare capacity on the original pool. Check controller progress if this persists.",
);

pub(super) const DEFINITION_DELETION_PENDING: PoolFailure = PoolFailure::retirement(
    "definition_deletion_pending",
    "Waiting for Kubernetes foreground deletion to remove the retired pool definitions. Check finalizers if this persists.",
);

pub(super) fn is_pending_retirement(
    failure: &layer1_public::rest::admin::warm_pools::WarmPoolFailure,
) -> bool {
    (failure.phase == SPARE_DRAIN_PENDING.phase && failure.reason == SPARE_DRAIN_PENDING.reason)
        || (failure.phase == DEFINITION_DELETION_PENDING.phase
            && failure.reason == DEFINITION_DELETION_PENDING.reason)
}

impl PoolFailure {
    pub(crate) const fn retirement(reason: &'static str, message: &'static str) -> Self {
        Self {
            phase: "retirement",
            reason,
            subreason: None,
            message,
        }
    }

    pub(crate) const fn retirement_with_subreason(
        reason: &'static str,
        subreason: &'static str,
        message: &'static str,
    ) -> Self {
        Self {
            phase: "retirement",
            reason,
            subreason: Some(subreason),
            message,
        }
    }

    pub(crate) const fn apply(reason: &'static str, message: &'static str) -> Self {
        Self {
            phase: "reconciliation",
            reason,
            subreason: None,
            message,
        }
    }
}

pub(super) fn report(target: &super::PoolTarget, operation: &str, reason: &str, error: &str) {
    tracing::warn!(
        target: "cma::warm_pools",
        pool = %target.id,
        revision = target.revision,
        operation,
        reason,
        error,
        "native warm pool reconciliation failed"
    );
}

pub(super) fn store_error(
    target: &super::PoolTarget,
    operation: &str,
    error: super::WarmPoolError,
    failure: PoolFailure,
) -> PoolFailure {
    let category = match error {
        super::WarmPoolError::Forbidden => "forbidden",
        super::WarmPoolError::Invalid => "invalid",
        super::WarmPoolError::Conflict => "conflict",
        super::WarmPoolError::NotFound => "not_found",
        super::WarmPoolError::Unavailable => "unavailable",
        super::WarmPoolError::ProviderConfigurationDrift => "provider_configuration_drift",
    };
    report(target, operation, failure.reason, category);
    failure
}

pub(super) fn provider_error(
    target: &super::PoolTarget,
    operation: &str,
    error: &layer3_adapter::AdapterError,
    fallback: PoolFailure,
) -> PoolFailure {
    use layer3_adapter::AdapterError::*;
    // Provider error strings can carry request data. Log only bounded diagnostics.
    let (category, detail) = match error {
        NativePoolBindingUidMismatch => ("binding_uid_mismatch", Some("The original pool or template has been replaced. Check the recorded pool binding.")),
        NativePoolTargetWatermarkDrift => ("target_watermark_drift", Some("The provider target differs from its recorded capacity. Submit an explicit resize to the live capacity or zero.")),
        NativePoolTargetSuperseded => ("target_superseded", Some("The provider retained a different or newer target. Refresh the pool before retrying.")),
        NativePoolConfigurationDrift => ("configuration_drift", Some("The provider configuration differs from the recorded plan. Restore the original pool and template policy before retrying.")),
        NativePoolDefinitionAbsent { .. } => ("definition_absent", Some("An original pool definition is missing. Check the pool and template before making further capacity changes.")),
        NativePoolDrainAttachedMember => ("spare_drain_attached_member", Some("A Sandbox still has a pool attachment that cannot be drained safely. Check its original member and Claim identities.")),
        NativePoolDrainUnrecordedClaim => ("spare_drain_unrecorded_claim", Some("An unrecorded or ambiguous Claim may still consume this pool. Check its original allocation and provider references.")),
        AdmittedSandboxSpecDrift => ("admitted_spec_drift", None),
        Unavailable(_) => ("unavailable", None),
        Rejected(_) => ("rejected", None),
        Unsupported(_) => ("unsupported", None),
        AtCapacity(_) | RuntimeCapacity(_) => ("at_capacity", None),
        _ => ("adapter_failure", None),
    };
    let failure = detail.map_or(fallback, |message| PoolFailure {
        phase: fallback.phase,
        reason: category,
        subreason: None,
        message,
    });
    report(target, operation, failure.reason, category);
    failure
}
