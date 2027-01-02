//! Verify that a billing row without a list of windows never counts as settled.
use cma::store::account_erasure::guards::rules::billing_hold;
use vstd::prelude::*;
verus! {
fn only_an_empty_list_without_a_pending_claim_is_settled() {
    let settled = billing_hold(false, Some(0), 1u8, 2u8);
    let pending = billing_hold(true, Some(0), 1u8, 2u8);
    let windows = billing_hold(false, Some(3), 1u8, 2u8);
    let damaged = billing_hold(false, None, 1u8, 2u8);
    let both = billing_hold(true, None, 1u8, 2u8);
    let ghost unsettled = pending == Some(1u8) && windows == Some(1u8);
    assert(settled is None && unsettled && damaged == Some(2u8) && both == Some(2u8)); // checks erasure_billing_rule with only_an_empty_list_without_a_pending_claim_is_settled in store::account_erasure::guards::rules_tests::only_an_empty_list_without_a_pending_claim_is_settled
}
}
