//! Decide whether a proof belongs to the running transaction.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What names one transaction: the session, and a random number drawn at its start.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TransactionStamp<'a, S> {
    pub session: &'a S,
    pub nonce: u128,
}

// Rule — A proof counts only in the transaction with its own number, on its own session.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a S, right: &'a S| #[trigger] equal.requires((left, right)),
        running.nonce == proof.nonce ==> crate::rules::single_answer(equal, (running.session, proof.session)),
    ensures transaction_stamp_rule(running, proof, equal, same),
))]
pub fn same_transaction<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    running: TransactionStamp<'a, S>,
    proof: TransactionStamp<'a, S>,
    equal: F,
) -> bool {
    running.nonce == proof.nonce && equal(running.session, proof.session)
}
