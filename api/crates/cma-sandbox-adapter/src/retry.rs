use http::Request;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_spec.rs");

/// API version shared by native pool objects and their write requests.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NATIVE_POOL_API_VERSION: &str = "extensions.agents.x-k8s.io/v1beta1";

/// Identify native pool mutations that must be sent once.
// formal: core — Classify a request from its method and unmodified namespaced API version and resource path segments. | retry::native_pool_write_parts
pub fn native_pool_write<B>(request: &Request<B>) -> bool {
    let method = request.method().as_str();
    let route = request
        .uri()
        .path()
        .strip_prefix("/apis/")
        .and_then(|path| path.split_once("/namespaces/"));
    let (api_version, resource) = route.map_or((None, None), |(version, namespaced)| {
        (Some(version), namespaced.split('/').nth(1))
    });
    native_pool_write_parts(method, api_version, resource)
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

// Rule — A marked Create or a native pool mutation must be dispatched only once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_dispatch_rule(marked_create, pool_write, result)))]
pub fn single_dispatch_required(marked_create: bool, pool_write: bool) -> bool {
    marked_create || pool_write
}
