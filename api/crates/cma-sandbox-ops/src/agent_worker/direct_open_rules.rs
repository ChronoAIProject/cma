#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("direct_open_rules_spec.rs");

use crate::rules::byte_prefix;

// Rule — Only an unavailable result with the exact cache-miss prefix can
// request hydration. All other faults retain their original result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_open_hydration_rule(unavailable_message, result)))]
pub fn direct_open_hydration(unavailable_message: Option<&[u8]>) -> bool {
    match unavailable_message {
        Some(message) => byte_prefix(message, b"unknown runtime "),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectOpenRetry {
    KeepFirst,
    Hydrate,
    Replay,
}

// Rule — Only the original cache-miss reply and its retained binding permit hydration. Replay needs its successful result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_open_retry_rule(cache_miss, bound, hydration, result)))]
pub fn direct_open_retry(
    cache_miss: bool,
    bound: bool,
    hydration: Option<Result<(), ()>>,
) -> DirectOpenRetry {
    if !cache_miss || !bound {
        return DirectOpenRetry::KeepFirst;
    }
    match hydration {
        None => DirectOpenRetry::Hydrate,
        Some(Ok(())) => DirectOpenRetry::Replay,
        Some(Err(())) => DirectOpenRetry::KeepFirst,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectOpenHandoff {
    Return,
    ReadScope,
    Confirm,
    Superseded,
}

// Rule — A successful successor Open needs current scope before it can confirm the original custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_open_handoff_rule(successor, reply, current, result)))]
pub fn direct_open_handoff(
    successor: bool,
    reply: Result<(), ()>,
    current: Option<bool>,
) -> DirectOpenHandoff {
    if !successor || matches!(reply, Err(())) {
        return DirectOpenHandoff::Return;
    }
    match current {
        None => DirectOpenHandoff::ReadScope,
        Some(true) => DirectOpenHandoff::Confirm,
        Some(false) => DirectOpenHandoff::Superseded,
    }
}
