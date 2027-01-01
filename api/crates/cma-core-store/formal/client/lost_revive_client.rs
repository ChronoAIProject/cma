use cma_core_store::sandbox_transactions::lost_revive_rules::{
    command_receipt_named, lost_revive_child, lost_revive_recoverable, previous_admission_fence,
    revive_rollback_dispatch, LostReviveChild, LostReviveLease,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn only_a_parked_rollback_of_a_lost_runtime_recovers() {
        let lost = LostReviveLease { phase: OpExecPhase::FencingRollback, runtime_lost: true };
        let recovers = lost_revive_recoverable(true, false, false, Some(lost));
        let running = lost_revive_recoverable(true, true, false, Some(lost));
        let busy = lost_revive_recoverable(true, false, true, Some(lost));
        let active = lost_revive_recoverable(false, false, false, Some(lost));
        let executing = lost_revive_recoverable(true, false, false, Some(LostReviveLease { phase: OpExecPhase::Executing, runtime_lost: true }));
        let other = lost_revive_recoverable(true, false, false, Some(LostReviveLease { phase: OpExecPhase::FencingRollback, runtime_lost: false }));
        let unleased = lost_revive_recoverable(true, false, false, None);
        assert(recovers && !running && !busy && !active && !executing && !other && !unleased); // checks lost_revive_recoverable_rule with lost_revive_client::only_a_parked_rollback_of_a_lost_runtime_recovers in lost_revive::only_a_parked_rollback_of_a_lost_runtime_recovers
    }

    pub fn only_the_current_dispatch_rolls_back(current: u64, lease: u64) {
        let same = |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r };
        let never = |l: u64, r: u64| -> (same: bool) requires false, { true };
        let any = revive_rollback_dispatch(SandboxStatus::Reviving, false, Some(current), lease, same, true);
        let settled = revive_rollback_dispatch(SandboxStatus::Reviving, false, None, lease, never, true);
        let active = revive_rollback_dispatch(SandboxStatus::Active, false, Some(lease), lease, same, true);
        let running = revive_rollback_dispatch(SandboxStatus::Reviving, true, Some(lease), lease, same, true);
        let ordinary = revive_rollback_dispatch(SandboxStatus::Reviving, false, Some(lease), lease, same, false);
        let ghost exact = any == (current == lease) && !settled && !active && !running && !ordinary;
        assert(exact); // checks revive_rollback_dispatch_rule with lost_revive_client::only_the_current_dispatch_rolls_back in lost_revive::only_the_current_dispatch_rolls_back
    }

    pub fn a_child_of_this_revive_is_not_written_again(parked: u64, successor: u64) {
        let same = |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r };
        let free = lost_revive_child(None, successor, |l: u64, r: u64| -> (same: bool) requires false, { true });
        let held = lost_revive_child(Some(parked), successor, same);
        let ghost exact = free is Install && (parked == successor ==> held is Keep)
            && (parked != successor ==> held == LostReviveChild::Replace(parked));
        assert(exact); // checks lost_revive_child_rule with lost_revive_client::a_child_of_this_revive_is_not_written_again in lost_revive::a_child_of_this_revive_is_not_written_again
    }

    pub fn a_first_admission_compares_no_fence() {
        let first = previous_admission_fence(0);
        let later = previous_admission_fence(4);
        assert(first is None && later == Some(4u64)); // checks previous_admission_fence_rule with lost_revive_client::a_first_admission_compares_no_fence in lost_revive::a_child_of_this_revive_is_not_written_again
    }

    pub fn a_receipt_needs_its_exact_digest() {
        proof {
            reveal_strlit("d1");
            reveal_strlit("d2");
            assert("d1"@[1] != "d2"@[1]);
        }
        let exact = command_receipt_named(Some("d1"), "d1");
        let other = command_receipt_named(Some("d2"), "d1");
        let missing = command_receipt_named(None, "d1");
        assert(exact && !other && !missing); // checks command_receipt_named_rule with lost_revive_client::a_receipt_needs_its_exact_digest in lost_revive::a_receipt_needs_its_exact_digest
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::lost_revive_rules::*;

    /// The same inputs have one answer.
    proof fn revive_rollback_dispatch_has_one_answer<L, Call4: FnOnce(L, L) -> bool>(
        status: SandboxStatus, runtime: bool, in_flight: Option<L>, lease: L, same: Call4, runtime_lost: bool, one: bool, other: bool,
    )
        requires
            revive_dispatch_answers(status, runtime, in_flight, lease, same, runtime_lost),
            revive_rollback_dispatch_rule(status, runtime, in_flight, lease, same, runtime_lost, one),
            revive_rollback_dispatch_rule(status, runtime, in_flight, lease, same, runtime_lost, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn lost_revive_child_has_one_answer<L: Copy, Call2: FnOnce(L, L) -> bool>(
        parked: Option<L>, successor: L, same: Call2, one: LostReviveChild<L>, other: LostReviveChild<L>,
    )
        requires
            lost_revive_child_answers(parked, successor, same),
            lost_revive_child_rule(parked, successor, same, one),
            lost_revive_child_rule(parked, successor, same, other),
        ensures
            one == other,
    {
    }
}
