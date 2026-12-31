use cma_core_store::sandbox_transactions::operation_phase_rules::{
    confirmed_transition, fence_refusal, marker_admission, marker_awaits_deadline, marker_cause,
    marker_parks_update, marker_receipt, marker_saves_usage, missing_claim, refreshed_fence,
    retry_admission, MarkerAdmission, RetryAdmission, RollbackMarker,
};
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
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
        let current = missing_claim(FenceCheck::Current);
        let stale = missing_claim(FenceCheck::StaleFence);
        assert(current is Superseded && stale is StaleFence); // checks missing_claim_rule with operation_phase_client::a_missing_row_confirms_no_claim in operation_phase::a_lost_fence_keeps_its_reason
    }

    pub fn a_marker_needs_an_applicable_cause() {
        let deadline = marker_admission(Some(RollbackCause::Deadline), true);
        let foreign = marker_admission(Some(RollbackCause::CreateCredentialExpiry), false);
        let unnamed = marker_admission(None, false);
        assert(deadline == MarkerAdmission::Admitted(RollbackCause::Deadline) && foreign is Conflict && unnamed is Superseded); // checks marker_admission_rule with operation_phase_client::a_marker_needs_an_applicable_cause in operation_phase::a_marker_needs_an_applicable_cause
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
}
