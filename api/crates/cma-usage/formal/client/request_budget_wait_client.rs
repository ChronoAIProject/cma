use cma_usage::request_budget_wait::request_budget_wait;
use vstd::prelude::*;

verus! {

fn check_request_budget_wait() {
    let ready = request_budget_wait(0);
    let absent = request_budget_wait(-1);
    let first = request_budget_wait(1);
    let boundary = request_budget_wait(1000);
    let next = request_budget_wait(1001);
    assert(next == Some(2)); // checks request_budget_wait_rule as request_budget_wait with check_request_budget_wait in request_budget::retry_delay_rounds_up_without_refusing_ready_calls
    assert(ready is None);
    assert(absent is None);
    assert(first == Some(1));
    assert(boundary == Some(1));
}

}
