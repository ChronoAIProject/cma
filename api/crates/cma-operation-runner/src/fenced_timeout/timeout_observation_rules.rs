//! Distinguish elapsed observations and unreadable clocks from confirmed expiry.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("timeout_observation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TimedEffect<T> {
    Observed(T),
    Deadline,
    LookAgain,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CustodyClock {
    Wait(u64),
    Expired,
    LookAgain,
}

// Rule — Keep a completed timed effect intact. Require wall-clock expiry before treating an elapsed read as a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timed_effect_rule(observed, now, deadline, result)))]
pub fn timed_effect<T, E>(observed: Result<T, E>, now: i64, deadline: i64) -> TimedEffect<T> {
    match observed {
        Ok(reply) => TimedEffect::Observed(reply),
        Err(_) if now >= deadline => TimedEffect::Deadline,
        Err(_) => TimedEffect::LookAgain,
    }
}

// Rule — Only a readable clock at or beyond the deadline proves custody expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_clock_rule(now, deadline, result)))]
pub fn custody_clock<E>(now: Result<i64, E>, deadline: i64) -> CustodyClock {
    match now {
        Ok(now) if now < deadline => {
            CustodyClock::Wait(super::saturate_timestamp(i128::from(deadline) - i128::from(now)) as u64)
        }
        Ok(_) => CustodyClock::Expired,
        Err(_) => CustodyClock::LookAgain,
    }
}
