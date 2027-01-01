//! Layer 3 provider and ownership validators for the infrastructure census.
use super::{api_error, model, rejected, unavailable, AgentSandboxClient};
use cma_sandbox_contract::error::Result;
use crate::metric_candidates::{self, MetricCandidates};
use futures_util::FutureExt;

impl AgentSandboxClient {
    // formal: core — Forward the actual LIST mode and selector with the same Pod, controller and binding validators. | cma_sandbox_adapter::metric_candidates::metric_candidates
    pub async fn metric_candidates(&self, after: Option<&str>) -> Result<MetricCandidates> {
        metric_candidates::metric_candidates(
            &self.pods,
            self.zero_list_enabled(),
            || self.selector(),
            after,
            |pod| {
                let client = self.clone();
                async move {
                    metric_candidates::metric_candidate(
                        &pod,
                        &client.config.namespace,
                        &client.config.deployment,
                        &client.sandboxes,
                        &client.claims,
                        |pod, name, uid| model::owned_pod(pod, &client.config, name, uid),
                        async |member| client.pools.metric_controller(member).await,
                        model::pod_binding,
                        api_error,
                        rejected,
                    )
                    .await
                }
                .boxed()
            },
            api_error,
            unavailable,
        )
        .await
    }
}
