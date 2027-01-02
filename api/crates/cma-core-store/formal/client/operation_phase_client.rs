use cma_core_store::sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal, missing_claim};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_core_store::sandbox_transactions::operation_phase_rules::{
    marker_admission, marker_admission_rule, marker_awaits_deadline, marker_cause,
    marker_parks_update, marker_readback_scope, marker_receipt, marker_saves_usage, marker_write,
    parked_failure, parked_predecessor, parking_row, retry_admission, sandbox_recorded_cause,
    FirstRevision, MarkerAdmission, MarkerPlan, MarkerReadback, MarkerWrite, Parking, ParkingRow,
    RecordedCauseRefusal, RetryAdmission, RollbackMarker,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn a_refused_write_keeps_its_reason() {
        let applied = confirmed_transition(TransitionOutcome::Applied);
        let stale = confirmed_transition(TransitionOutcome::StaleFence);
        let superseded = confirmed_transition(TransitionOutcome::Superseded);
        assert(applied is Applied && stale is StaleFence && superseded is Superseded); // checks confirmed_transition_rule with operation_phase_client::a_refused_write_keeps_its_reason in sandbox_claim_rules::a_refused_write_keeps_its_reason
    }

    pub fn only_the_current_fence_writes() {
        let current = fence_refusal::<u64>(FenceCheck::Current);
        let stale = fence_refusal::<u64>(FenceCheck::StaleFence);
        let superseded = fence_refusal::<u64>(FenceCheck::Superseded);
        assert(current is None && stale == Some(Confirmed::<u64>::StaleFence) && superseded == Some(Confirmed::<u64>::Superseded)); // checks fence_refusal_rule with operation_phase_client::only_the_current_fence_writes in sandbox_claim_rules::only_the_current_fence_writes
    }

    pub fn a_missing_row_confirms_no_claim() {
        let current = missing_claim::<u64>(FenceCheck::Current);
        let stale = missing_claim::<u64>(FenceCheck::StaleFence);
        assert(current is Superseded && stale is StaleFence); // checks missing_claim_rule with operation_phase_client::a_missing_row_confirms_no_claim in sandbox_claim_rules::a_missing_row_confirms_no_claim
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
        assert(exact); // checks marker_admission_rule with operation_phase_client::a_marker_needs_an_applicable_cause in sandbox_phase_marker::a_marker_needs_an_applicable_cause
    }

    pub fn an_image_update_parks_the_row_of_its_marker(row: u64) {
        let recorded = parking_row(MajorOpKind::UpdateSandboxImage, Some(row));
        let new = parking_row(MajorOpKind::UpdateSandboxImage, None::<u64>);
        let other = parking_row(MajorOpKind::ReviveSandbox, Some(row));
        assert(recorded == ParkingRow::Recorded(row) && new is Ready && other is Unneeded); // checks parking_row_rule with operation_phase_client::an_image_update_parks_the_row_of_its_marker in sandbox_phase_marker::a_recorded_marker_is_written_only_to_park_its_request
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
        assert(exact); // checks marker_write_rule with operation_phase_client::a_recorded_marker_is_written_only_to_park in sandbox_phase_marker::a_recorded_marker_is_written_only_to_park_its_request
    }

    pub fn a_parked_sandbox_replaces_its_predecessor(parked: u64) {
        let next = parked_predecessor(Some((parked, 8)));
        let first = parked_predecessor(Some((parked, 0)));
        let none = parked_predecessor(None::<(u64, u64)>);
        let ghost exact = next is Ok && next->Ok_0 == Some((parked, 7u64)) && first is Err && none is Ok && none->Ok_0 is None;
        assert(exact); // checks parked_predecessor_rule with operation_phase_client::a_parked_sandbox_replaces_its_predecessor in sandbox_phase_marker::a_parked_sandbox_names_its_predecessor_and_failure
    }

    pub fn a_marker_carries_only_its_parked_failure(failure: u64) {
        let parked = parked_failure(Some(Some(failure)));
        let without = parked_failure(Some(None::<u64>));
        let unparked = parked_failure(None::<Option<u64>>);
        assert(parked == Some(failure) && without is None && unparked is None); // checks parked_failure_rule with operation_phase_client::a_marker_carries_only_its_parked_failure in sandbox_phase_marker::a_parked_sandbox_names_its_predecessor_and_failure
    }

    pub fn a_failure_is_read_back_with_its_cause(failure: u64) {
        let exactly = marker_readback_scope(RollbackMarker { cause: RollbackCause::Deadline, failure: Some(failure) });
        let phase = marker_readback_scope(RollbackMarker { cause: RollbackCause::Deadline, failure: None::<u64> });
        let ghost exact = exactly == (MarkerReadback::Exact { cause: RollbackCause::Deadline, failure }) && phase is Phase;
        assert(exact); // checks marker_readback_rule with operation_phase_client::a_failure_is_read_back_with_its_cause in sandbox_phase_marker::a_written_marker_returns_its_receipt
    }

    pub fn only_an_image_update_parks_its_request() {
        let update = marker_parks_update(MajorOpKind::UpdateSandboxImage);
        let revive = marker_parks_update(MajorOpKind::ReviveSandbox);
        assert(update && !revive); // checks marker_parks_update_rule with operation_phase_client::only_an_image_update_parks_its_request in sandbox_phase_marker::a_marker_needs_an_applicable_cause
    }

    pub fn only_a_deadline_waits_for_the_clock() {
        let deadline = marker_awaits_deadline(RollbackCause::Deadline);
        let refused = marker_awaits_deadline(RollbackCause::EffectRefused);
        let expired = marker_awaits_deadline(RollbackCause::CreateCredentialExpiry);
        assert(deadline && !refused && !expired); // checks marker_awaits_deadline_rule with operation_phase_client::only_a_deadline_waits_for_the_clock in sandbox_phase_marker::a_marker_needs_an_applicable_cause
    }

    pub fn a_refused_marker_saves_no_usage() {
        let applied = marker_saves_usage(&Confirmed::Applied(()), true);
        let unchanged = marker_saves_usage(&Confirmed::Applied(()), false);
        let refused = marker_saves_usage(&Confirmed::Superseded, true);
        assert(applied && !unchanged && !refused); // checks marker_saves_usage_rule with operation_phase_client::a_refused_marker_saves_no_usage in sandbox_phase_marker::a_written_marker_returns_its_receipt
    }

    pub fn a_refused_marker_returns_no_receipt() {
        let applied = marker_receipt(Confirmed::Applied(()), 7u64);
        let refused = marker_receipt(Confirmed::StaleFence, 7u64);
        assert(applied == Confirmed::Applied(7u64) && refused is StaleFence); // checks marker_receipt_rule with operation_phase_client::a_refused_marker_returns_no_receipt in sandbox_phase_marker::a_written_marker_returns_its_receipt
    }

    pub fn the_answer_keeps_the_recorded_cause(failure: Option<u64>) {
        let recorded = RollbackMarker { cause: RollbackCause::EffectRefused, failure };
        let replayed = marker_cause(Confirmed::Replayed(recorded));
        let refused = marker_cause(Confirmed::<RollbackMarker<u64>>::Superseded);
        assert(replayed == Confirmed::Replayed(RollbackCause::EffectRefused) && refused is Superseded); // checks marker_cause_rule with operation_phase_client::the_answer_keeps_the_recorded_cause in sandbox_phase_marker::a_written_marker_returns_its_receipt
    }

    pub fn a_retry_ends_at_the_deadline() {
        let due = retry_admission(10, 10, 1);
        let late = retry_admission(11, 10, u32::MAX);
        let exhausted = retry_admission(10, 10, u32::MAX);
        assert(due == RetryAdmission::Attempt(2) && late is PastDeadline && exhausted is Exhausted); // checks retry_admission_rule with operation_phase_client::a_retry_ends_at_the_deadline in sandbox_phase_marker::a_retry_ends_at_the_deadline
    }

    proof fn marker_admission_has_one_answer<A: FnOnce(RollbackCause) -> bool>(
        recorded: Option<RollbackCause>, named: Option<RollbackCause>, applies: A,
        one: MarkerAdmission, other: MarkerAdmission,
    )
        requires
            recorded is Some ==> cma_core_store::rules::answers_one_result_to(applies, recorded->0),
            recorded is None && named is Some ==> cma_core_store::rules::answers_one_result_to(applies, named->0),
            marker_admission_rule(recorded, named, applies, one),
            marker_admission_rule(recorded, named, applies, other),
        ensures
            one == other,
    {
    }

    pub fn read_cause_without_changing_its_payload(cause: u64, error: u64) {
        let missing = sandbox_recorded_cause::<u64, u64>(None);
        let malformed = sandbox_recorded_cause::<u64, u64>(Some(Err(error)));
        let decoded = sandbox_recorded_cause::<u64, u64>(Some(Ok(cause)));
        assert((missing matches Err(RecordedCauseRefusal::Missing)) && malformed == Err(RecordedCauseRefusal::Malformed(error)) && decoded == Ok(cause)); // checks sandbox_recorded_cause_rule with operation_phase_client::read_cause_without_changing_its_payload in sandbox_phase_marker::recorded_cause_keeps_the_exact_decode_result
    }
}
