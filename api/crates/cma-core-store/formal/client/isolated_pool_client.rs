use cma_core_store::transaction_terminal::isolated_pool_rules::{retirement_access, rotation_plan};
use vstd::prelude::*;

verus! {

pub fn fallback_never_marks_an_epoch() {
    let unowned = retirement_access(false);
    let owned = retirement_access(true);
    assert(unowned is LeaveFallback && owned is MarkOwned); // checks epoch_ownership_rule with fallback_never_marks_an_epoch in isolated_epoch_rotation_requires_live_owned_epoch
}

pub fn rotation_keeps_the_exact_live_epoch_and_counter(active: u64, next: u64) {
    let fresh = rotation_plan(Some(active), active, next);
    let stale = rotation_plan(Some(3), 2, 5);
    let missing = rotation_plan(None, 2, 5);
    let max = rotation_plan(Some(3), 3, u64::MAX);
    assert((fresh matches Some(plan) && plan.replacement == next && plan.next as int == if next == u64::MAX { next as int } else { next as int + 1 }) && stale is None && missing is None && (max matches Some(plan) && plan.replacement == u64::MAX && plan.next == u64::MAX)); // checks isolated_epoch_rotation_rule with rotation_keeps_the_exact_live_epoch_and_counter in isolated_epoch_rotation_requires_live_owned_epoch
}

}
