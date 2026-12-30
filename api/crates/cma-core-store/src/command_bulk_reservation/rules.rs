#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BulkFailure {
    IncompatibleServer,
    Command(i32),
    Other,
}

// Rule — Sequential writes are permitted only when MongoDB cannot perform the bulk command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bulk_fallback_rule(failure, result)))]
pub fn sequential_fallback(failure: BulkFailure) -> bool {
    match failure {
        BulkFailure::IncompatibleServer => true,
        BulkFailure::Command(code) => code == 59,
        BulkFailure::Other => false,
    }
}

// Rule — Each guarded mutation must match exactly one record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bulk_update_rule(matched, result)))]
pub fn one_update(matched: Option<u64>) -> bool {
    matched == Some(1)
}

// Rule — A refusal points to the first unacknowledged result in the caller's write order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bulk_missing_rule(acked@, result)))]
pub fn first_missing(acked: &[bool]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= acked.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] acked@[i],
        decreases acked.len() - index
    ))]
    while index < acked.len() {
        if !acked[index] {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ClaimWrite {
    Absent,
    Inserted,
    Updated(Option<u64>),
}

// Rule — Mark the claim sealed only after its checked insert or a one-row update.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bulk_claim_rule(claim, result)))]
pub fn claim_sealed(claim: ClaimWrite) -> bool {
    match claim {
        ClaimWrite::Absent => false,
        ClaimWrite::Inserted => true,
        ClaimWrite::Updated(matched) => one_update(matched),
    }
}
