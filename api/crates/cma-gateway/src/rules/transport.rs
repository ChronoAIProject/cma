#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyRole {
    Agent,
    Route,
}

// Rule — A key generation identifies a retained generation from one through the current generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_key_generation(generation, current, result)))]
pub fn key_generation_allowed(generation: u64, current: u64) -> bool {
    generation > 0 && generation <= current
}

// Rule — Recognize only the exact provider key role labels stored in a Bot key name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_role_rule(label, result)))]
pub fn key_role(label: &str) -> Option<KeyRole> {
    if label == "agent" {
        Some(KeyRole::Agent)
    } else if label == "route" {
        Some(KeyRole::Route)
    } else {
        None
    }
}

// Rule — Accept callback readback only when the provider returns both the requested key and callback URL.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures callback_readback_rule(requested_key, requested_url, seen_key, seen_url, result)))]
pub fn callback_readback_matches(
    requested_key: &str,
    requested_url: &str,
    seen_key: &str,
    seen_url: Option<&str>,
) -> bool {
    seen_key == requested_key && crate::response_rules::matches_text(seen_url, requested_url)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionResponse {
    Forbidden,
    Missing,
    Unsupported,
    Empty,
    Conflict,
    Decode,
}

// Rule — Preserve exact HTTP refusal precedence and decode only where the connection protocol permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_response_rule(status, protocol, result)))]
pub fn connection_response(status: u16, protocol: bool) -> ConnectionResponse {
    match status {
        401 | 403 => ConnectionResponse::Forbidden,
        404 => ConnectionResponse::Missing,
        200..=299 if !protocol => ConnectionResponse::Unsupported,
        204 => ConnectionResponse::Empty,
        409 => ConnectionResponse::Conflict,
        _ => ConnectionResponse::Decode,
    }
}

// Rule — A successful connection or deletion response carries the exact single-byte version marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures gateway_protocol_header_rule(value, result)))]
pub fn gateway_protocol_header(value: Option<&[u8]>) -> bool {
    match value {
        Some(bytes) => bytes.len() == 1 && bytes[0] == b'1',
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyPolicy<'a> {
    pub owner_matches: bool,
    pub scope: &'a str,
    pub all_services: bool,
    pub all_nodes: bool,
    pub auto_connected_services: bool,
    pub exact_node_ids: bool,
    pub purpose: &'a str,
    pub scheduled_write: bool,
    pub bindings: u64,
    pub role: &'a KeyRole,
    pub services: usize,
    pub nodes: usize,
    pub platform: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_custody_rule(policy, result)))]
pub fn key_custody_allowed(policy: KeyPolicy<'_>) -> bool {
    let base = policy.owner_matches
        && policy.scope == "proxy read"
        && !policy.all_services
        && !policy.all_nodes
        && !policy.auto_connected_services
        && policy.exact_node_ids
        && policy.purpose == "general"
        && !policy.scheduled_write
        && policy.bindings == 0;
    base && (!matches!(policy.role, KeyRole::Route)
        || (policy.services == 0
            && policy.nodes == 0
            && crate::response_rules::matches_text(policy.platform, "generic")))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_bot_rule(expected_bot, expected_owner, seen_bot, seen_owner, active, platform, result)))]
pub fn provider_bot_matches(
    expected_bot: &str,
    expected_owner: &str,
    seen_bot: &str,
    seen_owner: &str,
    active: bool,
    platform: &str,
) -> bool {
    active
        && seen_bot == expected_bot
        && seen_owner == expected_owner
        && (platform == "telegram" || platform == "telegram-new")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_route_rule(expected_bot, seen_bot, platform, uses_held_key, conversation, default_agent, result)))]
pub fn exact_provider_route(
    expected_bot: &str,
    seen_bot: Option<&str>,
    platform: &str,
    uses_held_key: bool,
    conversation: &str,
    default_agent: bool,
) -> bool {
    crate::response_rules::matches_text(seen_bot, expected_bot)
        && (platform == "telegram" || platform == "telegram-new")
        && uses_held_key
        && conversation == "*"
        && default_agent
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_rule(total, count, result)))]
pub fn inventory_complete(total: u64, count: usize) -> bool {
    total <= 1_000 && total as usize == count
}

// Rule — The count of all accepted and incoming connection rows must fit the inventory limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_inventory_budget_rule(seen, incoming, result)))]
pub fn connection_inventory_fits(seen: usize, incoming: usize) -> bool {
    super::next_reservation(seen, incoming, 1_000).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expires_at_fraction_rule(bytes@, result)))]
pub fn whole_second_fraction(bytes: &[u8]) -> bool {
    let mut end = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= bytes.len(),
            decimal_prefix(bytes@, end as int),
            forall |i: int| 0 <= i < end ==> bytes@[i] == b'0',
        decreases bytes.len() - end
    ))]
    while end < bytes.len() {
        let byte = bytes[end];
        if !byte.is_ascii_digit() {
            return true;
        }
        if byte != b'0' {
            return false;
        }
        end += 1;
    }
    true
}
