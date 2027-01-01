//! Keep the existing Hosted tool binding entry points.

use super::*;
use crate::RuntimeCredential;

impl HostedProviderToolBinding {
    /// Trusted source only: the capability must resolve to this exact provider
    /// binding, Agent creation, native conversation and runtime incarnation.
    /// The relay supplies the current issuer credential only on the server.
    // formal: blocked — Forward the original relay update to the Adapter binding. | URL and opaque Wire credential | Apply the same origin and capability checks with the original binding scope. | provider_relay_rejects_issuer_and_access_credentials_and_other_scopes
    pub fn with_transport(
        self,
        origin: &str,
        credential: RuntimeCredential,
    ) -> crate::Result<Self> {
        self.0.with_transport(origin, credential).map(Self).map_err(binding_error)
    }

    pub fn transport_origin(&self) -> Option<&str> {
        self.0.transport_origin()
    }

    /// Compare transport independently of the adapter's fresh proxy observation.
    // formal: blocked — Compare the actual retained provider relays. | Cross-crate Wire credential projection | The Adapter compares the original three transport fields. | provider_relay_refreshed_transport_matches_only_the_original_fields
    pub fn same_transport(&self, other: &Self) -> bool {
        self.0.same_transport(&other.0)
    }
}
