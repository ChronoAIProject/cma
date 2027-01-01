use crate::completeness_contract::Basis;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_outcome_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredAttempt {
    NoRow,
    Row(Option<i64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Staged,
    Retry(&'a str),
    Held(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetryWrite {
    Leave,
    Delete,
    Schedule { delay_seconds: i64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OutcomeWrite<'a> {
    pub attempts: i64,
    pub status: &'static str,
    pub reason: Option<&'a str>,
    pub upsert: bool,
    pub retry: RetryWrite,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retry_delay_rule(attempts, result),
))]
pub fn retry_delay(attempts: i64) -> i64 {
    match attempts {
        ..=0 => 60,
        1 => 120,
        2 => 240,
        3 => 480,
        4 => 960,
        5 => 1920,
        _ => 3600,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outcome_write_rule(previous, basis, outcome, result),
))]
pub fn outcome_write<'a>(
    previous: StoredAttempt,
    basis: Basis,
    outcome: Outcome<'a>,
) -> Option<OutcomeWrite<'a>> {
    let (attempts, upsert) = match previous {
        StoredAttempt::NoRow => (1, true),
        StoredAttempt::Row(None) => (1, false),
        StoredAttempt::Row(Some(saved)) => (saved.checked_add(1)?, false),
    };
    let (status, reason) = match outcome {
        Outcome::Staged => ("staged", None),
        Outcome::Retry(reason) => ("pending", Some(reason)),
        Outcome::Held(reason) => ("held", Some(reason)),
    };
    let retry = match (basis, outcome) {
        (Basis::Measured, _) => RetryWrite::Leave,
        (Basis::Allocated, Outcome::Retry(_)) => RetryWrite::Schedule {
            delay_seconds: retry_delay(attempts),
        },
        (Basis::Allocated, _) => RetryWrite::Delete,
    };
    Some(OutcomeWrite {
        attempts,
        status,
        reason,
        upsert,
        retry,
    })
}

#[cfg(test)]
#[path = "completeness_outcome_plan/tests.rs"]
mod tests;
