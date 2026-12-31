//! Interpret the exact stored outcome after an unacknowledged completion.

use cma_types::content_digest::order::compare;
use cma_types::operation::{OperationReservation, StoreError};
use std::{cmp::Ordering, ops::Range};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The original three acquisition attempts, including the initial insert.
#[cfg_attr(verus_keep_ghost, verus_spec(attempts => ensures reservation_attempts_rule(&attempts)))]
pub fn reservation_attempts() -> Range<usize> {
    0..3
}

/// Preserve the original result for callers that do not need expiry details.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures reservation_reply_rule(result, reply)))]
pub fn reservation_reply(
    result: Result<(OperationReservation, bool), StoreError>,
) -> Result<OperationReservation, StoreError> {
    match result {
        Ok((reservation, _)) => Ok(reservation),
        Err(error) => Err(error),
    }
}

/// This ledger shares its operation rows with folded command claims.
#[cfg_attr(verus_keep_ghost, verus_spec(enabled => ensures folded_command_claim_rule(enabled)))]
pub fn folded_command_claim_enabled() -> bool {
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletionEvidence<'a> {
    pub owner: Option<&'a str>,
    pub fingerprint: &'a [u8],
    pub outcome: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CompletionReplay {
    Confirmed,
    Missing,
    Replaced,
    MalformedFingerprint { width: usize },
    ChangedFingerprint,
    DifferentOutcome,
    Unfinished,
}

/// Confirm only the original owner, exact fingerprint and exact recorded bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_replay_rule(stored, owner, fingerprint, outcome, result)))]
pub fn completion_replay(
    stored: Option<CompletionEvidence<'_>>,
    owner: &str,
    fingerprint: &[u8],
    outcome: &[u8],
) -> CompletionReplay {
    let Some(stored) = stored else {
        return CompletionReplay::Missing;
    };
    let Some(stored_owner) = stored.owner else {
        return CompletionReplay::Replaced;
    };
    if stored_owner != owner {
        return CompletionReplay::Replaced;
    }
    if stored.fingerprint.len() != 32 {
        return CompletionReplay::MalformedFingerprint {
            width: stored.fingerprint.len(),
        };
    }
    if !same_bytes(stored.fingerprint, fingerprint) {
        return CompletionReplay::ChangedFingerprint;
    }
    match stored.outcome {
        None => CompletionReplay::Unfinished,
        Some(held) if same_bytes(held, outcome) => CompletionReplay::Confirmed,
        Some(_) => CompletionReplay::DifferentOutcome,
    }
}

/// Full equality of the bytes, including their length.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures outcome_bytes_rule(left, right, equal)))]
pub fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    let order = compare(left, right);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use cma_types::content_digest::order::{first_difference, lex_less, symbol};
        if left@ == right@ {
            assert forall|i: int| !#[trigger] first_difference(left@, right@, i) by {
                assert(symbol(left@, i) == symbol(right@, i));
            }
            assert(!lex_less(left@, right@));
        }
    }
    matches!(order, Ordering::Equal)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReservationEvidence<'a, O> {
    pub fingerprint: &'a [u8],
    pub outcome: Option<O>,
    pub expires_at_ms: Option<i64>,
    pub lease_expires_at_ms: Option<i64>,
    pub recovery_required: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReservationDecision<O> {
    RetryMissing,
    ExpireCompleted,
    MalformedFingerprint { width: usize },
    ChangedFingerprint,
    Complete(O),
    RecoveryRequired,
    Pending,
    FenceForRecovery,
}

/// Compare BSON milliseconds against the full observation, including fractions of a millisecond.
#[cfg_attr(verus_keep_ghost, verus_spec(elapsed => ensures claim_time_elapsed_rule(deadline_ms, observed_ns, elapsed)))]
pub fn claim_time_elapsed(deadline_ms: i64, observed_ns: i128) -> bool {
    deadline_ms as i128 * 1_000_000 <= observed_ns
}

/// Interpret the exact row after a conflicting insert in the original refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures reservation_decision_rule(stored, fingerprint, observed_ns, next)))]
pub fn reservation_decision<O>(
    stored: Option<ReservationEvidence<'_, O>>,
    fingerprint: &[u8],
    observed_ns: i128,
) -> ReservationDecision<O> {
    let Some(stored) = stored else {
        return ReservationDecision::RetryMissing;
    };
    if stored.outcome.is_some() {
        if let Some(deadline) = stored.expires_at_ms {
            if claim_time_elapsed(deadline, observed_ns) {
                return ReservationDecision::ExpireCompleted;
            }
        }
    }
    if stored.fingerprint.len() != 32 {
        return ReservationDecision::MalformedFingerprint {
            width: stored.fingerprint.len(),
        };
    }
    if !same_bytes(stored.fingerprint, fingerprint) {
        return ReservationDecision::ChangedFingerprint;
    }
    if let Some(outcome) = stored.outcome {
        return ReservationDecision::Complete(outcome);
    }
    if stored.recovery_required {
        return ReservationDecision::RecoveryRequired;
    }
    if let Some(deadline) = stored.lease_expires_at_ms {
        if !claim_time_elapsed(deadline, observed_ns) {
            return ReservationDecision::Pending;
        }
    }
    ReservationDecision::FenceForRecovery
}

