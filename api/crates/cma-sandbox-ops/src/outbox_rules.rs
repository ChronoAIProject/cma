//! Time and custody policy for a claimed compensation debt.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AttemptError {
    Unavailable,
    ReauthorizationRequired,
    AuthorityMismatch,
    ProofUnavailable,
    InvalidPayload,
    InvalidEnvelope,
    CounterExhausted,
}

impl AttemptError {
    // Rule — Encode every outbox attempt error using its original stored tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures outbox_attempt_error_tag_rule(self, tag)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::ReauthorizationRequired => "reauthorization_required",
            Self::AuthorityMismatch => "authority_mismatch",
            Self::ProofUnavailable => "proof_unavailable",
            Self::InvalidPayload => "invalid_payload",
            Self::InvalidEnvelope => "invalid_envelope",
            Self::CounterExhausted => "counter_exhausted",
        }
    }
}

// Rule — Cap the duration at the largest signed millisecond count before adding it to the clock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_deadline_rule(at_ms, duration_ms, result)))]
pub fn outbox_deadline(at_ms: i64, duration_ms: u128) -> i64 {
    let duration = if duration_ms > i64::MAX as u128 {
        i64::MAX
    } else {
        duration_ms as i64
    };
    let sum = at_ms as i128 + duration as i128;
    if sum > i64::MAX as i128 {
        i64::MAX
    } else {
        sum as i64
    }
}

// Rule — Express the nonnegative clock gap in milliseconds at the original signed limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_remaining_rule(until_ms, at_ms, result)))]
pub fn outbox_remaining(until_ms: i64, at_ms: i64) -> u64 {
    let gap = until_ms as i128 - at_ms as i128;
    if gap <= 0 {
        0
    } else if gap > i64::MAX as i128 {
        i64::MAX as u64
    } else {
        gap as u64
    }
}

// Rule — An effect has at most twenty seconds and may use only the remaining live claim time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_effect_budget_rule(expires_ms, at_ms, result)))]
pub fn outbox_effect_budget(expires_ms: i64, at_ms: i64) -> u64 {
    let remaining = outbox_remaining(expires_ms, at_ms);
    if remaining > 20_000 {
        20_000
    } else {
        remaining
    }
}

// Rule — Compensation retries use the indexed delay and cap attempts at the last delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_retry_delay_rule(attempts, result)))]
pub fn outbox_retry_delay(attempts: u64) -> u64 {
    match attempts {
        0 => 1,
        1 => 2,
        2 => 5,
        3 => 15,
        4 => 30,
        _ => 60,
    }
}

// Rule — A claimed lease authorizes dispatch only strictly before expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_claim_live_rule(at_ms, expires_ms, result)))]
pub fn outbox_claim_live(at_ms: i64, expires_ms: i64) -> bool {
    at_ms < expires_ms
}

// Rule — Only a committed settlement produces a duration sample, floored at zero when the clock goes backwards.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_settlement_elapsed_rule(settled, started_ms, finished_ms, result)))]
pub fn outbox_settlement_elapsed(settled: bool, started_ms: i64, finished_ms: i64) -> Option<u64> {
    if settled {
        Some(outbox_remaining(finished_ms, started_ms))
    } else {
        None
    }
}

// Rule — Poll every second while work may be pending and every ten seconds while idle.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbox_poll_seconds_rule(idle, result)))]
pub fn outbox_poll_seconds(idle: bool) -> u64 {
    if idle {
        10
    } else {
        1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutboxPassReport<T> {
    Settled(T),
    ClaimWriteFailed,
    Quiet,
}

// Rule — Report original elapsed time only for a confirmed settlement and report only original claim-write errors as failures.
#[cfg_attr(verus_keep_ghost, verus_spec(report => ensures outbox_pass_report_rule(result, report)))]
pub fn outbox_pass_report<T, E>(result: Result<Option<T>, E>) -> OutboxPassReport<T> {
    match result {
        Ok(Some(elapsed)) => OutboxPassReport::Settled(elapsed),
        Ok(None) => OutboxPassReport::Quiet,
        Err(_) => OutboxPassReport::ClaimWriteFailed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DueBatch {
    Due,
    Idle,
}

// Rule — A pass reports due work exactly when it was given one or more due rows.
#[cfg_attr(verus_keep_ghost, verus_spec(batch => ensures outbox_due_batch_rule(count, batch)))]
pub fn outbox_due_batch(count: usize) -> DueBatch {
    if count > 0 {
        DueBatch::Due
    } else {
        DueBatch::Idle
    }
}
