use cma_core_store::sandbox_transactions::operation_phase_rules::{
    confirmed_transition, fence_refusal, marker_admission, marker_awaits_deadline, marker_cause,
    marker_parks_update, marker_readback_scope, marker_receipt, marker_saves_usage, marker_write,
    missing_claim, parked_failure, parked_predecessor, parking_row, refreshed_fence,
    retry_admission, stored_cause, update_parking, MarkerAdmission, MarkerPlan, MarkerReadback, MarkerWrite, MissingCause,
    Parking, ParkingRow, RetryAdmission, RollbackMarker, UpdateParking,
};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn a_refused_write_keeps_its_reason() {
        let applied = confirmed_transition(TransitionOutcome::Applied);
        let stale = confirmed_transition(TransitionOutcome::StaleFence);
        let superseded = confirmed_transition(TransitionOutcome::Superseded);
        assert(applied is Applied && stale is StaleFence && superseded is Superseded); // checks confirmed_transition_rule with operation_phase_client::a_refused_write_keeps_its_reason in operation_phase::a_lost_fence_keeps_its_reason
    }

    pub fn only_the_current_fence_writes() {
        let current = fence_refusal::<u64>(FenceCheck::Current);
        let stale = fence_refusal::<u64>(FenceCheck::StaleFence);
        let superseded = fence_refusal::<u64>(FenceCheck::Superseded);
        assert(current is None && stale == Some(Confirmed::<u64>::StaleFence) && superseded == Some(Confirmed::<u64>::Superseded)); // checks fence_refusal_rule with operation_phase_client::only_the_current_fence_writes in operation_phase::a_lost_fence_keeps_its_reason
    }

    pub fn a_missing_row_confirms_no_claim() {
        let current = missing_claim::<u64>(FenceCheck::Current);
        let stale = missing_claim::<u64>(FenceCheck::StaleFence);
        assert(current is Superseded && stale is StaleFence); // checks missing_claim_rule with operation_phase_client::a_missing_row_confirms_no_claim in operation_phase::a_lost_fence_keeps_its_reason
    }

    pub fn a_marker_needs_an_applicable_cause() {
        let own = |cause: RollbackCause| -> (applies: bool) ensures applies == !(cause is CreateCredentialExpiry), { !matches!(cause, RollbackCause::CreateCredentialExpiry) };
        let due = marker_admission(None, Some(RollbackCause::Deadline), own);
        let refused = marker_admission(None, Some(RollbackCause::EffectRefused), own);
        let recorded = marker_admission(Some(RollbackCause::Deadline), Some(RollbackCause::EffectRefused), own);
        let foreign = marker_admission(Some(RollbackCause::CreateCredentialExpiry), Some(RollbackCause::Deadline), own);
        let unnamed = marker_admission(None, None, |cause: RollbackCause| -> (applies: bool) requires false, { true });
        let ghost exact = due == MarkerAdmission::Admitted(MarkerPlan { cause: RollbackCause::Deadline, phase: OpExecPhase::Executing, awaits_deadline: true })
            && refused == MarkerAdmission::Admitted(MarkerPlan { cause: RollbackCause::EffectRefused, phase: OpExecPhase::Executing, awaits_deadline: false })
            && recorded == MarkerAdmission::Admitted(MarkerPlan { cause: RollbackCause::Deadline, phase: OpExecPhase::FencingRollback, awaits_deadline: false })
            && foreign is Conflict && unnamed is Superseded;
        assert(exact); // checks marker_admission_rule with operation_phase_client::a_marker_needs_an_applicable_cause in operation_phase::a_marker_needs_an_applicable_cause
    }

    pub fn an_image_update_parks_the_row_of_its_marker(row: u64) {
        let recorded = parking_row(MajorOpKind::UpdateSandboxImage, Some(row));
        let new = parking_row(MajorOpKind::UpdateSandboxImage, None::<u64>);
        let other = parking_row(MajorOpKind::ReviveSandbox, Some(row));
        assert(recorded == ParkingRow::Recorded(row) && new is Ready && other is Unneeded); // checks parking_row_rule with operation_phase_client::an_image_update_parks_the_row_of_its_marker in operation_phase::a_recorded_marker_is_written_only_to_park_its_request
    }

    pub fn a_recorded_marker_is_written_only_to_park(parked: u64) {
        let replayed = marker_write(true, Parking::Read(None::<u64>));
        let unneeded = marker_write(true, Parking::<u64>::Unneeded);
        let parks = marker_write(true, Parking::Read(Some(parked)));
        let new = marker_write(false, Parking::<u64>::Unneeded);
        let unparked = marker_write(false, Parking::Read(None::<u64>));
        let gone = marker_write(false, Parking::<u64>::Missing);
        let ghost exact = replayed is Replay && unneeded is Replay && parks == MarkerWrite::Write(Some(parked))
            && new == MarkerWrite::Write(None::<u64>) && unparked == MarkerWrite::Write(None::<u64>) && gone is Superseded;
        assert(exact); // checks marker_write_rule with operation_phase_client::a_recorded_marker_is_written_only_to_park in operation_phase::a_recorded_marker_is_written_only_to_park_its_request
    }

    pub fn an_update_parks_its_own_target_once(target: u64, retained: u64, prior: u64) {
        let read = || -> (found: Result<u64, u8>) ensures found == Ok::<u64, u8>(retained), { Ok(retained) };
        let same = |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r };
        let new = update_parking(Some(target), read, same, Some(OpExecPhase::Executing), Some(None::<u64>));
        let kept = update_parking(Some(retained), read, same, Some(OpExecPhase::Executing), Some(Some(prior)));
        let legacy = update_parking(Some(retained), read, same, Some(OpExecPhase::FencingRollback), Some(None::<u64>));
        let parked = update_parking(Some(retained), read, same, Some(OpExecPhase::FencingRollback), Some(Some(prior)));
        let settled = update_parking(Some(retained), read, same, None, Some(Some(prior)));
        let unrequested = update_parking(Some(retained), read, same, Some(OpExecPhase::Executing), None::<Option<u64>>);
        let unread = update_parking(Some(target), || -> (found: Result<u64, u8>) ensures found == Err::<u64, u8>(9u8), { Err(9u8) }, |l: u64, r: u64| -> (same: bool) requires false, { true }, None, None::<Option<u64>>);
        let idle = update_parking(None::<u64>, || -> (found: Result<u64, u8>) requires false, { Err(9u8) }, |l: u64, r: u64| -> (same: bool) requires false, { true }, None, None::<Option<u64>>);
        let ghost exact = (target == retained ==> new == Ok::<UpdateParking<u64>, u8>(UpdateParking::Park(None::<u64>)))
            && (target != retained ==> new == Ok::<UpdateParking<u64>, u8>(UpdateParking::Disagrees))
            && kept == Ok::<UpdateParking<u64>, u8>(UpdateParking::Park(Some(prior)))
            && legacy == Ok::<UpdateParking<u64>, u8>(UpdateParking::Park(None::<u64>))
            && parked == Ok::<UpdateParking<u64>, u8>(UpdateParking::AlreadyParked)
            && settled == Ok::<UpdateParking<u64>, u8>(UpdateParking::Conflict)
            && unrequested == Ok::<UpdateParking<u64>, u8>(UpdateParking::Conflict)
            && unread == Err::<UpdateParking<u64>, u8>(9u8)
            && idle == Ok::<UpdateParking<u64>, u8>(UpdateParking::NotAdmitted);
        assert(exact); // checks update_parking_rule with operation_phase_client::an_update_parks_its_own_target_once in operation_phase::an_update_parks_its_own_target_once
    }

    pub fn a_parked_sandbox_replaces_its_predecessor(parked: u64) {
        let next = parked_predecessor(Some((parked, 8)));
        let first = parked_predecessor(Some((parked, 0)));
        let none = parked_predecessor(None::<(u64, u64)>);
        let ghost exact = next is Ok && next->Ok_0 == Some((parked, 7u64)) && first is Err && none is Ok && none->Ok_0 is None;
        assert(exact); // checks parked_predecessor_rule with operation_phase_client::a_parked_sandbox_replaces_its_predecessor in operation_phase::a_parked_sandbox_names_its_predecessor_and_failure
    }

    pub fn a_marker_carries_only_its_parked_failure(failure: u64) {
        let parked = parked_failure(Some(Some(failure)));
        let without = parked_failure(Some(None::<u64>));
        let unparked = parked_failure(None::<Option<u64>>);
        assert(parked == Some(failure) && without is None && unparked is None); // checks parked_failure_rule with operation_phase_client::a_marker_carries_only_its_parked_failure in operation_phase::a_parked_sandbox_names_its_predecessor_and_failure
    }

    pub fn a_failure_is_read_back_with_its_cause(failure: u64) {
        let exactly = marker_readback_scope(RollbackMarker { cause: RollbackCause::Deadline, failure: Some(failure) });
        let phase = marker_readback_scope(RollbackMarker { cause: RollbackCause::Deadline, failure: None::<u64> });
        let ghost exact = exactly == (MarkerReadback::Exact { cause: RollbackCause::Deadline, failure }) && phase is Phase;
        assert(exact); // checks marker_readback_rule with operation_phase_client::a_failure_is_read_back_with_its_cause in operation_phase::a_written_marker_returns_its_receipt
    }

    pub fn only_an_image_update_parks_its_request() {
        let update = marker_parks_update(MajorOpKind::UpdateSandboxImage);
        let revive = marker_parks_update(MajorOpKind::ReviveSandbox);
        assert(update && !revive); // checks marker_parks_update_rule with operation_phase_client::only_an_image_update_parks_its_request in operation_phase::a_marker_needs_an_applicable_cause
    }

    pub fn only_a_deadline_waits_for_the_clock() {
        let deadline = marker_awaits_deadline(RollbackCause::Deadline);
        let refused = marker_awaits_deadline(RollbackCause::EffectRefused);
        let expired = marker_awaits_deadline(RollbackCause::CreateCredentialExpiry);
        assert(deadline && !refused && !expired); // checks marker_awaits_deadline_rule with operation_phase_client::only_a_deadline_waits_for_the_clock in operation_phase::a_marker_needs_an_applicable_cause
    }

    pub fn a_refused_marker_saves_no_usage() {
        let applied = marker_saves_usage(&Confirmed::Applied(()), true);
        let unchanged = marker_saves_usage(&Confirmed::Applied(()), false);
        let refused = marker_saves_usage(&Confirmed::Superseded, true);
        assert(applied && !unchanged && !refused); // checks marker_saves_usage_rule with operation_phase_client::a_refused_marker_saves_no_usage in operation_phase::a_written_marker_returns_its_receipt
    }

    pub fn a_refused_marker_returns_no_receipt() {
        let applied = marker_receipt(Confirmed::Applied(()), 7u64);
        let refused = marker_receipt(Confirmed::StaleFence, 7u64);
        assert(applied == Confirmed::Applied(7u64) && refused is StaleFence); // checks marker_receipt_rule with operation_phase_client::a_refused_marker_returns_no_receipt in operation_phase::a_written_marker_returns_its_receipt
    }

    pub fn the_answer_keeps_the_recorded_cause(failure: Option<u64>) {
        let recorded = RollbackMarker { cause: RollbackCause::EffectRefused, failure };
        let replayed = marker_cause(Confirmed::Replayed(recorded));
        let refused = marker_cause(Confirmed::<RollbackMarker<u64>>::Superseded);
        assert(replayed == Confirmed::Replayed(RollbackCause::EffectRefused) && refused is Superseded); // checks marker_cause_rule with operation_phase_client::the_answer_keeps_the_recorded_cause in operation_phase::a_written_marker_returns_its_receipt
    }

    pub fn a_retry_ends_at_the_deadline() {
        let due = retry_admission(10, 10, 1);
        let late = retry_admission(11, 10, u32::MAX);
        let exhausted = retry_admission(10, 10, u32::MAX);
        assert(due == RetryAdmission::Attempt(2) && late is PastDeadline && exhausted is Exhausted); // checks retry_admission_rule with operation_phase_client::a_retry_ends_at_the_deadline in operation_phase::a_retry_ends_at_the_deadline
    }

    pub fn a_successor_fence_serves_no_old_attempt() {
        let same = refreshed_fence(4, 4);
        let later = refreshed_fence(5, 4);
        let earlier = refreshed_fence(3, 4);
        assert(same && !later && !earlier); // checks refreshed_fence_rule with operation_phase_client::a_successor_fence_serves_no_old_attempt in operation_phase::refreshed_custody_of_a_successor_is_not_reused
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::operation_phase_rules::*;

    /// The same inputs have one answer.
    proof fn marker_admission_has_one_answer<Call2: FnOnce(RollbackCause) -> bool>(
        recorded: Option<RollbackCause>, named: Option<RollbackCause>, applies: Call2, one: MarkerAdmission, other: MarkerAdmission,
    )
        requires
            marker_answers(recorded, named, applies),
            marker_admission_rule(recorded, named, applies, one),
            marker_admission_rule(recorded, named, applies, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn update_parking_has_one_answer<T, U, F, E, Call1: FnOnce() -> Result<U, E>, Call2: FnOnce(T, U) -> bool>(
        admitted: Option<T>, retained: Call1, same: Call2, phase: Option<OpExecPhase>, failure: Option<Option<F>>, one: Result<UpdateParking<F>, E>, other: Result<UpdateParking<F>, E>,
    )
        requires
            update_parking_answers(
                admitted, retained, same,
            ),
            update_parking_rule(admitted, retained, same, phase, failure, one),
            update_parking_rule(admitted, retained, same, phase, failure, other),
        ensures
            one == other,
    {
    }
}

verus! {
    pub fn a_rollback_without_a_cause_is_damaged(recorded: u64) {
        let known = stored_cause(Some(recorded));
        let missing = stored_cause(None::<u64>);
        let ghost exact = known == Ok::<u64, MissingCause>(recorded) && missing is Err;
        assert(exact); // checks stored_cause_rule with operation_phase_client::a_rollback_without_a_cause_is_damaged in operation_phase::a_recorded_cause_is_decoded_or_corrupt
    }
}
