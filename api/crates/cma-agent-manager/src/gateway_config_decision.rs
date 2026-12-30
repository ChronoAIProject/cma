//! Pair the Gateway transport addresses and validate its API path grammar.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("gateway_config_decision_spec.rs");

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
        Some(value) if !value.as_str().is_empty() => Some(value),
        _ => None,
    };
    let public = match public {
        Some(value) if !value.as_str().is_empty() => Some(value),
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
