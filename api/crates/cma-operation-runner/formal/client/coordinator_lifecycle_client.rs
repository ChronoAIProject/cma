use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
    late_grant_read_needed, lifecycle_drain_admission, lifecycle_stop_admission,
    retain_custody_error, Lifecycle,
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

pub fn check_late_grant_read() {
    let draining = late_grant_read_needed(false, &None::<u8>);
    assert(!draining); // checks late_grant_read_result with check_late_grant_read in lifecycle_transition::custody_keeps_late_grants_and_error_priority
    let idle = late_grant_read_needed(true, &None::<u8>);
    assert(idle);
    let owned = late_grant_read_needed(true, &Some(7u8));
    assert(!owned);
}

pub fn check_custody_error_priority() {
    let later = retain_custody_error(Some(OwnershipError::Unavailable(String::new())), OwnershipError::Stale);
    assert(later is Stale); // checks custody_error_result with check_custody_error_priority in lifecycle_transition::custody_keeps_late_grants_and_error_priority
    let first = retain_custody_error(Some(OwnershipError::Stale), OwnershipError::IncompatibleProtocol);
    assert(first is Stale);
    let only = retain_custody_error(None, OwnershipError::IncompatibleProtocol);
    assert(only is IncompatibleProtocol);
}

}
