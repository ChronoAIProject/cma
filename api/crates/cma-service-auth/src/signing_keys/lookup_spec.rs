verus! {

pub open spec fn key_cache_defaults_rule<T>(
    ttl: T,
    max_endpoints: usize,
    defaults: KeyCacheDefaults<T>,
) -> bool {
    &&& defaults.ttl == ttl
    &&& defaults.max_endpoints == max_endpoints
    &&& defaults.cooldown_seconds == 5
    &&& defaults.max_body_bytes == 32_768
}

pub open spec fn prepared_refresh_rule<S, R>(
    sender: S,
    joined: R,
    caller: R,
    result: ([RefreshStart<S, R>; 2], R),
) -> bool {
    &&& result.0@[0] == RefreshStart::InstallReceiver(joined)
    &&& result.0@[1] == RefreshStart::SpawnTask(sender)
    &&& result.1 == caller
}

pub open spec fn refresh_publication_rule(success: bool, steps: Seq<RefreshStep>) -> bool {
    let prerequisites = if success {
        seq![RefreshStep::InstallKeys, RefreshStep::ClearFailure, RefreshStep::UpdateGate]
    } else {
        seq![RefreshStep::UpdateGate, RefreshStep::RecordFailure]
    };
    steps =~= prerequisites + seq![RefreshStep::Publish, RefreshStep::ClearFlight]
}

pub open spec fn lookup_plan<K, F, E, D>(
    current: Option<(K, bool)>,
    flight: Option<F>,
    cooldown: Option<D>,
    failure: Option<E>,
    result: Lookup<K, F, E, D>,
) -> bool {
    let hit = current.is_some() && current->Some_0.1;
    let may_admit = !hit && flight.is_none();
    let gated = may_admit && cooldown.is_some();
    match result {
        Lookup::Cached(keys) => hit && keys == current->Some_0.0,
        Lookup::Join(joined) => !hit && flight == Some(joined),
        Lookup::StartRefresh => may_admit && cooldown.is_none(),
        Lookup::UnknownKey => gated && current.is_some(),
        Lookup::Throttled => gated && current.is_none() && failure.is_none(),
        Lookup::Cooldown(error, gate) => may_admit && current.is_none()
            && cooldown == Some(gate) && failure == Some(error),
    }
}

pub open spec fn key_window_open_rule(remaining: Option<u128>, result: bool) -> bool {
    result <==> (remaining matches Some(nanos) && nanos > 0)
}

pub open spec fn completed_flight_rule<K>(
    role: FlightRole,
    cache: RecheckedCache<K>,
    failed: bool,
    result: CompletedFlight<K>,
) -> bool {
    match role {
        FlightRole::Starter => result is UseResult,
        FlightRole::Joiner => match cache {
            RecheckedCache::BeforeRead => result is ReadCache,
            RecheckedCache::Observed(Some((keys, true))) => result matches CompletedFlight::Cached(selected) && selected == keys,
            RecheckedCache::Observed(Some((_, false))) => result is UnknownKey,
            RecheckedCache::Observed(None) => if failed { result is UseResult } else { result is Retry },
        },
    }
}

pub open spec fn completed_key_rule<K>(keys: K, contains: bool, result: Option<K>) -> bool {
    &&& result is Some <==> contains
    &&& result matches Some(selected) ==> selected == keys
}

pub open spec fn endpoint_full_rule(entries: usize, limit: usize, result: bool) -> bool {
    result == !(entries < limit)
}

pub open spec fn endpoint_referenced_rule(owners: usize, result: bool) -> bool {
    result == (owners >= 2)
}

pub open spec fn lost_refresh_rule(same_channel: Option<bool>, result: bool) -> bool {
    result == (same_channel == Some(true))
}

}
