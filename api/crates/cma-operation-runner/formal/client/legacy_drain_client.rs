use cma_operation_runner::legacy_drain::{legacy_drain_confirmation, lifecycle_drain_budget_ns};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_drain_budget(remaining_ns: u128) {
    let budget = lifecycle_drain_budget_ns(remaining_ns);
    assert(budget <= 5_000_000_000 && budget as int <= remaining_ns as int);
    let zero = lifecycle_drain_budget_ns(0);
    let near = lifecycle_drain_budget_ns(4_999_999_999);
    let at = lifecycle_drain_budget_ns(5_000_000_000);
    let after = lifecycle_drain_budget_ns(u128::MAX);
    assert(zero == 0 && near == 4_999_999_999 && at == 5_000_000_000 && after == 5_000_000_000); // checks lifecycle_drain_budget_result with check_lifecycle_drain_budget in legacy_drain::uses_the_exact_lifecycle_budget
}

pub fn check_legacy_drain_confirmation(handoffs: &[Result<(), u8>], custody: &Result<(), u8>) {
    let result = legacy_drain_confirmation(handoffs, custody);
    assert(result is Ok ==> custody is Ok);
    assert(result is Ok ==> forall |i: int| 0 <= i < handoffs@.len()
        ==> #[trigger] handoffs@[i] is Ok);
    let refused = legacy_drain_confirmation(&[Ok(()), Err(5u8)], &Err(8u8));
    assert(refused matches Err(reason) && reason@ == "Agent Manager receiver drain was not confirmed"@); // checks legacy_drain_confirmation_result with check_legacy_drain_confirmation in legacy_drain::receiver_failure_precedes_lease_failure
    let lease_failure = legacy_drain_confirmation(&[Ok::<(), u8>(())], &Err(8u8));
    assert(lease_failure matches Err(reason) && reason@ == "Agent Manager lease operation drain was not confirmed"@);
    let finished = legacy_drain_confirmation(&[] as &[Result<(), u8>], &Ok::<(), u8>(()));
    assert(finished is Ok);
}

}
