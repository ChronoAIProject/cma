//! Render the conversation-scoped provider relay from the original origin and capability.

use cma_runtime_wire::runtime::RuntimeCredential;

use super::provider_relay_policy::{
    provider_relay_envelope, provider_relay_identity, provider_relay_origin, RelayIdentity,
    RelayOrigin,
};

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderToolRelay {
    pub origin: String,
    pub endpoint: String,
    pub credential: RuntimeCredential,
}

// formal: blocked — Parse and render the original relay URL. | URL parser and opaque Wire credential | Apply provider_relay_origin to the parsed components before checking the actual credential envelope against the held scope. | hosted_provider_relay::relay_preserves_the_original_origin_and_endpoint
pub fn provider_tool_relay(
    origin: &str,
    credential: RuntimeCredential,
    provenance: &str,
) -> Option<ProviderToolRelay> {
    let mut endpoint = url::Url::parse(origin).ok()?;
    if !provider_relay_origin(RelayOrigin {
        scheme: endpoint.scheme(),
        host: endpoint.host_str(),
        username: endpoint.username(),
        password: endpoint.password(),
        query: endpoint.query(),
        fragment: endpoint.fragment(),
        path: endpoint.path(),
    }) || !provider_relay_envelope(credential.expose().as_bytes(), provenance.as_bytes())
    {
        return None;
    }
    let origin = endpoint.to_string();
    endpoint.set_path("/api/v1/provider-tools");
    Some(ProviderToolRelay {
        origin,
        endpoint: endpoint.to_string(),
        credential,
    })
}

// formal: blocked — Borrow every field of each optional relay. | Wire credential projection | Compare the actual optional relay fields through provider_relay_identity. | hosted_provider_relay::relay_identity_includes_every_retained_transport_field
pub fn same_provider_relay(
    left: Option<&ProviderToolRelay>,
    right: Option<&ProviderToolRelay>,
) -> bool {
    provider_relay_identity(left.map(relay_identity), right.map(relay_identity))
}

// formal: blocked — Borrow the exact original relay fields. | Wire credential projection | Forward the actual origin, endpoint and opaque credential text as the equality inputs. | hosted_provider_relay::relay_identity_includes_every_retained_transport_field
fn relay_identity(relay: &ProviderToolRelay) -> RelayIdentity<'_> {
    RelayIdentity {
        origin: &relay.origin,
        endpoint: &relay.endpoint,
        credential: relay.credential.expose(),
    }
}
