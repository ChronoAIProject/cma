use cma_core_store::operation_claims::rules::{FoldedClaimDecision, FoldedClaimOutcome};
use cma_core_store::sandbox_transactions::retirement_admission::rules::*;
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn a_claim_is_asked_before_the_admission(claim: u8, row: u16) {
        let erasing = claim_gate(Some(claim), true, Some(row));
        let stored = claim_gate(Some(claim), false, Some(row));
        let missing = claim_gate::<u8, u16>(Some(claim), false, None);
        let unclaimed = claim_gate::<u8, u16>(None, true, Some(row));
        assert(erasing is Erasing && stored == ClaimGate::Stored(claim, row) && missing is Open && unclaimed is Open); // checks claim_gate_rule with retirement_admission_client::a_claim_is_asked_before_the_admission in retirement_admission::a_claim_is_asked_before_the_admission
    }

    pub fn a_stored_claim_keeps_its_answer(bytes: Vec<u8>) {
        let ghost kept = bytes;
        let replayed = stored_claim_answer::<u8>(FoldedClaimDecision::Replay(bytes));
        let other = stored_claim_answer::<u8>(FoldedClaimDecision::FingerprintMismatch);
        let fallback = stored_claim_answer::<u8>(FoldedClaimDecision::Fallback);
        assert(replayed == FoldedClaimOutcome::<u8>::Replayed(kept) && other is FingerprintMismatch && fallback is Fallback); // checks stored_claim_answer_rule with retirement_admission_client::a_stored_claim_keeps_its_answer in retirement_admission::a_stored_claim_keeps_its_answer
    }

    pub fn an_admitted_change_keeps_its_sandbox(change: u8) {
        let admitted = retained_change_refuses(true, 4, Some(change));
        let last = retained_change_refuses::<u8>(true, u64::MAX, None);
        let free = retained_change_refuses::<u8>(true, 4, None);
        let ignored = retained_change_refuses(false, u64::MAX, Some(change));
        assert(admitted && last && !free && !ignored); // checks retained_change_refuses_rule with retirement_admission_client::an_admitted_change_keeps_its_sandbox in retirement_admission::an_admitted_change_keeps_its_sandbox
    }

    pub fn only_a_retirement_under_its_fence_is_replayed() {
        let unread = replay_hold(MajorOpKind::RetireSandbox, None);
        let held = replay_hold(MajorOpKind::RetireSandbox, Some(FenceCheck::Current));
        let stale = replay_hold(MajorOpKind::RetireSandbox, Some(FenceCheck::StaleFence));
        let newer = replay_hold(MajorOpKind::RetireSandbox, Some(FenceCheck::Superseded));
        let other = replay_hold(MajorOpKind::PauseSandbox, Some(FenceCheck::Current));
        assert(unread is CheckFence && held is Held && stale is Conflict && newer is Conflict && other is Conflict); // checks replay_hold_rule with retirement_admission_client::only_a_retirement_under_its_fence_is_replayed in retirement_admission::only_a_retirement_under_its_fence_is_replayed
    }

    pub fn the_status_names_the_answer() {
        let unsealed = replay_answer(SandboxStatus::Retiring, false);
        let sealed = replay_answer(SandboxStatus::Retiring, true);
        let retired = replay_answer(SandboxStatus::Retired, false);
        assert(unsealed is CompleteAdmission && sealed is Accepted && retired is Retired); // checks replay_answer_rule with retirement_admission_client::the_status_names_the_answer in retirement_admission::the_status_names_the_answer
    }

    pub fn only_a_moved_fence_names_the_replaced_lease(lease: u8) {
        let unmoved = replaced_predecessor(Some(lease), 3, 3);
        let moved = replaced_predecessor(Some(lease), 3, 4);
        assert(unmoved is None && moved == Some(lease)); // checks replaced_predecessor_rule with retirement_admission_client::only_a_moved_fence_names_the_replaced_lease in retirement_admission::only_a_moved_fence_names_the_replaced_lease
    }

    pub fn an_unmoved_fence_waits_for_the_seal() {
        let next = seal_fence(3, 3, Some(2));
        let first = seal_fence(1, 1, None);
        let other = seal_fence(3, 3, Some(4));
        let full = seal_fence(3, 3, Some(u64::MAX));
        let moved = seal_fence(3, 5, Some(2));
        assert(next == SealFence::WithSeal { stored: Some(2u64) } && first == SealFence::WithSeal { stored: None } && other is Conflict && full is Overflow && moved == SealFence::BeforeChildren { stored: Some(4u64) }); // checks seal_fence_rule with retirement_admission_client::an_unmoved_fence_waits_for_the_seal in retirement_admission::an_unmoved_fence_waits_for_the_seal
    }

    pub fn a_parent_is_written_at_its_own_fence() {
        let own = moved_fence_is_written(PreemptionOutcome::Applied { fence: 5 }, 5);
        let other = moved_fence_is_written(PreemptionOutcome::Applied { fence: 6 }, 5);
        let stale = moved_fence_is_written(PreemptionOutcome::StaleFence, 5);
        let newer = moved_fence_is_written(PreemptionOutcome::Superseded, 5);
        assert(own && !other && !stale && !newer); // checks moved_fence_is_written_rule with retirement_admission_client::a_parent_is_written_at_its_own_fence in retirement_admission::a_parent_is_written_at_its_own_fence
    }
}
