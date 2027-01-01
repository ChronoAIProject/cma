use cma_usage::request_budget_outcome::*;
use vstd::prelude::*;

verus! {

fn check_request_budget_write() {
    let confirmed = request_budget_write::<u64, u64, u64>(Err((4, false, true)), Some(17), true);
    assert(confirmed == RequestBudgetWrite::Confirm { error: 4, receipt: 17 }); // checks request_budget_write_rule as request_budget_write with check_request_budget_write in request_budget::only_a_prepaid_write_concern_error_reads_back_the_receipt
    let no_session = request_budget_write::<u64, u64, u64>(Err((4, false, true)), Some(17), false);
    let no_receipt = request_budget_write::<u64, u64, u64>(Err((4, false, true)), None, true);
    let duplicate = request_budget_write::<u64, u64, u64>(Err((4, true, true)), Some(17), true);
    let failed = request_budget_write::<u64, u64, u64>(Err((4, false, false)), Some(17), true);
    assert(no_session == RequestBudgetWrite::Refuse(4));
    assert(no_receipt == RequestBudgetWrite::Refuse(4));
    assert(duplicate is Retry);
    assert(failed == RequestBudgetWrite::Refuse(4));
}

fn check_request_budget_confirmed() {
    let found = request_budget_confirmed::<u64, u64>(Ok(Some(17)));
    let absent = request_budget_confirmed::<u64, u64>(Ok(None));
    let failed = request_budget_confirmed::<u64, u64>(Err(19));
    assert(!absent); // checks request_budget_confirmed_rule as request_budget_confirmed with check_request_budget_confirmed in request_budget::a_missing_or_failed_read_cannot_confirm_a_prepaid_charge
    assert(found);
    assert(!failed);
}

}
