use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::pause_marker::{install_pause_marker, pause_cancellation_cause, pause_cancellation_for_leases, pause_marker, pause_stored_marker, PauseMarker};

verus! {

pub fn check_pause_marker(until: i64, deadline: i64, now: i64, cause: Option<RollbackCause>) {
    let actual = pause_marker(OpExecPhase::Executing, until, deadline, now, None, cause);
    if let PauseMarker::Install(installed) = actual {
        assert(now < until);
        assert(cause == Some(installed));
        assert(installed is EffectRefused || now >= deadline);
    }
    let early = pause_marker(OpExecPhase::Executing, 21, 15, 14, None, Some(RollbackCause::Deadline));
    assert(early is Superseded); // checks pause_marker_result with check_pause_marker in pause_marker_respects_expiry_deadline_and_first_cause
    let deadline = pause_marker(OpExecPhase::Executing, 21, 15, 15, None, Some(RollbackCause::Deadline));
    assert(deadline == PauseMarker::Install(RollbackCause::Deadline));
    let replay = pause_marker(OpExecPhase::FencingRollback, 21, 15, 15, Some(RollbackCause::EffectRefused), Some(RollbackCause::Deadline));
    assert(replay == PauseMarker::Replay(RollbackCause::EffectRefused));
}

pub fn check_pause_stored_marker_observation(
    lease: &ActiveOpLease, now_ms: i64, stored: Option<RollbackCause>, requested: Option<RollbackCause>,
) {
    let actual = pause_stored_marker(lease, now_ms, stored, requested);
    assert(now_ms >= lease_facts(lease).5 ==> actual is Superseded);
    assert(actual is Replay ==> lease_facts(lease).7 is FencingRollback);
}

pub fn check_pause_stored_marker_known_lease(executing: &ActiveOpLease, marked: &ActiveOpLease)
    requires
        lease_facts(executing) == ("pause"@, MajorOpKind::PauseSandbox, 2u64, Some(1u64), "owner"@, 36_000i64, 31_000i64, OpExecPhase::Executing),
        lease_facts(marked) == ("pause"@, MajorOpKind::PauseSandbox, 2u64, Some(1u64), "owner"@, 36_000i64, 31_000i64, OpExecPhase::FencingRollback),
{
    let deadline = pause_stored_marker(executing, 31_000, None, Some(RollbackCause::Deadline));
    assert(deadline == PauseMarker::Install(RollbackCause::Deadline)); // checks pause_stored_marker_result with check_pause_stored_marker_known_lease in pause_stored_marker_uses_lease_expiry_and_original_deadline
    let early = pause_stored_marker(executing, 30_999, None, Some(RollbackCause::Deadline));
    assert(early is Superseded);
    let live = pause_stored_marker(marked, 35_999, Some(RollbackCause::Deadline), None);
    assert(live == PauseMarker::Replay(RollbackCause::Deadline));
    let expired = pause_stored_marker(marked, 36_000, Some(RollbackCause::Deadline), None);
    assert(expired is Superseded);
}

pub fn check_pause_cancellation_cause(observed: (&str, u64), event: (&str, u64), stored: Option<RollbackCause>) {
    let any = pause_cancellation_cause(observed, event, stored);
    assert(any is Some <==> observed.0@ == event.0@ && observed.1 == event.1);
    assert(any is Some && stored is Some ==> any == stored);
    let existing = pause_cancellation_cause(("pause", 9), ("pause", 9), Some(RollbackCause::Deadline));
    assert(existing == Some(RollbackCause::Deadline)); // checks pause_cancellation_cause_result with check_pause_cancellation_cause in pause_cancellation_matches_event_and_keeps_the_first_cause
    let missing = pause_cancellation_cause(("pause", 9), ("pause", 9), None);
    assert(missing == Some(RollbackCause::EffectRefused));
    let other = pause_cancellation_cause(("pause", 9), ("pause", 8), None);
    assert(other is None);
}

pub fn check_pause_cancellation_lease(
    before: &ActiveOpLease, after: &ActiveOpLease, event: (&str, u64), stored: Option<RollbackCause>,
) {
    let result = pause_cancellation_for_leases(before, after, event, stored);
    if let Some(_) = result {
        assert(lease_facts(before).7 is Executing);
        assert(lease_facts(after).7 is FencingRollback);
        assert(lease_facts(after).2 == event.1);
    }
}

pub fn check_pause_cancellation_lease_known_row(before: &ActiveOpLease, after: &ActiveOpLease)
    requires
        lease_facts(before) == ("pause"@, MajorOpKind::PauseSandbox, 1u64, None, "owner"@, 6_000i64, 31_000i64, OpExecPhase::Executing),
        lease_facts(after) == ("pause"@, MajorOpKind::PauseSandbox, 1u64, None, "owner"@, 6_000i64, 31_000i64, OpExecPhase::FencingRollback),
{
    let exact = pause_cancellation_for_leases(before, after, ("pause", 1), Some(RollbackCause::Deadline));
    assert(exact == Some(RollbackCause::Deadline)); // checks pause_cancellation_lease_result with check_pause_cancellation_lease_known_row in pause_cancellation_requires_exact_rollback_custody_and_event
    let wrong_phase = pause_cancellation_for_leases(before, before, ("pause", 1), None);
    assert(wrong_phase is None);
    let wrong_fence = pause_cancellation_for_leases(before, after, ("pause", 2), None);
    assert(wrong_fence is None);
}

pub fn check_pause_marker_write() {
    let mut phase = OpExecPhase::Executing;
    let mut cause = None;
    install_pause_marker(&mut phase, &mut cause, RollbackCause::Deadline);
    assert(cause == Some(RollbackCause::Deadline)); // checks pause_marker_write_result with check_pause_marker_write in pause_marker_write_sets_phase_and_the_selected_cause
    assert(phase is FencingRollback);
}

} // verus!
