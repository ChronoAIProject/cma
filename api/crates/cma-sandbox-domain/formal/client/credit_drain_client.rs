use cma_sandbox_domain::owner_pause::drain::credit_drain_completion;
use vstd::prelude::*;

verus! {

fn check_credit_drain_completion() {
    let early_pending = credit_drain_completion(vec![None, Some(23u64)]);
    let late_pending = credit_drain_completion(vec![Some(17u64), None]);
    let settled = credit_drain_completion(vec![Some(17u64), Some(23u64)]);
    let empty = credit_drain_completion(Vec::<Option<u64>>::new());
    let ghost settled_in_order = settled matches Some(receipts) && receipts@ == seq![17u64, 23u64];
    let ghost empty_complete = empty matches Some(receipts) && receipts@.len() == 0;
    assert(early_pending is None && late_pending is None && settled_in_order && empty_complete); // checks credit_drain_completion_rule with credit_drain_client::check_credit_drain_completion in owner_pause::credit_pause_requires_every_reply_to_settle_in_order
}

}
