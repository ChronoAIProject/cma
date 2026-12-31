use cma_sandbox_adapter::hosted_acp_open_reply_loss::{
    completed_open_allows_claim, open_reply_loss_digest, open_reply_loss_from_claim,
};
use vstd::prelude::*;

verus! {

pub fn check_open_reply_loss_digest(input: Result<u32, u8>) {
    let actual = open_reply_loss_digest(input);
    let literal = open_reply_loss_digest(Ok::<u32, u8>(42));
    let refused = open_reply_loss_digest(Err::<u32, u8>(9));
    assert((match input { Ok(digest) => actual == Some(digest), Err(_) => actual is None }) // checks open_reply_loss_digest_rule with hosted_acp_open_reply_loss::check_open_reply_loss_digest in hosted_acp_open_reply_loss::open_reply_loss_keeps_the_original_digest_proof_and_claim
        && literal == Some(42) && refused is None);
}

pub fn check_completed_open_allows_claim(input: Result<u32, u8>) {
    let actual = completed_open_allows_claim(input);
    let complete = completed_open_allows_claim(Ok::<u32, u8>(11));
    let refused = completed_open_allows_claim(Err::<u32, u8>(9));
    assert(actual == (input is Ok) && complete && !refused); // checks completed_open_allows_claim_rule with hosted_acp_open_reply_loss::check_completed_open_allows_claim in hosted_acp_open_reply_loss::open_reply_loss_keeps_the_original_digest_proof_and_claim
}

pub fn check_open_reply_loss_claim(claimed: bool) {
    let actual = open_reply_loss_from_claim(claimed);
    let won = open_reply_loss_from_claim(true);
    let lost = open_reply_loss_from_claim(false);
    assert(((actual is Drop) == claimed) && won is Drop && lost is Keep); // checks open_reply_loss_claim_rule with hosted_acp_open_reply_loss::check_open_reply_loss_claim in hosted_acp_open_reply_loss::open_reply_loss_keeps_the_original_digest_proof_and_claim
}

}
