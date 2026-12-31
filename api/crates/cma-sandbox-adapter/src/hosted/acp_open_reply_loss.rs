//! Preserve the exact open reply handling around the existing one-shot claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_open_reply_loss_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenReplyLoss {
    Keep,
    Drop,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_reply_loss_digest_rule(digest, result)))]
pub fn open_reply_loss_digest<Digest, Error>(digest: Result<Digest, Error>) -> Option<Digest> {
    match digest {
        Ok(digest) => Some(digest),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_open_allows_claim_rule(completion, result)))]
pub fn completed_open_allows_claim<Proof, Error>(completion: Result<Proof, Error>) -> bool {
    completion.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_reply_loss_claim_rule(claimed, result)))]
pub fn open_reply_loss_from_claim(claimed: bool) -> OpenReplyLoss {
    if claimed {
        OpenReplyLoss::Drop
    } else {
        OpenReplyLoss::Keep
    }
}
