//! Select the original recovery publication and retained log reads.

use super::result_rules::{recovery_identity_matches, RecoveryIdentity, ResultPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_read_spec.rs");

/// The first work revision reuses admission. Later records use their own numbered publication.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures recovery_receipt_step_rule(revision, step)))]
pub fn recovery_receipt_step(revision: u64) -> Option<u64> {
    if revision == 1 {
        None
    } else {
        Some(revision)
    }
}

/// Completed work must verify exactly its stored status event.
#[cfg_attr(verus_keep_ghost, verus_spec(point => ensures recovery_receipt_event_rule(phase, through, point)))]
pub fn recovery_receipt_event(phase: ResultPhase, through: u64) -> Option<u64> {
    if matches!(phase, ResultPhase::Completed) {
        Some(through)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiptRequest<'a> {
    pub identity: RecoveryIdentity<'a>,
    pub failure_sequence: u64,
    pub requested_at: &'a str,
}

/// Require the whole original request even when its derived key names the same failure.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_receipt_request_rule(stored, request, allowed)))]
pub fn recovery_receipt_request_matches(
    stored: ReceiptRequest<'_>,
    request: ReceiptRequest<'_>,
) -> bool {
    recovery_identity_matches(stored.identity, request.identity)
        && stored.failure_sequence == request.failure_sequence
        && stored.requested_at == request.requested_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptReadFailure<E> {
    Driver(E),
    Unresolved,
}

/// Absence leaves the publication unresolved. Preserve every driver error and found row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_publication_observation_rule(observed, result)))]
pub fn recovery_publication_row<T, E>(
    observed: Result<Option<T>, E>,
) -> Result<T, ReceiptReadFailure<E>> {
    match observed {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(ReceiptReadFailure::Unresolved),
        Err(error) => Err(ReceiptReadFailure::Driver(error)),
    }
}
