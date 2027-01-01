verus! {

#[verifier::prophetic]
pub open spec fn transaction_stamp_rule<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    running: TransactionStamp<'a, S>, proof: TransactionStamp<'a, S>, equal: F, same: bool,
) -> bool {
    if running.nonce == proof.nonce {
        equal.ensures((running.session, proof.session), same)
    } else {
        !same
    }
}

}
