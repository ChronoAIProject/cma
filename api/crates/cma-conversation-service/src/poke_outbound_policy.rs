//! Queue admission of a recent outbound wake.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("poke_outbound_policy_spec.rs");

// Rule — A recent WarmPool wake keeps its exact deadline. Other recent wakes are rate limited.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures poke_recent_wake_rule(warm_pool, &recent, &next)))]
pub fn poke_recent_wake<T>(warm_pool: bool, recent: Option<T>) -> Result<Option<T>, ()> {
    match recent {
        Some(until) if warm_pool => Ok(Some(until)),
        Some(_) => Err(()),
        None => Ok(None),
    }
}
