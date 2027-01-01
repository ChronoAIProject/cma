//! Preserve the exact byte, node, depth and reserved-key checks of the JSON walker.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_json_budget_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures output_json_payload_rule(bytes, limit, allowed)))]
pub fn output_json_payload_allowed(bytes: usize, limit: usize) -> bool {
    bytes <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures output_json_node_rule(remaining, next)))]
pub fn output_json_node_remaining(remaining: usize) -> Option<usize> {
    remaining.checked_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures output_json_depth_rule(depth, limit, allowed)))]
pub fn output_json_depth_allowed(depth: usize, limit: usize) -> bool {
    depth <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures output_json_key_rule(key, allowed)))]
pub fn output_json_key_allowed(key: &str) -> bool {
    key != "$serde_json::private::RawValue" && key != "$serde_json::private::Number"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Bytes,
    Nodes,
    Depth,
    InvalidJson,
    PrivateKey,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures output_json_refusal_rule(refusal, reason)))]
pub fn output_json_refusal_reason(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Bytes => "runtime output JSON exceeds its byte limit",
        Refusal::Nodes => "runtime output JSON exceeds its node limit",
        Refusal::Depth => "runtime output JSON exceeds its nesting limit",
        Refusal::InvalidJson => "runtime output JSON is malformed",
        Refusal::PrivateKey => "runtime output JSON contains a reserved parser key",
    }
}
