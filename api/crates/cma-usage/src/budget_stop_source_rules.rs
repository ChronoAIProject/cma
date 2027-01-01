use crate::budget::{BudgetError, Closure, ClosureReason};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_stop_source_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures platform_stop_hint_rule(hint, enabled)))]
pub fn platform_stop_hint(hint: Option<bool>) -> bool {
    match hint {
        Some(enabled) => enabled,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures platform_stop_seed_rule(read, update)))]
pub fn platform_stop_seed<P, E>(read: Result<Option<Option<P>>, E>) -> Option<bool> {
    match read {
        Ok(Some(Some(_))) => Some(true),
        Ok(Some(None) | None) => Some(false),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures platform_stop_cache_key_rule(cached, key, selected)
))]
pub fn platform_stop_cache_key<'a, T>(
    cached: Option<(&str, &'a T)>,
    key: &str,
) -> Option<&'a T> {
    match cached {
        Some((period, value)) if period == key => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(stop => ensures platform_stop_cache_age_rule(age_seconds, closed, stop)))]
pub fn platform_stop_cache_age(age_seconds: u64, closed: bool) -> Option<bool> {
    if age_seconds < 5 {
        Some(closed)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(turn =>
    ensures budget_stop_active_turn_rule(retained_generation, requested_generation, active_turn, turn)
))]
pub fn budget_stop_active_turn(
    retained_generation: Option<u64>,
    requested_generation: u64,
    active_turn: Option<u64>,
) -> Option<u64> {
    if retained_generation == Some(requested_generation) {
        active_turn
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StopParentEvidence<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub turn: Option<u64>,
    pub settled: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures budget_stop_parent_rule(parent, agent, owner, turn, allowed)
))]
pub fn budget_stop_parent(
    parent: StopParentEvidence<'_>,
    agent: &str,
    owner: &str,
    turn: u64,
) -> bool {
    parent.agent == agent && parent.owner == owner && parent.turn == Some(turn) && !parent.settled
}

#[cfg_attr(verus_keep_ghost, verus_spec(exhausted =>
    ensures budget_stop_owner_exhausted_rule(spent, reserved, limit, exhausted)
))]
pub fn budget_stop_owner_exhausted(spent: u64, reserved: u64, limit: u64) -> bool {
    spent as u128 + reserved as u128 > limit as u128
}

#[cfg_attr(verus_keep_ghost, verus_spec(noted => ensures platform_stop_noted_rule(enabled, noted)))]
pub fn platform_stop_noted(enabled: bool) -> Option<bool> {
    Some(enabled)
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures budget_stop_missing_parent_rule(policy, reason)))]
pub fn budget_stop_missing_parent<P>(policy: Option<&P>) -> Option<BudgetError> {
    match policy {
        Some(_) => Some(BudgetError::Unavailable),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures budget_stop_root_closed_rule(root, closed)))]
pub fn budget_stop_root_closed(root: Option<&[Closure]>) -> bool {
    let Some(closures) = root else {
        return false;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= closures.len(), root == Some(closures),
            forall |i: int| 0 <= i < index ==> !(#[trigger] closures@[i].reason is SpendStop),
        decreases closures.len() - index
    ))]
    while index < closures.len() {
        if matches!(closures[index].reason, ClosureReason::SpendStop) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures budget_stop_receipt_key_rule(agent, turn, key@)))]
pub fn budget_stop_receipt_key(agent: &str, turn: &str) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("stop:");
    }
    let mut key = "stop:".to_owned();
    key.push_str(agent);
    key.push(':');
    key.push_str(turn);
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetStopSettingsFields<P, O> {
    pub platform: Option<P>,
    pub owner: Option<O>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(settings =>
    ensures budget_stop_settings_fields_rule(platform, owner, &settings)
))]
pub fn budget_stop_settings_fields<P, O>(
    platform: Option<P>,
    owner: Option<O>,
) -> BudgetStopSettingsFields<P, O> {
    BudgetStopSettingsFields { platform, owner }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetStopAgentFields<I, O> {
    pub id: I,
    pub owner: O,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(agent =>
    ensures budget_stop_agent_fields_rule(id, owner, runtime_generation, active_turn, &agent)
))]
pub fn budget_stop_agent_fields<I, O>(
    id: I,
    owner: O,
    runtime_generation: Option<u64>,
    active_turn: Option<u64>,
) -> BudgetStopAgentFields<I, O> {
    BudgetStopAgentFields { id, owner, runtime_generation, active_turn }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PlatformStopCacheEntry<T> {
    pub period_key: String,
    pub closed: bool,
    pub read_at: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures platform_stop_cache_entry_rule(period_key, closed, read_at, &entry)
))]
pub fn platform_stop_cache_entry<T>(
    period_key: String,
    closed: bool,
    read_at: T,
) -> PlatformStopCacheEntry<T> {
    PlatformStopCacheEntry { period_key, closed, read_at }
}
