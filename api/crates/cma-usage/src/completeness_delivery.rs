//! Decisions for replaying frozen completeness statements.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_delivery_spec.rs");

/// A claim may send only the bytes retained for its exact ID and namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures frozen_statement_rule(request, stored, result)))]
pub fn frozen_statement<'a>(
    request: StatementIdentity<'_>,
    stored: FrozenStatement<'a>,
) -> Option<&'a [u8]> {
    if first_difference(request.id, stored.identity.id).is_none()
        && first_difference(request.namespace, stored.identity.namespace).is_none()
        && first_difference(stored.digest, stored.computed_digest).is_none()
        && first_difference(stored.canonical, stored.encoded).is_none()
    {
        Some(stored.canonical)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StatementIdentity<'a> {
    pub id: &'a [u8],
    pub namespace: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FrozenStatement<'a> {
    pub identity: StatementIdentity<'a>,
    pub digest: &'a [u8],
    pub computed_digest: &'a [u8],
    pub canonical: &'a [u8],
    pub encoded: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_difference_rule(left, right, result)))]
pub fn first_difference(left: &[u8], right: &[u8]) -> Option<usize> {
    let common = left.len().min(right.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= common <= left.len(), common <= right.len(),
            common == left.len() || common == right.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases common - index,
    ))]
    while index < common {
        if left[index] != right[index] {
            return Some(index);
        }
        index += 1;
    }
    if left.len() == right.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(left@ =~= right@); }
        None
    } else {
        Some(common)
    }
}

/// A conflicting stream is sealed. An unresolved statement keeps its place.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_statement_rule(held, pending, id, result)))]
pub fn claim_statement_guard(held: bool, pending: Option<&str>, id: &str) -> bool {
    if held {
        return false;
    }
    match pending {
        None => true,
        Some(pending_id) => pending_id == id,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StatementDelivery {
    Accepted,
    Retry,
    Prerequisite,
    Invalid,
    Conflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StatementDisposition {
    Accept,
    Retry,
    WaitForPredecessor,
    HoldStatement,
    HoldStream,
}

/// A conflicting receipt or terminal HTTP conflict stops this source's lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_disposition_rule(outcome, result)))]
pub fn delivery_disposition(outcome: StatementDelivery) -> StatementDisposition {
    match outcome {
        StatementDelivery::Accepted => StatementDisposition::Accept,
        StatementDelivery::Retry => StatementDisposition::Retry,
        StatementDelivery::Prerequisite => StatementDisposition::WaitForPredecessor,
        StatementDelivery::Invalid => StatementDisposition::HoldStatement,
        StatementDelivery::Conflict => StatementDisposition::HoldStream,
    }
}

#[cfg(test)]
mod tests;
