use cma_operation_runner::agent_ownership::renewal_diagnostics::{renewal_log_plan, RenewalLogEvent};
use cma_operation_runner::agent_ownership::heartbeat_diagnostics::{
    heartbeat_cancelled, heartbeat_outcome,
};
use cma_operation_runner::agent_ownership::HeartbeatError;
use cma_operation_runner::agent_ownership::coordinator_lifecycle::{
    acquisition_finish, acquisition_finish_mode, late_grant_read_needed, lifecycle_drain_admission,
    lifecycle_stop_admission, retain_custody_error, AcquisitionFinish, AcquisitionFinishMode,
    Lifecycle,
};

verus! {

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
