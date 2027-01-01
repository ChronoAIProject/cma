use super::HostedAdapter;
use crate::hosted::{HostedProviderToolBinding, HostedProviderToolSource};
use crate::{AdapterError, AgentOpenRequest, RuntimeHandle};
use cma_sandbox_adapter::hosted_provider_tools::{self, ProviderToolRefusal};
use std::sync::Arc;

impl HostedAdapter {
    // formal: no decision — Store the supplied provider source unchanged.
    pub fn with_provider_tools(mut self, source: Arc<dyn HostedProviderToolSource>) -> Self {
        self.provider_tools = Some(source);
        self
    }

    // formal: blocked — Supply the existing provider source, retained state and runtime exchange. | Hosted runtime and supervisor transport | Pass the full original request and exact binding to the checked provider tool scope. | provider_tool_resolver_checks_the_live_binding_before_dispatch
    pub(super) async fn resolve_provider_tools(
        &self,
        handle: &RuntimeHandle,
        request: &AgentOpenRequest,
        fence: u64,
    ) -> crate::Result<Option<HostedProviderToolBinding>> {
        hosted_provider_tools::resolve_provider_tools(
            self.provider_tools.as_deref(),
            (handle, request, fence),
            |source, handle, request, fence| source.resolve(handle, request, fence),
            HostedProviderToolBinding::scope,
            || async {
                let state = self.known_state(handle).await?;
                Ok((state.provision.sandbox_id, state.provision.generation))
            },
            |frame| self.exchange(handle, frame),
            HostedProviderToolBinding::observe,
            provider_tool_refusal,
        )
        .await
    }
}

// formal: blocked — Keep the original Layer 3 refusal categories and text. | Cross-crate ProviderToolRefusal | Map the two typed Adapter refusals to the original diagnostics. | provider_tool_refusals_keep_the_original_rejected_errors
fn provider_tool_refusal(value: ProviderToolRefusal) -> AdapterError {
    match value {
        ProviderToolRefusal::ChangedScope => {
            AdapterError::Rejected("provider tool attachment scope changed".into())
        }
        ProviderToolRefusal::UnexpectedReply => {
            AdapterError::Rejected("runtime did not prove its tool endpoint".into())
        }
    }
}

#[cfg(test)]
#[path = "adapter_provider_tool_bindings_tests.rs"]
mod tests;
