use super::ClientKey;
use crate::config::TrustedProxyConfig;
use axum::extract::Request;

#[cfg(test)]
pub(super) use cma_kit_http::client_network::normalize_client_ip;

pub(super) fn resolve_client(request: &Request, trusted: &TrustedProxyConfig) -> ClientKey {
    cma_kit_http::client_network::resolve_client(
        request,
        &trusted.cidrs,
        trusted.forwarded_hops,
        &trusted.cloudflare_cidrs,
    )
    .map_or(ClientKey::Unidentified, ClientKey::Network)
}
