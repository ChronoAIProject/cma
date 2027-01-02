//! Recovery of a refused, frozen stream opening.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("opening_replay_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningClaim {
    Ordinary,
    Hold,
    ReplayAfter(i64),
    ReceiptOnly,
}

// Rule — Allow at most three delayed resends of an unreceipted opening and only a receipt read after an uncertain last send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    opening_claim_rule(sequence, part, kind, held, reason, generation, has_receipt, result)
))]
pub fn opening_claim(
    sequence: u64,
    part: Option<i64>,
    kind: Option<&str>,
    held: bool,
    reason: Option<&str>,
    generation: i64,
    has_receipt: bool,
) -> OpeningClaim {
    let reason = reason.unwrap_or("");
    if !held {
        return OpeningClaim::Ordinary;
    }
    if sequence != 1
        || part != Some(-1)
        || kind.unwrap_or("") != "stream_open"
        || has_receipt
        || generation < 1
    {
        return OpeningClaim::Hold;
    }
    if reason != "invalid_contract"
        && reason != "produced_at_in_future"
        && reason != "opening_replay"
    {
        return OpeningClaim::Hold;
    }
    if generation < 4 {
        OpeningClaim::ReplayAfter(30)
    } else if reason == "opening_replay" {
        OpeningClaim::ReceiptOnly
    } else {
        OpeningClaim::Hold
    }
}
