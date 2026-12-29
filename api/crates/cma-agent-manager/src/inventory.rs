use http::Request;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const AGENTS: &str = "/api/v1/agents";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROVENANCE: &str = "/api/v1/agents/provenance";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SANDBOXES: &str = "/api/v1/sandboxes";

/// Select the inventory gate's label for an exact GET or HEAD request.
// formal: core — Classify the request from its exact method and URI path. | inventory::inventory_route_path
pub fn inventory_route<B>(request: &Request<B>) -> Option<&'static str> {
    let method = request.method().as_str();
    let path = request.uri().path();
    inventory_route_path(method, path)
}

// Rule — Return the exact inventory path for GET or HEAD on the Agents, provenance, or Sandboxes list. Refuse every other method and path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_route_rule(method, path, result)))]
pub fn inventory_route_path(method: &str, path: &str) -> Option<&'static str> {
    if method != "GET" && method != "HEAD" {
        return None;
    }
    if path == AGENTS {
        Some(AGENTS)
    } else if path == PROVENANCE {
        Some(PROVENANCE)
    } else if path == SANDBOXES {
        Some(SANDBOXES)
    } else {
        None
    }
}
