//! Pure checks used by the public client and durable slot reservation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures fixture_match_rule(candidate@, selected@, matches)))]
pub(crate) fn fixture_matches(candidate: &[u8], selected: &[u8]) -> bool {
    if candidate.len() != selected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= candidate.len() == selected.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] candidate@[i] == selected@[i],
        decreases candidate.len() - index
    ))]
    while index < candidate.len() {
        if candidate[index] != selected[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct ServingIdentity {
    pub run: bool,
    pub lane: bool,
    pub candidate: bool,
    pub origin: bool,
    pub replica: bool,
    pub process: bool,
    pub nonce: bool,
    pub method: bool,
    pub path: bool,
    pub status: bool,
    pub body: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures serving_identity_rule(identity, accepted)))]
pub(crate) fn serving_identity_matches(identity: ServingIdentity) -> bool {
    identity.run
        && identity.lane
        && identity.candidate
        && identity.origin
        && identity.replica
        && identity.process
        && identity.nonce
        && identity.method
        && identity.path
        && identity.status
        && identity.body
}

#[cfg_attr(verus_keep_ghost, verus_spec(claimable => ensures slot_claimable_rule(since, last, slot, now, claimable)))]
pub(crate) fn slot_claimable(since: Option<i64>, last: Option<i64>, slot: i64, now: i64) -> bool {
    let Some(since) = since else {
        return false;
    };
    let newer = match last {
        Some(last) => slot > last,
        None => true,
    };
    newer && since <= slot && slot <= now
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures funding_window_rule(count, cost, attempt_limit, credit_limit, max_cost, allowed)))]
pub(crate) fn funding_window_allows(
    count: i64,
    cost: i64,
    attempt_limit: u32,
    credit_limit: u32,
    max_cost: u32,
) -> bool {
    count < i64::from(attempt_limit) && (cost as i128 + max_cost as i128) <= credit_limit as i128
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ReceiptPreflight {
    OriginalSubmissionMismatch,
    HttpStatusMismatch,
    ReadBody,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures receipt_preflight_rule(identity_matches, original_status, observed_status, decision)
))]
pub(crate) fn receipt_preflight(
    identity_matches: bool,
    original_status: u16,
    observed_status: u16,
) -> ReceiptPreflight {
    if !identity_matches || !matches!(original_status, 200..=202) {
        ReceiptPreflight::OriginalSubmissionMismatch
    } else if !matches!(observed_status, 200..=202) {
        ReceiptPreflight::HttpStatusMismatch
    } else {
        ReceiptPreflight::ReadBody
    }
}