/// Accept only the current persisted document schema before using a read row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures operation_schema_rule(observed, accepted)))]
pub fn operation_schema_matches(observed: i64) -> bool {
    observed == crate::DOCUMENT_SCHEMA_VERSION
}

/// Only MongoDB's DuplicateKey code from a single write triggers a conflicting-row read.
/// https://www.mongodb.com/docs/manual/reference/error-codes/
#[cfg_attr(verus_keep_ghost, verus_spec(duplicate => ensures single_write_duplicate_rule(code, duplicate)))]
pub fn single_write_duplicate_key(code: Option<i32>) -> bool {
    matches!(code, Some(11_000))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimScope<'a> {
    pub subject: &'a str,
    pub operation: &'a str,
    pub key: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletionWrite<'a, T, O> {
    pub scope_path: &'static str,
    pub scope: ClaimScope<'a>,
    pub schema_path: &'static str,
    pub schema: i64,
    pub owner_path: &'static str,
    pub claim_id: &'a str,
    pub fingerprint_path: &'static str,
    pub fingerprint: &'a [u8; 32],
    pub outcome_path: &'static str,
    pub outcome: O,
    pub recovery_path: &'static str,
    pub recovery_required: bool,
    pub expiry_path: &'static str,
    pub expires_at: T,
}

/// Bind the original claim and outcome to the completion expiry observed by the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures completion_write_rule(scope, claim_id, fingerprint, outcome, expires_at, &write)))]
pub fn completion_write<'a, T, O>(
    scope: ClaimScope<'a>,
    claim_id: &'a str,
    fingerprint: &'a [u8; 32],
    outcome: O,
    expires_at: Option<T>,
) -> Option<CompletionWrite<'a, T, O>> {
    let expires_at = expires_at?;
    Some(CompletionWrite {
        scope_path: "_id",
        scope,
        schema_path: "document_schema_version",
        schema: crate::DOCUMENT_SCHEMA_VERSION,
        owner_path: "claim_id",
        claim_id,
        fingerprint_path: "fingerprint",
        fingerprint,
        outcome_path: "outcome",
        outcome,
        recovery_path: "recovery_required",
        recovery_required: false,
        expiry_path: "expires_at",
        expires_at,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimSelectorRequest<'a, T> {
    Held,
    Expire { now: T },
    Recover { fingerprint: &'a [u8; 32], now: T },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimSelector<'a, T> {
    pub scope_path: &'static str,
    pub scope: ClaimScope<'a>,
    pub schema_path: &'static str,
    pub schema: i64,
    pub predicate: ClaimSelection<'a, T>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimSelection<'a, T> {
    Held,
    Expire {
        outcome_path: &'static str,
        outcome_type: &'static str,
        expiry_path: &'static str,
        before_or_at: &'static str,
        now: T,
    },
    Recover {
        fingerprint_path: &'static str,
        fingerprint: &'a [u8; 32],
        outcome_path: &'static str,
        recovery_path: &'static str,
        lease_path: &'static str,
        before_or_at: &'static str,
        now: T,
    },
}

/// Use the same compound key for lookup, completed expiry and unfinished recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_selector_rule(scope, request, &result)))]
pub fn claim_selector<'a, T>(
    scope: ClaimScope<'a>,
    request: ClaimSelectorRequest<'a, T>,
) -> ClaimSelector<'a, T> {
    let predicate = match request {
        ClaimSelectorRequest::Held => ClaimSelection::Held,
        ClaimSelectorRequest::Expire { now } => ClaimSelection::Expire {
            outcome_path: "outcome",
            outcome_type: "binData",
            expiry_path: "expires_at",
            before_or_at: "$lte",
            now,
        },
        ClaimSelectorRequest::Recover { fingerprint, now } => ClaimSelection::Recover {
            fingerprint_path: "fingerprint",
            fingerprint,
            outcome_path: "outcome",
            recovery_path: "recovery_required",
            lease_path: "lease_expires_at",
            before_or_at: "$lte",
            now,
        },
    };
    ClaimSelector {
        scope_path: "_id",
        scope,
        schema_path: "document_schema_version",
        schema: crate::DOCUMENT_SCHEMA_VERSION,
        predicate,
    }
}
