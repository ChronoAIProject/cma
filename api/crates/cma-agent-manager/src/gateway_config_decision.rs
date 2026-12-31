//! Pair the Gateway transport addresses and validate its public API bases.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("gateway_config_decision_spec.rs");

use crate::access_config_decision::has_byte_prefix;
use crate::process_endpoint_decision::EndpointParts;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GatewayAddressPlan {
    Disabled,
    Configured { base: String, public: String },
    Refused,
}

// Rule — Supply both transport addresses, or leave all Gateway configuration absent.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures gateway_address_plan_rule(base, public, has_api_address, alias_count, binding_enabled, reset_enabled, plan),
))]
pub fn gateway_address_plan(
    base: Option<String>,
    public: Option<String>,
    has_api_address: bool,
    alias_count: usize,
    binding_enabled: bool,
    reset_enabled: bool,
) -> GatewayAddressPlan {
    let base = match base {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    let public = match public {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    match (base, public) {
        (Some(base), Some(public)) => GatewayAddressPlan::Configured { base, public },
        (None, None)
            if !has_api_address && alias_count == 0 && !binding_enabled && !reset_enabled =>
        {
            GatewayAddressPlan::Disabled
        }
        _ => GatewayAddressPlan::Refused,
    }
}

// Rule — Allow the root or a path of nonempty ASCII API segments separated by single slashes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures gateway_api_path_rule(path@, valid)))]
pub fn gateway_api_path_valid(path: &[u8]) -> bool {
    let len = path.len();
    if len == 0 || path[0] != b'/' {
        return false;
    }
    if len == 1 {
        return true;
    }
    if path[len - 1] == b'/' {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            2 <= len == path.len(), 1 <= index <= len,
            path@[0] == 47, path@[len as int - 1] != 47,
            forall|i: int| 1 <= i < index ==> gateway_path_byte(#[trigger] path@[i])
                || (path@[i] == 47 && path@[i - 1] != 47),
        decreases len - index
    ))]
    while index < len {
        let byte = path[index];
        if !(byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_')
            || byte == b'/' && path[index - 1] != b'/')
        {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Match the URL serialization after removing only trailing slashes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures gateway_serialized_base_rule(raw@, serialized@, valid),
))]
pub fn gateway_serialized_base_matches(raw: &[u8], serialized: &[u8]) -> bool {
    let length = raw.len();
    if length == 0 || raw[length - 1] == b'/' || !has_byte_prefix(serialized, raw) {
        return false;
    }
    let mut index = length;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < length == raw.len(),
            raw@[length as int - 1] != 47,
            crate::access_config_decision::starts_with_bytes(serialized@, raw@),
            length <= index <= serialized.len(),
            forall|i: int| length <= i < index ==> #[trigger] serialized@[i] == 47,
        decreases serialized.len() - index,
    ))]
    while index < serialized.len() {
        if serialized[index] != b'/' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum GatewayHost<'a> {
    Domain(&'a str),
    V4(u32),
    V6(u128),
}

// Rule — A bounded canonical HTTPS API base may use HTTP only on a loopback host.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures gateway_public_api_base_rule(raw@, serialized@, parts, host, path@, valid),
))]
pub fn gateway_public_api_base_valid(
    raw: &[u8],
    serialized: &[u8],
    parts: &EndpointParts<'_>,
    host: Option<GatewayHost<'_>>,
    path: &[u8],
) -> bool {
    // RFC 1122 §3.2.1.3 reserves 127/8. RFC 4291 §2.5.3 specifies ::1.
    let Some(host) = host else {
        return false;
    };
    let loopback = match host {
        GatewayHost::Domain(name) => name == "localhost",
        GatewayHost::V4(bits) => matches!(bits, 0x7f00_0000..=0x7fff_ffff),
        GatewayHost::V6(bits) => bits == 1,
    };
    (parts.scheme == "https" || parts.scheme == "http" && loopback)
        && parts.username.is_empty()
        && !parts.password_present
        && !parts.query_present
        && !parts.fragment_present
        && raw.len() <= 2_048
        && gateway_serialized_base_matches(raw, serialized)
        && gateway_api_path_valid(path)
}

// Rule — The fallback API base retains the entire origin except its trailing slashes.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures gateway_origin_end_rule(origin@, end),
))]
pub fn gateway_origin_end(origin: &[u8]) -> usize {
    let mut end = origin.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= origin.len(),
            forall|i: int| end <= i < origin.len() ==> #[trigger] origin@[i] == 47,
        decreases end,
    ))]
    while end > 0 && origin[end - 1] == b'/' {
        end -= 1;
    }
    end
}
