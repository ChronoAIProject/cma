use cma_service_auth::{
    completed_key, key_window_open, plan_completed_flight, plan_lookup, plan_refresh_publication,
    CompletedFlight, FlightRole, Lookup, RecheckedCache, RefreshStep,
};
use vstd::prelude::*;

verus! {

pub fn check_lookup_order() {
    let hit = plan_lookup(Some((1u32, true)), Some(2u32), Some(3u32), Some(4u32));
    assert(hit == Lookup::Cached(1u32)); // checks lookup_plan as key-lookup with lookup::check_lookup_order in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
    let join = plan_lookup(Some((1u32, false)), Some(2u32), Some(3u32), Some(4u32));
    assert(join == Lookup::Join(2u32));
    let missing = plan_lookup(Some((1u32, false)), None::<u32>, Some(3u32), Some(4u32));
    assert(missing == Lookup::UnknownKey);
    let failure = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), Some(4u32));
    assert(failure == Lookup::Cooldown(4u32, 3u32));
    let throttled = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), None::<u32>);
    assert(throttled == Lookup::Throttled);
    let refresh = plan_lookup(Some((1u32, false)), None::<u32>, None::<u32>, Some(4u32));
    assert(refresh == Lookup::StartRefresh);
}

pub fn check_refresh_publication_order() {
    let success = plan_refresh_publication(true);
    assert(success@ == seq![RefreshStep::InstallKeys, RefreshStep::ClearFailure, // checks refresh_publication_rule as key-publication with lookup::check_refresh_publication_order in refresh_and_cooldown_preserve_the_cause_and_later_delay
        RefreshStep::UpdateGate, RefreshStep::Publish, RefreshStep::ClearFlight]);
    let failure = plan_refresh_publication(false);
    assert(failure@ == seq![RefreshStep::UpdateGate, RefreshStep::RecordFailure,
        RefreshStep::Publish, RefreshStep::ClearFlight]);
}

pub fn check_key_window() {
    let one = key_window_open(Some(1));
    let due = key_window_open(Some(0));
    let absent = key_window_open(None);
    assert(one && !due && !absent); // checks key_window_open_rule as key-cache-window with lookup::check_key_window in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
}

pub fn check_completed_flight() {
    let starter = plan_completed_flight::<u32>(FlightRole::Starter, RecheckedCache::BeforeRead, false);
    let joiner = plan_completed_flight::<u32>(FlightRole::Joiner, RecheckedCache::BeforeRead, true);
    let cached = plan_completed_flight(FlightRole::Joiner, RecheckedCache::Observed(Some((2u32, true))), true);
    let missing = plan_completed_flight(FlightRole::Joiner, RecheckedCache::Observed(Some((2u32, false))), true);
    let failed = plan_completed_flight::<u32>(FlightRole::Joiner, RecheckedCache::Observed(None), true);
    let retry = plan_completed_flight::<u32>(FlightRole::Joiner, RecheckedCache::Observed(None), false);
    assert(starter is UseResult && joiner is ReadCache && (cached matches CompletedFlight::Cached(keys) && keys == 2) && missing is UnknownKey && failed is UseResult && retry is Retry); // checks completed_flight_rule as key-completed-flight with lookup::check_completed_flight in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
}

pub fn check_completed_key<K>(key: K, present: bool) {
    let known = completed_key(4u32, true);
    let absent = completed_key(4u32, false);
    assert(known == Some(4u32) && absent is None); // checks completed_key_rule as key-completed-key with lookup::check_completed_key in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
    let checked = completed_key(key, present);
    assert(checked is Some ==> present);
}

}
