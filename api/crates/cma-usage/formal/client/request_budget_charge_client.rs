use cma_usage::request_budget_charge::*;
use vstd::prelude::*;

verus! {

fn check_request_budget_charge() {
    let multi = request_budget_charge(7, 20, 3);
    assert(multi matches Some(charge) && charge.retention_ms == 231440); // checks request_budget_charge_rule as request_budget_charge with check_request_budget_charge in request_budget::valid_charge_keeps_exact_debt_and_retention
    assert(multi matches Some(charge) && charge.interval_ms == 8572 && charge.tolerance_ms == 145724 && charge.increment_ms == 25716);
    let single = request_budget_charge(60, 1, 1);
    assert(single matches Some(charge) && charge.retention_ms == 120000 && charge.tolerance_ms == 0);
    let no_rate = request_budget_charge(0, 1, 1);
    let over_burst = request_budget_charge(60, 1, 2);
    let no_tokens = request_budget_charge(60, 1, 0);
    assert(no_rate is None);
    assert(over_burst is None);
    assert(no_tokens is None);
}


fn check_request_budget_mode() {
    let prepaid = request_budget_mode(&RequestBudgetMode::Prepaid, 0);
    let minute = request_budget_mode(&RequestBudgetMode::Minute, 7);
    let lifecycle = request_budget_mode(&RequestBudgetMode::Lifecycle { burst: 3 }, 0);
    assert(prepaid == (1u32, 1u32, false, true)); // checks request_budget_mode_rule as request_budget_mode with check_request_budget_mode in request_budget::explicit_modes_preserve_rate_burst_and_receipt
    assert(minute == (7u32, 7u32, false, false));
    assert(lifecycle == (0u32, 3u32, true, false));
}

}
