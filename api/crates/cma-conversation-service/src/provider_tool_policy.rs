//! Request admission for the provider-tool relay.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_tool_policy_spec.rs");

// Rule — Require a relative request target without a query or declared content encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    provider_tool_target_rule(query, scheme, authority, content_encoding, allowed)
))]
pub fn provider_tool_target(
    query: bool,
    scheme: bool,
    authority: bool,
    content_encoding: bool,
) -> bool {
    !(query || scheme || authority || content_encoding)
}

// Rule — Recognize only the supported version, setup methods, and tool invocation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_setup_rule(version, method, result)))]
pub fn provider_tool_setup(version: &str, method: &str) -> Option<bool> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("2.0");
        reveal_strlit("initialize");
        reveal_strlit("ping");
        reveal_strlit("tools/list");
        reveal_strlit("notifications/initialized");
        reveal_strlit("tools/call");
    }
    // JSON-RPC 2.0 §4 defines the version field. The relay supports the existing MCP method subset.
    if version != "2.0" {
        None
    } else if method == "tools/call" {
        Some(false)
    } else if method == "initialize"
        || method == "ping"
        || method == "tools/list"
        || method == "notifications/initialized"
    {
        Some(true)
    } else {
        None
    }
}
