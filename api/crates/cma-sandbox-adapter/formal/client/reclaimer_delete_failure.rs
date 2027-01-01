use cma_sandbox_adapter::provider_reclaimer_delete_failure::reclaimer_delete_failure;
use vstd::prelude::*;

verus! {

pub fn checks_delete_failure() {
    let reason = reclaimer_delete_failure(Some((409, "NotFound")), 0, 3);
    let code = reclaimer_delete_failure(Some((404, "Forbidden")), 0, 3);
    let penultimate = reclaimer_delete_failure(Some((409, "Conflict")), 1, 3);
    let final_attempt = reclaimer_delete_failure(Some((409, "Conflict")), 2, 3);
    let transport = reclaimer_delete_failure(None, 0, 3);
    let no_budget = reclaimer_delete_failure(Some((409, "Conflict")), 0, 0);
    assert(reason is ConfirmedAbsent && code is Refuse && penultimate is Refresh // checks reclaimer_delete_failure_rule with reclaimer_delete_failure::checks_delete_failure in provider_reclaimer::delete_retry_obeys_the_observed_reason_and_attempt_budget
        && final_attempt is Refuse && transport is Refuse && no_budget is Refuse);
}

}
