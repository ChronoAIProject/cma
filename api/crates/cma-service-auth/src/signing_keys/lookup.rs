#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lookup_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Lookup<K, F, E, D> {
    Cached(K),
    Join(F),
    UnknownKey,
    Throttled,
    Cooldown(E, D),
    StartRefresh,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshStep {
    InstallKeys,
    ClearFailure,
    UpdateGate,
    RecordFailure,
    Publish,
    ClearFlight,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_publication_rule(success, result@)))]
pub fn plan_refresh_publication(success: bool) -> Vec<RefreshStep> {
    let mut steps = Vec::new();
    if success {
        steps.push(RefreshStep::InstallKeys);
        steps.push(RefreshStep::ClearFailure);
    }
    steps.push(RefreshStep::UpdateGate);
    if !success {
        steps.push(RefreshStep::RecordFailure);
    }
    steps.push(RefreshStep::Publish);
    steps.push(RefreshStep::ClearFlight);
    steps
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lookup_plan(current, flight, cooldown, failure, result)))]
pub fn plan_lookup<K, F, E, D>(
    current: Option<(K, bool)>,
    flight: Option<F>,
    cooldown: Option<D>,
    failure: Option<E>,
) -> Lookup<K, F, E, D> {
    if let Some((keys, true)) = current {
        return Lookup::Cached(keys);
    }
    if let Some(flight) = flight {
        return Lookup::Join(flight);
    }
    match (cooldown, current, failure) {
        (None, _, _) => Lookup::StartRefresh,
        (Some(_), Some(_), _) => Lookup::UnknownKey,
        (Some(gate), None, Some(error)) => Lookup::Cooldown(error, gate),
        (Some(_), None, None) => Lookup::Throttled,
    }
}

/// A sampled lease or cooldown is open only while time remains.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_window_open_rule(remaining, result)))]
pub fn key_window_open(remaining: Option<u128>) -> bool {
    matches!(remaining, Some(nanos) if nanos > 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FlightRole {
    Starter,
    Joiner,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecheckedCache<K> {
    BeforeRead,
    Observed(Option<(K, bool)>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletedFlight<K> {
    ReadCache,
    Cached(K),
    UnknownKey,
    UseResult,
    Retry,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completed_flight_rule(role, cache, failed, result),
))]
pub fn plan_completed_flight<K>(
    role: FlightRole,
    cache: RecheckedCache<K>,
    failed: bool,
) -> CompletedFlight<K> {
    match (role, cache) {
        (FlightRole::Starter, _) => CompletedFlight::UseResult,
        (FlightRole::Joiner, RecheckedCache::BeforeRead) => CompletedFlight::ReadCache,
        (FlightRole::Joiner, RecheckedCache::Observed(Some((keys, true)))) => {
            CompletedFlight::Cached(keys)
        }
        (FlightRole::Joiner, RecheckedCache::Observed(Some((_, false)))) => {
            CompletedFlight::UnknownKey
        }
        (FlightRole::Joiner, RecheckedCache::Observed(None)) if failed => {
            CompletedFlight::UseResult
        }
        (FlightRole::Joiner, RecheckedCache::Observed(None)) => CompletedFlight::Retry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures completed_key_rule(keys, contains, result),
))]
pub fn completed_key<K>(keys: K, contains: bool) -> Option<K> {
    if contains {
        Some(keys)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_full_rule(entries, limit, result)))]
pub fn endpoint_full(entries: usize, limit: usize) -> bool {
    entries >= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_referenced_rule(owners, result)))]
pub fn endpoint_referenced(owners: usize) -> bool {
    owners > 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lost_refresh_rule(same_channel, result)))]
pub fn clear_lost_refresh(same_channel: Option<bool>) -> bool {
    matches!(same_channel, Some(true))
}
