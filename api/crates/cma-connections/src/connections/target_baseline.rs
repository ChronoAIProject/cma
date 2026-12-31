use cma_types::ServiceId;

use super::ConnectionError;

/// Read the baseline service grants from the current Sandbox policy.
#[async_trait::async_trait]
pub trait ConnectionBaselineLookup: Send + Sync {
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError>;
}
