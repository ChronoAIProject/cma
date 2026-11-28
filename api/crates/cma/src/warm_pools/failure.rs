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
