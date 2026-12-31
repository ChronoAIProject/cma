use cma_types::ServiceId;

use super::ConnectionError;

/// Read the baseline service grants from the current Sandbox policy.
#[async_trait::async_trait]
pub trait ConnectionBaselineLookup: Send + Sync {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError>;
}

// formal: core — Carry only the successful baseline read into the calculation. | crate::rules::connection_policy_read
pub(super) async fn read(
    baseline: &dyn ConnectionBaselineLookup,
) -> Result<Vec<ServiceId>, ConnectionError> {
    crate::rules::connection_policy_read(baseline.baseline_services().await)
        .ok_or(ConnectionError::Unavailable)
}
