//! Provider tool binding evidence and the exact retained supervisor observation.

use cma_runtime_wire::agent::AgentOpenRequest;
use cma_runtime_wire::provider_finality::identifier;
use cma_runtime_wire::runtime::{RuntimeCredential, RuntimeHandle};
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::tool_proxy::{ToolProxyRequest, ToolProxyStatus, LOCAL_TOOL_PROXY_URL};

use super::hosted_provider_relay::{provider_tool_relay, same_provider_relay, ProviderToolRelay};
use super::provider_binding_policy::{
    provider_binding_authority, provider_binding_rejoin, provider_tool_descriptor,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedToolOpenReceipt {
    pub boot_id: String,
    pub conversation: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderToolBinding {
    provenance_sha256: String,
    runtime: RuntimeHandle,
    request: AgentOpenRequest,
    authority_fence: u64,
    proxy: ToolProxyRequest,
    retained: Option<HostedToolOpenReceipt>,
    observed: Option<ToolProxyStatus>,
    relay: Option<ProviderToolRelay>,
}

pub enum ProviderToolBindingError {
    Authority,
    Wire(WireValueError),
}

impl ProviderToolBinding {
    // formal: blocked — Construct the exact binding after validating the original proxy and retained receipt. | Wire proxy and digest validation | Apply provider_binding_authority to the actual provenance and fence before checking the full request hash and the optional retained receipt. | hosted_provider_binding::binding_constructor_preserves_refusal_order
    pub fn new(
        provenance_sha256: String,
        runtime: RuntimeHandle,
        request: AgentOpenRequest,
        authority_fence: u64,
        proxy: ToolProxyRequest,
        retained: Option<HostedToolOpenReceipt>,
    ) -> Result<Self, ProviderToolBindingError> {
        proxy.validate().map_err(ProviderToolBindingError::Wire)?;
        if !provider_binding_authority(&provenance_sha256, authority_fence)
            || !request.has_valid_sha256()
        {
            return Err(ProviderToolBindingError::Authority);
        }
        if let Some(receipt) = &retained {
            if !identifier(&receipt.conversation)
                || (ToolProxyStatus {
                    request: proxy.clone(),
                    boot_id: receipt.boot_id.clone(),
                })
                .validate_for(&proxy)
                .is_err()
            {
                return Err(ProviderToolBindingError::Authority);
            }
        }
        Ok(Self {
            provenance_sha256,
            runtime,
            request,
            authority_fence,
            proxy,
            retained,
            observed: None,
            relay: None,
        })
    }

    // formal: no decision — Borrow the original four binding scope fields.
    pub fn scope(&self) -> (&RuntimeHandle, &AgentOpenRequest, u64, &ToolProxyRequest) {
        (
            &self.runtime,
            &self.request,
            self.authority_fence,
            &self.proxy,
        )
    }

    // formal: no decision — Borrow the original optional supervisor observation.
    pub fn observed(&self) -> Option<&ToolProxyStatus> {
        self.observed.as_ref()
    }

    // formal: no decision — Borrow the original retained provenance.
    pub fn provenance_sha256(&self) -> &str {
        &self.provenance_sha256
    }

    // formal: blocked — Replace the held supervisor observation after exact proxy validation. | Wire ToolProxyStatus validation | Validate against the original proxy and copy the actual accepted observation. | hosted_provider_binding::binding_rejoin_uses_the_exact_observed_boot_and_conversation
    pub fn observe(&mut self, status: ToolProxyStatus) -> Result<(), WireValueError> {
        status.validate_for(&self.proxy)?;
        self.observed = Some(status);
        Ok(())
    }

    // formal: core — Match the original retained receipt and supervisor boot. | hosted::provider_binding_policy::provider_binding_rejoin
    pub fn retained_for(&self, conversation: &str) -> bool {
        provider_binding_rejoin(
            self.retained
                .as_ref()
                .map(|receipt| (receipt.conversation.as_str(), receipt.boot_id.as_str())),
            self.observed.as_ref().map(|status| status.boot_id.as_str()),
            conversation,
        )
    }

    // formal: blocked — Render the original provider relay and retain it as the transport. | URL and Wire credential | Apply original relay origin and envelope rules with the held provenance. | hosted_provider_binding::binding_preserves_descriptor_and_clone_lengths
    pub fn with_transport(
        mut self,
        origin: &str,
        credential: RuntimeCredential,
    ) -> Result<Self, ProviderToolBindingError> {
        self.relay = Some(
            provider_tool_relay(origin, credential, self.provenance_sha256())
                .ok_or(ProviderToolBindingError::Authority)?,
        );
        Ok(self)
    }

    // formal: no decision — Borrow the origin from the existing optional relay.
    pub fn transport_origin(&self) -> Option<&str> {
        self.relay.as_ref().map(|relay| relay.origin.as_str())
    }

    // formal: blocked — Compare the exact retained optional transports. | Wire credential projection | Use the original relay origin endpoint and credential comparison. | hosted_provider_binding::binding_preserves_descriptor_and_clone_lengths
    pub fn same_transport(&self, other: &Self) -> bool {
        same_provider_relay(self.relay.as_ref(), other.relay.as_ref())
    }

    // formal: core — Select the original relay or local descriptor. | hosted::provider_binding_policy::provider_tool_descriptor
    pub fn descriptor(&self) -> (&str, Option<&RuntimeCredential>) {
        provider_tool_descriptor(
            self.relay
                .as_ref()
                .map(|relay| (relay.endpoint.as_str(), &relay.credential)),
            LOCAL_TOOL_PROXY_URL,
        )
    }
    // formal: blocked — Read each value's exact allocation length for the original ingress plan. | Wire credential and Rust String storage | Keep the positions, including zero for absent values, so the original allocation check sees every owned field. | hosted_provider_binding::binding_preserves_descriptor_and_clone_lengths
    pub fn clone_component_lengths(&self) -> [usize; 19] {
        [
            self.provenance_sha256.len(),
            self.runtime.0.len(),
            self.request.operation_id.len(),
            self.request.request_sha256.len(),
            self.request
                .resume_conversation
                .as_ref()
                .map_or(0, String::len),
            self.request.options.model.as_ref().map_or(0, String::len),
            self.request.options.working_directory.len(),
            self.request.options.home_directory.len(),
            self.request.options.slot.0.len(),
            self.proxy.sandbox_id.len(),
            self.proxy.endpoint.len(),
            self.retained
                .as_ref()
                .map_or(0, |receipt| receipt.boot_id.len()),
            self.retained
                .as_ref()
                .map_or(0, |receipt| receipt.conversation.len()),
            self.observed
                .as_ref()
                .map_or(0, |status| status.boot_id.len()),
            self.observed
                .as_ref()
                .map_or(0, |status| status.request.sandbox_id.len()),
            self.observed
                .as_ref()
                .map_or(0, |status| status.request.endpoint.len()),
            self.relay.as_ref().map_or(0, |relay| relay.origin.len()),
            self.relay.as_ref().map_or(0, |relay| relay.endpoint.len()),
            self.relay
                .as_ref()
                .map_or(0, |relay| relay.credential.expose().len()),
        ]
    }
}
