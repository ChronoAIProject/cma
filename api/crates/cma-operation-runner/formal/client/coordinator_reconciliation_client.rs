use cma_operation_runner::agent_ownership::coordinator_reconciliation::reconciliation_skips_allow_observation;

verus! {

pub fn check_reconciliation_skips() {
    let skipped = reconciliation_skips_allow_observation(1);
    assert(!skipped); // checks reconciliation_skips_result with check_reconciliation_skips in coordinator_reconciliation::reconciliation_requires_a_current_membership_tick
    let current = reconciliation_skips_allow_observation(0);
    assert(current);
}

}
