//! The erasure guards retain each usage delivery obligation independently.
use cma::store::account_erasure::guards::usage_rules::{usage_delete_policy, usage_hold};
use vstd::prelude::*;

verus! {
fn only_a_boolean_delivery_releases_a_claimed_event() {
    let delivered = usage_hold(Some(Some(true)), true, true, 1u8, 2u8);
    let damaged = usage_hold(Some(None), true, false, 1u8, 2u8);
    let claimed = usage_hold(Some(None), false, true, 1u8, 2u8);
    let missing = usage_hold(None, true, false, 1u8, 2u8);
    let open = usage_hold(Some(Some(false)), false, true, 1u8, 2u8);
    let clear = usage_hold(Some(None), false, false, 1u8, 2u8);
    let ghost named = damaged == Some(2u8) && claimed == Some(2u8) && missing == Some(1u8) && open == Some(1u8);
    assert(delivered is None && clear is None && named); // checks erasure_usage_hold_rule with only_a_boolean_delivery_releases_a_claimed_event in store::account_erasure::guards::usage_tests::only_a_boolean_delivery_releases_a_claimed_event
}
fn only_disabled_billing_allows_unclaimed_usage() {
    let enabled = usage_delete_policy(true);
    let disabled = usage_delete_policy(false);
    assert(enabled is Delivered && disabled is DeliveredOrUnclaimed); // checks erasure_usage_delete_policy_rule with only_disabled_billing_allows_unclaimed_usage in store::account_erasure::guards::usage_tests::usage_delete_predicates_match_only_the_stored_value_itself
}
}
