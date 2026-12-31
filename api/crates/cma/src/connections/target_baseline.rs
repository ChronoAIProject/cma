use std::sync::Arc;

use cma_connections::{ConnectionBaselineLookup, ConnectionError};
use layer2_core::{sandbox::SandboxPolicySource, ServiceId};

pub(super) struct SandboxBaselines(pub(super) Arc<dyn SandboxPolicySource>);

#[async_trait::async_trait]
impl ConnectionBaselineLookup for SandboxBaselines {
    // formal: blocked — The async SandboxPolicySource returns a policy or its store error. Connections connection_policy_read checks the observed outcome. | profile_target_distinguishes_an_unavailable_baseline_from_a_missing_revision
    async fn baseline_services(&self) -> Result<Vec<ServiceId>, ConnectionError> {
        self.0
            .current_sandbox_policy()
            .await
            .map(|policy| policy.baseline_services)
            .map_err(|_| ConnectionError::Unavailable)
    }
}
