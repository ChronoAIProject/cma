//! Distinguish elapsed observations and unreadable clocks from confirmed expiry.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("timeout_observation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TimedEffect<T> {
    Observed(T),
    LookAgain,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodyClock {
    Wait(u64),
    Expired,
    LookAgain,
}

// Rule — Keep a completed timed effect intact. Timer expiry without a reply calls for a fresh observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timed_effect_rule(observed, result)))]
pub fn timed_effect<T, E>(observed: Result<T, E>) -> TimedEffect<T> {
    match observed {
        Ok(reply) => TimedEffect::Observed(reply),
        Err(_) => TimedEffect::LookAgain,
    }
}

// Rule — Only a readable clock at or beyond the deadline proves custody expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_clock_rule(now, deadline, result)))]
pub fn custody_clock<E>(now: Result<i64, E>, deadline: i64) -> CustodyClock {
    match now {
        Ok(now) if now < deadline => {
            CustodyClock::Wait(deadline.saturating_sub(now) as u64)
        }
        Ok(_) => CustodyClock::Expired,
        Err(_) => CustodyClock::LookAgain,
    }
}
