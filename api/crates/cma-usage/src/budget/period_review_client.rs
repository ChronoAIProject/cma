use super::*;

verus! {

pub fn check_closure_copy() {
    let closures = [Closure {
        reason: ClosureReason::SpendStop, since: 7, settings_revision: 3, committed_at_entry: 42,
    }];
    let copied = copy_closures(&closures);
    assert(copied@.len() == 1 && copied@[0].reason == ClosureReason::SpendStop && copied@[0].committed_at_entry == 42); // checks budget::period::copy_closure_order_rule as period_copy_closures with check_closure_copy in platform_evaluation_preserves_closure_order_and_revision_fences
    let empty = copy_closures(&[]);
    assert(empty@.len() == 0);
}

pub fn check_period_copy() {
    let ledger = PlatformPeriodLedger {
        period_start: 5, period_end: 25, settings_revision: 2, spent: 7, reserved: 9,
        adjustments: 1, cloud: None, closures: Vec::new(), evaluated_at: 16, revision: 3,
    };
    let copied = copy_period(&ledger);
    assert(copied.spent == 7 && copied.reserved == 9 && copied.revision == 3 && copied.period_end == 25); // checks budget::period::copy_period_rule as period_copy_ledger with check_period_copy in platform_evaluation_preserves_closure_order_and_revision_fences
}

}
