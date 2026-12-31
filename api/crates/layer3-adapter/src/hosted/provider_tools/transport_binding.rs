//! Keep the existing Hosted tool binding entry points over the relocated relay.

use super::*;
use crate::RuntimeCredential;
use cma_sandbox_adapter::hosted_provider_relay::{provider_tool_relay, same_provider_relay};

pub(super) use cma_sandbox_adapter::hosted_provider_relay::ProviderToolRelay as Relay;

impl HostedProviderToolBinding {
    /// Trusted source only: the capability must resolve to this exact provider
    /// binding, Agent creation, native conversation and runtime incarnation.
    /// The relay supplies the current issuer credential only on the server.
    // formal: blocked — Store the original provider relay after Adapter has checked its origin and envelope. | URL rendering and Wire credential | Reuse the original binding provenance and retain its typed invalid error. | provider_relay_rejects_issuer_and_access_credentials_and_other_scopes
    pub fn with_transport(
        mut self,
        origin: &str,
        credential: RuntimeCredential,
    ) -> crate::Result<Self> {
        self.relay = Some(
            provider_tool_relay(origin, credential, self.provenance_sha256())
                .ok_or_else(invalid)?,
        );
        Ok(self)
    }

    // formal: no decision — Borrow the origin from the original optional relay.
    pub fn transport_origin(&self) -> Option<&str> {
        self.relay.as_ref().map(|relay| relay.origin.as_str())
    }

    /// Compare transport independently of the adapter's fresh proxy observation.
    // formal: blocked — Compare the actual retained relays through the checked Adapter rule. | Cross-crate Wire credential projection | Forward both actual optional relays and compare the original three fields. | provider_relay_refreshed_transport_matches_only_the_original_fields
    pub fn same_transport(&self, other: &Self) -> bool {
        same_provider_relay(self.relay.as_ref(), other.relay.as_ref())
    }
}
