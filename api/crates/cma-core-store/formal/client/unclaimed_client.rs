use cma_core_store::agent_commands::unclaimed::rules::{
    one_receipt_answer, refusal_writes, retains_refusal_identity, revive_owns_command,
    unclaimed_refusal_identity,
};
use vstd::prelude::*;

verus! {
    pub fn only_admitted_rows_with_a_revive_field_are_held(status: Option<&str>, revive: bool) {
        let held = revive_owns_command(Some("admitted"), true);
        let no_revive = revive_owns_command(Some("admitted"), false);
        let queued = revive_owns_command(Some("queued"), true);
        let missing = revive_owns_command(None, true);
        let observed = revive_owns_command(status, revive);
        assert(held && !no_revive && !queued && !missing && (observed <==> (revive && (status matches Some(value) && value@ == "admitted"@)))); // checks unclaimed_revive_custody with unclaimed_client::only_admitted_rows_with_a_revive_field_are_held in unclaimed::revive_owns_only_its_admitted_command
    }

    fn equal(left: &u64, right: &u64) -> (same: bool)
        ensures same == (*left == *right),
    {
        *left == *right
    }

    pub fn both_receipt_and_key_must_match(receipt: u64, key: &str) {
        let accepted = retains_refusal_identity(&17u64, &17u64, "key-1", "key-1", equal);
        let wrong_receipt = retains_refusal_identity(&18u64, &17u64, "key-1", "key-1", equal);
        let wrong_key = retains_refusal_identity(&17u64, &17u64, "key-2", "key-1", equal);
        let observed = retains_refusal_identity(&receipt, &17u64, key, "key-1", equal);
        assert(accepted && !wrong_receipt && !wrong_key && (observed <==> (receipt == 17 && key@ == "key-1"@))); // checks unclaimed_refusal_identity with unclaimed_client::both_receipt_and_key_must_match in unclaimed::refusal_requires_the_exact_receipt_and_key
    }

    pub fn one_receipt_answer_gives_one_decision<'a, Same: Fn(&'a u64, &'a u64) -> bool + Copy>(
        observed: &'a u64, expected: &'a u64, key: &str, same: Same,
    )
        requires cma_core_store::agent_commands::unclaimed::rules::one_receipt_answer(observed, expected, same),
    {
        let first = retains_refusal_identity(observed, expected, key, key, same);
        let second = retains_refusal_identity(observed, expected, key, key, same);
        assert(first == second);
    }

    pub fn release_is_last_and_the_parent_is_first() {
        let plan = refusal_writes();
        assert(plan@[0] is FenceParent && plan@[1] is WriteCommand && plan@[2] is ReleaseBudget); // checks unclaimed_refusal_write_order with unclaimed_client::release_is_last_and_the_parent_is_first in unclaimed::parent_and_command_must_succeed_before_release
    }

    /// The same inputs have one answer.
    proof fn retains_refusal_identity_has_one_answer<'a, Receipt, MatchReceipt: Fn(&'a Receipt, &'a Receipt) -> bool>(
        observed: &'a Receipt, expected: &'a Receipt, observed_key: &str, expected_key: &str, same_receipt: MatchReceipt, one: bool, other: bool,
    )
        requires
            one_receipt_answer(observed, expected, same_receipt),
            unclaimed_refusal_identity(observed, expected, observed_key, expected_key, same_receipt, one),
            unclaimed_refusal_identity(observed, expected, observed_key, expected_key, same_receipt, other),
        ensures
            one == other,
    {
    }
}
