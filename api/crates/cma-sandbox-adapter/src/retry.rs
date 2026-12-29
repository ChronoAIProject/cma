use super::scheduling::{matches_edge, Edge};
use http::Request;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_spec.rs");

/// API version shared by native pool objects and their write requests.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NATIVE_POOL_API_VERSION: &str = "extensions.agents.x-k8s.io/v1beta1";

/// Identify native pool mutations that must be sent once.
// formal: core — Classify a request from its method and unmodified URI path. | retry::native_pool_write_uri
pub fn native_pool_write<B>(request: &Request<B>) -> bool {
    native_pool_write_uri(request.method().as_str(), request.uri().path())
}

// Rule — Only POST, PUT, PATCH or DELETE on a native claim, warm pool or template in the exact API version qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == native_pool_write_rule(method, api_version, resource)))]
pub fn native_pool_write_parts(
    method: &str,
    api_version: Option<&str>,
    resource: Option<&str>,
) -> bool {
    let (Some(api_version), Some(resource)) = (api_version, resource) else {
        return false;
    };
    (method == "POST" || method == "PUT" || method == "PATCH" || method == "DELETE")
        && api_version == NATIVE_POOL_API_VERSION
        && (resource == "sandboxclaims"
            || resource == "sandboxwarmpools"
            || resource == "sandboxtemplates")
}

// Rule — Recognize a native pool write by the exact unmodified namespaced API path and resource segment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == native_pool_write_uri_rule(method, path)))]
pub fn native_pool_write_uri(method: &str, path: &str) -> bool {
    let prefix: &[u8] = b"/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/";
    let bytes = path.as_bytes();
    if !native_pool_write_parts(method, Some(NATIVE_POOL_API_VERSION), Some("sandboxclaims"))
        || !matches_edge(bytes, prefix, Edge::Start)
    {
        return false;
    }

    let mut separator = prefix.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == path.spec_bytes(),
            prefix.len() <= separator <= bytes.len(),
            prefix@ =~= b"/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/"@,
            scheduler_edge_rule(bytes@, prefix@, Edge::Start),
            native_pool_write_rule(method, Some(NATIVE_POOL_API_VERSION), Some("sandboxclaims")),
            no_namespace_separator(bytes@, prefix.len() as int, separator as int),
        decreases bytes.len() - separator
    ))]
    while separator < bytes.len() && bytes[separator] != b'/' {
        separator += 1;
    }
    if separator == bytes.len() {
        return false;
    }
    let resource = separator + 1;
    matches_resource(bytes, resource, b"sandboxclaims")
        || matches_resource(bytes, resource, b"sandboxwarmpools")
        || matches_resource(bytes, resource, b"sandboxtemplates")
}

// Rule — Match the complete raw resource segment at the given offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_segment_rule(path@, offset as int, expected@)))]
pub fn matches_resource(path: &[u8], offset: usize, expected: &[u8]) -> bool {
    if offset > path.len() || expected.len() > path.len() - offset {
        return false;
    }
    let end = offset + expected.len();
    if end < path.len() && path[end] != b'/' {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= path.len(),
            expected.len() <= path.len() - offset,
            end == offset + expected.len(),
            end == path.len() || path@[end as int] == b'/',
            index <= expected.len(),
            resource_segment_prefix(path@, offset as int, expected@, index as int),
        decreases expected.len() - index
    ))]
    for index in 0..expected.len() {
        if path[offset + index] != expected[index] {
            return false;
        }
    }
    true
}

// Rule — A marked Create or a native pool mutation must be dispatched only once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_dispatch_rule(marked_create, pool_write, result)))]
pub fn single_dispatch_required(marked_create: bool, pool_write: bool) -> bool {
    marked_create || pool_write
}
