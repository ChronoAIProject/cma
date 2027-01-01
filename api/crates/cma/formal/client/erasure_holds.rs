//! Verify that each of the three holds keeps the erasure of a Sandbox waiting by itself.
use cma::store::account_erasure::sandbox_claims::rules::{
    claim_row_action, erasure_row_hold_rule, row_holds, row_is_readable,
};
use vstd::prelude::*;
verus! {
fn a_row_holds_by_its_ledger_or_its_archive() {
    let marked = || -> (held: Result<bool, u8>) ensures held == Ok::<bool, u8>(true) { Ok(true) };
    let free = || -> (held: Result<bool, u8>) ensures held == Ok::<bool, u8>(false) { Ok(false) };
    let corrupt = || -> (held: Result<bool, u8>) ensures held == Err::<bool, u8>(3) { Err(3) };
    let pending = || -> (held: bool) ensures held { true };
    let done = || -> (held: bool) ensures !held { false };
    let ledger = row_holds(marked, done);
    let archive = row_holds(free, pending);
    let neither = row_holds(free, done);
    let unread = row_holds(corrupt, done);
    let ghost held = ledger == Ok::<bool, u8>(true) && archive == Ok::<bool, u8>(true);
    assert(held && neither == Ok::<bool, u8>(false) && unread == Err::<bool, u8>(3)); // checks erasure_row_hold_rule with a_row_holds_by_its_ledger_or_its_archive in store::account_erasure::sandbox_claims::rules_tests::a_row_holds_by_its_ledger_or_its_archive
}
fn an_erasure_claim_requires_a_free_row_and_clear_allocations() {
    let free = claim_row_action(false, Some(false));
    let row = claim_row_action(true, Some(false));
    let allocations = claim_row_action(false, Some(true));
    let unread = claim_row_action(false, None);
    let held_without_read = claim_row_action(true, None);
    assert(free is Claim && row is Hold && allocations is Hold && unread is ReadAllocations && held_without_read is Hold); // checks erasure_claim_row_rule with an_erasure_claim_requires_a_free_row_and_clear_allocations in store::account_erasure::sandbox_claims::rules_tests::claims_check_allocations_only_for_free_rows
}

/// One row has one answer, also when its ledger cannot be read.
proof fn a_row_has_one_answer<E, L: FnOnce() -> Result<bool, E>, A: FnOnce() -> bool>(
    ledger: L, archive: A, one: Result<bool, E>, two: Result<bool, E>,
)
    requires
        row_is_readable(ledger, archive),
        erasure_row_hold_rule(ledger, archive, one),
        erasure_row_hold_rule(ledger, archive, two),
    ensures
        one == two,
{
}
}
