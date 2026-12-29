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
