//! Stored outbox lease, identity and BSON-compatible field decisions.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_stored_fields_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenceRefusal {
    Invalid,
    Stale,
}

// Rule — A stored lease fence is current only when its exact nonnegative value agrees.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_outbox_fence_rule(stored, expected, result)))]
pub fn qualify_fence(stored: Option<i64>, expected: i64) -> Result<(), FenceRefusal> {
    match stored {
        Some(current) if current >= 0 => {
            if current == expected {
                Ok(())
            } else {
                Err(FenceRefusal::Stale)
            }
        }
        _ => Err(FenceRefusal::Invalid),
    }
}

// Rule — A legacy lease without an admitted fence uses its current write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_admitted_fence_rule(stored, current, expected, result)))]
pub fn admitted_fence_matches(stored: Option<i64>, current: i64, expected: i64) -> bool {
    stored.unwrap_or(current) == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum LeaseDocument<T> {
    Absent,
    Malformed,
    Document(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseDocumentRefusal {
    Superseded,
    Invalid,
}

// Rule — An absent lease is superseded and a malformed lease is invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_lease_document_rule(lease, result)))]
pub fn stored_lease_document<T>(lease: LeaseDocument<T>) -> Result<T, LeaseDocumentRefusal> {
    match lease {
        LeaseDocument::Absent => Err(LeaseDocumentRefusal::Superseded),
        LeaseDocument::Malformed => Err(LeaseDocumentRefusal::Invalid),
        LeaseDocument::Document(lease) => Ok(lease),
    }
}

// Rule — The original owner and operation require exact stored text.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures stored_origin_field_rule(actual, expected, matches)))]
pub fn stored_origin_field(actual: Option<&str>, expected: &str) -> bool {
    actual == Some(expected)
}

// Rule — The stored status names exactly one of the four durable variants.
#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures stored_outbox_status_rule(text, status)))]
pub fn stored_outbox_status(text: &str) -> Option<OutboxStatus> {
    if text == "guard_pending" {
        Some(OutboxStatus::GuardPending)
    } else if text == "pending" {
        Some(OutboxStatus::Pending)
    } else if text == "settled" {
        Some(OutboxStatus::Settled)
    } else if text == "dead_letter" {
        Some(OutboxStatus::DeadLetter)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum StoredNumeric {
    Missing,
    Int32(i32),
    Int64(i64),
    Invalid,
}

// Rule — BSON Int32 widens exactly and Int64 retains its exact value. Missing and malformed integers remain distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_numeric_field_rule(field, result)))]
pub fn stored_numeric_field(field: StoredNumeric) -> Option<Option<i64>> {
    match field {
        StoredNumeric::Missing => Some(None),
        StoredNumeric::Int32(value) => Some(Some(i64::from(value))),
        StoredNumeric::Int64(value) => Some(Some(value)),
        StoredNumeric::Invalid => None,
    }
}

// Rule — A durable unsigned fence is expressible in BSON only in the signed integer range.
#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures stored_signed_fence_rule(fence, signed)))]
pub fn stored_signed_fence(fence: u64) -> Option<i64> {
    if fence <= i64::MAX as u64 {
        Some(fence as i64)
    } else {
        None
    }
}

// Rule — Every expected immutable BSON field must be present with the same value.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures stored_identity_subset_rule(fields, exact)))]
pub fn stored_identity_subset(fields: &[Option<bool>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= fields.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] fields@[i] == Some(true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if fields[index] != Some(true) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum StoredDue<A, R, D> {
    Unchanged(A),
    Retry(i64, R),
    Defer(i64, D),
}

// Rule — Retry and quiescence deferral raise their due time to the floor and retain the original payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_due_floor_rule(attempt, floor, result)))]
pub fn stored_due_floor<A, R, D>(attempt: StoredDue<A, R, D>, floor: i64) -> StoredDue<A, R, D> {
    use crate::outbox_finality_rules::debt_retry_floor;
    match attempt {
        StoredDue::Retry(due, error) => StoredDue::Retry(debt_retry_floor(due, floor), error),
        StoredDue::Defer(due, anchor) => StoredDue::Defer(debt_retry_floor(due, floor), anchor),
        StoredDue::Unchanged(attempt) => StoredDue::Unchanged(attempt),
    }
}
