use cma_operation_runner::agent_ownership::renewal_diagnostics::{renewal_log_plan, RenewalLogEvent};
use cma_operation_runner::agent_ownership::heartbeat_diagnostics::{
    heartbeat_cancelled, heartbeat_diagnostic_millis, heartbeat_outcome,
};
use cma_operation_runner::agent_ownership::{HeartbeatError, MaintenancePolicy};
use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
    acquisition_finish, acquisition_finish_mode, drain_membership, drain_registration,
    drain_uses_maintenance_lock, late_grant_read_needed, lifecycle_drain_admission,
    lifecycle_stop_admission, retain_custody_error, stop_admission_revocation, AcquisitionFinish, AcquisitionFinishMode,
    DrainMembership, Lifecycle,
};

verus! {

pub fn check_stop_admission_revocation(contains_failures: bool) {
    let containment = stop_admission_revocation(true);
    let legacy = stop_admission_revocation(false);
    assert((containment matches Some(reason) && reason@ == "manager_drain"@) && legacy is None); // checks stop_admission_revocation_result with check_stop_admission_revocation in lifecycle_transition::drain_and_failure_preserve_watch_and_revocation_order
    let result = stop_admission_revocation(contains_failures);
    assert(result is None <==> !contains_failures);
}

pub fn check_heartbeat_diagnostic_millis(millis: u128) {
    let last = heartbeat_diagnostic_millis(u64::MAX as u128);
    let cutoff = 1u128 << 64;
    let wrapped = heartbeat_diagnostic_millis(cutoff);
    assert((u64::MAX as u128) % (1u128 << 64) == u64::MAX as u128) by (bit_vector);
    assert(cutoff % (1u128 << 64) == 0) by (bit_vector)
        requires cutoff == 1u128 << 64;
    assert(last == u64::MAX && wrapped == 0); // checks heartbeat_diagnostic_millis_result with check_heartbeat_diagnostic_millis in lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    let result = heartbeat_diagnostic_millis(millis);
    assert(millis <= u64::MAX as u128 ==> millis % (1u128 << 64) == millis) by (bit_vector);
    assert(millis <= u64::MAX as u128 ==> result as u128 == millis);
}

pub fn check_acquisition_finish_mode(skip_busy_agents: bool) {
    let mode = acquisition_finish_mode(skip_busy_agents);
    let polling = acquisition_finish_mode(true);
    let draining = acquisition_finish_mode(false);
    assert((mode is Drain <==> !skip_busy_agents) && polling is Poll && draining is Drain); // checks acquisition_finish_mode_result with check_acquisition_finish_mode in lifecycle_transition::custody_keeps_late_grants_and_error_priority
}

pub fn check_acquisition_finish<E>(mode: AcquisitionFinishMode, remaining: bool, error: Option<E>) {
    let ghost original = error;
    let finished = acquisition_finish(mode, remaining, error);
    let retained = acquisition_finish(AcquisitionFinishMode::Drain, true, Some(9u8));
    let unresolved = acquisition_finish::<u8>(AcquisitionFinishMode::Drain, true, None);
    let polling = acquisition_finish::<u8>(AcquisitionFinishMode::Poll, true, None);
    let empty = acquisition_finish::<u8>(AcquisitionFinishMode::Drain, false, None);
    let ghost kept = &finished matches AcquisitionFinish::Failed(reason) ==> original == Some(*reason);
    let ghost no_error = finished is Complete <==> original is None && (mode is Poll || !remaining);
    let ghost waits = finished is Unresolved <==> original is None && mode is Drain && remaining;
    assert(kept && no_error && waits && (retained matches AcquisitionFinish::Failed(9)) && unresolved is Unresolved && polling is Complete && empty is Complete); // checks acquisition_finish_result with check_acquisition_finish in lifecycle_transition::custody_keeps_late_grants_and_error_priority
}

pub fn check_drain_registration<R>(registered: bool, observed: Option<&Option<R>>) {
    let selected = drain_registration(registered, observed);
    let pending = Some(9u8);
    let empty = None::<u8>;
    let wait = drain_registration::<u8>(false, None);
    let skip = drain_registration(false, Some(&pending));
    let consumed = drain_registration(false, Some(&empty));
    let ready = drain_registration::<u8>(true, None);
    let ghost retained = observed matches Some(slot) && *slot is Some;
    let ghost synchronizes = selected is WaitForActivation <==> !registered && observed is None;
    let ghost skips = selected is CompleteUnregistered <==> !registered && retained;
    assert(synchronizes && skips && wait is WaitForActivation && skip is CompleteUnregistered && consumed is Continue && ready is Continue); // checks drain_registration_result with check_drain_registration in lifecycle_transition::durable_drain_keeps_registration_and_heartbeat_order
}

pub fn check_drain_maintenance(policy: MaintenancePolicy) {
    let locked = drain_uses_maintenance_lock(policy);
    let legacy = drain_uses_maintenance_lock(MaintenancePolicy::Legacy);
    let contained = drain_uses_maintenance_lock(MaintenancePolicy::ContainFailures);
    assert((locked <==> policy is Legacy) && legacy && !contained); // checks drain_maintenance_result with check_drain_maintenance in lifecycle_transition::durable_drain_keeps_registration_and_heartbeat_order
}

pub fn check_drain_membership<M>(outcome: Result<M, OwnershipError>) {
    let ghost original = outcome;
    let selected = drain_membership(outcome);
    let confirmed = drain_membership(Ok(7u8));
    let unconfirmed = drain_membership::<u8>(Err(OwnershipError::Unavailable(String::new())));
    let stale = drain_membership::<u8>(Err(OwnershipError::Stale));
    let ghost kept = &selected matches DrainMembership::Confirm(membership) ==> original == Ok(*membership);
    let ghost refused = &selected matches DrainMembership::Refuse(error) ==> original == Err(*error);
    let ghost reads = selected is ReadMembership <==> original matches Err(OwnershipError::Unavailable(_));
    assert(kept && refused && reads && (confirmed matches DrainMembership::Confirm(7)) && unconfirmed is ReadMembership && (stale matches DrainMembership::Refuse(OwnershipError::Stale))); // checks drain_membership_result with check_drain_membership in lifecycle_transition::durable_drain_keeps_registration_and_heartbeat_order
}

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

pub fn check_heartbeat_outcome() {
    let server = heartbeat_outcome(Some(&HeartbeatError::Deadline), Some(50));
    assert(server is Some && server->Some_0@ == "server_deadline"@); // checks heartbeat_outcome_result with check_heartbeat_outcome in lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    let local = heartbeat_outcome(Some(&HeartbeatError::Deadline), None);
    assert(local is Some && local->Some_0@ == "deadline"@);
    let complete = heartbeat_outcome(None, Some(50));
    assert(complete is None);
}

pub fn check_heartbeat_cancelled() {
    let complete = heartbeat_cancelled(true);
    assert(complete is None); // checks heartbeat_cancelled_result with check_heartbeat_cancelled in lifecycle_transition::heartbeat_diagnostics_preserve_original_outcomes
    let cancelled = heartbeat_cancelled(false);
    assert(cancelled is Some && cancelled->Some_0@ == "caller_cancelled"@);
}

pub fn check_renewal_log_plan(reason: &str) {
    let completed = renewal_log_plan(RenewalLogEvent::Completed(None));
    assert(completed.warning is None); // checks renewal_log_plan_result with check_renewal_log_plan in lifecycle_transition::renewal_diagnostics_keep_completion_and_drop_distinct
    assert(completed.timing is Some && completed.timing->Some_0@ == "completed"@);
    let failed = renewal_log_plan(RenewalLogEvent::Completed(Some(reason)));
    assert(failed.timing == Some(reason) && failed.warning == Some(reason));
    let dropped = renewal_log_plan(RenewalLogEvent::Dropped { finished: false });
    assert(dropped.timing is Some && dropped.timing->Some_0@ == "caller_cancelled"@);
    assert(dropped.warning == dropped.timing);
    let reported = renewal_log_plan(RenewalLogEvent::Dropped { finished: true });
    assert(reported.timing is None && reported.warning is None);
}

}
