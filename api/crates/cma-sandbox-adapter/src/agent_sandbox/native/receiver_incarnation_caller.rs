//! Layer 3 access to the exact ready runtime Pod.

use super::{model, rejected, AgentSandboxClient, PodBinding};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::Result;
use crate::receiver_incarnation::observe_receiver_incarnation;
pub(crate) use crate::receiver_incarnation::ReceiverIncarnation;

impl AgentSandboxClient {
    // formal: core — Use the existing ready Pod and compare its actual binding with the captured one. | cma_sandbox_adapter::agent_sandbox::receiver_incarnation::observe_receiver_incarnation
    pub(crate) async fn receiver_incarnation(
        &self,
        runtime: &RuntimeHandle,
        expected: &PodBinding,
    ) -> Result<ReceiverIncarnation> {
        let (sandbox, pod) = self.ready_runtime_pod(runtime).await?;
        let current = model::runtime_pod_binding(&sandbox, &pod)?;
        observe_receiver_incarnation(&sandbox, &pod, &current, expected).map_err(rejected)
    }
}
