use cma_core_store::agent_log_segments::transaction_scope::rules::*;
use vstd::prelude::*;

verus! {

fn same_session(left: &u64, right: &u64) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_proof_counts_only_in_its_own_transaction(session: u64, other: u64, nonce: u128, later: u128)
    requires session != other, nonce != later,
{
    let running = TransactionStamp { session: &session, nonce };
    let own = same_transaction(running, TransactionStamp { session: &session, nonce }, same_session);
    let earlier = same_transaction(running, TransactionStamp { session: &session, nonce: later }, same_session);
    let foreign = same_transaction(running, TransactionStamp { session: &other, nonce }, same_session);
    assert(own && !earlier && !foreign); // checks transaction_stamp_rule with transaction_scope_client::a_proof_counts_only_in_its_own_transaction in agent_log_transaction_scope::a_proof_counts_only_in_its_own_transaction
}

}
