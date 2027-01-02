#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CLAIMED_FIELD: &str = "staging_open_reply_loss_claimed";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimPlan<'a> {
    pub sandbox: (&'static str, &'a str),
    pub status: (&'static str, &'static str),
    pub absent: (&'static str, &'static str, bool),
    pub update: (&'static str, &'static str, bool),
    pub timeout_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures open_reply_claim_plan_rule(sandbox, &plan)))]
pub fn open_reply_claim_plan(sandbox: &str) -> ClaimPlan<'_> {
    ClaimPlan {
        sandbox: ("_id", sandbox),
        status: ("status", "active"),
        absent: (CLAIMED_FIELD, "$exists", false),
        update: ("$set", CLAIMED_FIELD, true),
        timeout_seconds: 2,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimAcknowledgement {
    Claimed,
    Unchanged,
    Unconfirmed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_reply_claim_ack_rule(modified, result)))]
pub fn open_reply_claim_ack(modified: Option<u64>) -> ClaimAcknowledgement {
    match modified {
        Some(1) => ClaimAcknowledgement::Claimed,
        Some(_) => ClaimAcknowledgement::Unchanged,
        None => ClaimAcknowledgement::Unconfirmed,
    }
}

/// How the database answered a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimResponse {
    /// The number of rows that the claim changed.
    Modified(u64),
    Failed,
    TimedOut,
}

/// Rule — A claim that failed or was not answered in time is unconfirmed, never an unchanged row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_reply_claim_answer_rule(response, result)))]
pub fn open_reply_claim_answer(response: ClaimResponse) -> ClaimAcknowledgement {
    match response {
        ClaimResponse::Modified(modified) => open_reply_claim_ack(Some(modified)),
        ClaimResponse::Failed | ClaimResponse::TimedOut => open_reply_claim_ack(None),
    }
}
