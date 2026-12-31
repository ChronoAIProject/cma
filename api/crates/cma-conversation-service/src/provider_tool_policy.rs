//! Request admission for the provider-tool relay.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_tool_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const BEARER_PREFIX: [u8; 7] = [b'B', b'e', b'a', b'r', b'e', b'r', b' '];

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

// Rule — Borrow the exact 136-byte capability after the Bearer prefix only when it has no Unicode whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_capability_rule(value, result)))]
pub fn provider_tool_capability(value: &str) -> Option<&str> {
    let prefix = BEARER_PREFIX;
    let bytes = value.as_bytes();
    if bytes.len() != prefix.len() + 136 || !bytes.starts_with(&prefix) {
        return None;
    }
    let prefix_len = prefix.len();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::utf8::*;
        encode_utf8_valid_utf8(value@);
        assert(is_char_boundary(bytes@, prefix_len as int)) by {
            reveal_with_fuel(valid_utf8, 8);
            reveal_with_fuel(is_char_boundary, 8);
        };
    }
    let capability = value.split_at(prefix_len).1;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::utf8::*;
        assert(capability.spec_bytes() =~= bytes@.skip(7));
        assert(capability.spec_bytes() == encode_utf8(capability@));
        encode_utf8_decode_utf8(capability@);
    }
    if capability.chars().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(clean: bool => ensures clean == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    ) {
        Some(capability)
    } else {
        None
    }
}
