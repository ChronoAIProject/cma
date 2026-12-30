//! Decide Bot work from observed expiry, mutation custody and retained keys.
use super::{audit::field_matches, provider_observation::holds_key};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_worker_rules_spec.rs");

// Rule — Active and disabled Bots renew only when expiry has arrived or is at most three days away.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures bot_renewal_rule(renewable, now, expiry, due)))]
pub fn bot_renewal_due(renewable: bool, now: u64, expiry: Option<u64>) -> bool {
    renewable
        && match expiry {
            Some(expiry) => expiry <= now.saturating_add(3 * 86_400),
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotRecovery {
    Preserve,
    CleanupCreation {
        step: &'static str,
        defer_seconds: u64,
    },
    Retry {
        step: &'static str,
    },
}

// Rule — A conflict or retained effect preserves custody. Other failed creates begin cleanup and other operations retry.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures bot_recovery_rule(conflict, pending_effect, creating, action)))]
pub fn bot_recovery(conflict: bool, pending_effect: bool, creating: bool) -> BotRecovery {
    if conflict || pending_effect {
        BotRecovery::Preserve
    } else if creating {
        BotRecovery::CleanupCreation {
            step: "cleanup_pending",
            defer_seconds: 120,
        }
    } else {
        BotRecovery::Retry {
            step: "dependency_retry",
        }
    }
}

// Rule — Revoke a discovered key only if neither retained credential nor the active route holds its exact ID.
#[cfg_attr(verus_keep_ghost, verus_spec(revoke => ensures revoke_old_bot_key_rule(id, agent, route, active, revoke)))]
pub fn revoke_old_bot_key(
    id: &str,
    agent: Option<&str>,
    route: Option<&str>,
    active: Option<&str>,
) -> bool {
    !field_matches(agent, Some(id))
        && !field_matches(route, Some(id))
        && !field_matches(active, Some(id))
}

// Rule — The earlier key expiry wins and equal expiry retains the Agent key timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(earlier => ensures earlier_route_expiry_rule(agent, route, earlier)))]
pub fn earlier_route_expiry(agent: u64, route: u64) -> bool {
    route < agent
}

// Rule — A replacement increments the retained generation exactly once and stops at the integer limit.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures replacement_generation_rule(current, next)))]
pub fn replacement_generation(current: u64) -> Option<u64> {
    current.checked_add(1)
}

// Rule — A relay route may change only when the worker is restoring delivery and there is no connection.
#[cfg_attr(verus_keep_ghost, verus_spec(reconcile => ensures reconcile_bot_route_rule(delivery, connection, reconcile)))]
pub fn reconcile_bot_route(delivery: bool, connection: bool) -> bool {
    delivery && !connection
}

// Rule — A created channel must retain the exact admitted record ID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures created_channel_rule(expected, received, same_keys, matches)))]
pub fn created_channel_matches(expected: &str, received: &str, same_keys: bool) -> bool {
    same_keys && expected == received
}

// Rule — Attached routes exactly match the retained route, with no other routes in the returned list.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures created_routes_rule(same_keys, expected, received@, matches)))]
pub fn created_routes_match(same_keys: bool, expected: Option<&str>, received: &[String]) -> bool {
    same_keys
        && match expected {
            Some(route) => received.len() == 1 && route == received[0].as_str(),
            None => received.is_empty(),
        }
}

// Rule — Preserve the discovered route key sequence and append an absent retained key once.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures cleanup_route_key_rule(old(keys)@, retained, final(keys)@),
))]
pub fn append_cleanup_route_key(keys: &mut Vec<String>, retained: Option<&str>) {
    if let Some(key) = retained {
        if !holds_key(keys.as_slice(), key) {
            keys.push(key.to_owned());
        }
    }
}
