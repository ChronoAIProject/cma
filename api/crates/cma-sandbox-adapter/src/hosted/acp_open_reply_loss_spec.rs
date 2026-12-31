verus! {

pub open spec fn open_reply_loss_digest_rule<Digest, Error>(
    digest: Result<Digest, Error>, result: Option<Digest>,
) -> bool {
    match digest {
        Ok(value) => result == Some(value),
        Err(_) => result is None,
    }
}

pub open spec fn completed_open_allows_claim_rule<Proof, Error>(
    completion: Result<Proof, Error>, result: bool,
) -> bool {
    result == (completion is Ok)
}

pub open spec fn open_reply_loss_claim_rule(claimed: bool, result: OpenReplyLoss) -> bool {
    match result {
        OpenReplyLoss::Drop => claimed,
        OpenReplyLoss::Keep => !claimed,
    }
}

}
