use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
    Lifecycle, lifecycle_drain_admission, lifecycle_stop_admission,
};

verus! {

pub fn check_lifecycle_stop() {
    let failed = lifecycle_stop_admission(Lifecycle::Failed);
    assert(failed is None); // checks lifecycle_stop_result with check_lifecycle_stop in lifecycle_transition::drain_and_failure_preserve_watch_and_revocation_order
    let serving = lifecycle_stop_admission(Lifecycle::Serving);
    assert(serving == Some(Lifecycle::Draining));
}

pub fn check_lifecycle_drain_admission() {
    let failed = lifecycle_drain_admission(&Err(OwnershipError::Stale));
    assert(failed is FailBeforeDrain); // checks lifecycle_drain_admission_result with check_lifecycle_drain_admission in lifecycle_transition::drain_and_failure_preserve_watch_and_revocation_order
    let admitted = lifecycle_drain_admission(&Ok(()));
    assert(admitted is Proceed);
}

}
