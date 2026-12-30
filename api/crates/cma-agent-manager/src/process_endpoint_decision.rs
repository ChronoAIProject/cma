//! Rules for endpoints supplied through the process configuration.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_endpoint_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EndpointParts<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password_present: bool,
    pub query_present: bool,
    pub fragment_present: bool,
}

// Rule — A provider endpoint uses HTTPS, has a host, and carries no credentials, query, or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures process_https_endpoint_rule(parts, valid)))]
pub fn https_endpoint_valid(parts: &EndpointParts<'_>) -> bool {
    parts.scheme == "https"
        && parts.host.is_some()
        && parts.username.is_empty()
        && !parts.password_present
        && !parts.query_present
        && !parts.fragment_present
}

// Rule — An OAuth resource also permits HTTP on exactly localhost or 127.0.0.1.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures oauth_resource_endpoint_rule(parts, valid)))]
pub fn oauth_resource_endpoint_valid(parts: &EndpointParts<'_>) -> bool {
    (parts.scheme == "https" && parts.host.is_some()
        || parts.scheme == "http"
            && (parts.host == Some("localhost") || parts.host == Some("127.0.0.1")))
        && parts.username.is_empty()
        && !parts.password_present
        && !parts.query_present
        && !parts.fragment_present
}
