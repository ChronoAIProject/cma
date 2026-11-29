#[derive(Clone, Copy)]
pub(crate) struct PoolFailure {
    pub(crate) phase: &'static str,
    pub(crate) reason: &'static str,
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
            message,
        }
    }

    pub(crate) const fn apply(reason: &'static str, message: &'static str) -> Self {
        Self {
            phase: "reconciliation",
            reason,
            message,
        }
    }
}
