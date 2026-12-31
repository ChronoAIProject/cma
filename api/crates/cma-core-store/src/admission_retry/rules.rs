//! When a contended admission may start another attempt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::rules::{admission_delay, increment_attempt};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmissionStart {
    pub attempt: u32,
    pub budget_millis: u64,
}

/// Rule — A new admission has made no attempt and may start further ones for five seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures admission_start_rule(start)))]
pub fn admission_start() -> AdmissionStart {
    AdmissionStart {
        attempt: 0,
        budget_millis: 5_000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionStep {
    First { attempt: u32 },
    Stop,
    Wait { nanos: u64 },
}

/// Rule — The first attempt starts at once. A later one waits for its delay but never past the deadline, and no time left ends the retries.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures admission_step_rule(attempt, seed, remaining_nanos, step)))]
pub fn admission_step(attempt: u32, seed: u64, remaining_nanos: u128) -> AdmissionStep {
    if attempt == 0 {
        return AdmissionStep::First { attempt: 1 };
    }
    if remaining_nanos == 0 {
        return AdmissionStep::Stop;
    }
    let delay = admission_delay(attempt, seed) * 1_000_000;
    if remaining_nanos < delay as u128 {
        AdmissionStep::Wait {
            nanos: remaining_nanos as u64,
        }
    } else {
        AdmissionStep::Wait { nanos: delay }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmissionWake {
    pub attempt: u32,
    pub open: bool,
}

/// Rule — A finished wait counts one attempt, and that attempt may start only before the deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(wake => ensures admission_wake_rule(attempt, remaining_nanos, wake)))]
pub fn admission_wake(attempt: u32, remaining_nanos: u128) -> AdmissionWake {
    AdmissionWake {
        attempt: increment_attempt(attempt),
        open: remaining_nanos > 0,
    }
}
