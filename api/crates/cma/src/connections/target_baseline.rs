use std::sync::Arc;

use cma_connections::{ConnectionBaselineLookup, ConnectionError};
use layer2_core::{sandbox::SandboxPolicySource, ServiceId};

pub(super) struct SandboxBaselines(pub(super) Arc<dyn SandboxPolicySource>);

#[async_trait::async_trait]
impl ConnectionBaselineLookup for SandboxBaselines {
    // formal: blocked — Async SandboxPolicySource supplies the baseline read by the verified inclusion rule.
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        self.0
            .current_sandbox_policy()
            .await
            .map(|policy| policy.baseline_services)
            .map_err(|_| ConnectionError::Unavailable)
    }
}
