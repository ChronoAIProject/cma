use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    sandbox_lifecycle_validation::*,
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_numbered_lifecycle(status: SandboxStatus, held: Option<&LeaseObservation<'_>>) {
    let route = numbered_lifecycle(status, held);
    assert(status is Paused ==> route matches Ok(NumberedLifecycle::Outside(_))); // checks numbered_lifecycle_result with check_numbered_lifecycle in sandbox_lifecycle_validation::lifecycle_numbered_custody_keeps_its_route_and_window
    assert(status is Rotating && held is None ==> route is Err);
    assert((status is Reviving && (held matches Some(lease) && lease.kind is ReviveSandbox))
        ==> (route matches Ok(NumberedLifecycle::Required(lease)) && held == Some(lease)));
}

pub fn check_numbered_lifecycle_lease(lease: &LeaseObservation<'_>) {
    let valid = numbered_lifecycle_lease(lease);
    assert(lease.origin > lease.fence ==> !valid); // checks numbered_lifecycle_lease_result with check_numbered_lifecycle_lease in sandbox_lifecycle_validation::lifecycle_numbered_custody_keeps_its_route_and_window
    assert(lease.deadline_ms <= 0 ==> !valid);
}

pub fn check_numbered_lifecycle_home(status: SandboxStatus, home: Option<(bool, Option<u8>)>, recovery: Option<&u8>) {
    let valid = numbered_lifecycle_home(status, home, recovery);
    assert((status is Pausing && recovery is None) ==> !valid); // checks numbered_lifecycle_home_result with check_numbered_lifecycle_home in sandbox_lifecycle_validation::lifecycle_numbered_custody_keeps_its_route_and_window
    assert((status is Rotating && home == Some((false, Some(1u8)))) ==> valid);
}

pub fn check_lifecycle_recovery_attempt(attempted: bool, numbered: Option<&LeaseObservation<'_>>) {
    let valid = lifecycle_recovery_attempt(attempted, numbered);
    assert(!attempted ==> valid); // checks lifecycle_recovery_attempt_result with check_lifecycle_recovery_attempt in sandbox_lifecycle_validation::lifecycle_home_keeps_recovery_and_release_distinct
    assert(attempted && numbered is None ==> !valid);
}

pub fn check_lifecycle_update_failure(status: SandboxStatus, failed_at: Option<&str>) {
    let valid = lifecycle_update_failure(status, failed_at);
    assert(status is Rotating && failed_at is Some ==> !valid); // checks lifecycle_update_failure_result with check_lifecycle_update_failure in sandbox_lifecycle_validation::lifecycle_home_keeps_recovery_and_release_distinct
    assert(status is Failed ==> valid);
}

pub fn check_lifecycle_home_recovery(
    status: SandboxStatus, numbered: Option<&LeaseObservation<'_>>, pause: Option<&u8>,
    interruption: Option<&u8>, unpublished: Option<&u8>, attempted: bool,
) {
    let valid = lifecycle_home_recovery(status, numbered, pause, interruption, unpublished, attempted);
    assert(numbered is None && pause is Some ==> !valid); // checks lifecycle_home_recovery_result with check_lifecycle_home_recovery in sandbox_lifecycle_validation::lifecycle_home_keeps_recovery_and_release_distinct
    assert(numbered is None && pause is None && status is Paused ==> valid);
}

pub fn check_lifecycle_retained_home(
    status: SandboxStatus, runtime: Option<&u8>, attachment: Option<u8>,
    released: bool, receipt: Option<&u8>, pool: Option<&u8>,
) {
    let valid = lifecycle_retained_home(status, runtime, attachment, released, receipt, pool);
    assert(status is Retired && !released ==> !valid); // checks lifecycle_retained_home_result with check_lifecycle_retained_home in sandbox_lifecycle_validation::lifecycle_home_keeps_recovery_and_release_distinct
    assert(runtime is Some && attachment is None ==> !valid);
    assert(status is Failed && runtime is None && receipt is None && pool is None ==> valid);
}

pub fn check_lifecycle_capture_stamp(authority: u64, completed: Option<&str>) {
    let valid = lifecycle_capture_stamp(authority, completed);
    assert(authority == 0 ==> !valid); // checks lifecycle_capture_stamp_result with check_lifecycle_capture_stamp in sandbox_lifecycle_validation::lifecycle_tail_keeps_capture_stamp_and_pause_requirements
    assert(authority > 0 && completed is None ==> valid);
}

pub fn check_lifecycle_pause(status: SandboxStatus, notice: Option<&str>, checkpoint: Option<&u8>, recovery: Option<&u8>) {
    let valid = lifecycle_pause(status, notice, checkpoint, recovery);
    assert(status is Paused && checkpoint is None && recovery is None ==> !valid); // checks lifecycle_pause_result with check_lifecycle_pause in sandbox_lifecycle_validation::lifecycle_tail_keeps_capture_stamp_and_pause_requirements
    assert(status is Active && notice is None ==> valid);
}

}
