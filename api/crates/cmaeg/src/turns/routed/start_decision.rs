#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum StartEvidence<T, R> {
    Accepted(T),
    NotAccepted(R),
    Rejected(T),
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum StartAction<T, R> {
    Settle(T),
    Retry(R),
    Refuse(T),
    RetryUnconfirmed(Option<R>),
    RetainUnconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum RetryRecord {
    Unconfirmed(i64),
    Prepared(i64),
    Exhausted,
}

#[cfg(verus_keep_ghost)]
include!("start_decision_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures start_action_is(evidence, exact_replay, recovering, result),
))]
pub(super) fn start_action<T, R>(
    evidence: StartEvidence<T, R>,
    exact_replay: bool,
    recovering: bool,
) -> StartAction<T, R> {
    match evidence {
        StartEvidence::Accepted(receipt) => StartAction::Settle(receipt),
        StartEvidence::Rejected(code) => StartAction::Refuse(code),
        StartEvidence::NotAccepted(retry) if recovering && exact_replay => {
            StartAction::RetryUnconfirmed(Some(retry))
        }
        StartEvidence::NotAccepted(retry) if !recovering => StartAction::Retry(retry),
        StartEvidence::Unknown if exact_replay => StartAction::RetryUnconfirmed(None),
        StartEvidence::NotAccepted(_) | StartEvidence::Unknown => StartAction::RetainUnconfirmed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retry_delay_is(eligible, retry_at, now, result),
))]
pub(super) fn retry_delay_ms(eligible: bool, retry_at: Option<i64>, now: i64) -> Option<u64> {
    let Some(at) = retry_at else {
        return None;
    };
    if eligible && at > now {
        let remaining = i128::from(at) - i128::from(now);
        Some(remaining.min(i128::from(i64::MAX)) as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retry_record_is(retry_at, busy_deadline, retain_uncertainty, result),
))]
pub(super) fn retry_record(
    retry_at: Option<i64>,
    busy_deadline: i64,
    retain_uncertainty: bool,
) -> RetryRecord {
    if retain_uncertainty {
        return RetryRecord::Unconfirmed(retry_at.unwrap_or(i64::MAX));
    }
    match retry_at {
        Some(at) if at <= busy_deadline => RetryRecord::Prepared(at),
        _ => RetryRecord::Exhausted,
    }
}
