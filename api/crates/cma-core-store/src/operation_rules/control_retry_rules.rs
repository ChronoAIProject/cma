//! Choose the durable result of retrying an Agent control receiver.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_retry_rules_spec.rs");

/// The fields that make a previous failure the same numbered retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetryFailure<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub kind: MajorOpKind,
    pub operation: &'a str,
    pub origin: u64,
    pub class: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryFailureDetail {
    LedgerHold,
    StartupHold,
    ReceiverRefused,
}

/// The next durable log operation on an identified retry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryLogPlan {
    KeepHistory,
    SequenceExhausted,
    Append {
        sequence: u64,
        detail: RetryFailureDetail,
    },
}

// Rule — The same reported failure for the same operation and tail adds no event.
// Otherwise append exactly one entry or report exhausted sequence space.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_retry_log_result(failure, observed, plan)))]
pub fn control_retry_log(
    failure: RetryFailure<'_>,
    observed: Option<RetryFailure<'_>>,
) -> RetryLogPlan {
    if matches!(observed, Some(tail) if tail.agent == failure.agent
        && tail.sequence == failure.sequence && tail.kind as u8 == failure.kind as u8
        && tail.operation == failure.operation && tail.origin == failure.origin && tail.class == failure.class)
    {
        return RetryLogPlan::KeepHistory;
    }
    let Some(sequence) = failure.sequence.checked_add(1) else {
        return RetryLogPlan::SequenceExhausted;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent_runtime_ledger_hold");
        reveal_strlit("agent_runtime_startup_hold");
    }
    let detail = if failure.class == "agent_runtime_ledger_hold" {
        RetryFailureDetail::LedgerHold
    } else if failure.class == "agent_runtime_startup_hold" {
        RetryFailureDetail::StartupHold
    } else {
        RetryFailureDetail::ReceiverRefused
    };
    RetryLogPlan::Append { sequence, detail }
}

/// The capacity marker changes only the first pending entry or drops the pending batch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetryCapacityPlan<T> {
    RestoreTail(u64),
    UseFirst(T),
    Keep,
}

// Rule — A retained capacity marker restores the observed tail. Otherwise the first pending
// entry, when present, becomes the only new capacity marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_retry_capacity_result(retained, tail_sequence, first, result)))]
pub fn control_retry_capacity<T>(
    retained: bool,
    tail_sequence: u64,
    first: Option<T>,
) -> RetryCapacityPlan<T> {
    if retained {
        RetryCapacityPlan::RestoreTail(tail_sequence)
    } else {
        match first {
            Some(entry) => RetryCapacityPlan::UseFirst(entry),
            None => RetryCapacityPlan::Keep,
        }
    }
}

/// The receipt data read from the Agent at its retry head.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedRetryReceipt<'a, R> {
    pub row: R,
    pub operation: Option<&'a str>,
    pub origin: Option<i64>,
    pub sequence: Option<i64>,
}

/// The preconditions for reading the retained history digest.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetryDigestRead<T, R, H> {
    DoesNotMatch,
    SequenceCorrupt,
    Compare { tail: T, row: R, integrity: H },
}

// Rule — Read the digest only when the tail, receipt and integrity record are present and
// the receipt names the operation, origin and published cursor. Refuse an overlarge cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    control_retry_digest_read_result(operation, origin, sequence, tail, row, integrity, result),
))]
pub fn control_retry_digest_read<T, R, H>(
    operation: &str,
    origin: u64,
    sequence: u64,
    tail: Option<T>,
    row: Option<RetainedRetryReceipt<'_, R>>,
    integrity: Option<H>,
) -> RetryDigestRead<T, R, H> {
    let (Some(tail), Some(row), Some(integrity)) = (tail, row, integrity) else {
        return RetryDigestRead::DoesNotMatch;
    };
    if sequence > i64::MAX as u64 {
        return RetryDigestRead::SequenceCorrupt;
    }
    let stored_origin = if origin <= i64::MAX as u64 {
        Some(origin as i64)
    } else {
        None
    };
    if matches!(row.operation, Some(id) if id == operation)
        && row.origin.is_some()
        && row.origin == stored_origin
        && row.sequence == Some(sequence as i64)
    {
        RetryDigestRead::Compare {
            tail,
            row: row.row,
            integrity,
        }
    } else {
        RetryDigestRead::DoesNotMatch
    }
}

/// Accept the retained retry head only when both stored digests and the head sequence agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    control_retry_hash_result(stored_digest, expected_digest, stored_hash, expected_hash,
        head_sequence, sequence, matches),
))]
pub fn control_retry_hash_matches(
    stored_digest: Option<(bool, &[u8])>,
    expected_digest: &[u8],
    stored_hash: Option<&[u8]>,
    expected_hash: &[u8],
    head_sequence: u64,
    sequence: u64,
) -> bool {
    use crate::agent_log_segments::active_proof::rules::certificate_digest_matches;

    let (Some((same_subtype, digest)), Some(hash)) = (stored_digest, stored_hash) else {
        return false;
    };
    certificate_digest_matches(same_subtype, digest, expected_digest)
        && certificate_digest_matches(true, hash, expected_hash)
        && head_sequence == sequence
}
