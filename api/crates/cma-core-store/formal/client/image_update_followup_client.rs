use cma_core_store::sandbox_transactions::image_update_followup_rules::{
    followup_aborts, followup_may_attempt, followup_member_named, followup_next,
    followup_owner_epoch, followup_refusal, followup_target, staged_result, FollowupNext,
    FollowupRefusal, FollowupResult, StageFailure, StoredOwnerEpoch,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_core_store::sandbox_transactions::image_update_followup_rules::staged_result_rule;
use vstd::prelude::*;

verus! {
    pub fn an_owner_is_named() {
        proof {
            reveal_strlit("");
            reveal_strlit("member");
        }
        let named = followup_member_named("member");
        let unnamed = followup_member_named("");
        assert(named && !unnamed); // checks followup_member_named_rule with image_update_followup_client::an_owner_is_named in image_update_followup::a_continuation_needs_an_owner_and_a_target
    }

    pub fn only_an_active_sandbox_continues(target: &str) {
        let active = followup_target(SandboxStatus::Active, Some(target));
        let empty = followup_target(SandboxStatus::Active, None);
        let paused = followup_target(SandboxStatus::Paused, Some(target));
        assert(active == Some(target) && empty is None && paused is None); // checks followup_target_rule with image_update_followup_client::only_an_active_sandbox_continues in image_update_followup::a_continuation_needs_an_owner_and_a_target
    }

    pub fn an_epoch_is_positive() {
        let missing = followup_owner_epoch(StoredOwnerEpoch::Missing);
        let first = followup_owner_epoch(StoredOwnerEpoch::Signed(1));
        let later = followup_owner_epoch(StoredOwnerEpoch::Signed(7));
        let zero = followup_owner_epoch(StoredOwnerEpoch::Signed(0));
        let negative = followup_owner_epoch(StoredOwnerEpoch::Signed(-1));
        let other = followup_owner_epoch(StoredOwnerEpoch::Other);
        assert(missing == Some(1u64) && first == Some(1u64) && later == Some(7u64) && zero is None && negative is None && other is None); // checks followup_owner_epoch_rule with image_update_followup_client::an_epoch_is_positive in image_update_followup::a_stored_epoch_keeps_its_type_and_sign
    }

    pub fn a_fourth_attempt_never_starts() {
        let first = followup_may_attempt(0);
        let last = followup_may_attempt(2);
        let more = followup_may_attempt(3);
        assert(first && last && !more); // checks followup_attempt_rule with image_update_followup_client::a_fourth_attempt_never_starts in image_update_followup::a_transient_failure_starts_three_attempts
    }

    pub fn every_result_has_one_continuation() {
        let staged = followup_next(FollowupResult::Staged);
        let committed = followup_next(FollowupResult::Committed);
        let unknown = followup_next(FollowupResult::CommitUnknown);
        let busy = followup_next(FollowupResult::StageRefused(FollowupRefusal::LifecycleBusy));
        let corrupt = followup_next(FollowupResult::StageRefused(FollowupRefusal::Other));
        let again = followup_next(FollowupResult::StageFailed { transient: true });
        let failed = followup_next(FollowupResult::StageFailed { transient: false });
        let unresolved = followup_next(FollowupResult::CommitUnresolved);
        assert(staged is Commit && committed is Complete && unknown is Confirm && busy is Defer && corrupt is Refuse && again is Retry && failed is Refuse && unresolved is Refuse); // checks followup_next_rule with image_update_followup_client::every_result_has_one_continuation in image_update_followup::a_staged_result_keeps_its_original_error
    }

    pub fn only_a_started_transaction_is_aborted() {
        let empty = followup_aborts(FollowupResult::NotPending);
        let refused = followup_aborts(FollowupResult::StageRefused(FollowupRefusal::Conflict));
        let failed = followup_aborts(FollowupResult::StageFailed { transient: true });
        let not_started = followup_aborts(FollowupResult::StartFailed { transient: true });
        let staged = followup_aborts(FollowupResult::Staged);
        let unresolved = followup_aborts(FollowupResult::CommitUnresolved);
        assert(empty && refused && failed && !not_started && !staged && !unresolved); // checks followup_aborts_rule with image_update_followup_client::only_a_started_transaction_is_aborted in image_update_followup::a_staged_result_keeps_its_original_error
    }

    pub fn a_refusal_keeps_its_own_name() {
        let conflict = followup_refusal(true, false, false);
        let busy = followup_refusal(false, true, false);
        let budget = followup_refusal(false, false, true);
        let other = followup_refusal(false, false, false);
        assert(conflict is Conflict && busy is LifecycleBusy && budget is Budget && other is Other); // checks followup_refusal_rule with image_update_followup_client::a_refusal_keeps_its_own_name in image_update_followup::a_staged_result_keeps_its_original_error
    }

    pub fn a_started_admission_keeps_its_failure(value: u64, error: u64) {
        let never = |error: u64| -> (again: bool) requires false, { true };
        let again = |error: u64| -> (again: bool) ensures again == (error == 7), { error == 7 };
        let unstarted = staged_result(Err::<Result<Option<u64>, StageFailure<u64>>, u64>(error), again);
        let failed = staged_result(Ok::<Result<Option<u64>, StageFailure<u64>>, u64>(Err(StageFailure::Driver(error))), again);
        let refused = staged_result(Ok::<Result<Option<u64>, StageFailure<u64>>, u64>(Err(StageFailure::Refused(FollowupRefusal::Budget))), never);
        let empty = staged_result(Ok::<Result<Option<u64>, StageFailure<u64>>, u64>(Ok(None)), never);
        let staged = staged_result(Ok::<Result<Option<u64>, StageFailure<u64>>, u64>(Ok(Some(value))), never);
        let ghost exact = unstarted == (FollowupResult::StartFailed { transient: error == 7 })
            && failed == (FollowupResult::StageFailed { transient: error == 7 })
            && refused == FollowupResult::StageRefused(FollowupRefusal::Budget) && empty is NotPending && staged is Staged;
        assert(exact); // checks staged_result_rule with image_update_followup_client::a_started_admission_keeps_its_failure in image_update_followup::a_staged_result_keeps_its_original_error
    }

    proof fn staged_result_has_one_answer<S, D, F: FnOnce(D) -> bool>(
        staged: Result<Result<Option<S>, StageFailure<D>>, D>, transient: F,
        one: FollowupResult, other: FollowupResult,
    )
        requires
            staged matches Err(error) ==> cma_core_store::rules::answers_one_result_to(transient, error),
            staged matches Ok(Err(StageFailure::Driver(error))) ==> cma_core_store::rules::answers_one_result_to(transient, error),
            staged_result_rule(staged, transient, one),
            staged_result_rule(staged, transient, other),
        ensures
            one == other,
    {
    }
}
